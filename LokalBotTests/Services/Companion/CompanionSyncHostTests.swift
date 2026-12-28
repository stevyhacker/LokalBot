import AVFoundation
import LokalBotSync
import os
import XCTest
@testable import LokalBot

final class CompanionSyncHostTests: XCTestCase {
    private var fixture: CompanionFixtureLibrary!

    override func setUpWithError() throws {
        fixture = try CompanionFixtureLibrary.make()
    }

    override func tearDown() {
        fixture?.remove()
        fixture = nil
    }

    func testRecordsAndPairingGoThroughTheCrate() throws {
        let factory = CompanionServerFactory.live
        let key = factory.generateStaticKey()
        XCTAssertEqual(key.privateKey.count, 32)
        XCTAssertEqual(try factory.publicKey(key.privateKey), key.publicKey)
        let fingerprint = factory.keyFingerprint(key.publicKey)
        XCTAssertEqual(fingerprint.count, 16)
        XCTAssertTrue(CompanionBonjourAdvertiser.instanceName(fingerprint: fingerprint).hasPrefix("LokalBot-"))

        let database = fixture.root.appendingPathComponent("companion", isDirectory: true)
        try FileManager.default.createDirectory(at: database, withIntermediateDirectories: true)
        let server = try factory.makeServer(
            .init(databasePath: database.appendingPathComponent("companion.sqlite").path,
                  macName: "Test Mac", staticPrivateKey: key.privateKey, port: 0),
            CompanionNoEvents())

        let publisher = CompanionPublisher(
            sink: server,
            context: .init(root: fixture.root, activityDatabaseURL: fixture.activityDatabaseURL,
                           sharing: CompanionSharing(), macName: "Test Mac"),
            calendar: fixture.calendar, debounce: .milliseconds(1), clock: { [now = fixture.now] in now })
        publisher.reconcileAll()
        let report = publisher.flush()
        XCTAssertEqual(report.failed, 0)
        XCTAssertGreaterThan(report.changed, 0)
        let meetingKey = fixture.designReview.id.uuidString.lowercased()
        XCTAssertTrue(try server.recordKeys(kind: "meeting").contains(meetingKey))
        XCTAssertTrue(try server.recordKeys(kind: "day").contains(fixture.dayKey))

        publisher.reconcileAll()
        XCTAssertEqual(publisher.flush().changed, 0)
        try FileManager.default.removeItem(at: fixture.designReview.folderURL(in: StorageManager(rootURL: fixture.root)))
        publisher.meetingsChanged([fixture.designReview.id], days: [fixture.designReview.startedAt])
        XCTAssertGreaterThan(publisher.flush().removed, 0)
        XCTAssertFalse(try server.recordKeys(kind: "meeting").contains(meetingKey))

        let offer = try server.beginPairing(addresses: ["192.168.1.20", "100.101.102.103"])
        XCTAssertTrue(offer.qrPayload.hasPrefix("lokalbot://pair?d="), offer.qrPayload)
        XCTAssertGreaterThan(offer.expiresAt, Date())
        XCTAssertLessThanOrEqual(offer.expiresAt, Date().addingTimeInterval(5 * 60 + 5))
        server.cancelPairing()
        XCTAssertEqual(try server.pairedDevices(), [])
        XCTAssertEqual(server.connectedDeviceIDs(), [])
    }

    @MainActor
    func testDeallocatingCompanionHostDuringStartStopsLeakedServer() async throws {
        let startEntered = expectation(description: "server start entered")
        let serverStopped = expectation(description: "leaked server stopped")
        let releaseStart = DispatchSemaphore(value: 0)
        let fakeServer = StubCompanionServer(
            onStart: {
                startEntered.fulfill()
                _ = releaseStart.wait(timeout: .now() + 5)
            },
            onStop: { serverStopped.fulfill() })
        let factory = Self.stubFactory(server: fakeServer) { _ in }

        var host: CompanionHost? = makeStubHost(factory: factory)
        var sharing = CompanionSharing()
        sharing.enabled = true
        host?.apply(sharing)

        await fulfillment(of: [startEntered], timeout: 2)
        host = nil
        releaseStart.signal()
        await fulfillment(of: [serverStopped], timeout: 2)
        XCTAssertEqual(fakeServer.stopCount, 1)
    }

