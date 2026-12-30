import Foundation
import Testing
@testable import LokalBotCompanionKit

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0

    func increment() {
        lock.withLock { value += 1 }
    }

    var count: Int {
        lock.withLock { value }
    }
}

private final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false

    func set(_ newValue: Bool) {
        lock.withLock { value = newValue }
    }

    var current: Bool {
        lock.withLock { value }
    }
}

private func isOnMainThread() -> Bool {
    Thread.isMainThread
}

struct StubLibrary: Sendable {
    var manifest: Manifest?
    var meetings: [Meeting] = []
    var recordings: [RecordingItem] = []
    var macName = "Test Mac"
    var lastSyncAt: Date?
    var cursor: UInt64 = 0
    var pendingOps = 0
    var sample = false
    var readsFail = false
    var pageGate: AsyncStream<Void>?
    var fixture: FixtureStore?
    var history: [AskExchange]?
    var queued: [AskRequest] = []
    var lookupFails = false
    var beforeLookup: (@Sendable () async -> Void)?
}

actor RefreshStubStore: CompanionStore {
    var paired: Bool
    var library = StubLibrary()
    var scriptedSync: (@Sendable (RefreshStubStore) async throws -> SyncReport)?
    var scriptedUpload: (@Sendable ([String]) async throws -> UploadReport)?
    var scriptedAsk: (@Sendable (AskRequest, [String]) async throws -> AskResult)?
    let statusError: CompanionStoreError?
    let syncHandler: @Sendable ([String]) async throws -> SyncReport
    private(set) var syncCalls = 0
    private(set) var uploadCalls = 0
    private(set) var uploadAddresses: [[String]] = []
    private(set) var askCalls: [AskRequest] = []
    private(set) var askAddresses: [[String]] = []
    private(set) var historyLimits: [Int] = []
    private(set) var lookups: [[String]] = []

    init(
        paired: Bool,
        statusError: CompanionStoreError? = nil,
        syncHandler: @escaping @Sendable ([String]) async throws -> SyncReport = { _ in
            SyncReport(received: 0, deleted: 0, opsApplied: 0, cursor: 1, address: "192.168.1.20:17890", finishedAt: Date())
        }
    ) {
        self.paired = paired
        self.statusError = statusError
        self.syncHandler = syncHandler
    }

    func edit(_ change: @Sendable (inout StubLibrary) -> Void) { change(&library) }
    func setPaired(_ paired: Bool) { self.paired = paired }
    func onSync(_ sync: @escaping @Sendable (RefreshStubStore) async throws -> SyncReport) { scriptedSync = sync }
    func onUpload(_ upload: @escaping @Sendable ([String]) async throws -> UploadReport) { scriptedUpload = upload }
    func onAsk(_ ask: @escaping @Sendable (AskRequest, [String]) async throws -> AskResult) { scriptedAsk = ask }

    private func readable() throws { if library.readsFail { throw CompanionStoreError.failed("Busy") } }

    func manifest() async throws -> Manifest? { library.manifest }
    func meetings(fromDay: String?, toDay: String?, limit: Int) async throws -> [Meeting] {
        try readable()
        return library.meetings
    }
    func newestMeetings(limit: Int) async throws -> MeetingsPage {
        if let gate = library.pageGate { for await _ in gate { break } }
        try readable()
        return MeetingsPage(meetings: library.meetings, hasMore: false)
    }
    func meeting(id: String) async throws -> Meeting? {
        try readable()
        return library.meetings.first { $0.id == id }
    }
    func transcript(meetingID: String) async throws -> Transcript? {
        try readable()
        return await library.fixture?.transcript(meetingID: meetingID)
    }
    func days(limit: Int) async throws -> [String] {
        try readable()
        return await library.fixture?.days(limit: limit) ?? []
    }
    func day(_ date: String) async throws -> DayRecord? {
        try readable()
        return await library.fixture?.day(date)
    }
    func actions(_ filter: ActionFilter) async throws -> [ActionRow] {
        try readable()
        return await library.fixture?.actions(filter) ?? []
    }
    func people() async throws -> [Person] {
        try readable()
        return await library.fixture?.people() ?? []
    }
    func person(id: String) async throws -> Person? {
        try readable()
        return await library.fixture?.person(id: id)
    }
    func projects() async throws -> [Project] {
        try readable()
        return await library.fixture?.projects() ?? []
    }
    func project(id: String) async throws -> Project? {
        try readable()
        return await library.fixture?.project(id: id)
    }
    func search(_ query: String, limit: Int) async throws -> [SearchHit] {
        try readable()
        return await library.fixture?.search(query, limit: limit) ?? []
    }
    func renameMeeting(meetingID: String, title: String) async throws {}
    func setActionStatus(meetingID: String, actionID: String, status: ActionStatus) async throws { library.pendingOps += 1 }
    func ask(_ request: AskRequest, extraAddresses: [String], onDelta: @escaping @Sendable (String) -> Void) async throws -> AskResult {
        askCalls.append(request)
        askAddresses.append(extraAddresses)
        if let scriptedAsk {
            let result = try await scriptedAsk(request, extraAddresses)
            library.queued.removeAll { $0.requestId == request.requestId }
            library.history = (library.history ?? []) + [AskExchange(request: request, result: result)]
            return result
        }
        guard library.history != nil else { throw CompanionStoreError.notPaired }
        let result = AskResult(requestId: request.id, answer: "Answer", engineLabel: "Test", answeredAt: Date())
        library.history?.insert(AskExchange(request: request, result: result), at: 0)
        return result
    }
    func queueQuestion(_ request: AskRequest) async throws { library.queued.append(request) }
    func queuedQuestions() async throws -> [AskRequest] { library.queued }
    func askHistory(limit: Int) async throws -> [AskExchange] {
        historyLimits.append(limit)
        try readable()
        if let history = library.history { return Array(history.prefix(limit)) }
        return await library.fixture?.askHistory(limit: limit) ?? []
    }
    func askExchanges(requestIDs: [String]) async throws -> [AskExchange] {
        lookups.append(requestIDs)
        await library.beforeLookup?()
        try readable()
        if library.lookupFails { throw CompanionStoreError.failed("Busy") }
        if let history = library.history { return requestIDs.compactMap { id in history.first { $0.id == id } } }
        return await library.fixture?.askExchanges(requestIDs: requestIDs) ?? []
    }
    func beginRecording(title: String?) async throws -> RecordingItem { throw CompanionStoreError.notPaired }
    func finishRecording(id: String, durationSeconds: Double) async throws -> RecordingItem { throw CompanionStoreError.notPaired }
    func recoverRecordings() async throws {}
    func discardRecording(id: String) async throws {}
    func setRecordingTitle(id: String, title: String) async throws {}
    func retryRecording(id: String) async throws {}
    func recordings() async throws -> [RecordingItem] { library.recordings }
    func uploadRecordings(extraAddresses: [String], onProgress: @escaping @Sendable (String, Int64, Int64) -> Void) async throws -> UploadReport {
        uploadCalls += 1
        uploadAddresses.append(extraAddresses)
        if let scriptedUpload { return try await scriptedUpload(extraAddresses) }
        return UploadReport(uploaded: 0, waiting: 0, failed: 0)
    }
    func pair(payload: String) async throws -> PairedMac { throw CompanionStoreError.pairingUnavailable }
    func pairedMac() async throws -> PairedMac? {
        guard paired else { return nil }
        return PairedMac(macName: library.macName, macKeyB64: Data(repeating: 1, count: 32).base64EncodedString(),
                         addresses: ["192.168.1.20"], port: 17890, pairedAt: SampleLibrary.referenceDate)
    }
    func sync(extraAddresses: [String]) async throws -> SyncReport {
        syncCalls += 1
        if let scriptedSync { return try await scriptedSync(self) }
        return try await syncHandler(extraAddresses)
    }
    func unpair() async throws {}
    func status() async throws -> SyncStatus {
        if let statusError { throw statusError }
        return SyncStatus(paired: paired, lastSyncAt: library.lastSyncAt, lastAddress: nil, cursor: library.cursor,
                          pendingOps: library.pendingOps, macName: paired ? library.macName : nil)
    }
    func loadSampleLibrary() async throws {}
    func isSample() async -> Bool { library.sample }
}

