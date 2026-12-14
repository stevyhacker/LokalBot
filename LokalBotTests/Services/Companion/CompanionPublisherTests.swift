import os
import XCTest
@testable import LokalBot

final class CompanionPublisherTests: XCTestCase {
    private var fixture: CompanionFixtureLibrary!
    private var sink: InMemoryCompanionSink!

    override func setUpWithError() throws {
        fixture = try CompanionFixtureLibrary.make()
        sink = InMemoryCompanionSink()
    }

    override func tearDown() {
        fixture?.remove()
        fixture = nil
        sink = nil
    }

    private func publisher(_ sharing: CompanionSharing = CompanionSharing()) -> CompanionPublisher {
        CompanionPublisher(
            sink: sink,
            context: .init(root: fixture.root, activityDatabaseURL: fixture.activityDatabaseURL,
                           sharing: sharing, macName: "Test Mac"),
            calendar: fixture.calendar, debounce: .milliseconds(1), clock: { [now = fixture.now] in now })
    }

    private var designKey: String { fixture.designReview.id.uuidString.lowercased() }

    func testReconcilePublishesEveryRecordAndTheManifest() {
        let publisher = publisher()
        publisher.reconcileAll()
        let report = publisher.flush()
        XCTAssertEqual(report.failed, 0)
        XCTAssertEqual(report.published, report.changed)
        XCTAssertNotNil(sink.body(.meeting, designKey))
        XCTAssertNotNil(sink.body(.transcript, designKey))
        XCTAssertNotNil(sink.body(.day, fixture.dayKey))
        XCTAssertFalse(sink.records["person", default: [:]].isEmpty)
        XCTAssertNotNil(sink.manifest)

        publisher.reconcileAll()
        XCTAssertEqual(publisher.flush().changed, 0)
    }

    func testNarrowingTheScopeWithdrawsRecords() {
        let publisher = publisher()
        publisher.reconcileAll()
        publisher.flush()
        let olderKey = fixture.olderMeeting.id.uuidString.lowercased()
        XCTAssertNotNil(sink.body(.meeting, olderKey))

        var sharing = CompanionSharing(history: .days30)
        sharing.dataClasses.transcripts = false
        publisher.update(context: .init(root: fixture.root, activityDatabaseURL: fixture.activityDatabaseURL,
                                        sharing: sharing, macName: "Test Mac"))
        let report = publisher.flush()
        XCTAssertGreaterThan(report.removed, 0)
        XCTAssertNil(sink.body(.meeting, olderKey), "out-of-window meetings become tombstones")
        XCTAssertNil(sink.body(.transcript, designKey), "a class turned off is withdrawn")
        XCTAssertNotNil(sink.body(.meeting, designKey))
        XCTAssertTrue(sink.tombstones.contains { $0.kind == "transcript" && $0.key == designKey })
    }

    func testDeletedMeetingBecomesATombstone() throws {
        let publisher = publisher()
        publisher.reconcileAll()
        publisher.flush()
        let storage = StorageManager(rootURL: fixture.root)
        try FileManager.default.removeItem(at: fixture.designReview.folderURL(in: storage))

        publisher.meetingsChanged([fixture.designReview.id], days: [fixture.designReview.startedAt])
        publisher.flush()
        XCTAssertNil(sink.body(.meeting, designKey))
        XCTAssertNil(sink.body(.transcript, designKey))
        let day = try XCTUnwrap(sink.body(.day, fixture.dayKey))
        XCTAssertFalse((day["meetingIds"] as? [String] ?? []).contains(designKey))
    }

    func testStatusChangeIsRepublishedBeforeReturning() throws {
        let publisher = publisher()
        publisher.reconcileAll()
        publisher.flush()
        let folder = fixture.designReview.folderURL(in: StorageManager(rootURL: fixture.root))
        var state = MeetingOutcomeStore.loadState(from: folder)
        state.actions["act-deck"] = .init(status: .done, userEdited: true)
        try MeetingOutcomeStore.writeState(state, to: folder)

        XCTAssertTrue(publisher.republishNow(meetingID: fixture.designReview.id))
        let meeting = try XCTUnwrap(sink.body(.meeting, designKey))
        let actions = try XCTUnwrap(meeting["actions"] as? [[String: Any]])
        XCTAssertEqual(actions.first { $0["id"] as? String == "act-deck" }?["status"] as? String, "done")
    }

