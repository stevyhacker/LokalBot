import Foundation

@MainActor
final class ProjectStore: ObservableObject {
    @Published private(set) var curation = ProjectCuration()
    @Published private(set) var summaries: [UUID: ProjectStatusSummary] = [:]
    @Published private(set) var writing: Set<UUID> = []
    @Published private(set) var errors: [UUID: String] = [:]
    @Published private(set) var lastError: String?

    let directory: URL
    private var automaticAttempts: Set<String> = []
    private var invalidationEpoch: UInt64 = 0
    private var invalidatedMeetings: [UUID: UInt64] = [:]
    private var invalidatedDays: [String: UInt64] = [:]
    private var dreamMemoryInvalidatedEpoch: UInt64 = 0

    var currentEvidenceEpoch: UInt64 { invalidationEpoch }

    init(directory: URL) {
        self.directory = directory
        load()
    }

    private var curationURL: URL { directory.appendingPathComponent(ProjectCuration.fileName) }
    private var summariesURL: URL { directory.appendingPathComponent(ProjectStatusSummary.fileName) }

    @discardableResult
    func track(name: String, otherNames: [String] = []) -> UUID? {
        let cleaned: String = Self.cleanName(name)
        guard !cleaned.isEmpty else { return nil }
        if let existing = curation.trackedProject(named: cleaned) { return existing.id }
        var updated = curation
        let project = ProjectCuration.TrackedProject(
            id: UUID(), name: cleaned, otherNames: Self.cleanOtherNames(otherNames, excluding: cleaned),
            createdAt: Date())
        updated.tracked.append(project)
        updated.hiddenNames.removeAll { $0 == PeopleDirectory.normalized(cleaned) }
        save(curation: updated)
        return project.id
    }

    func update(_ id: UUID, name: String, otherNames: [String]) {
        let cleaned: String = Self.cleanName(name)
        guard !cleaned.isEmpty, let index = curation.tracked.firstIndex(where: { $0.id == id }) else { return }
        var updated = curation
        updated.tracked[index].name = cleaned
        updated.tracked[index].otherNames = Self.cleanOtherNames(otherNames, excluding: cleaned)
        save(curation: updated)
    }

    func merge(_ sourceID: UUID, into targetID: UUID) {
        guard sourceID != targetID,
              let source = curation.tracked(sourceID),
              let index = curation.tracked.firstIndex(where: { $0.id == targetID }) else { return }
        var updated = curation
        let target = updated.tracked[index]
        updated.tracked[index].otherNames = Self.cleanOtherNames(
            target.otherNames + source.allNames, excluding: target.name)
        updated.tracked.removeAll { $0.id == sourceID }
        for assignmentIndex in updated.assignments.indices where updated.assignments[assignmentIndex].projectID == sourceID {
            updated.assignments[assignmentIndex].projectID = targetID
        }
        var seenRules: Set<String> = []
        var mergedRules: [ProjectCuration.MatchRule] = []
        for var rule in updated.rules {
            if rule.projectID == sourceID { rule.projectID = targetID }
            let key = Self.ruleDeduplicationKey(rule)
            if seenRules.insert(key).inserted { mergedRules.append(rule) }
        }
        updated.rules = mergedRules
        save(curation: updated)
        removeSummary(for: sourceID)
    }

    func addName(_ name: String, to id: UUID) {
        guard let project = curation.tracked(id) else { return }
        update(id, name: project.name, otherNames: project.otherNames + [name])
    }

    func assignWork(dayKey: String, start: Date, end: Date, to projectID: UUID?) {
        guard end > start else { return }
        if let projectID, curation.tracked(projectID) == nil { return }
        var updated = curation
        updated.assignments = Self.carving(updated.assignments, dayKey: dayKey, start: start, end: end)
        updated.assignments.append(ProjectCuration.WorkAssignment(
            id: UUID(), projectID: projectID, dayKey: dayKey, start: start, end: end, createdAt: Date()))
        save(curation: updated)
    }

    func clearWorkAssignment(dayKey: String, start: Date, end: Date) {
        guard end > start else { return }
        var updated = curation
        let carved = Self.carving(updated.assignments, dayKey: dayKey, start: start, end: end)
        guard carved != updated.assignments else { return }
        updated.assignments = carved
        save(curation: updated)
    }