    @MainActor
    func testEventsBridgeAcceptsRecordingsWithoutMainSyncAndStopUnblocksUpload() async throws {
        let capturedEvents = OSAllocatedUnfairLock<CompanionServerEvents?>(initialState: nil)
        let fakeServer = StubCompanionServer(onStart: {}, onStop: {})
        let factory = Self.stubFactory(server: fakeServer) { events in
            capturedEvents.withLock { $0 = events }
        }
        let uploadStarted = expectation(description: "upload started")
        let host = makeStubHost(
            factory: factory,
            importRecording: { _, _ in
                uploadStarted.fulfill()
                try await Task.sleep(for: .seconds(30))
                throw CancellationError()
            })

        var sharing = CompanionSharing()
        sharing.enabled = true
        sharing.acceptsRecordings = true
        host.apply(sharing)

        let deadline = Date().addingTimeInterval(2)
        while !host.isListening, Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(host.isListening)
        let events = try XCTUnwrap(capturedEvents.withLock { $0 })

        XCTAssertTrue(events.acceptsRecordings())
        sharing.acceptsRecordings = false
        host.apply(sharing)
        XCTAssertFalse(events.acceptsRecordings())
        sharing.acceptsRecordings = true
        host.apply(sharing)
        XCTAssertTrue(events.acceptsRecordings())

        let outcomeBox = OSAllocatedUnfairLock<CompanionUploadOutcome?>(initialState: nil)
        let finished = expectation(description: "receiveRecording unblocked")
        let startedAt = Date()
        let fileURL = fixture.root.appendingPathComponent("upload.m4a")
        try Data("audio".utf8).write(to: fileURL)
        let payload = """
        {"id":"\(UUID().uuidString)","title":"Check-in","startedAt":"2026-11-20T10:00:00Z","format":"aac-adts","deviceName":"Phone"}
        """
        DispatchQueue.global(qos: .userInitiated).async {
            let outcome = events.receiveRecording(payload, fileURL: fileURL)
            outcomeBox.withLock { $0 = outcome }
            finished.fulfill()
        }

        await fulfillment(of: [uploadStarted], timeout: 2)
        host.stop()
        await fulfillment(of: [finished], timeout: 2)
        XCTAssertLessThan(Date().timeIntervalSince(startedAt), 5)
        XCTAssertEqual(outcomeBox.withLock { $0 }?.status, .deferred)
        XCTAssertEqual(events.applyOp("{}").status, .deferred)
    }

