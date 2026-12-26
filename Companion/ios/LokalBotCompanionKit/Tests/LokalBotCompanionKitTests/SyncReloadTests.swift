import Foundation
import Testing
@testable import LokalBotCompanionKit

@MainActor
@Suite("Reloads after a sync")
struct SyncReloadTests {
    let store = RefreshStubStore(paired: true)
    let session: CompanionSession

    init() async throws {
        session = CompanionSession(store: store)
        session.referenceDateOverride = SampleLibrary.referenceDate
        let meetings = try await FixtureStore.sampleLibrary().meetings(fromDay: nil, toDay: nil, limit: 3)
        await store.edit {
            $0.meetings = meetings
            $0.manifest = Self.manifest()
            $0.cursor = 7
        }
        await store.onSync { store in await store.finish() }
        await session.start()
        await session.syncNow()
    }

    private nonisolated static func manifest(transcripts: Bool = true) -> Manifest {
        Manifest(schemaVersion: 1, libraryName: "Library", macName: "Test Mac", dataClasses: .init(meetings: true, transcripts: transcripts),
                 historyDays: 90, askEnabled: true, generatedAt: SampleLibrary.referenceDate)
    }

    private func reloads(_ work: () async throws -> Void) async rethrows -> Int {
        let before = session.revision
        try await work()
        return session.revision - before
    }

    private func reloadsOnSync(_ sync: @escaping @Sendable (RefreshStubStore) async throws -> SyncReport) async -> Int {
        await store.onSync(sync)
        return await reloads { await session.syncNow() }
    }

    @Test func syncsThatChangeNothingReloadNothing() async {
        let calls = await store.syncCalls
        let count = await reloads {
            for _ in 0..<20 { await session.syncNow() }
        }
        #expect(count == 0)
        #expect(await store.syncCalls == calls + 20)
    }

    @Test func aSyncWithoutChangesStillUpdatesWhenItLastSynced() async {
        let later = SampleLibrary.referenceDate.addingTimeInterval(180)
        let count = await reloadsOnSync { store in
            await store.edit { $0.lastSyncAt = later }
            return await store.finish()
        }
        #expect(count == 0)
        #expect(session.status.lastSyncAt == later)
        #expect(session.presentation == .synced(at: later, route: nil))
    }

    @Test(arguments: [SyncReport(received: 1), SyncReport(deleted: 1), SyncReport(opsApplied: 1)])
    func aReportedChangeReloads(_ report: SyncReport) async {
        #expect(await reloadsOnSync { _ in report } == 1)
    }

    @Test func removedMeetingsLeaveTheScreen() async throws {
        let model = MeetingsModel()
        await model.load(session)
        let shown = model.groups.flatMap(\.meetings).count
        try #require(shown > 1)
        let count = await reloadsOnSync { store in
            await store.edit { $0.meetings.removeFirst() }
            return await store.finish(deleted: 1)
        }
        #expect(count == 1)
        await model.load(session)
        #expect(model.groups.flatMap(\.meetings).count == shown - 1)
    }

    @Test(arguments: [CompanionStoreError.unreachable as any Error, CompanionStoreError.failed("Dropped"), CancellationError()])
    func pullReloadsADeletionAfterAnEarlierRecordingUpdate(_ error: any Error) async throws {
        let today = TodayModel()
        await today.load(session)
        let removed = try #require(await store.library.meetings.first).id
        let before = session.revision
        await store.onSync { [session] store in
            await session.recordingsDidChange()
            await today.load(session)
            await store.edit { $0.meetings.removeFirst() }
            throw error
        }
        await session.pullToRefresh()
        if session.revision > before + 1 { await today.load(session) }
        #expect(today.meetings.count == 2)
        #expect(!today.meetings.contains { $0.id == removed })
        #expect(await reloadsOnSync { store in await store.finish() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test func aRefusedChangeReloads() async {
        await store.edit { $0.pendingOps = 1 }
        #expect(session.status.pendingOps == 0)
        let count = await reloadsOnSync { store in
            await store.edit { $0.pendingOps = 0 }
            return await store.finish()
        }
        #expect(count == 1)
    }

    @Test func aChangeMadeWhileSyncingReloadsWithItsResult() async throws {
        let started = AsyncStream<Void>.makeStream()
        let answer = AsyncStream<Void>.makeStream()
        await store.onSync { store in
            started.continuation.yield()
            for await _ in answer.stream { break }
            await store.edit { $0.pendingOps = 0 }
            return await store.finish()
        }
        let sync = Task { await session.syncNow() }
        for await _ in started.stream { break }
        try await session.setActionStatus(.done, meetingID: "m", actionID: "a")
        let edited = session.revision
        answer.continuation.finish()
        await sync.value
        #expect(session.revision > edited)
    }

    @Test func changedSharingReloads() async {
        let count = await reloadsOnSync { store in
            await store.edit { $0.manifest = Self.manifest(transcripts: false) }
            return await store.finish()
        }
        #expect(count == 1)
        #expect(session.manifest?.dataClasses.transcripts == false)
    }

