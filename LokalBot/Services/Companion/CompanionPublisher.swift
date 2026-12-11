import Foundation
import os

protocol CompanionRecordSink: AnyObject {
    @discardableResult func publish(kind: String, key: String, bodyJSON: String) throws -> Bool
    @discardableResult func remove(kind: String, key: String) throws -> Bool
    func recordKeys(kind: String) throws -> [String]
    func setManifest(bodyJSON: String) throws
}

final class CompanionPublisher: @unchecked Sendable {
    struct Context: Equatable, Sendable {
        var root: URL
        var activityDatabaseURL: URL
        var sharing: CompanionSharing
        var macName: String
        var libraryName = "LokalBot"
    }

    struct Report: Equatable, Sendable {
        var published = 0
        var changed = 0
        var removed = 0
        var failed = 0
    }

    private struct Pending {
        var full = false
        var meetingIDs: Set<UUID> = []
        var dayKeys: Set<String> = []
        var connections = false

        var isEmpty: Bool { !full && meetingIDs.isEmpty && dayKeys.isEmpty && !connections }
    }

    private struct ControlState {
        var stopped = false
        var debounceItem: DispatchWorkItem?
        var waiters: [UUID: () -> Void] = [:]
    }

    private let queue = DispatchQueue(label: "me.dotenv.LokalBot.companion-publisher", qos: .utility)
    private let sink: CompanionRecordSink
    private let calendar: Calendar
    private let debounce: DispatchTimeInterval
    private let clock: () -> Date
    private let control = OSAllocatedUnfairLock(initialState: ControlState())

    private var context: Context
    private var pending = Pending()
    private var scheduled = false
    private var projectionCache: [UUID: MeetingOutcomeProjection] = [:]
    private var library: CompanionLibrary?

    init(sink: CompanionRecordSink, context: Context, calendar: Calendar = .current,
         debounce: DispatchTimeInterval = .seconds(2), clock: @escaping () -> Date = Date.init) {
        self.sink = sink
        self.context = context
        self.calendar = calendar
        self.debounce = debounce
        self.clock = clock
    }

    deinit {
        stop()
    }

    private var isStopped: Bool {
        control.withLock { $0.stopped }
    }

    func stop() {
        let (debounceItem, wakeups) = control.withLock { state -> (DispatchWorkItem?, [() -> Void]) in
            state.stopped = true
            let item = state.debounceItem
            state.debounceItem = nil
            let pendingWaiters = Array(state.waiters.values)
            state.waiters.removeAll()
            return (item, pendingWaiters)
        }
        debounceItem?.cancel()
        for wake in wakeups { wake() }
    }