    func testRepublishNowUnblocksOnStopAndDoesNotRetainPublisher() async {
        let sink = BlockingCompanionSink()
        var retained: CompanionPublisher? = CompanionPublisher(
            sink: sink,
            context: .init(root: fixture.root, activityDatabaseURL: fixture.activityDatabaseURL,
                           sharing: CompanionSharing(), macName: "Test Mac"),
            calendar: fixture.calendar, debounce: .seconds(60), clock: { [now = fixture.now] in now })
        weak var weakPublisher = retained

        retained?.reconcileAll()
        let publishStarted = expectation(description: "republish entered queue")
        sink.onPublish = { publishStarted.fulfill() }

        let resultBox = OSAllocatedUnfairLock<Bool?>(initialState: nil)
        let done = expectation(description: "republish returned")
        let startedAt = Date()
        let meetingID = fixture.designReview.id
        if let publisherRef = retained {
            DispatchQueue.global(qos: .utility).async {
                resultBox.withLock { $0 = publisherRef.republishNow(meetingID: meetingID, timeout: 30) }
                done.fulfill()
            }
        }

        await fulfillment(of: [publishStarted], timeout: 2)
        retained?.stop()
        await fulfillment(of: [done], timeout: 2)
        XCTAssertEqual(resultBox.withLock { $0 }, false)
        XCTAssertLessThan(Date().timeIntervalSince(startedAt), 5)

        sink.unblock()
        retained = nil
        let deadline = Date().addingTimeInterval(2)
        while weakPublisher != nil, Date() < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertNil(weakPublisher)
    }

    func testRepublishNowAsyncRepublishesAndRespectsCancellation() async throws {
        let publisher = publisher()
        publisher.reconcileAll()
        publisher.flush()
        let folder = fixture.designReview.folderURL(in: StorageManager(rootURL: fixture.root))
        var state = MeetingOutcomeStore.loadState(from: folder)
        state.actions["act-deck"] = .init(status: .done, userEdited: true)
        try MeetingOutcomeStore.writeState(state, to: folder)

        let ok = await publisher.republishNowAsync(meetingID: fixture.designReview.id)
        XCTAssertTrue(ok)
        let meeting = try XCTUnwrap(sink.body(.meeting, designKey))
        let actions = try XCTUnwrap(meeting["actions"] as? [[String: Any]])
        XCTAssertEqual(actions.first { $0["id"] as? String == "act-deck" }?["status"] as? String, "done")

        let blockingSink = BlockingCompanionSink()
        let slowPublisher = CompanionPublisher(
            sink: blockingSink,
            context: .init(root: fixture.root, activityDatabaseURL: fixture.activityDatabaseURL,
                           sharing: CompanionSharing(), macName: "Test Mac"),
            calendar: fixture.calendar, debounce: .seconds(60), clock: { [now = fixture.now] in now })
        let blocked = expectation(description: "slow publish started")
        blockingSink.onPublish = { blocked.fulfill() }
        let startedAt = Date()
        let task = Task { await slowPublisher.republishNowAsync(meetingID: fixture.designReview.id, timeout: .seconds(30)) }
        await fulfillment(of: [blocked], timeout: 2)
        task.cancel()
        let cancelledResult = await task.value
        XCTAssertFalse(cancelledResult)
        XCTAssertLessThan(Date().timeIntervalSince(startedAt), 5)
        slowPublisher.stop()
        blockingSink.unblock()
    }
}

private final class BlockingCompanionSink: CompanionRecordSink, @unchecked Sendable {
    private let gate = DispatchSemaphore(value: 0)
    private let state = OSAllocatedUnfairLock(initialState: (signaled: false, unblocked: false))
    var onPublish: (@Sendable () -> Void)?

    func unblock() {
        let shouldSignal = state.withLock { current -> Bool in
            guard !current.unblocked else { return false }
            current.unblocked = true
            return true
        }
        if shouldSignal { gate.signal() }
    }

    func publish(kind: String, key: String, bodyJSON: String) throws -> Bool {
        let notify = state.withLock { current -> Bool in
            guard !current.signaled else { return false }
            current.signaled = true
            return true
        }
        if notify { onPublish?() }
        if !state.withLock({ $0.unblocked }) {
            _ = gate.wait(timeout: .now() + 10)
        }
        return true
    }

    func remove(kind: String, key: String) throws -> Bool { false }
    func recordKeys(kind: String) throws -> [String] { [] }
    func setManifest(bodyJSON: String) throws {}
}