    @MainActor
    func testBusyMainQueueLeavesPhoneEditPending() async throws {
        let captured = OSAllocatedUnfairLock<CompanionServerEvents?>(initialState: nil)
        let factory = Self.stubFactory(server: StubCompanionServer(onStart: {}, onStop: {})) { events in
            captured.withLock { $0 = events }
        }
        let host = makeStubHost(factory: factory, bridgeTimeouts: .init(opApply: 0.01))
        defer { host.stop() }
        var sharing = CompanionSharing()
        sharing.enabled = true
        host.apply(sharing)
        let deadline = Date().addingTimeInterval(2)
        while !host.isListening, Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(host.isListening)
        let events = try XCTUnwrap(captured.withLock { $0 })
        let result = OSAllocatedUnfairLock<CompanionOpResult?>(initialState: nil)
        let done = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            let response = events.applyOp("{}")
            result.withLock { $0 = response }
            done.signal()
        }
        XCTAssertEqual(done.wait(timeout: .now() + 2), .success)
        XCTAssertEqual(result.withLock { $0 }?.status, .deferred)
    }

    @MainActor
    func testShouldCancelActiveQuestionsWhenSharingNarrows() {
        let base = CompanionSharing()
        XCTAssertFalse(CompanionHost.shouldCancelActiveQuestions(from: base, to: base))

        var noAsk = base
        noAsk.answersQuestions = false
        XCTAssertTrue(CompanionHost.shouldCancelActiveQuestions(from: base, to: noAsk))

        var noMeetings = base
        noMeetings.dataClasses.meetings = false
        XCTAssertTrue(CompanionHost.shouldCancelActiveQuestions(from: base, to: noMeetings))

        var noTitles = base
        noTitles.dataClasses.windowTitles = false
        XCTAssertTrue(CompanionHost.shouldCancelActiveQuestions(from: base, to: noTitles))

        var narrowedHistory = base
        narrowedHistory.history = .days30
        XCTAssertTrue(CompanionHost.shouldCancelActiveQuestions(from: base, to: narrowedHistory))
        XCTAssertFalse(CompanionHost.shouldCancelActiveQuestions(from: narrowedHistory, to: base))

        var recordingsOff = base
        recordingsOff.acceptsRecordings = false
        XCTAssertFalse(CompanionHost.shouldCancelActiveQuestions(from: base, to: recordingsOff))
    }

    @MainActor
    func testApplyUpdatesAcceptsQuestionsAndClearsCachedAnswersWhenNarrowed() async throws {
        let capturedEvents = OSAllocatedUnfairLock<CompanionServerEvents?>(initialState: nil)
        let fakeServer = StubCompanionServer(onStart: {}, onStop: {})
        let factory = Self.stubFactory(server: fakeServer) { events in
            capturedEvents.withLock { $0 = events }
        }
        let host = makeStubHost(factory: factory)
        defer { host.stop() }

        var sharing = CompanionSharing()
        sharing.enabled = true
        sharing.answersQuestions = true
        host.apply(sharing)
        let deadline = Date().addingTimeInterval(2)
        while !host.isListening, Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(host.isListening)
        let events = try XCTUnwrap(capturedEvents.withLock { $0 })
        XCTAssertTrue(events.acceptsQuestions())
        XCTAssertEqual(fakeServer.clearAnswersCount, 0)

        sharing.acceptsRecordings = false
        host.apply(sharing)
        XCTAssertEqual(fakeServer.clearAnswersCount, 0)

        sharing.answersQuestions = false
        host.apply(sharing)
        XCTAssertFalse(events.acceptsQuestions())
        XCTAssertEqual(fakeServer.clearAnswersCount, 1)

        sharing.answersQuestions = true
        host.apply(sharing)
        XCTAssertTrue(events.acceptsQuestions())
        XCTAssertEqual(fakeServer.clearAnswersCount, 1)

        sharing.dataClasses.meetings = false
        host.apply(sharing)
        XCTAssertEqual(fakeServer.clearAnswersCount, 2)
    }

    @MainActor
    private func makeStubHost(
        factory: CompanionServerFactory,
        bridgeTimeouts: CompanionHost.BridgeTimeouts = .standard,
        importRecording: @escaping @MainActor (URL, MeetingImportService.DeviceOrigin) async throws -> Meeting = { _, _ in
            throw CancellationError()
        }
    ) -> CompanionHost {
        let storage = StorageManager(rootURL: fixture.root)
        let outcomes = OutcomeIndex(storage: storage)
        let opApplier = CompanionOpApplier(outcomes: outcomes, meetings: { [] })
        let askResponder = CompanionAskResponder(dependencies: .init(
            settings: { AppSettings() },
            makeEngine: { throw TextEngineError.unavailable("stub") },
            tools: { StubChatToolRunner() },
            meetings: { [] }))
        let receiver = CompanionRecordingReceiver(dependencies: .init(
            meetingExists: { _ in false },
            language: { .english },
            importRecording: importRecording,
            didImport: { _ in }))
        return CompanionHost(
            root: fixture.root,
            activityDatabaseURL: fixture.activityDatabaseURL,
            factory: factory,
            opApplier: opApplier,
            askResponder: askResponder,
            recordingReceiver: receiver,
            language: { .english },
            keyLoader: { _ in
                CompanionStaticKey(privateKey: Data(repeating: 1, count: 32),
                                   publicKey: Data(repeating: 2, count: 32))
            },
            bridgeTimeouts: bridgeTimeouts)
    }

    private static func stubFactory(
        server: StubCompanionServer,
        onCreate: @escaping @Sendable (CompanionServerEvents) -> Void
    ) -> CompanionServerFactory {
        CompanionServerFactory(
            makeServer: { _, events in
                onCreate(events)
                return server
            },
            generateStaticKey: {
                CompanionStaticKey(privateKey: Data(repeating: 1, count: 32),
                                   publicKey: Data(repeating: 2, count: 32))
            },
            publicKey: { _ in Data(repeating: 2, count: 32) },
            keyFingerprint: { _ in "0123456789abcdef" },
            localAddresses: { ["127.0.0.1"] })
    }
}

