import Foundation

extension MeetingOutcomeProjection {
    static func load(for meeting: Meeting, storage: StorageManager) -> Self? {
        load(for: meeting, root: storage.rootURL)
    }
}

@MainActor
final class OutcomeIndex: ObservableObject {
    private var loadGeneration = 0
    private var projectionRevisions: [UUID: Int] = [:]
    @Published private(set) var projections: [Meeting.ID: MeetingOutcomeProjection] = [:]
    @Published private(set) var userActionThreads: [ActionThread] = []
    private(set) var allActionThreads: [ActionThread] = []
    private var sourceStamps: [UUID: OutcomeSourceStamp] = [:]
    private var threadMemo = ActionThreadMemo()

    private let storage: StorageManager
    private let load: @Sendable (Meeting, URL) -> LoadedOutcomes?
    private let mutateEvidence: ([Meeting], () throws -> Void) throws -> Void
    private let onEvidenceChanged: ([Meeting]) -> Void
    private let onWorkflowStateChanged: ([Meeting]) -> Void
    @Published private(set) var lastError: String?

    init(
        storage: StorageManager,
        load: @escaping @Sendable (Meeting, URL) -> LoadedOutcomes? = { LoadedOutcomes.load(for: $0, root: $1) },
        mutateEvidence: @escaping ([Meeting], () throws -> Void) throws -> Void = { _, mutation in try mutation() },
        onEvidenceChanged: @escaping ([Meeting]) -> Void = { _ in },
        onWorkflowStateChanged: @escaping ([Meeting]) -> Void = { _ in }
    ) {
        self.storage = storage
        self.load = load
        self.mutateEvidence = mutateEvidence
        self.onEvidenceChanged = onEvidenceChanged
        self.onWorkflowStateChanged = onWorkflowStateChanged
    }

    var all: [MeetingOutcomeProjection] {
        projections.values.sorted { $0.meeting.startedAt > $1.meeting.startedAt }
    }

    var openUserActions: [OutcomeActionReference] {
        all.filter(\.meeting.isOwnWork).flatMap(\.actionReferences)
            .filter { $0.isForUser && $0.status == .open }
            .sorted {
                let first = $0.resolvedDueDate ?? .distantFuture
                let second = $1.resolvedDueDate ?? .distantFuture
                return first == second ? $0.meetingStartedAt > $1.meetingStartedAt : first < second
            }
    }

    var openUserActionThreads: [ActionThread] {
        userActionThreads.filter { $0.status == .open }
    }

    func projection(for meetingID: Meeting.ID) -> MeetingOutcomeProjection? {
        projections[meetingID]
    }

    func refresh(meetings: [Meeting]) {
        loadGeneration &+= 1
        let rootPath = storage.rootURL.path
        var next: [Meeting.ID: MeetingOutcomeProjection] = [:]
        var stamps: [UUID: OutcomeSourceStamp] = [:]
        for meeting in meetings {
            if let stamp = sourceStamps[meeting.id], let loaded = projections[meeting.id],
               loaded.meeting == meeting,
               stamp == OutcomeSourceStamp(folder: rootPath + "/" + meeting.relativePath) {
                next[meeting.id] = loaded
                stamps[meeting.id] = stamp
            } else if let loaded = load(meeting, storage.rootURL) {
                next[meeting.id] = loaded.projection
                stamps[meeting.id] = loaded.stamp
            }
        }
        sourceStamps = stamps
        projections = next
        rebuildActionThreads()
    }

    func refresh(meeting: Meeting) {
        replaceProjection(load(meeting, storage.rootURL), for: meeting.id)
    }

    func refreshInBackground(meetings: [Meeting]) async {
        loadGeneration &+= 1
        let generation = loadGeneration, revisions = projectionRevisions, root = storage.rootURL
        let loaded = await Task.detached(priority: .utility) { [load] in
            meetings.compactMap { load($0, root) }
        }.value
        guard !Task.isCancelled, generation == loadGeneration else { return }
        var next = Dictionary(uniqueKeysWithValues: loaded.map { ($0.projection.id, $0.projection) })
        var stamps = Dictionary(uniqueKeysWithValues: loaded.map { ($0.projection.id, $0.stamp) })
            .compactMapValues { $0 }
        for id in Set(projectionRevisions.keys).union(revisions.keys)
            where projectionRevisions[id] != revisions[id] {
            next[id] = projections[id]
            stamps[id] = sourceStamps[id]
        }
        sourceStamps = stamps
        guard next != projections else { return }
        projections = next
        rebuildActionThreads()
    }