@Suite("Background refresh")
struct BackgroundRefreshTests {
    @Test func unpairedSkipsSyncAndCancelsFutureRefreshes() async {
        let store = RefreshStubStore(paired: false)
        let scheduled = Counter()
        let cancelled = Counter()
        let synced = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: { scheduled.increment() },
            cancelScheduled: { cancelled.increment() },
            onSynced: { _, _, _ in synced.increment() },
            budget: .seconds(5)
        )

        let outcome = await coordinator.run()
        #expect(outcome == .skippedUnpaired)
        #expect(scheduled.count == 0)
        #expect(cancelled.count == 1)
        #expect(synced.count == 0)
        #expect(await store.syncCalls == 0)
    }

    @Test func unavailableStatusSchedulesAnotherAttemptWithoutUnpairing() async {
        let store = RefreshStubStore(paired: true, statusError: .failed("Busy"))
        let scheduled = Counter()
        let cancelled = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: { scheduled.increment() },
            cancelScheduled: { cancelled.increment() }
        )
        #expect(await coordinator.run() == .failed)
        #expect(scheduled.count == 1)
        #expect(cancelled.count == 0)
        #expect(await store.syncCalls == 0)
    }

    @Test func pairedSchedulesSyncsOffMainActorAndNotifies() async {
        let ranOnMain = Flag()
        let store = RefreshStubStore(paired: true) { _ in
            ranOnMain.set(isOnMainThread())
            return SyncReport(received: 2, deleted: 0, opsApplied: 0, cursor: 5, address: "192.168.1.20:17890", finishedAt: Date())
        }
        let scheduled = Counter()
        let cancelled = Counter()
        let synced = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            discoverAddresses: { _ in ["192.168.1.20:17890"] },
            scheduleNext: { scheduled.increment() },
            cancelScheduled: { cancelled.increment() },
            onSynced: { _, _, _ in synced.increment() },
            budget: .seconds(5)
        )

        let outcome = await coordinator.run()
        #expect(outcome == .completed)
        #expect(!ranOnMain.current)
        #expect(scheduled.count == 1)
        #expect(cancelled.count == 0)
        #expect(synced.count == 1)
        #expect(await store.syncCalls == 1)
    }

    @Test func budgetExpirationCancelsSyncCleanly() async {
        let sawCancel = Flag()
        let store = RefreshStubStore(paired: true) { _ in
            try await withTaskCancellationHandler {
                try await Task.sleep(for: .seconds(10))
                return SyncReport(received: 0, deleted: 0, opsApplied: 0, cursor: 1, address: nil, finishedAt: Date())
            } onCancel: {
                sawCancel.set(true)
            }
        }
        let synced = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onSynced: { _, _, _ in synced.increment() },
            budget: .milliseconds(80)
        )

        let started = ContinuousClock.now
        let outcome = await coordinator.run()
        let elapsed = started.duration(to: .now)

        #expect(outcome == .expired)
        #expect(sawCancel.current)
        #expect(synced.count == 0)
        #expect(elapsed < .seconds(2))
    }

    @Test func externalExpirationCancelsInFlightSync() async {
        let syncStarted = AsyncStream<Void>.makeStream()
        let cleanedUp = Flag()
        let store = RefreshStubStore(paired: true) { _ in
            syncStarted.continuation.yield()
            do {
                try await Task.sleep(for: .seconds(10))
            } catch {
                cleanedUp.set(true)
                throw error
            }
            return SyncReport(received: 0, deleted: 0, opsApplied: 0, cursor: 1, address: nil, finishedAt: Date())
        }
        let synced = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onSynced: { _, _, _ in synced.increment() },
            budget: .seconds(10)
        )

        let task = Task { await coordinator.run() }
        var iterator = syncStarted.stream.makeAsyncIterator()
        _ = await iterator.next()
        task.cancel()
        let outcome = await task.value

        #expect(outcome == .expired)
        #expect(cleanedUp.current)
        #expect(synced.count == 0)
    }

    @Test func revocationCancelsScheduledRefreshAndNotifies() async {
        let store = RefreshStubStore(paired: true) { _ in
            throw CompanionStoreError.revoked
        }
        let cancelled = Counter()
        let revoked = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: { cancelled.increment() },
            onRevoked: { revoked.increment() },
            budget: .seconds(5)
        )

        let outcome = await coordinator.run()
        #expect(outcome == .failed)
        #expect(cancelled.count == 1)
        #expect(revoked.count == 1)
    }

    @MainActor
    @Test func cancelledForegroundSyncIsNotReportedAsFailure() async {
        let syncStarted = AsyncStream<Void>.makeStream()
        let store = RefreshStubStore(paired: true) { _ in
            syncStarted.continuation.yield()
            try await Task.sleep(for: .seconds(10))
            return SyncReport(received: 0, deleted: 0, opsApplied: 0, cursor: 1, address: nil, finishedAt: Date())
        }
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.mode == .paired)

        let sync = Task { await session.syncNow() }
        var iterator = syncStarted.stream.makeAsyncIterator()
        _ = await iterator.next()
        sync.cancel()
        await sync.value

        #expect(session.lastSyncError == nil)
        #expect(!session.isSyncing)
        #expect(session.presentation == .neverSynced)
        #expect(await store.syncCalls == 1)
    }

    @Test func backgroundUploadsWaitingRecordingsAndDrainsQueuedQuestions() async {
        let store = RefreshStubStore(paired: true)
        let waiting = RecordingItem(id: "rec-1", title: "Standup", state: .waiting, startedAt: SampleLibrary.referenceDate)
        let alreadyAnswered = AskRequest(requestId: "q-done", conversationId: "c1", question: "Already answered?")
        let inFlight = AskRequest(requestId: "q-active", conversationId: "c1", question: "Currently asking?")
        let pending = AskRequest(requestId: "q-pending", conversationId: "c1", question: "What did we agree?")
        await store.edit {
            $0.recordings = [waiting]
            $0.queued = [alreadyAnswered, inFlight, pending]
            $0.history = [AskExchange(
                request: alreadyAnswered,
                result: AskResult(requestId: alreadyAnswered.requestId, answer: "Done", engineLabel: "Test", answeredAt: SampleLibrary.referenceDate)
            )]
        }
        await store.onUpload { _ in UploadReport(uploaded: 1, waiting: 0, failed: 0) }
        await store.onAsk { request, _ in
            AskResult(requestId: request.requestId, answer: "Ship on Friday", engineLabel: "Test", answeredAt: SampleLibrary.referenceDate)
        }
        let recordingsChanged = Counter()
        let answered = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            discoverAddresses: { _ in ["192.168.1.20:17890"] },
            scheduleNext: {},
            cancelScheduled: {},
            onRecordingsChanged: { recordingsChanged.increment() },
            onQueuedAnswer: { request, result in
                if request.requestId == "q-pending" && result.answer == "Ship on Friday" {
                    answered.increment()
                }
            },
            inFlightQuestionIDs: { ["q-active"] },
            budget: .seconds(5)
        )

        #expect(await coordinator.run() == .completed)
        #expect(await store.uploadCalls == 1)
        #expect(await store.uploadAddresses == [["192.168.1.20:17890"]])
        #expect(recordingsChanged.count == 1)
        #expect(await store.askCalls.map(\.requestId) == ["q-pending"])
        #expect(await store.askAddresses == [["192.168.1.20:17890"]])
        #expect(answered.count == 1)
    }

    @Test func backgroundSkipsUploadWhenNoRecordingIsWaitingOrUploadBusy() async {
        let store = RefreshStubStore(paired: true)
        await store.edit {
            $0.recordings = [RecordingItem(id: "rec-1", title: "Done", state: .uploaded, startedAt: SampleLibrary.referenceDate)]
        }
        let recordingsChanged = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onRecordingsChanged: { recordingsChanged.increment() },
            budget: .seconds(5)
        )
        #expect(await coordinator.run() == .completed)
        #expect(await store.uploadCalls == 0)
        #expect(recordingsChanged.count == 0)

        await store.edit {
            $0.recordings = [RecordingItem(id: "rec-2", title: "Waiting", state: .waiting, startedAt: SampleLibrary.referenceDate)]
        }
        let busyCoordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            canUploadRecordings: { false },
            onRecordingsChanged: { recordingsChanged.increment() },
            budget: .seconds(5)
        )
        #expect(await busyCoordinator.run() == .completed)
        #expect(await store.uploadCalls == 0)
        #expect(recordingsChanged.count == 0)
    }

    @Test func budgetExpirationDuringUploadOrQueuedAskCancelsCleanly() async {
        let uploadStore = RefreshStubStore(paired: true)
        await uploadStore.edit {
            $0.recordings = [RecordingItem(id: "rec-1", title: "Long", state: .waiting, startedAt: SampleLibrary.referenceDate)]
        }
        let uploadCancelled = Flag()
        await uploadStore.onUpload { _ in
            try await withTaskCancellationHandler {
                try await Task.sleep(for: .seconds(10))
                return UploadReport(uploaded: 0, waiting: 1, failed: 0)
            } onCancel: {
                uploadCancelled.set(true)
            }
        }
        let interrupted = Counter()
        let uploadCoordinator = BackgroundRefreshCoordinator(
            storeProvider: { uploadStore },
            scheduleNext: {},
            cancelScheduled: {},
            onInterrupted: { interrupted.increment() },
            budget: .milliseconds(80)
        )
        #expect(await uploadCoordinator.run() == .expired)
        #expect(uploadCancelled.current)
        #expect(interrupted.count == 1)

        let askStore = RefreshStubStore(paired: true)
        await askStore.edit {
            $0.queued = [AskRequest(requestId: "q-slow", conversationId: "c1", question: "Slow?")]
        }
        let askCancelled = Flag()
        await askStore.onAsk { request, _ in
            try await withTaskCancellationHandler {
                try await Task.sleep(for: .seconds(10))
                return AskResult(requestId: request.requestId, answer: "", engineLabel: "Test", answeredAt: SampleLibrary.referenceDate)
            } onCancel: {
                askCancelled.set(true)
            }
        }
        let askCoordinator = BackgroundRefreshCoordinator(
            storeProvider: { askStore },
            scheduleNext: {},
            cancelScheduled: {},
            onInterrupted: { interrupted.increment() },
            budget: .milliseconds(80)
        )
        #expect(await askCoordinator.run() == .expired)
        #expect(askCancelled.current)
        #expect(interrupted.count == 2)
    }

    @Test func revocationDuringUploadOrQueuedAskCancelsFutureRefreshes() async {
        let uploadStore = RefreshStubStore(paired: true)
        await uploadStore.edit {
            $0.recordings = [RecordingItem(id: "rec-1", title: "Call", state: .waiting, startedAt: SampleLibrary.referenceDate)]
        }
        await uploadStore.onUpload { _ in throw CompanionStoreError.revoked }
        let cancelled = Counter()
        let revoked = Counter()
        let uploadCoordinator = BackgroundRefreshCoordinator(
            storeProvider: { uploadStore },
            scheduleNext: {},
            cancelScheduled: { cancelled.increment() },
            onRevoked: { revoked.increment() },
            budget: .seconds(5)
        )
        #expect(await uploadCoordinator.run() == .failed)
        #expect(cancelled.count == 1)
        #expect(revoked.count == 1)

        let askStore = RefreshStubStore(paired: true)
        await askStore.edit {
            $0.queued = [AskRequest(requestId: "q-1", conversationId: "c1", question: "Still paired?")]
        }
        await askStore.onAsk { _, _ in throw CompanionStoreError.revoked }
        let askCoordinator = BackgroundRefreshCoordinator(
            storeProvider: { askStore },
            scheduleNext: {},
            cancelScheduled: { cancelled.increment() },
            onRevoked: { revoked.increment() },
            budget: .seconds(5)
        )
        #expect(await askCoordinator.run() == .failed)
        #expect(cancelled.count == 2)
        #expect(revoked.count == 2)
    }

    @Test func transientUploadOrAskErrorsStillCompleteAfterSync() async {
        let store = RefreshStubStore(paired: true)
        await store.edit {
            $0.recordings = [RecordingItem(id: "rec-1", title: "Call", state: .waiting, startedAt: SampleLibrary.referenceDate)]
            $0.queued = [
                AskRequest(requestId: "q-1", conversationId: "c1", question: "First?"),
                AskRequest(requestId: "q-2", conversationId: "c1", question: "Second?"),
            ]
        }
        await store.onUpload { _ in throw CompanionStoreError.unreachable }
        await store.onAsk { _, _ in throw CompanionStoreError.unreachable }
        let recordingsChanged = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onRecordingsChanged: { recordingsChanged.increment() },
            budget: .seconds(5)
        )
        #expect(await coordinator.run() == .completed)
        #expect(await store.uploadCalls == 1)
        #expect(recordingsChanged.count == 1)
        #expect(await store.askCalls.map(\.requestId) == ["q-1"])
    }

    @Test func externalExpirationDuringUnpairedMigrationStopsBatchAndExpiresCleanly() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("bg-refresh-migrate-cancel-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }

        actor ImportedTracker {
            private(set) var ids: [String] = []
            func append(_ id: String) { ids.append(id) }
        }

        final class Clock: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Date
            init(_ start: Date) { value = start }
            func next() -> Date {
                lock.withLock {
                    value = value.addingTimeInterval(60)
                    return value
                }
            }
        }

        let clock = Clock(SampleLibrary.referenceDate)
        let vault = UnpairedRecordingsVault(directory: directory, now: { clock.next() })
        for index in 0..<3 {
            let draft = try await vault.begin(title: "Pre-pair \(index)")
            try Data([0xFF, 0xF1, 0x50, UInt8(index)]).write(to: URL(fileURLWithPath: draft.filePath))
            _ = try await vault.finish(id: draft.id, durationSeconds: 10)
        }
        let ordered = await vault.waitingForMigration()
        #expect(ordered.count == 3)
        let first = try #require(ordered.first)
        let remainingExpected = Array(ordered.dropFirst().map(\.id))

        let migrator = UnpairedRecordingsMigrator(vault: vault)
        let tracker = ImportedTracker()
        let firstStarted = AsyncStream<Void>.makeStream()
        let releaseFirst = AsyncStream<Void>.makeStream()
        let networkUploadStarted = Flag()

        let store = RefreshStubStore(paired: true)
        await store.edit { $0.recordings = ordered }
        await store.onUpload { _ in
            try Task.checkCancellation()
            await migrator.migrate(
                canMigrate: { true },
                importItem: { item in
                    await tracker.append(item.id)
                    if item.id == first.id {
                        firstStarted.continuation.yield()
                        var iterator = releaseFirst.stream.makeAsyncIterator()
                        _ = await iterator.next()
                    }
                }
            )
            try Task.checkCancellation()
            networkUploadStarted.set(true)
            return UploadReport(uploaded: 1, waiting: 0, failed: 0)
        }

        let recordingsChanged = Counter()
        let interrupted = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onRecordingsChanged: { recordingsChanged.increment() },
            onInterrupted: { interrupted.increment() },
            budget: .seconds(10)
        )

        let task = Task { await coordinator.run() }
        var startedIterator = firstStarted.stream.makeAsyncIterator()
        _ = await startedIterator.next()
        task.cancel()
        releaseFirst.continuation.yield()
        let outcome = await task.value

        #expect(outcome == .expired)
        #expect(await tracker.ids == [first.id])
        #expect(await vault.waitingForMigration().map(\.id) == remainingExpected)
        #expect(!networkUploadStarted.current)
        #expect(recordingsChanged.count == 0)
        #expect(interrupted.count == 1)
    }

    @Test func cancellationAfterUploadReturnsSkipsRecordingsChangedAndExpires() async {
        let uploadStarted = AsyncStream<Void>.makeStream()
        let releaseUpload = AsyncStream<Void>.makeStream()
        let store = RefreshStubStore(paired: true)
        await store.edit {
            $0.recordings = [RecordingItem(id: "rec-1", title: "Call", state: .waiting, startedAt: SampleLibrary.referenceDate)]
            $0.queued = [AskRequest(requestId: "q-1", conversationId: "c1", question: "Still running?")]
        }
        await store.onUpload { _ in
            uploadStarted.continuation.yield()
            var iterator = releaseUpload.stream.makeAsyncIterator()
            _ = await iterator.next()
            return UploadReport(uploaded: 0, waiting: 1, failed: 0)
        }

        let recordingsChanged = Counter()
        let interrupted = Counter()
        let coordinator = BackgroundRefreshCoordinator(
            storeProvider: { store },
            scheduleNext: {},
            cancelScheduled: {},
            onRecordingsChanged: { recordingsChanged.increment() },
            onInterrupted: { interrupted.increment() },
            budget: .seconds(10)
        )

        let task = Task { await coordinator.run() }
        var startedIterator = uploadStarted.stream.makeAsyncIterator()
        _ = await startedIterator.next()
        task.cancel()
        releaseUpload.continuation.yield()
        let outcome = await task.value

        #expect(outcome == .expired)
        #expect(recordingsChanged.count == 0)
        #expect(await store.askCalls.isEmpty)
        #expect(interrupted.count == 1)
    }
}
