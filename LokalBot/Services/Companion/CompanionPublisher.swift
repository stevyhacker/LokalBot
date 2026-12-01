import Foundation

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
        var reviewDesk = false

        var isEmpty: Bool { !full && meetingIDs.isEmpty && dayKeys.isEmpty && !connections && !reviewDesk }
    }

    private let queue = DispatchQueue(label: "me.dotenv.LokalBot.companion-publisher", qos: .utility)
    private let sink: CompanionRecordSink
    private let calendar: Calendar
    private let debounce: DispatchTimeInterval
    private let clock: () -> Date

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

    func update(context next: Context) {
        queue.async { [self] in
            let rebuild = next.sharing.recordScope != context.sharing.recordScope || next.root != context.root
            context = next
            if rebuild {
                library = nil
                projectionCache = [:]
                enqueue { $0.full = true }
            } else {
                publishManifest()
            }
        }
    }

    func reconcileAll() {
        queue.async { [self] in enqueue { $0.full = true } }
    }

    func meetingsChanged(_ ids: Set<UUID>, days: [Date] = []) {
        let keys = Set(days.map { CompanionJSON.day($0, calendar: calendar) })
        queue.async { [self] in
            enqueue {
                $0.meetingIDs.formUnion(ids)
                $0.dayKeys.formUnion(keys)
                $0.connections = true
            }
        }
    }

    func daysChanged(_ days: [Date]) {
        let keys = Set(days.map { CompanionJSON.day($0, calendar: calendar) })
        guard !keys.isEmpty else { return }
        queue.async { [self] in enqueue { $0.dayKeys.formUnion(keys) } }
    }

    func connectionsChanged() {
        queue.async { [self] in enqueue { $0.connections = true } }
    }

    func reviewDeskChanged() {
        queue.async { [self] in enqueue { $0.reviewDesk = true } }
    }

    @discardableResult
    func republishReviewDeskNow(timeout: TimeInterval = 30) -> Bool {
        let done = DispatchSemaphore(value: 0)
        queue.async { [self] in
            pending.reviewDesk = true
            _ = drain()
            done.signal()
        }
        return done.wait(timeout: .now() + timeout) == .success
    }

    func refreshTodayIfActive(window: TimeInterval = 15 * 60) {
        queue.async { [self] in
            let now = clock()
            let latest = ActivityStore(databaseURL: context.activityDatabaseURL, readOnly: true).latestActivityEnd()
            guard let latest, now.timeIntervalSince(latest) <= window else { return }
            let key = CompanionJSON.day(now, calendar: calendar)
            enqueue { $0.dayKeys.insert(key) }
        }
    }

    @discardableResult
    func republishNow(meetingID: UUID, timeout: TimeInterval = 30) -> Bool {
        let done = DispatchSemaphore(value: 0)
        queue.async { [self] in
            pending.meetingIDs.insert(meetingID)
            pending.connections = true
            _ = drain()
            done.signal()
        }
        return done.wait(timeout: .now() + timeout) == .success
    }

    @discardableResult
    func flush() -> Report {
        queue.sync { drain() }
    }

    private func enqueue(_ change: (inout Pending) -> Void) {
        change(&pending)
        guard !scheduled else { return }
        scheduled = true
        queue.asyncAfter(deadline: .now() + debounce) { [self] in
            scheduled = false
            _ = drain()
        }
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
        let records = builder.nonReviewRecords()
        publish(records, into: &report)
        for kind in CompanionRecordKind.reconciled where kind != .reviewDocument && kind != .reviewFollowUp {
            let wanted = Set(records.filter { $0.kind == kind }.map(\.key))
            withdraw(kind: kind, keeping: wanted, into: &report)
        }
        reconcileReviewDesk(with: builder, into: &report)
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
        if work.reviewDesk {
            reconcileReviewDesk(with: builder, into: &report)
        }
        return report
    }

    private func reconcileReviewDesk(with builder: CompanionRecordBuilder, into report: inout Report) {
        do {
            let reviewDocs = try builder.reviewDocumentRecords()
            publish(reviewDocs, into: &report)
            withdraw(kind: .reviewDocument, keeping: Set(reviewDocs.map(\.key)), into: &report)
        } catch {
            report.failed += 1
            lokalbotLog("companion review document build failed: \(error.localizedDescription)")
        }
        do {
            let followUps = try builder.reviewFollowUpRecords()
            publish(followUps, into: &report)
            withdraw(kind: .reviewFollowUp, keeping: Set(followUps.map(\.key)), into: &report)
        } catch {
            report.failed += 1
            lokalbotLog("companion review follow-up build failed: \(error.localizedDescription)")
        }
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