    func refreshInBackground(meeting: Meeting) async {
        projectionRevisions[meeting.id, default: 0] &+= 1
        let generation = loadGeneration, revision = projectionRevisions[meeting.id], root = storage.rootURL
        let loaded = await Task.detached(priority: .userInitiated) { [load] in
            load(meeting, root)
        }.value
        guard !Task.isCancelled, generation == loadGeneration,
              revision == projectionRevisions[meeting.id] else { return }
        replaceProjection(loaded, for: meeting.id)
    }

    private func replaceProjection(_ loaded: LoadedOutcomes?, for id: UUID) {
        projectionRevisions[id, default: 0] &+= 1
        sourceStamps[id] = loaded?.stamp
        guard projections[id] != loaded?.projection else { return }
        projections[id] = loaded?.projection
        rebuildActionThreads()
    }

    @discardableResult
    func setStatus(_ status: OutcomeStatus, actionID: String,
                   meetingID: Meeting.ID) -> Bool {
        guard projection(for: meetingID)?.actionReferences.contains(where: { $0.action.id == actionID }) == true else { return false }
        return mutateAction(actionID: actionID, meetingID: meetingID) { state in
            state.status = status
            state.userEdited = true
        }
    }

    @discardableResult
    func setStatus(_ status: OutcomeStatus, for references: [OutcomeActionReference]) -> [String] {
        var failed: [String] = []
        for reference in references {
            if !setStatus(status, actionID: reference.action.id, meetingID: reference.meetingID) {
                failed.append(reference.text)
            }
        }
        if !failed.isEmpty { lastError = "Could not update: " + failed.joined(separator: "; ") }
        return failed
    }

    @discardableResult
    func setStatus(_ status: OutcomeStatus, thread: ActionThread) -> Bool {
        setStatus(status, threads: [thread]).isEmpty
    }

