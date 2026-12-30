import Foundation
import Testing
@testable import LokalBotCompanionKit

@MainActor
private final class FakeCapture: AudioCapture {
    var onEvent: ((AudioCaptureEvent) -> Void)?
    var currentTime: TimeInterval = 0
    var level: Float = 0
    var permission = true
    var startError: Error?
    var writes = true
    private(set) var url: URL?
    private(set) var stopped = 0
    private(set) var resumed = 0

    func requestPermission() async -> Bool { permission }

    func start(url: URL) throws {
        if let startError { throw startError }
        self.url = url
        if writes { try Data([0xFF, 0xF1, 0x50]).write(to: url) }
        currentTime = 12.5
    }

    func resume() throws { resumed += 1 }

    func stop() -> TimeInterval {
        stopped += 1
        return currentTime
    }
}

private struct Boom: LocalizedError {
    var errorDescription: String? { "The microphone is busy." }
}

@MainActor
private func pairedSession(reachable: Bool = true) async throws -> CompanionSession {
    let status = SyncStatus(paired: true, lastSyncAt: Date(), lastAddress: "192.168.1.20:17890", macName: "Dev Mac")
    let store = try FixtureStore.sampleLibrary(configuration: .init(pairedStatus: status, macReachable: reachable))
    let session = CompanionSession(store: store)
    await session.start()
    return session
}