    func addRule(kind: ProjectCuration.MatchRule.Kind, value: String, app: String? = nil, to projectID: UUID) {
        let cleaned = Self.cleanName(value)
        guard !cleaned.isEmpty, curation.tracked(projectID) != nil else { return }
        let cleanedApp = app.map(Self.cleanName).flatMap { $0.isEmpty ? nil : $0 }
        let newRule = ProjectCuration.MatchRule(
            id: UUID(), projectID: projectID, kind: kind, value: cleaned, app: cleanedApp, createdAt: Date())
        let matchKey = Self.ruleMatchKey(kind: kind, value: cleaned, app: cleanedApp)
        var updated = curation
        updated.rules.removeAll { Self.ruleMatchKey(kind: $0.kind, value: $0.value, app: $0.app) == matchKey }
        updated.rules.append(newRule)
        save(curation: updated)
    }

    func removeRule(_ id: UUID) {
        var updated = curation
        let before = updated.rules.count
        updated.rules.removeAll { $0.id == id }
        guard updated.rules.count != before else { return }
        save(curation: updated)
    }

    func stopTracking(_ id: UUID) {
        guard curation.tracked(id) != nil else { return }
        var updated = curation
        updated.tracked.removeAll { $0.id == id }
        updated.assignments.removeAll { $0.projectID == id }
        updated.rules.removeAll { $0.projectID == id }
        save(curation: updated)
        removeSummary(for: id)
    }

    func hideSuggestion(named name: String) {
        let key: String = PeopleDirectory.normalized(name)
        guard !key.isEmpty, !curation.hiddenNames.contains(key) else { return }
        var updated = curation
        updated.hiddenNames.append(key)
        save(curation: updated)
    }

    func restoreHiddenSuggestions() {
        guard !curation.hiddenNames.isEmpty else { return }
        var updated = curation
        updated.hiddenNames = []
        save(curation: updated)
    }

    enum SummaryState: Equatable {
        case missing
        case current
        case outdated
    }

    func summaryState(for project: ProjectProfile) -> SummaryState {
        guard let id = project.trackedID, let summary = summaries[id] else { return .missing }
        let evidence = ProjectStatusGenerator.evidence(for: project)
        return summary.evidenceFingerprint == ProjectStatusGenerator.fingerprint(evidence) ? .current : .outdated
    }

    func shouldWriteAutomatically(_ project: ProjectProfile) -> Bool {
        guard let id = project.trackedID, !writing.contains(id) else { return false }
        let evidence = ProjectStatusGenerator.evidence(for: project)
        guard !evidence.isEmpty, summaryState(for: project) != .current else { return false }
        let epoch = project.evidenceEpoch ?? invalidationEpoch
        guard !isInvalidated(
            meetingIDs: Set(evidence.meetingIDs),
            dayKeys: Set(evidence.sourceDayKeys),
            usesDreamMemory: evidence.usesDreamMemory,
            since: epoch) else { return false }
        return !automaticAttempts.contains(id.uuidString + ProjectStatusGenerator.fingerprint(evidence))
    }

    func writeSummary(for project: ProjectProfile, automatic: Bool, location: String,
                      language: DailySummaryLanguage = .english,
                      makeEngine: @escaping @MainActor () async throws -> TextEngine) async {
        await startWritingSummary(for: project, automatic: automatic, location: location, language: language,
                                  makeEngine: makeEngine)?.value
    }

    @discardableResult
    func startWritingSummary(for project: ProjectProfile, automatic: Bool, location: String,
                             language: DailySummaryLanguage = .english,
                             makeEngine: @escaping @MainActor () async throws -> TextEngine) -> Task<Void, Never>? {
        guard let id = project.trackedID, !writing.contains(id) else { return nil }
        let evidence = ProjectStatusGenerator.evidence(for: project)
        let startedEpoch = project.evidenceEpoch ?? invalidationEpoch
        guard !isInvalidated(
            meetingIDs: Set(evidence.meetingIDs),
            dayKeys: Set(evidence.sourceDayKeys),
            usesDreamMemory: evidence.usesDreamMemory,
            since: startedEpoch) else { return nil }
        let attemptKey = id.uuidString + ProjectStatusGenerator.fingerprint(evidence)
        if automatic { automaticAttempts.insert(attemptKey) }
        writing.insert(id)
        errors[id] = nil
        return Task { [weak self] in
            await self?.finishWritingSummary(
                id: id,
                evidence: evidence,
                attemptKey: attemptKey,
                startedEpoch: startedEpoch,
                location: location,
                language: language,
                makeEngine: makeEngine)
        }
    }

