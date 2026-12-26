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
    var lookupFails = false
    var beforeLookup: (@Sendable () async -> Void)?
}

actor RefreshStubStore: CompanionStore {
    var paired: Bool
    var library = StubLibrary()
    var scriptedSync: (@Sendable (RefreshStubStore) async throws -> SyncReport)?
    let statusError: CompanionStoreError?
    let syncHandler: @Sendable ([String]) async throws -> SyncReport
    private(set) var syncCalls = 0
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
        guard library.history != nil else { throw CompanionStoreError.notPaired }
        let result = AskResult(requestId: request.id, answer: "Answer", engineLabel: "Test", answeredAt: Date())
        library.history?.insert(AskExchange(request: request, result: result), at: 0)
        return result
    }
    func queueQuestion(_ request: AskRequest) async throws {}
    func queuedQuestions() async throws -> [AskRequest] { [] }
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
        UploadReport(uploaded: 0, waiting: 0, failed: 0)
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
}
