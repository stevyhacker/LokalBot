import Foundation
import Observation

@MainActor @Observable
public final class CompanionSession {
    public enum Mode: Equatable, Sendable {
        case loading
        case unpaired
        case sample
        case paired
    }

    public private(set) var store: any CompanionStore
    @ObservationIgnored private nonisolated let storeLock = NSLock()
    @ObservationIgnored private nonisolated(unsafe) var latestStore: any CompanionStore
    public private(set) var mode: Mode = .loading
    public private(set) var status: SyncStatus = .unpaired
    public private(set) var pairedMac: PairedMac?
    public private(set) var manifest: Manifest?
    public private(set) var revision = 0
    private var askChanges = 0
    public var askRevision: Int { revision + askChanges }
    public private(set) var isSyncing = false
    public private(set) var macUnreachable = false
    public private(set) var lastSyncError: String?
    public var notice: String?
    public private(set) var recordings: [RecordingItem] = []
    public private(set) var isUploading = false
    public private(set) var uploadProgress: [String: Double] = [:]
    var askingIDs: Set<String> = []
    public private(set) var actionChange: ActionChange?
    private var answeringQueued = false
    private var editedDuringSync = false
    @ObservationIgnored private var shown: Shown?
    @ObservationIgnored private var reloadOwed = false
    @ObservationIgnored var currentTimeZone: () -> TimeZone = { .current }

    private struct Shown: Equatable {
        var mode: Mode
        var pairedMac: PairedMac?
        var manifest: Manifest?
        var recordings: [RecordingItem]
        var cursor: UInt64
        var pendingOps: Int
        var day: DayKey
        var timeZone: TimeZone
    }

    public var discoverAddresses: @MainActor () async -> [String] = { [] }
    public var onQueuedAnswer: @MainActor (AskRequest, AskResult) -> Void = { _, _ in }
    public var holdWhileUploading: @MainActor () -> (@MainActor () -> Void) = { {} }

    public init(store: any CompanionStore) {
        self.store = store
        self.latestStore = store
    }

    public nonisolated var backgroundStore: any CompanionStore {
        storeLock.withLock { latestStore }
    }

    public var referenceDate: Date {
        referenceDateOverride ?? (mode == .sample ? SampleLibrary.referenceDate : Date())
    }

    public var referenceDateOverride: Date?

    public var today: DayKey { DayKey(referenceDate) }

    public var presentation: SyncPresentation {
        switch mode {
        case .loading, .unpaired: return .notPaired
        case .sample: return .sample
        case .paired:
            if isSyncing { return .syncing(lastSync: status.lastSyncAt) }
            if macUnreachable { return .unreachable(lastSync: status.lastSyncAt) }
            if let lastSyncError { return .failed(message: lastSyncError, lastSync: status.lastSyncAt) }
            guard let last = status.lastSyncAt else { return .neverSynced }
            return .synced(at: last, route: NetworkRoute(address: status.lastAddress))
        }
    }

    public var macName: String {
        pairedMac?.macName ?? status.macName ?? manifest?.macName ?? String(localized: "your computer")
    }

    public func start() async {
        try? await store.recoverRecordings()
        await refresh()
    }

    public func refresh() async {
        await refresh(changed: true)
    }

    public func refresh(after report: SyncReport, hadPendingOps: Bool, startingRevision: Int) async {
        await refresh(changed: hadPendingOps || revision != startingRevision
            || report.received > 0 || report.deleted > 0 || report.opsApplied > 0)
    }

    public func reloadAfterNextSync() {
        reloadOwed = true
    }

    public func read<T: Sendable>(_ work: (any CompanionStore) async throws -> T?) async -> T? {
        do {
            return try await work(store)
        } catch {
            reloadAfterNextSync()
            return nil
        }
    }

    public func pullToRefresh() async {
        let startingRevision = revision
        await syncNow()
        if reloadOwed || revision == startingRevision { revision += 1 }
    }

    private func refresh(changed: Bool) async {
        status = (try? await store.status()) ?? .unpaired
        pairedMac = try? await store.pairedMac()
        manifest = try? await store.manifest()
        recordings = (try? await store.recordings()) ?? []
        if status.paired {
            mode = .paired
        } else if await store.isSample() {
            mode = .sample
        } else {
            mode = .unpaired
        }
        let current = Shown(mode: mode, pairedMac: pairedMac, manifest: manifest, recordings: recordings,
                            cursor: status.cursor, pendingOps: status.pendingOps, day: today, timeZone: currentTimeZone())
        if changed || reloadOwed || current != shown { revision += 1 }
        shown = current
        reloadOwed = false
    }

    public func replaceStore(_ store: any CompanionStore) async {
        self.store = store
        storeLock.withLock { latestStore = store }
        await refresh()
    }