@Suite("Recording")
@MainActor
struct RecordingModelTests {
    @Test func recordingGoesToTheMacWhenStopped() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)

        await model.begin()
        #expect(model.isPresented)
        #expect(model.phase == .recording)
        #expect(session.recordings.first?.state == .recording)
        model.title = "  Site visit "

        await model.stop()
        #expect(model.phase == .idle)
        #expect(!model.isPresented)
        #expect(capture.stopped == 1)
        let row = try #require(session.recordings.first)
        #expect(row.state == .uploaded)
        #expect(row.title == "Site visit")
        #expect(row.durationSeconds == 12.5)
        #expect(!FileManager.default.fileExists(atPath: try #require(capture.url).path), "the audio left the device")
    }

    @Test func aRecordingWaitsWhileTheMacIsAway() async throws {
        let session = try await pairedSession(reachable: false)
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        await model.stop()
        #expect(session.recordings.first?.state == .waiting)
        #expect(FileManager.default.fileExists(atPath: try #require(capture.url).path))
        try? FileManager.default.removeItem(at: try #require(capture.url))
    }

    @Test func aRefusedMicrophoneRecordsNothing() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        capture.permission = false
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        #expect(model.isPresented)
        #expect(model.microphoneDenied)
        #expect(model.phase == .idle)
        #expect(session.recordings.isEmpty)
    }

    @Test func aRecorderThatWontStartLeavesNoRow() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        capture.startError = Boom()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        #expect(model.phase == .idle)
        #expect(model.errorMessage == "The microphone is busy.")
        #expect(session.recordings.isEmpty)
    }

    @Test func stoppingWithNothingWrittenSaysSo() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        capture.writes = false
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        await model.stop()
        #expect(model.errorMessage == "Nothing was recorded.")
        #expect(session.recordings.isEmpty)
    }

    @Test func discardLeavesNothing() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        await model.discard()
        #expect(capture.stopped == 1)
        #expect(!model.isPresented)
        #expect(session.recordings.isEmpty)
    }

    @Test func aCallPausesAndResumeCarriesOn() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        capture.onEvent?(.interrupted)
        #expect(model.phase == .interrupted)
        model.resume()
        #expect(capture.resumed == 1)
        #expect(model.phase == .recording)
        capture.onEvent?(.interrupted)
        capture.onEvent?(.resumed)
        #expect(model.phase == .recording)
        await model.stop()
    }

    @Test func aRecorderFailureKeepsTheRecordingAndSaysSo() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        capture.onEvent?(.failed)
        for _ in 0..<500 where session.recordings.first?.state != .uploaded {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(model.phase == .idle)
        #expect(model.errorMessage?.contains("saved") == true)
        #expect(session.recordings.first?.state == .uploaded)
    }

    @Test func beingRemovedStopsTheRecorder() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        await session.removeThisDevice()
        model.sessionModeChanged()
        #expect(capture.stopped == 1)
        #expect(model.phase == .idle)
        #expect(!model.isPresented)
        #expect(session.recordings.isEmpty)
    }

    @Test func aSecondTapOnRecordStartsNothingMore() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        async let first: Void = model.begin()
        async let second: Void = model.begin()
        _ = await (first, second)
        #expect(session.recordings.count == 1)
        await model.stop()
    }

    @Test func beingRemovedByTheMacKeepsWhatWasRecorded() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        let store = try #require(session.store as? FixtureStore)
        await store.forgetPairingKeepingRecordings()
        await session.refresh()
        model.sessionModeChanged()
        for _ in 0..<500 where session.recordings.first?.state != .waiting {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(capture.stopped == 1)
        #expect(session.recordings.first?.state == .waiting)
        try? FileManager.default.removeItem(at: try #require(capture.url))
    }

    @Test func aCallAsksForAttentionAndComingBackClearsIt() async throws {
        let session = try await pairedSession()
        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        var interruptions = 0
        var resumes = 0
        model.onInterrupted = { interruptions += 1 }
        model.onResumed = { resumes += 1 }
        await model.begin()
        capture.onEvent?(.interrupted)
        #expect(interruptions == 1)
        model.resume()
        #expect(resumes == 1)
        await model.stop()
    }

    @Test func aRecordingCutShortIsKeptAtLaunch() async throws {
        let status = SyncStatus(paired: true, macName: "Dev Mac")
        let store = try FixtureStore.sampleLibrary(configuration: .init(pairedStatus: status, macReachable: false))
        await store.setRecordings([RecordingItem(id: "a", state: .recording, startedAt: Date())])
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.recordings.first?.state == .waiting)
    }

    @Test func unpairedRecordingSavesLocallyAndUploadsAfterPairing() async throws {
        let store = FixtureStore(envelopes: [])
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.mode == .unpaired)

        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        #expect(model.phase == .recording)
        model.title = "Coffee chat"
        await model.stop()

        let held = try #require(session.recordings.first)
        #expect(held.state == .waiting)
        #expect(held.title == "Coffee chat")
        #expect(held.durationSeconds == 12.5)
        let audioURL = try #require(capture.url)
        #expect(FileManager.default.fileExists(atPath: audioURL.path))

        await store.simulatePairing(macName: "Work Linux")
        await session.refresh()
        #expect(session.mode == .paired)
        await session.uploadRecordings()

        let uploaded = try #require(session.recordings.first)
        #expect(uploaded.state == .uploaded)
        #expect(!FileManager.default.fileExists(atPath: audioURL.path))
    }

    @Test func sampleModeAllowsRecordingAndLeavingSampleKeepsRecordings() async throws {
        let store = try FixtureStore.sampleLibrary()
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.mode == .sample)

        let capture = FakeCapture()
        let model = RecordingModel(session: session, capture: capture)
        await model.begin()
        model.title = "Walkthrough"
        await model.stop()

        #expect(session.recordings.count == 1)
        #expect(session.recordings.first?.state == .waiting)

        await session.removeThisDevice()
        #expect(session.mode == .unpaired)
        #expect(session.recordings.count == 1)
        #expect(session.recordings.first?.title == "Walkthrough")
        try? FileManager.default.removeItem(at: try #require(capture.url))
    }
}

@Suite("Unpaired recordings vault")
struct UnpairedRecordingsVaultTests {
    private final class Clock: @unchecked Sendable {
        var now: Date
        init(_ start: Date) { self.now = start }
    }

    @Test func persistsRecoversRenamesAndDeletesRecordings() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let clock = Clock(Date(timeIntervalSince1970: 1_760_000_000))
        let vault = UnpairedRecordingsVault(directory: directory, now: { clock.now })

        let first = try await vault.begin(title: "Kickoff")
        try Data([0xFF, 0xF1, 0x50]).write(to: URL(fileURLWithPath: first.filePath))
        let finished = try await vault.finish(id: first.id, durationSeconds: 45)
        #expect(finished.state == .waiting)
        #expect(finished.byteCount == 3)
        #expect(finished.durationSeconds == 45)

        clock.now = clock.now.addingTimeInterval(60)
        let crashed = try await vault.begin(title: "")
        try Data([0xFF, 0xF1, 0x50, 0x80]).write(to: URL(fileURLWithPath: crashed.filePath))

        clock.now = clock.now.addingTimeInterval(60)
        let empty = try await vault.begin(title: "Empty")
        _ = empty