@MainActor
private final class StubChatToolRunner: ChatToolRunner {
    var specs: [ChatToolSpec] { [] }
    func libraryOverview() -> String { "" }
    func run(_ call: ChatToolCall) async -> ChatToolResult {
        ChatToolResult(text: "", summary: "")
    }
}

private final class StubCompanionServer: CompanionServer, @unchecked Sendable {
    private let onStart: @Sendable () -> Void
    private let onStop: @Sendable () -> Void
    private let stops = OSAllocatedUnfairLock(initialState: 0)
    private let clears = OSAllocatedUnfairLock(initialState: 0)

    init(onStart: @escaping @Sendable () -> Void, onStop: @escaping @Sendable () -> Void) {
        self.onStart = onStart
        self.onStop = onStop
    }

    var stopCount: Int { stops.withLock { $0 } }
    var clearAnswersCount: Int { clears.withLock { $0 } }

    func start() throws { onStart() }
    func stop() {
        stops.withLock { $0 += 1 }
        onStop()
    }
    func boundPort() -> Int { 51_234 }
    func beginPairing(addresses: [String]) throws -> CompanionPairingOffer {
        CompanionPairingOffer(qrPayload: "lokalbot://pair?d=stub", pairingID: "stub", expiresAt: Date().addingTimeInterval(60))
    }
    func cancelPairing() {}
    func clearAnswers() { clears.withLock { $0 += 1 } }
    func pairedDevices() throws -> [CompanionPairedDevice] { [] }
    func removeDevice(id: String) throws {}
    func connectedDeviceIDs() -> Set<String> { [] }
    func publish(kind: String, key: String, bodyJSON: String) throws -> Bool { false }
    func remove(kind: String, key: String) throws -> Bool { false }
    func recordKeys(kind: String) throws -> [String] { [] }
    func setManifest(bodyJSON: String) throws {}
}