    public func syncNow() async {
        guard mode == .paired, !isSyncing else { return }
        isSyncing = true
        let startingRevision = revision
        let addresses = await discoverAddresses()
        var synced = false
        do {
            let hadPendingOps = (try? await store.status())?.pendingOps != 0
            let report = try await store.sync(extraAddresses: addresses)
            macUnreachable = false
            lastSyncError = nil
            await refresh(after: report, hadPendingOps: hadPendingOps, startingRevision: startingRevision)
            synced = true
        } catch CompanionStoreError.unreachable {
            reloadAfterNextSync()
            macUnreachable = true
            status = (try? await store.status()) ?? status
        } catch CompanionStoreError.revoked {
            await handleRevoked()
        } catch is CancellationError {
            reloadAfterNextSync()
        } catch {
            reloadAfterNextSync()
            lastSyncError = error.localizedDescription
        }
        isSyncing = false
        if editedDuringSync {
            editedDuringSync = false
            Task { await syncNow() }
        }
        guard synced else { return }
        Task { await uploadRecordings() }
        await answerQueuedQuestions(addresses: addresses)
    }

    public func handleRevoked() async {
        notice = CompanionStoreError.revoked.errorDescription
        await refresh()
    }

    func askHistoryDidChange() {
        askChanges += 1
    }

    public var activeQuestionIDs: Set<String> {
        askingIDs
    }

    public func didAnswerQueuedQuestion(_ request: AskRequest, result: AskResult) {
        askHistoryDidChange()
        onQueuedAnswer(request, result)
    }

    private func answerQueuedQuestions(addresses: [String]) async {
        guard !answeringQueued else { return }
        answeringQueued = true
        defer { answeringQueued = false }
        guard let queued = try? await store.queuedQuestions(), !queued.isEmpty else { return }
        for request in queued where !askingIDs.contains(request.requestId) {
            askingIDs.insert(request.requestId)
            defer { askingIDs.remove(request.requestId) }
            do {
                let result = try await store.ask(request, extraAddresses: addresses, onDelta: { _ in })
                askHistoryDidChange()
                onQueuedAnswer(request, result)
            } catch CompanionStoreError.revoked {
                await handleRevoked()
                return
            } catch {
                break
            }
        }
    }

    public func uploadRecordings() async {
        guard mode == .paired, !isUploading, recordings.contains(where: { $0.state == .waiting }) else { return }
        isUploading = true
        let release = holdWhileUploading()
        defer {
            isUploading = false
            uploadProgress = [:]
            release()
        }
        let addresses = await discoverAddresses()
        var uploaded = 0
        do {
            let report = try await store.uploadRecordings(extraAddresses: addresses) { id, sent, total in
                Task { @MainActor [weak self] in
                    guard let self, self.isUploading else { return }
                    self.uploadProgress[id] = total > 0 ? Double(sent) / Double(total) : 0
                }
            }
            uploaded = report.uploaded
        } catch CompanionStoreError.revoked {
            await handleRevoked()
            return
        } catch {
        }
        await recordingsDidChange()
        if uploaded > 0 { await syncNow() }
    }

    public func recordingsDidChange() async {
        recordings = (try? await store.recordings()) ?? recordings
        shown?.recordings = recordings
        revision += 1
    }

    public func retryRecording(id: String) async {
        try? await store.retryRecording(id: id)
        await recordingsDidChange()
        await uploadRecordings()
    }

    public func discardRecording(id: String) async {
        try? await store.discardRecording(id: id)
        await recordingsDidChange()
    }

    public func renameMeeting(_ meetingID: String, to title: String) async throws {
        let title = title.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard !title.isEmpty else { throw CompanionStoreError.failed(String(localized: "Enter a meeting title.")) }
        try await store.renameMeeting(meetingID: meetingID, title: title)
        libraryEdited()
    }

    public struct ActionChange: Identifiable, Equatable, Sendable {
        public let id = UUID()
        public let meetingID: String
        public let actionID: String
        public let from: ActionStatus
        public let to: ActionStatus
    }

    public func setActionStatus(_ status: ActionStatus, meetingID: String, actionID: String) async throws {
        let previous = try? await store.meeting(id: meetingID)?.actions.first { $0.id == actionID }?.status
        try await store.setActionStatus(meetingID: meetingID, actionID: actionID, status: status)
        if let previous, previous != status {
            actionChange = ActionChange(meetingID: meetingID, actionID: actionID, from: previous, to: status)
        }
        libraryEdited()
    }

    public func undoActionChange() async throws {
        guard let change = actionChange else { return }
        actionChange = nil
        try await store.setActionStatus(meetingID: change.meetingID, actionID: change.actionID, status: change.from)
        libraryEdited()
    }

    public func dismissActionChange(_ id: UUID) {
        if actionChange?.id == id { actionChange = nil }
    }

    private func libraryEdited() {
        revision += 1
        guard mode == .paired else { return }
        if isSyncing {
            editedDuringSync = true
        } else {
            Task { await syncNow() }
        }
    }

    public func pair(payload: String) async throws -> PairedMac {
        let mac = try await store.pair(payload: payload)
        await refresh()
        Task {
            await syncNow()
            await uploadRecordings()
        }
        return mac
    }

    public func showSampleLibrary() async throws {
        try await store.loadSampleLibrary()
        await refresh()
    }

    public func removeThisDevice() async {
        try? await store.unpair()
        macUnreachable = false
        lastSyncError = nil
        await refresh()
    }
}