    func update(context next: Context) {
        guard !isStopped else { return }
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            let rebuild = next.sharing.recordScope != self.context.sharing.recordScope || next.root != self.context.root
            self.context = next
            if rebuild {
                self.library = nil
                self.projectionCache = [:]
                self.enqueue { $0.full = true }
            } else {
                self.publishManifest()
            }
        }
    }

    func reconcileAll() {
        guard !isStopped else { return }
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            self.enqueue { $0.full = true }
        }
    }

    func meetingsChanged(_ ids: Set<UUID>, days: [Date] = []) {
        guard !isStopped else { return }
        let keys = Set(days.map { CompanionJSON.day($0, calendar: calendar) })
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            self.enqueue {
                $0.meetingIDs.formUnion(ids)
                $0.dayKeys.formUnion(keys)
                $0.connections = true
            }
        }
    }

    func daysChanged(_ days: [Date]) {
        guard !isStopped else { return }
        let keys = Set(days.map { CompanionJSON.day($0, calendar: calendar) })
        guard !keys.isEmpty else { return }
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            self.enqueue { $0.dayKeys.formUnion(keys) }
        }
    }

    func connectionsChanged() {
        guard !isStopped else { return }
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            self.enqueue { $0.connections = true }
        }
    }

    func refreshTodayIfActive(window: TimeInterval = 15 * 60) {
        guard !isStopped else { return }
        queue.async { [weak self] in
            guard let self, !self.isStopped else { return }
            let now = self.clock()
            let latest = ActivityStore(databaseURL: self.context.activityDatabaseURL, readOnly: true).latestActivityEnd()
            guard let latest, now.timeIntervalSince(latest) <= window else { return }
            let key = CompanionJSON.day(now, calendar: self.calendar)
            self.enqueue { $0.dayKeys.insert(key) }
        }
    }

    @discardableResult
    func republishNow(meetingID: UUID, timeout: TimeInterval = 30) -> Bool {
        let done = DispatchSemaphore(value: 0)
        let completion = OSAllocatedUnfairLock(initialState: (signaled: false, succeeded: false))
        let token = UUID()
        let finish: @Sendable (Bool) -> Void = { ok in
            let shouldSignal = completion.withLock { state -> Bool in
                guard !state.signaled else { return false }
                state.signaled = true
                state.succeeded = ok
                return true
            }
            if shouldSignal { done.signal() }
        }
        let registered = control.withLock { state -> Bool in
            guard !state.stopped else { return false }
            state.waiters[token] = { finish(false) }
            return true
        }
        guard registered else { return false }

        queue.async { [weak self] in
            guard let self, !self.isStopped else {
                finish(false)
                return
            }
            self.pending.meetingIDs.insert(meetingID)
            self.pending.connections = true
            _ = self.drain()
            _ = self.control.withLock { $0.waiters.removeValue(forKey: token) }
            finish(!self.isStopped)
        }

        let waited = done.wait(timeout: .now() + timeout)
        _ = control.withLock { $0.waiters.removeValue(forKey: token) }
        return waited == .success && completion.withLock { $0.succeeded }
    }

    @discardableResult
    func republishNowAsync(meetingID: UUID, timeout: Duration = .seconds(30)) async -> Bool {
        guard !Task.isCancelled, !isStopped else { return false }
        let token = UUID()
        let state = OSAllocatedUnfairLock<(continuation: CheckedContinuation<Bool, Never>?, result: Bool?)>(
            initialState: (nil, nil))
        let resolve: @Sendable (Bool) -> Void = { [weak self] ok in
            _ = self?.control.withLock { $0.waiters.removeValue(forKey: token) }
            let continuation = state.withLock { current -> CheckedContinuation<Bool, Never>? in
                guard current.result == nil else { return nil }
                current.result = ok
                let pending = current.continuation
                current.continuation = nil
                return pending
            }
            continuation?.resume(returning: ok)
        }
        let registered = control.withLock { current -> Bool in
            guard !current.stopped else { return false }
            current.waiters[token] = { resolve(false) }
            return true
        }
        guard registered else { return false }

        let components = timeout.components
        let millis = components.seconds * 1_000 + components.attoseconds / 1_000_000_000_000_000
        let interval = DispatchTimeInterval.milliseconds(Int(max(1, min(millis, Int64(Int.max)))))
        let timeoutItem = DispatchWorkItem { resolve(false) }
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + interval, execute: timeoutItem)
        defer { timeoutItem.cancel() }

        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                let immediate = state.withLock { current -> Bool? in
                    if let result = current.result { return result }
                    current.continuation = continuation
                    return nil
                }
                if let immediate {
                    continuation.resume(returning: immediate)
                    return
                }
                queue.async { [weak self] in
                    guard let self, !self.isStopped else {
                        resolve(false)
                        return
                    }
                    self.pending.meetingIDs.insert(meetingID)
                    self.pending.connections = true
                    _ = self.drain()
                    resolve(!self.isStopped)
                }
            }
        } onCancel: {
            resolve(false)
        }
    }

    @discardableResult
    func flush() -> Report {
        guard !isStopped else { return Report() }
        return queue.sync {
            guard !isStopped else { return Report() }
            return drain()
        }
    }

    private func enqueue(_ change: (inout Pending) -> Void) {
        guard !isStopped else { return }
        change(&pending)
        guard !scheduled else { return }
        scheduled = true
        let item = DispatchWorkItem { [weak self] in
            guard let self, !self.isStopped else { return }
            self.scheduled = false
            self.control.withLock { $0.debounceItem = nil }
            _ = self.drain()
        }
        let allowed = control.withLock { state -> Bool in
            guard !state.stopped else { return false }
            state.debounceItem = item
            return true
        }
        guard allowed else {
            scheduled = false
            return
        }
        queue.asyncAfter(deadline: .now() + debounce, execute: item)
    }

    private func drain() -> Report {
        let work = pending
        pending = Pending()
        guard !work.isEmpty else { return Report() }
        let started = Date()
        let report = work.full ? reconcile() : apply(work)
        lokalbotLog(String(
            format: "companion publish %@: %d built, %d changed, %d withdrawn, %d failed in %.2fs",
            work.full ? "full" : "incremental", report.published, report.changed, report.removed,
            report.failed, Date().timeIntervalSince(started)))
        return report
    }

    private func reconcile() -> Report {
        let now = clock()
        let loaded = CompanionLibrary.load(
            root: context.root, activityDatabaseURL: context.activityDatabaseURL,
            scope: context.sharing.recordScope, now: now, calendar: calendar)
        library = loaded
        projectionCache = loaded.projections
        let activity = ActivityStore(databaseURL: context.activityDatabaseURL, readOnly: true)
        let builder = CompanionRecordBuilder(library: loaded, activity: activity)
        var report = Report()
        let records = builder.allRecords()
        publish(records, into: &report)
        for kind in CompanionRecordKind.reconciled {
            let wanted = Set(records.filter { $0.kind == kind }.map(\.key))
            withdraw(kind: kind, keeping: wanted, into: &report)
        }
        publishManifest()
        return report
    }

    private func apply(_ work: Pending) -> Report {
        let now = clock()
        guard var current = library else { return reconcile() }
        for id in work.meetingIDs { projectionCache[id] = nil }
        current = CompanionLibrary.reloading(
            current, now: now, cachedProjections: projectionCache,
            recomputeConnections: work.connections || !work.meetingIDs.isEmpty)
        library = current
        projectionCache = current.projections
        let activity = ActivityStore(databaseURL: context.activityDatabaseURL, readOnly: true)
        let builder = CompanionRecordBuilder(library: current, activity: activity)
        var report = Report()
        var dayKeys = work.dayKeys
        let byID = Dictionary(current.allMeetings.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        for id in work.meetingIDs {
            let key = CompanionJSON.id(id)
            let records = byID[id].map(builder.meetingRecords(for:)) ?? []
            publish(records, into: &report)
            for kind in [CompanionRecordKind.meeting, .transcript] where !records.contains(where: { $0.kind == kind }) {
                remove(kind: kind, key: key, into: &report)
            }
            if let meeting = byID[id] { dayKeys.insert(CompanionJSON.day(meeting.startedAt, calendar: calendar)) }
        }
        for key in dayKeys {
            if let record = builder.dayRecord(forKey: key) {
                publish([record], into: &report)
            } else {
                remove(kind: .day, key: key, into: &report)
            }
        }
        if work.connections || !work.meetingIDs.isEmpty {
            let people = builder.personRecords()
            let projects = builder.projectRecords()
            publish(people + projects, into: &report)
            withdraw(kind: .person, keeping: Set(people.map(\.key)), into: &report)
            withdraw(kind: .project, keeping: Set(projects.map(\.key)), into: &report)
        }
        return report
    }

    private func publishManifest() {
        guard let body = CompanionRecordBuilder.manifest(
            sharing: context.sharing, macName: context.macName,
            libraryName: context.libraryName, now: clock()) else { return }
        do {
            try sink.setManifest(bodyJSON: body)
        } catch {
            lokalbotLog("companion manifest publish failed: \(error.localizedDescription)")
        }
    }

    private func publish(_ records: [CompanionRecord], into report: inout Report) {
        for record in records {
            report.published += 1
            do {
                if try sink.publish(kind: record.kind.rawValue, key: record.key, bodyJSON: record.bodyJSON) {
                    report.changed += 1
                }
            } catch {
                report.failed += 1
                lokalbotLog("companion publish failed kind=\(record.kind.rawValue): \(error.localizedDescription)")
            }
        }
    }

    private func remove(kind: CompanionRecordKind, key: String, into report: inout Report) {
        do {
            if try sink.remove(kind: kind.rawValue, key: key) { report.removed += 1 }
        } catch {
            report.failed += 1
            lokalbotLog("companion withdraw failed kind=\(kind.rawValue): \(error.localizedDescription)")
        }
    }

    private func withdraw(kind: CompanionRecordKind, keeping wanted: Set<String>, into report: inout Report) {
        let existing: [String]
        do {
            existing = try sink.recordKeys(kind: kind.rawValue)
        } catch {
            report.failed += 1
            lokalbotLog("companion key listing failed kind=\(kind.rawValue): \(error.localizedDescription)")
            return
        }
        for key in existing where !wanted.contains(key) {
            remove(kind: kind, key: key, into: &report)
        }
    }
}