    func setStatus(_ status: OutcomeStatus, threads: [ActionThread]) -> [ActionThread.ID: String] {
        let current = Dictionary(allActionThreads.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var failures: [ActionThread.ID: String] = [:]
        var changedMeetings: [Meeting] = []
        for thread in threads {
            if current[thread.id] != thread {
                lastError = "The action thread changed. Review its sources and try again."
            } else if setStatus(status, references: thread.references, changedMeetings: &changedMeetings) {
                lastError = nil
                continue
            }
            failures[thread.id] = lastError ?? "The action is no longer available."
        }
        if !changedMeetings.isEmpty { rebuildActionThreads() }
        notifyWorkflowStateChanged(changedMeetings)
        return failures
    }

    private func setStatus(_ status: OutcomeStatus, references: [OutcomeActionReference],
                           changedMeetings: inout [Meeting]) -> Bool {
        for reference in references where reference.status != status {
            guard mutateAction(
                actionID: reference.action.id,
                meetingID: reference.meetingID,
                notify: false,
                rebuildThreads: false,
                change: { state in
                    state.status = status
                    state.userEdited = true
                })
            else { return false }
            if let meeting = projections[reference.meetingID]?.meeting {
                changedMeetings.append(meeting)
            }
        }
        return true
    }

    @discardableResult
    func correctAction(actionID: String, meetingID: Meeting.ID,
                       text: String?, owner: String?, due: String?, reviewing meeting: Meeting? = nil) -> Bool {
        mutateAction(actionID: actionID, meetingID: meetingID, reviewing: meeting) { state in
            let now = Date().outcomePersistedTimestamp
            let text = Self.nilIfBlank(text)
            let ownerValue = Self.nilIfBlank(owner)
            let dueValue = Self.nilIfBlank(due)
            let ownerWasCleared = owner != nil && ownerValue == nil
            let dueWasCleared = due != nil && dueValue == nil
            if state.textCorrection != text {
                state.textCorrection = text
                state.textCorrectedAt = text == nil ? nil : now
            }
            if state.ownerOverride != ownerValue || state.ownerWasCleared != ownerWasCleared {
                state.ownerOverride = ownerValue
                state.ownerWasCleared = ownerWasCleared
                state.ownerCorrectedAt = ownerValue == nil && !ownerWasCleared ? nil : now
            }
            if state.dueOverride != dueValue || state.dueWasCleared != dueWasCleared {
                state.dueOverride = dueValue
                state.dueWasCleared = dueWasCleared
                state.dueCorrectedAt = dueValue == nil && !dueWasCleared ? nil : now
            }
            state.userEdited = true
        }
    }

    @discardableResult
    func setThreadExcluded(_ excluded: Bool, actionID: String, meetingID: Meeting.ID) -> Bool {
        mutateAction(actionID: actionID, meetingID: meetingID) { state in
            state.isThreadExcluded = excluded
            state.userEdited = true
        }
    }

    @discardableResult
    func saveFollowUp(_ draft: FollowUpDraft, meetingID: Meeting.ID) -> Bool {
        guard var projection = projections[meetingID] else { return false }
        var next = draft
        next.updatedAt = Date().outcomePersistedTimestamp
        next.seeded = false
        next.sourceMeetingID = meetingID
        sourceStamps[meetingID] = nil
        do {
            try MeetingOutcomeStore.writeFollowUp(
                next, to: projection.meeting.folderURL(in: storage))
            projection.followUp = next
            projections[meetingID] = projection
            projectionRevisions[meetingID, default: 0] &+= 1
            lastError = nil
            if !projection.isArchived { onWorkflowStateChanged([projection.meeting]) }
            return true
        } catch {
            lastError = error.localizedDescription
            return false
        }
    }

    private func mutateAction(
        actionID: String,
        meetingID: Meeting.ID,
        reviewing meeting: Meeting? = nil,
        notify: Bool = true,
        rebuildThreads: Bool = true,
        change: (inout MeetingOutcomeState.ActionState) -> Void
    ) -> Bool {
        guard meeting == nil || meeting?.id == meetingID else {
            lastError = "This action belongs to a different meeting. Reopen it and try again."
            return false
        }
        let current = projections[meetingID]
        guard var projection = current ?? meeting.flatMap({ projectionForReview(of: $0) }),
              projection.outcomes.actionItems.contains(where: { $0.id == actionID })
        else {
            lastError = "This action is no longer available. Reopen the meeting's actions and try again."
            return false
        }
        var actionState = projection.state.actions[actionID] ?? .init()
        let previous = actionState
        change(&actionState)
        actionState.updatedAt = Date().outcomePersistedTimestamp
        projection.state.actions[actionID] = actionState
        let ownerOrTextChanged = previous.ownerOverride != actionState.ownerOverride
            || previous.ownerWasCleared != actionState.ownerWasCleared
            || previous.textCorrection != actionState.textCorrection
        let dueChanged = previous.dueOverride != actionState.dueOverride
            || previous.dueWasCleared != actionState.dueWasCleared
        let evidenceChanged = ownerOrTextChanged || dueChanged
        let folder = projection.meeting.folderURL(in: storage)
        let write: () throws -> Void = {
            try MeetingOutcomeStore.writeState(projection.state, to: folder)
            guard !projection.isArchived, evidenceChanged else { return }
            let kept = try MeetingSummaryOutcomeSynchronizer.applyActionCorrections(
                in: folder, outcomes: projection.correctedOutcomes)
            if !kept, ownerOrTextChanged {
                try MeetingAttributionArtifacts.invalidate(in: folder, preservingOutcomes: true)
            }
        }
        sourceStamps[meetingID] = nil
        do {
            if evidenceChanged && !projection.isArchived {
                try mutateEvidence([projection.meeting], write)
            } else {
                try write()
            }
            if current != nil { projections[meetingID] = projection }
            projectionRevisions[meetingID, default: 0] &+= 1
            if rebuildThreads && !projection.isArchived { rebuildActionThreads() }
            lastError = nil
            if notify && !projection.isArchived {
                if evidenceChanged {
                    onEvidenceChanged([projection.meeting])
                } else {
                    onWorkflowStateChanged([projection.meeting])
                }
            }
            return true
        } catch {
            lastError = error.localizedDescription
            return false
        }
    }

    func projectionForReview(of meeting: Meeting) -> MeetingOutcomeProjection? {
        projections[meeting.id] ?? MeetingOutcomeProjection.load(
            for: meeting, root: storage.rootURL, includingPrevious: true)
    }

    private func notifyWorkflowStateChanged(_ meetings: [Meeting]) {
        var notified: Set<Meeting.ID> = []
        let changed = meetings.filter { notified.insert($0.id).inserted }
        if !changed.isEmpty { onWorkflowStateChanged(changed) }
    }

    private func rebuildActionThreads() {
        allActionThreads = ActionThreadClusterer.cluster(
            all.filter(\.meeting.isOwnWork).flatMap(\.actionReferences), memo: &threadMemo)
        userActionThreads = allActionThreads.filter(\.isForUser)
    }

    private static func nilIfBlank(_ value: String?) -> String? {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines),
              !value.isEmpty else { return nil }
        return value
    }
}