    private func finishWritingSummary(id: UUID, evidence: ProjectStatusGenerator.Evidence,
                                      attemptKey: String, startedEpoch: UInt64, location: String,
                                      language: DailySummaryLanguage,
                                      makeEngine: @MainActor () async throws -> TextEngine) async {
        defer { writing.remove(id) }
        do {
            let engine = try await makeEngine()
            let summary = try await ProjectStatusGenerator.generate(
                evidence: evidence, projectID: id, engine: engine, location: location, language: language)
            let citedMeetings = Set(evidence.meetingIDs).union(summary.meetingIDs)
            let citedDays = Set(evidence.sourceDayKeys).union(summary.sourceDayKeys)
            let usesDreamMemory = evidence.usesDreamMemory || Self.usesDreamMemory(summary)
            guard curation.tracked(id) != nil,
                  !isInvalidated(
                    meetingIDs: citedMeetings,
                    dayKeys: citedDays,
                    usesDreamMemory: usesDreamMemory,
                    since: startedEpoch) else {
                automaticAttempts.remove(attemptKey)
                return
            }
            var updated = summaries
            updated[id] = summary
            save(summaries: updated)
        } catch is CancellationError {
            return
        } catch {
            errors[id] = error.localizedDescription
        }
    }

    func withdrawSummariesOrThrow(citing meetingIDs: Set<UUID> = [], citingDays dayKeys: Set<String> = []) throws {
        guard !meetingIDs.isEmpty || !dayKeys.isEmpty else { return }
        invalidationEpoch &+= 1
        for id in meetingIDs { invalidatedMeetings[id] = invalidationEpoch }
        for day in dayKeys { invalidatedDays[day] = invalidationEpoch }
        automaticAttempts.removeAll()
        let kept = summaries.filter { entry in
            entry.value.meetingIDs.allSatisfy { !meetingIDs.contains($0) }
                && entry.value.sourceDayKeys.allSatisfy { !dayKeys.contains($0) }
        }
        guard kept.count != summaries.count else { return }
        do {
            try persistSummaries(kept)
            summaries = kept
            lastError = nil
        } catch {
            lastError = "Could not save project summaries: \(error.localizedDescription)"
            throw error
        }
    }

    func withdrawSummaries(citing meetingIDs: Set<UUID>) {
        try? withdrawSummariesOrThrow(citing: meetingIDs)
    }

    func withdrawSummaries(citingDays dayKeys: Set<String>) {
        try? withdrawSummariesOrThrow(citingDays: dayKeys)
    }

    func withdrawSummariesUsingDreamMemoryOrThrow() throws {
        invalidationEpoch &+= 1
        dreamMemoryInvalidatedEpoch = invalidationEpoch
        automaticAttempts.removeAll()
        let kept = summaries.filter { !Self.usesDreamMemory($0.value) }
        guard kept.count != summaries.count else { return }
        do {
            try persistSummaries(kept)
            summaries = kept
            lastError = nil
        } catch {
            lastError = "Could not save project summaries: \(error.localizedDescription)"
            throw error
        }
    }

    func withdrawSummariesUsingDreamMemory() {
        try? withdrawSummariesUsingDreamMemoryOrThrow()
    }

    static func usesDreamMemory(_ summary: ProjectStatusSummary) -> Bool {
        summary.evidenceSources.contains(.review)
            || summary.points.contains { $0.resolvedSourceKind == .review }
    }

    func withdrawSummaries(missingFrom library: Set<UUID>) {
        let cited: Set<UUID> = Set(summaries.values.flatMap(\.meetingIDs))
        withdrawSummaries(citing: cited.subtracting(library))
    }

    private func isInvalidated(
        meetingIDs: Set<UUID>,
        dayKeys: Set<String>,
        usesDreamMemory: Bool = false,
        since epoch: UInt64
    ) -> Bool {
        guard invalidationEpoch > epoch else { return false }
        if usesDreamMemory, dreamMemoryInvalidatedEpoch > epoch { return true }
        if meetingIDs.contains(where: { (invalidatedMeetings[$0] ?? 0) > epoch }) { return true }
        if dayKeys.contains(where: { (invalidatedDays[$0] ?? 0) > epoch }) { return true }
        return false
    }