final class CompanionRecordingTripTests: XCTestCase {
    @MainActor
    func testARecordingFromAPairedDeviceBecomesAMeeting() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("CompanionTrip-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        var added: [Meeting] = []
        let receiver = CompanionRecordingReceiver(dependencies: .init(
            meetingExists: { id in added.contains { $0.id == id } },
            language: { .english },
            importRecording: { url, origin in
                try await MeetingImportService.importDeviceRecording(from: url, origin: origin, storage: storage)
            },
            didImport: { added.append($0) }))
        let factory = CompanionServerFactory.live
        let events = CompanionTripEvents(receiver: receiver)
        let server = try CompanionSyncServer(
            configuration: .init(databasePath: root.appendingPathComponent("companion/companion.sqlite").path,
                                 macName: "Test Mac", staticPrivateKey: factory.generateStaticKey().privateKey, port: 0),
            events: events, loopbackOnly: true)
        try server.start()
        addTeardownBlock { server.stop() }
        let client = try SyncClient(config: ClientConfig(
            dbPath: root.appendingPathComponent("phone/companion.sqlite").path,
            deviceId: UUID().uuidString, deviceName: "Test iPad", platform: "ipados",
            staticPrivateKey: factory.generateStaticKey().privateKey))
        let offer = try server.beginPairing(addresses: ["127.0.0.1"])
        let sample = root.appendingPathComponent("sample.aac")
        try CompanionTripEvents.writeSpeechlessADTS(to: sample)

        let (id, report) = try await Task.detached {
            _ = try client.pair(payload: offer.qrPayload)
            let draft = try client.beginRecording(title: "Site visit")
            try FileManager.default.copyItem(atPath: sample.path, toPath: draft.filePath)
            _ = try client.finishRecording(id: draft.id, durationSeconds: 2)
            return (draft.id, try client.uploadRecordings(extraAddresses: [], listener: CompanionTripProgress()))
        }.value

        XCTAssertEqual(report.uploaded, 1)
        let meeting = try XCTUnwrap(added.first)
        XCTAssertEqual(meeting.id, UUID(uuidString: id))
        XCTAssertEqual(meeting.title, "Site visit")
        XCTAssertEqual(meeting.appName, "Test iPad")
        XCTAssertNotNil(MeetingAudioFiles.transcribableURL(for: .mic, in: meeting.folderURL(in: storage)))
        XCTAssertEqual(try client.recordings().first?.state, "uploaded")
    }
}

private final class CompanionTripProgress: UploadListener, @unchecked Sendable {
    func onProgress(recordingId: String, sentBytes: UInt64, totalBytes: UInt64) {}
}

private final class CompanionTripEvents: CompanionServerEvents, @unchecked Sendable {
    private let receiver: CompanionRecordingReceiver

    init(receiver: CompanionRecordingReceiver) {
        self.receiver = receiver
    }

    static func writeSpeechlessADTS(to url: URL) throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 44_100, channels: 1))
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 88_200))
        buffer.frameLength = 88_200
        let samples = try XCTUnwrap(buffer.floatChannelData)[0]
        for index in 0..<88_200 { samples[index] = 0.2 * sinf(Float(index) * 2 * .pi * 220 / 44_100) }
        let file = try AVAudioFile(forWriting: url, settings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 44_100,
            AVNumberOfChannelsKey: 1, AVEncoderBitRateKey: 64_000,
        ])
        try file.write(from: buffer)
    }

    func approvePairing(deviceName: String, platform: String) -> Bool { true }
    func applyOp(_ json: String) -> CompanionOpResult { CompanionOpResult(status: .rejected) }
    func acceptsQuestions() -> Bool { false }
    func ask(_ requestJSON: String, output: CompanionAskOutput) { output.failed("not in tests") }
    func devicesChanged() {}
    func acceptsRecordings() -> Bool { true }

    func receiveRecording(_ json: String, fileURL: URL) -> CompanionUploadOutcome {
        let finished = DispatchSemaphore(value: 0)
        let outcome = OSAllocatedUnfairLock<CompanionUploadOutcome?>(initialState: nil)
        Task { @MainActor [receiver] in
            let result = await receiver.receive(json, fileURL: fileURL)
            outcome.withLock { $0 = result }
            finished.signal()
        }
        finished.wait()
        return outcome.withLock { $0 } ?? .deferred("no answer")
    }
}

private final class CompanionNoEvents: CompanionServerEvents {
    func approvePairing(deviceName: String, platform: String) -> Bool { false }
    func applyOp(_ json: String) -> CompanionOpResult { CompanionOpResult(status: .rejected) }
    func acceptsQuestions() -> Bool { false }
    func ask(_ requestJSON: String, output: CompanionAskOutput) { output.failed("not in tests") }
    func devicesChanged() {}
    func acceptsRecordings() -> Bool { false }
    func receiveRecording(_ json: String, fileURL: URL) -> CompanionUploadOutcome { .rejected("not in tests") }
}