extension CompanionLibrary {
    static func reloading(
        _ previous: CompanionLibrary, now: Date,
        cachedProjections: [UUID: MeetingOutcomeProjection],
        recomputeConnections: Bool
    ) -> CompanionLibrary {
        let all = (try? SessionLookup.loadAllMeetings(root: previous.root, includeMergedSources: true)) ?? []
        let scope = previous.scope
        let shared = all.filter { isShared($0, history: scope.history, now: now, calendar: previous.calendar) }
        let classes = scope.dataClasses
        var projections: [UUID: MeetingOutcomeProjection] = [:]
        if classes.meetings || classes.people || classes.projects {
            for meeting in shared {
                if let cached = cachedProjections[meeting.id], cached.meeting == meeting {
                    projections[meeting.id] = cached
                } else if let projection = MeetingOutcomeProjection.load(for: meeting, root: previous.root) {
                    projections[meeting.id] = projection
                }
            }
        }
        guard recomputeConnections else {
            return CompanionLibrary(
                root: previous.root, activityDatabaseURL: previous.activityDatabaseURL, scope: scope,
                now: now, calendar: previous.calendar, allMeetings: all, meetings: shared,
                projections: projections, people: previous.people, projects: previous.projects,
                projectSummaries: previous.projectSummaries)
        }
        let rebuilt = load(root: previous.root, activityDatabaseURL: previous.activityDatabaseURL,
                           scope: scope, now: now, calendar: previous.calendar,
                           meetings: all, projections: projections)
        return rebuilt
    }
}