        let reopened = UnpairedRecordingsVault(directory: directory)
        let recovered = try await reopened.recover()
        #expect(recovered == 1)
        let rows = await reopened.recordings()
        #expect(rows.count == 2)
        #expect(rows.map(\.id) == [crashed.id, first.id])

        let migrationOrder = await reopened.waitingForMigration()
        #expect(migrationOrder.map(\.id) == [first.id, crashed.id])

        try await reopened.setTitle(id: crashed.id, title: "Recovered notes")
        #expect(await reopened.recordings().first?.title == "Recovered notes")

        try await reopened.discard(id: first.id)
        #expect(!FileManager.default.fileExists(atPath: first.filePath))
        #expect(await reopened.recordings().map(\.id) == [crashed.id])

        try await reopened.removeAll()
        #expect(await reopened.recordings().isEmpty)
        #expect(!FileManager.default.fileExists(atPath: directory.path))
    }

    @Test func anUnreadableIndexIsNeverReplaced() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-corrupt-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let index = directory.appendingPathComponent("index.json")
        let original = Data("[{\"id\":".utf8)
        try original.write(to: index)

        let vault = UnpairedRecordingsVault(directory: directory)
        #expect(await vault.recordings().isEmpty)
        await #expect(throws: (any Error).self) {
            try await vault.begin(title: "New")
        }
        #expect(try Data(contentsOf: index) == original)
    }

    @Test func finishingEmptyFileRejectsAndCleansUp() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-empty-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let vault = UnpairedRecordingsVault(directory: directory)
        let draft = try await vault.begin(title: nil)
        await #expect(throws: CompanionStoreError.failed("Nothing was recorded.")) {
            try await vault.finish(id: draft.id, durationSeconds: 5)
        }
        #expect(await vault.recordings().isEmpty)
    }

    private final class AtomicCounter: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0

        func increment() {
            lock.withLock { value += 1 }
        }

        var count: Int {
            lock.withLock { value }
        }
    }

    private actor MigrationRecorder {
        private(set) var importedIDs: [String] = []

        func recordImport(_ id: String) {
            importedIDs.append(id)
        }
    }

    private func seedWaitingRecording(
        in vault: UnpairedRecordingsVault,
        title: String,
        clock: Clock,
        advanceSeconds: TimeInterval = 60
    ) async throws -> RecordingItem {
        clock.now = clock.now.addingTimeInterval(advanceSeconds)
        let draft = try await vault.begin(title: title)
        try Data([0xFF, 0xF1, 0x50, 0x80]).write(to: URL(fileURLWithPath: draft.filePath))
        return try await vault.finish(id: draft.id, durationSeconds: 15)
    }

    @Test func migrationStopsBetweenItemsWhenCancelled() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-cancel-batch-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let clock = Clock(Date(timeIntervalSince1970: 1_760_000_000))
        let vault = UnpairedRecordingsVault(directory: directory, now: { clock.now })
        let first = try await seedWaitingRecording(in: vault, title: "First", clock: clock)
        let second = try await seedWaitingRecording(in: vault, title: "Second", clock: clock)
        let third = try await seedWaitingRecording(in: vault, title: "Third", clock: clock)

        let migrator = UnpairedRecordingsMigrator(vault: vault)
        let recorder = MigrationRecorder()
        let errors = AtomicCounter()
        let firstStarted = AsyncStream<Void>.makeStream()
        let releaseFirst = AsyncStream<Void>.makeStream()

        let task = Task {
            await migrator.migrate(
                canMigrate: { true },
                importItem: { item in
                    await recorder.recordImport(item.id)
                    if item.id == first.id {
                        firstStarted.continuation.yield()
                        var iterator = releaseFirst.stream.makeAsyncIterator()
                        _ = await iterator.next()
                    }
                },
                onError: { _ in
                    errors.increment()
                }
            )
        }

        var startedIterator = firstStarted.stream.makeAsyncIterator()
        _ = await startedIterator.next()
        task.cancel()
        releaseFirst.continuation.yield()
        await task.value

        #expect(await recorder.importedIDs == [first.id])
        #expect(errors.count == 0)
        #expect(await vault.waitingForMigration().map(\.id) == [second.id, third.id])

        await migrator.migrate(
            canMigrate: { true },
            importItem: { item in
                await recorder.recordImport(item.id)
            }
        )
        #expect(await recorder.importedIDs == [first.id, second.id, third.id])
        #expect(await vault.waitingForMigration().isEmpty)
    }

    @Test func cancelledMigrationWaiterExitsWithoutBlockingOnGateHolder() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-cancel-waiter-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let clock = Clock(Date(timeIntervalSince1970: 1_760_000_000))
        let vault = UnpairedRecordingsVault(directory: directory, now: { clock.now })
        let first = try await seedWaitingRecording(in: vault, title: "Held", clock: clock)
        let migrator = UnpairedRecordingsMigrator(vault: vault)

        let holderStarted = AsyncStream<Void>.makeStream()
        let releaseHolder = AsyncStream<Void>.makeStream()
        let holderRecorder = MigrationRecorder()
        let holder = Task {
            await migrator.migrate(
                canMigrate: { true },
                importItem: { item in
                    await holderRecorder.recordImport(item.id)
                    holderStarted.continuation.yield()
                    var iterator = releaseHolder.stream.makeAsyncIterator()
                    _ = await iterator.next()
                }
            )
        }

        var holderIterator = holderStarted.stream.makeAsyncIterator()
        _ = await holderIterator.next()

        let waiterRecorder = MigrationRecorder()
        let waiterCanMigrateCalls = AtomicCounter()
        let waiter = Task {
            await migrator.migrate(
                canMigrate: {
                    waiterCanMigrateCalls.increment()
                    return true
                },
                importItem: { item in
                    await waiterRecorder.recordImport(item.id)
                }
            )
        }

        try await Task.sleep(for: .milliseconds(30))
        waiter.cancel()
        await waiter.value

        #expect(await waiterRecorder.importedIDs.isEmpty)
        #expect(waiterCanMigrateCalls.count == 0)

        releaseHolder.continuation.yield()
        await holder.value
        #expect(await holderRecorder.importedIDs == [first.id])
        #expect(await vault.waitingForMigration().isEmpty)

        let followUp = try await seedWaitingRecording(in: vault, title: "Follow up", clock: clock)
        let followUpRecorder = MigrationRecorder()
        await migrator.migrate(
            canMigrate: { true },
            importItem: { item in
                await followUpRecorder.recordImport(item.id)
            }
        )
        #expect(await followUpRecorder.importedIDs == [followUp.id])
        #expect(await vault.waitingForMigration().isEmpty)
    }

    @Test func cancellationErrorInsideImportLeavesRecordingInVaultWithoutError() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpaired-vault-cancel-import-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        let clock = Clock(Date(timeIntervalSince1970: 1_760_000_000))
        let vault = UnpairedRecordingsVault(directory: directory, now: { clock.now })
        let first = try await seedWaitingRecording(in: vault, title: "First", clock: clock)
        let second = try await seedWaitingRecording(in: vault, title: "Second", clock: clock)

        let migrator = UnpairedRecordingsMigrator(vault: vault)
        let recorder = MigrationRecorder()
        let errors = AtomicCounter()

        await migrator.migrate(
            canMigrate: { true },
            importItem: { item in
                await recorder.recordImport(item.id)
                throw CancellationError()
            },
            onError: { _ in
                errors.increment()
            }
        )

        #expect(await recorder.importedIDs == [first.id])
        #expect(errors.count == 0)
        #expect(await vault.waitingForMigration().map(\.id) == [first.id, second.id])
    }
}

@Suite("Recording rows")
struct RecordingRowTests {
    @Test func theManifestFieldIsOptionalForOlderMacs() throws {
        let json = """
        {"schemaVersion":1,"libraryName":"L","macName":"M","historyDays":0,"askEnabled":true,\
        "dataClasses":{"meetings":true,"transcripts":true,"digests":true,"timeline":true,\
        "windowTitles":true,"people":true,"projects":true},"generatedAt":"2026-10-31T10:12:00.000Z"}
        """
        #expect(try CompanionJSON.decode(Manifest.self, from: json).recordingsEnabled == nil)
    }

    @Test func onlyWhatHasNotReachedTheMacIsTheOnlyCopy() {
        let row = RecordingItem(id: "a", state: .waiting, startedAt: Date())
        #expect(row.isOnlyCopy)
        var sent = row
        sent.state = .uploaded
        #expect(!sent.isOnlyCopy)
    }
}