    private func removeSummary(for id: UUID) {
        guard summaries[id] != nil else { return }
        var updated = summaries
        updated[id] = nil
        save(summaries: updated)
    }

    private func load() {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        if let data = try? Data(contentsOf: curationURL) {
            do {
                curation = try decoder.decode(ProjectCuration.self, from: data)
            } catch {
                lastError = "Could not read tracked projects: \(error.localizedDescription)"
            }
        }
        if let data = try? Data(contentsOf: summariesURL),
           let list = try? decoder.decode([ProjectStatusSummary].self, from: data) {
            let trackedIDs: Set<UUID> = Set(curation.tracked.map(\.id))
            for summary in list where trackedIDs.contains(summary.projectID) { summaries[summary.projectID] = summary }
        }
    }

    private func save(curation updated: ProjectCuration) {
        do {
            try write(updated, to: curationURL)
            curation = updated
            lastError = nil
        } catch {
            lastError = "Could not save tracked projects: \(error.localizedDescription)"
        }
    }

    private func save(summaries updated: [UUID: ProjectStatusSummary]) {
        do {
            try persistSummaries(updated)
            summaries = updated
            lastError = nil
        } catch {
            lastError = "Could not save project summaries: \(error.localizedDescription)"
        }
    }

    private func persistSummaries(_ updated: [UUID: ProjectStatusSummary]) throws {
        let list = updated.values.sorted { $0.projectID.uuidString < $1.projectID.uuidString }
        if list.isEmpty {
            do {
                try FileManager.default.removeItem(at: summariesURL)
            } catch let error as CocoaError where error.code == .fileNoSuchFile {
                return
            } catch let error as NSError where error.domain == NSPOSIXErrorDomain && error.code == Int(ENOENT) {
                return
            }
        } else {
            try write(list, to: summariesURL)
        }
    }

    private func write<T: Encodable>(_ value: T, to url: URL) throws {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let fileManager = FileManager.default
        try fileManager.createDirectory(at: directory, withIntermediateDirectories: true,
                                        attributes: [.posixPermissions: 0o700])
        try encoder.encode(value).write(to: url, options: .atomic)
        try fileManager.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    private static func cleanName(_ name: String) -> String {
        name.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private static func cleanOtherNames(_ names: [String], excluding name: String) -> [String] {
        var seen: Set<String> = [PeopleDirectory.normalized(name)]
        var result: [String] = []
        for raw in names {
            let cleaned = cleanName(raw)
            let key = PeopleDirectory.normalized(cleaned)
            guard !key.isEmpty, seen.insert(key).inserted else { continue }
            result.append(cleaned)
        }
        return result
    }

    private static func carving(
        _ assignments: [ProjectCuration.WorkAssignment],
        dayKey: String,
        start: Date,
        end: Date
    ) -> [ProjectCuration.WorkAssignment] {
        var result: [ProjectCuration.WorkAssignment] = []
        for existing in assignments {
            guard existing.dayKey == dayKey, existing.end > start, existing.start < end else {
                result.append(existing)
                continue
            }
            if existing.start < start {
                result.append(ProjectCuration.WorkAssignment(
                    id: UUID(), projectID: existing.projectID, dayKey: existing.dayKey,
                    start: existing.start, end: start, createdAt: existing.createdAt))
            }
            if existing.end > end {
                result.append(ProjectCuration.WorkAssignment(
                    id: UUID(), projectID: existing.projectID, dayKey: existing.dayKey,
                    start: end, end: existing.end, createdAt: existing.createdAt))
            }
        }
        return result
    }

    private static func ruleMatchKey(kind: ProjectCuration.MatchRule.Kind, value: String, app: String?) -> String {
        kind.rawValue + "\u{1f}" + PeopleDirectory.normalized(value) + "\u{1f}" + PeopleDirectory.normalized(app ?? "")
    }

    private static func ruleDeduplicationKey(_ rule: ProjectCuration.MatchRule) -> String {
        rule.projectID.uuidString + "\u{1f}" + ruleMatchKey(kind: rule.kind, value: rule.value, app: rule.app)
    }
}
