import Combine
import XCTest
@testable import LokalBot

@MainActor
final class OutcomeReloadTests: XCTestCase {
    private var root: URL!
    private var storage: StorageManager!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-outcome-reload-\(UUID().uuidString)", isDirectory: true)
        storage = StorageManager(rootURL: root)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    func testLoadingUnchangedFilesTwiceGivesEqualProjections() throws {
        for (name, meeting) in try variedMeetings() {
            let first = try XCTUnwrap(load(meeting), name)
            waitForClock()
            XCTAssertEqual(try XCTUnwrap(load(meeting), name), first, name)
        }
    }

    func testReloadingUnchangedMeetingsPublishesNothing() async throws {
        let meetings = try variedMeetings().map(\.meeting)
        let index = OutcomeIndex(storage: storage)
        index.refresh(meetings: meetings)
        let projections = index.projections, threads = index.allActionThreads
        XCTAssertFalse(threads.isEmpty)
        waitForClock()

        var publishes = 0
        let observer = index.objectWillChange.sink { publishes += 1 }
        for meeting in meetings {
            index.refresh(meeting: meeting)
            await index.refreshInBackground(meeting: meeting)
        }
        await index.refreshInBackground(meetings: meetings)
        withExtendedLifetime(observer) {}

        XCTAssertEqual(publishes, 0)
        XCTAssertEqual(index.projections, projections)
        XCTAssertEqual(index.allActionThreads, threads)
    }

    func testReloadPicksUpFilesChangedElsewhere() throws {
        let meeting = try makeMeeting("Changed elsewhere")
        let folder = meeting.folderURL(in: storage)
        try outcomes("Send the plan").write(to: folder)
        let index = OutcomeIndex(storage: storage)
        index.refresh(meeting: meeting)
        var publishes = 0
        let observer = index.objectWillChange.sink { publishes += 1 }

        try outcomes("Send the budget").write(to: folder)
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.allActionThreads.flatMap(\.references).map(\.text), ["Send the budget"])
        XCTAssertTrue(try XCTUnwrap(index.projection(for: meeting.id)).followUp.body.contains("Send the budget"))
        XCTAssertGreaterThan(publishes, 0)

        let actionID = try XCTUnwrap(index.projection(for: meeting.id)?.outcomes.actionItems.first?.id)
        try MeetingOutcomeStore.writeState(
            .init(actions: [actionID: .init(status: .done, userEdited: true)]), to: folder)
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.allActionThreads.map(\.status), [.done])

        try Data("{".utf8).write(to: folder.appendingPathComponent(MeetingOutcomeState.fileName))
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.allActionThreads.map(\.status), [.open])

        try MeetingOutcomeStore.writeFollowUp(.init(subject: "Edited elsewhere", seeded: false), to: folder)
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.projection(for: meeting.id)?.followUp.subject, "Edited elsewhere")

        try Data("{".utf8).write(to: folder.appendingPathComponent(FollowUpDraft.fileName))
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.projection(for: meeting.id)?.followUp.seeded, true)

        try FileManager.default.removeItem(at: folder)
        index.refresh(meeting: meeting)
        XCTAssertNil(index.projection(for: meeting.id))
        XCTAssertTrue(index.allActionThreads.isEmpty)
        withExtendedLifetime(observer) {}
    }

    func testSavingAnOutlineRecordsTheTimeOfTheSave() throws {
        let meeting = try makeMeeting("Follow up")
        try outcomes("Send the plan").write(to: meeting.folderURL(in: storage))
        let index = OutcomeIndex(storage: storage)
        index.refresh(meeting: meeting)
        var draft = try XCTUnwrap(index.projection(for: meeting.id)?.followUp)
        XCTAssertEqual(draft.updatedAt, meeting.startedAt.outcomePersistedTimestamp)
        XCTAssertTrue(draft.seeded)

        draft.subject = "Plan"
        let before = Date().outcomePersistedTimestamp
        XCTAssertTrue(index.saveFollowUp(draft, meetingID: meeting.id))
        let saved = try XCTUnwrap(index.projection(for: meeting.id)?.followUp)
        XCTAssertGreaterThanOrEqual(saved.updatedAt, before)
        XCTAssertFalse(saved.seeded)

        waitForClock()
        index.refresh(meeting: meeting)
        XCTAssertEqual(index.projection(for: meeting.id)?.followUp, saved)
    }

    private func variedMeetings() throws -> [(name: String, meeting: Meeting)] {
        let plain = try makeMeeting("Plain")
        try outcomes("Send the plan").write(to: plain.folderURL(in: storage))

        let empty = try makeMeeting("Empty")
        try MeetingOutcomes().write(to: empty.folderURL(in: storage))

        let legacy = try makeMeeting("Legacy")
        try Data(#"{"action_items":[{"text":"Book the room","owner":"Me"},{"text":"Call the venue"}],"decisions":["Use the small room"]}"#.utf8)
            .write(to: legacy.folderURL(in: storage).appendingPathComponent(MeetingOutcomes.fileName))

        let edited = try makeMeeting("Edited")
        let editedOutcomes = outcomes("Review the contract")
        try editedOutcomes.write(to: edited.folderURL(in: storage))
        try MeetingOutcomeStore.writeState(.init(actions: [
            editedOutcomes.actionItems[0].id: .init(
                status: .deferred, ownerOverride: "Ana", dueOverride: "Friday",
                textCorrection: "Review the lease", userEdited: true),
        ]), to: edited.folderURL(in: storage))

        let saved = try makeMeeting("Saved draft")
        try outcomes("Share the notes").write(to: saved.folderURL(in: storage))
        try MeetingOutcomeStore.writeFollowUp(
            .init(subject: "Notes", body: "Attached.", seeded: false), to: saved.folderURL(in: storage))

        let damaged = try makeMeeting("Damaged extras")
        try outcomes("Fix the build").write(to: damaged.folderURL(in: storage))
        for file in [MeetingOutcomeState.fileName, FollowUpDraft.fileName] {
            try Data("{".utf8).write(to: damaged.folderURL(in: storage).appendingPathComponent(file))
        }
        return [("plain", plain), ("empty", empty), ("legacy", legacy), ("edited", edited),
                ("saved draft", saved), ("damaged extras", damaged)]
    }

    private func outcomes(_ action: String) -> MeetingOutcomes {
        MeetingOutcomes(
            actionItems: [.init(text: action, owner: "Me", due: "tomorrow", citations: [
                .init(segmentID: "segment-1", start: 1, end: 2, speaker: "me", excerpt: action),
            ])],
            decisions: ["Ship on Monday"], openQuestions: ["Who signs?"])
    }

    private func makeMeeting(_ title: String) throws -> Meeting {
        let startedAt = Date(timeIntervalSince1970: 1_790_000_000.123_456)
        let path = try storage.reserveMeetingFolder(title: title, startedAt: startedAt)
        return Meeting(id: UUID(), title: title, appName: "Zoom", startedAt: startedAt,
                       endedAt: startedAt.addingTimeInterval(1_800), relativePath: path)
    }

    private func load(_ meeting: Meeting) -> MeetingOutcomeProjection? {
        MeetingOutcomeProjection.load(for: meeting, root: root)
    }

    private func waitForClock() {
        Thread.sleep(forTimeInterval: 0.01)
    }
}