    @Test func aRenamedComputerReloads() async {
        let count = await reloadsOnSync { store in
            await store.edit { $0.macName = "New Mac" }
            return await store.finish()
        }
        #expect(count == 1)
        #expect(session.macName == "New Mac")
    }

    @Test func recordsAnotherSyncBroughtReload() async {
        let count = await reloadsOnSync { store in
            await store.edit { $0.cursor += 1 }
            return await store.finish()
        }
        #expect(count == 1)
    }

    @Test func aRecordingThatChangedStateReloads() async {
        let item = RecordingItem(id: "r", title: "Call", state: .uploaded, startedAt: SampleLibrary.referenceDate)
        let count = await reloadsOnSync { store in
            await store.edit { $0.recordings = [item] }
            return await store.finish()
        }
        #expect(count == 1)
        #expect(session.recordings == [item])
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test func aRecordingChangeAlreadyShownDoesNotReloadAgain() async {
        await store.edit {
            $0.recordings = [RecordingItem(id: "r", title: "Call", state: .failed, startedAt: SampleLibrary.referenceDate)]
        }
        #expect(await reloads { await session.recordingsDidChange() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test func aNewDayReloadsOnce() async {
        session.referenceDateOverride = SampleLibrary.referenceDate.addingTimeInterval(86_400)
        #expect(await reloads { await session.syncNow() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test func aNewTimeZoneReloadsOnce() async throws {
        let start = session.currentTimeZone().secondsFromGMT()
        let moved = try #require(TimeZone(secondsFromGMT: start == 0 ? 3_600 : 0))
        session.currentTimeZone = { moved }
        #expect(await reloads { await session.syncNow() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test(arguments: [CompanionStoreError.unreachable as any Error, CompanionStoreError.failed("Dropped"), CancellationError()])
    func theFirstSyncAfterAFailureReloads(_ error: any Error) async {
        #expect(await reloadsOnSync { _ in throw error } == 0)
        #expect(await reloadsOnSync { store in await store.finish() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
        #expect(!session.macUnreachable)
        #expect(session.lastSyncError == nil)
    }

    private var background: BackgroundRefreshCoordinator {
        BackgroundRefreshCoordinator(
            storeProvider: { [store] in store }, scheduleNext: {}, cancelScheduled: {},
            onSynced: { [session] report, hadPendingOps, startingRevision in
                await session.refresh(after: report, hadPendingOps: hadPendingOps, startingRevision: startingRevision)
            },
            currentRevision: { [session] in await session.revision },
            onInterrupted: { [session] in await session.reloadAfterNextSync() })
    }

    @Test func backgroundSkipsUnchangedSyncsAndRepairsFailedReadsOnce() async {
        let original = session.revision
        #expect(await background.run() == .completed)
        #expect(session.revision == original)
        session.reloadAfterNextSync()
        #expect(await background.run() == .completed)
        #expect(session.revision == original + 1)
        #expect(await background.run() == .completed)
        #expect(session.revision == original + 1)
    }

    @Test func backgroundReloadsForRecordsPendingEditsAndConcurrentChanges() async {
        let original = session.revision
        await store.onSync { store in await store.finish(deleted: 1) }
        #expect(await background.run() == .completed)
        #expect(session.revision == original + 1)
        await store.edit { $0.pendingOps = 1 }
        await store.onSync { store in
            await store.edit { $0.pendingOps = 0 }
            return await store.finish()
        }
        #expect(await background.run() == .completed)
        #expect(session.revision == original + 2)
        await store.onSync { [session] store in
            await session.recordingsDidChange()
            return await store.finish()
        }
        #expect(await background.run() == .completed)
        #expect(session.revision == original + 4)
    }

    @Test(arguments: [CompanionStoreError.unreachable as any Error, CancellationError()])
    func theFirstSyncAfterABackgroundFailureReloads(_ error: any Error) async {
        await store.onSync { _ in throw error }
        #expect(await background.run() != .completed)
        #expect(await reloadsOnSync { store in await store.finish() } == 1)
        #expect(await reloads { await session.syncNow() } == 0)
    }

    @Test func aRevokedDeviceReloadsWithoutItsLibrary() async {
        let count = await reloadsOnSync { store in
            await store.edit { $0 = StubLibrary() }
            await store.setPaired(false)
            throw CompanionStoreError.revoked
        }
        #expect(count == 1)
        #expect(session.mode == .unpaired)
        #expect(session.manifest == nil)
        #expect(session.notice != nil)
    }

    @Test func pairingAndClosingTheLibraryReload() async throws {
        await store.setPaired(false)
        #expect(await reloads { await session.removeThisDevice() } == 1)
        await store.edit { $0.sample = true }
        #expect(try await reloads { try await session.showSampleLibrary() } == 1)
        #expect(await reloads { await session.replaceStore(RefreshStubStore(paired: true)) } == 1)
        #expect(session.mode == .paired)
    }
}

extension RefreshStubStore {
    func finish(deleted: Int = 0) -> SyncReport {
        SyncReport(deleted: deleted, cursor: library.cursor, finishedAt: SampleLibrary.referenceDate)
    }
}
