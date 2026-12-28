import Foundation

struct TimelineProjectAttribution: Sendable {
    struct Share: Equatable, Sendable {
        let project: String
        let seconds: TimeInterval
    }

    struct DaySplit: Equatable, Sendable {
        var projects: [Share] = []
        var unattributedSeconds: TimeInterval = 0
    }

    private struct WindowRule: Sendable {
        let projectName: String
        let appNormalized: String?
        let valueFolded: String
        let terms: Set<String>
    }

    private struct AssignmentEntry: Sendable {
        let assignment: ProjectCuration.WorkAssignment
        let projectName: String?
    }

    let bursts: [CodingAgentBurst]
    private let projects: [(name: String, termSets: [Set<String>])]
    private let burstProjects: [String?]
    private let latestBurstEnds: [Date]
    private let canonicalNames: [Data: String?]
    private let assignments: [AssignmentEntry]
    private let windowRules: [WindowRule]
    private let agentProjectRules: [String: String]
    private let trackedMatchers: [(id: UUID, name: String, normalizedNames: Set<String>, termSets: [Set<String>])]

    static let edgeMargin: TimeInterval = 2 * 60

    init(bursts source: [CodingAgentBurst], curation: ProjectCuration = ProjectCuration()) {
        let trackedByID: [UUID: ProjectCuration.TrackedProject] = Dictionary(
            uniqueKeysWithValues: curation.tracked.map { ($0.id, $0) })
        let matchers: [(id: UUID, name: String, normalizedNames: Set<String>, termSets: [Set<String>])] =
            curation.tracked.map { tracked in
                let normalized = Set(tracked.allNames.map(PeopleDirectory.normalized).filter { !$0.isEmpty })
                let sets = tracked.allNames.map(ProjectLinks.significantTerms).filter { !$0.isEmpty }
                return (tracked.id, tracked.name, normalized, sets)
            }
        var agentRules: [String: String] = [:]
        var winRules: [WindowRule] = []
        for rule in curation.rules {
            guard let tracked = trackedByID[rule.projectID] else { continue }
            switch rule.kind {
            case .agentProject:
                let key = PeopleDirectory.normalized(rule.value)
                if !key.isEmpty { agentRules[key] = tracked.name }
            case .windowTitle:
                let folded = rule.value
                    .folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                guard !folded.isEmpty else { continue }
                let appKey = rule.app.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                    .flatMap { $0.isEmpty ? nil : $0 }
                winRules.append(WindowRule(
                    projectName: tracked.name,
                    appNormalized: appKey,
                    valueFolded: folded,
                    terms: ProjectLinks.significantTerms(rule.value)))
            }
        }
        trackedMatchers = matchers
        agentProjectRules = agentRules
        windowRules = winRules
        assignments = curation.assignments
            .compactMap { assignment -> AssignmentEntry? in
                guard assignment.end > assignment.start else { return nil }
                if let projectID = assignment.projectID {
                    guard let tracked = trackedByID[projectID] else { return nil }
                    return AssignmentEntry(assignment: assignment, projectName: tracked.name)
                }
                return AssignmentEntry(assignment: assignment, projectName: nil)
            }
            .sorted { lhs, rhs in
                if lhs.assignment.createdAt != rhs.assignment.createdAt {
                    return lhs.assignment.createdAt > rhs.assignment.createdAt
                }
                return lhs.assignment.id.uuidString > rhs.assignment.id.uuidString
            }

        bursts = source.filter { !$0.isScheduledRun && $0.end > $0.start }
            .sorted { $0.start < $1.start }
        var names: [Data: String?] = [:]
        let resolvedBurstProjects: [String?] = bursts.map { burst in
            guard let raw = burst.workProject else { return nil }
            let key = Data(raw.utf8)
            if let known = names[key] { return known }
            let name = Self.canonicalize(raw, agentRules: agentRules, matchers: matchers)
            names[key] = .some(name)
            return name
        }
        canonicalNames = names
        burstProjects = resolvedBurstProjects
        var latestEnd = Date.distantPast
        latestBurstEnds = bursts.map { burst in
            latestEnd = max(latestEnd, burst.end)
            return latestEnd
        }
        var activeByProject: [String: TimeInterval] = [:]
        var linksByRepository: [Set<String>: [String: Int]] = [:]
        for (burst, project) in zip(bursts, resolvedBurstProjects) {
            guard let project else { continue }
            activeByProject[project, default: 0] += burst.activeDuration
            for pullRequest in burst.pullRequestReferences {
                let terms = ProjectLinks.significantTerms(pullRequest.repository)
                linksByRepository[terms, default: [:]][project, default: 0] += 1
            }
        }
        var ranked = activeByProject.keys.sorted {
            let left = activeByProject[$0] ?? 0, right = activeByProject[$1] ?? 0
            return left == right ? $0 < $1 : left > right
        }
        var rankedSet = Set(ranked)
        for matcher in matchers where rankedSet.insert(matcher.name).inserted {
            ranked.append(matcher.name)
        }
        var termSets: [String: [Set<String>]] = [:]
        for name in ranked {
            termSets[name] = [ProjectLinks.significantTerms(name)]
        }
        for matcher in matchers {
            var existing = termSets[matcher.name] ?? []
            for set in matcher.termSets where !existing.contains(set) {
                existing.append(set)
            }
            termSets[matcher.name] = existing
        }
        let projectNames = Set(ranked.flatMap { termSets[$0] ?? [] })
        for (repository, links) in linksByRepository where !repository.isEmpty && !projectNames.contains(repository) {
            var owner: (project: String, count: Int)?
            for (project, count) in links {
                if let current = owner, current.count > count || (current.count == count && current.project < project) {
                    continue
                }
                owner = (project, count)
            }
            if let owner { termSets[owner.project, default: []].append(repository) }
        }
        projects = ranked.map { name in (name, (termSets[name] ?? []).filter { !$0.isEmpty }) }
    }

    var isEmpty: Bool { projects.isEmpty && assignments.isEmpty && windowRules.isEmpty }

    func canonicalProject(for burst: CodingAgentBurst) -> String? {
        guard let raw = burst.workProject else { return nil }
        if let known = canonicalNames[Data(raw.utf8)] { return known }
        return Self.canonicalize(raw, agentRules: agentProjectRules, matchers: trackedMatchers)
    }

    func trackedProjectID(named name: String) -> UUID? {
        let key = PeopleDirectory.normalized(name)
        guard !key.isEmpty else { return nil }
        return trackedMatchers.first { $0.normalizedNames.contains(key) }?.id
    }

    func explicitAssignment(for start: Date, end: Date) -> ProjectCuration.WorkAssignment? {
        assignments.first { $0.assignment.end > start && $0.assignment.start < end }?.assignment
    }

    func dominantProject(for block: ActivityBlock) -> String? {
        shares(for: block).first?.project
    }

    func shares(for block: ActivityBlock) -> [Share] {
        shares(for: block, namedProject: namedProject(title: block.title, app: block.app))
    }

    func shares(for blocks: [ActivityBlock]) -> [[Share]] {
        struct Window: Hashable {
            let app: String
            let title: String
        }
        var named: [Window: String?] = [:]
        var result: [[Share]] = []
        result.reserveCapacity(blocks.count)
        for block in blocks {
            let key = Window(app: block.app, title: block.title)
            let project: String?
            if let cached = named[key] {
                project = cached
            } else {
                project = namedProject(title: block.title, app: block.app)
                named[key] = project
            }
            result.append(shares(for: block, namedProject: project))
        }
        return result
    }

    func split(of blocks: [ActivityBlock]) -> DaySplit {
        let counted = blocks.filter { !TimelineWorkSession.isSystemOnly(app: $0.app) }
        let sharesByBlock = shares(for: counted)
        var seconds: [String: TimeInterval] = [:]
        var unattributed: TimeInterval = 0
        for (block, shares) in zip(counted, sharesByBlock) {
            var attributed: TimeInterval = 0
            for share in shares {
                seconds[share.project, default: 0] += share.seconds
                attributed += share.seconds
            }
            unattributed += max(0, block.duration - attributed)
        }
        var shares: [Share] = []
        for (project, total) in seconds where total > 0 {
            shares.append(Share(project: project, seconds: total))
        }
        return DaySplit(projects: Self.ranked(shares), unattributedSeconds: unattributed)
    }

    private func shares(for block: ActivityBlock, namedProject: String?) -> [Share] {
        #if LOKALBOT_TEST_HOOKS
        ProjectLinkingWork.current?.recordShareComputation()
        #endif
        let duration = block.end.timeIntervalSince(block.start)
        guard duration > 0, !isEmpty else { return [] }
        if !assignments.isEmpty {
            let resolved = assignmentShares(for: block, namedProject: namedProject)
            if let resolved { return resolved }
        }
        return automaticShares(for: block, duration: duration, namedProject: namedProject)
    }

    private func assignmentShares(for block: ActivityBlock, namedProject: String?) -> [Share]? {
        var remaining: [DateInterval] = [DateInterval(start: block.start, end: block.end)]
        var assignedSeconds: [String: TimeInterval] = [:]
        var hitAny = false
        for entry in assignments {
            guard entry.assignment.end > block.start && entry.assignment.start < block.end else { continue }
            var nextRemaining: [DateInterval] = []
            for slice in remaining {
                let overlapStart = max(slice.start, entry.assignment.start)
                let overlapEnd = min(slice.end, entry.assignment.end)
                guard overlapEnd > overlapStart else {
                    nextRemaining.append(slice)
                    continue
                }
                hitAny = true
                if let name = entry.projectName {
                    assignedSeconds[name, default: 0] += overlapEnd.timeIntervalSince(overlapStart)
                }
                if slice.start < overlapStart {
                    nextRemaining.append(DateInterval(start: slice.start, end: overlapStart))
                }
                if overlapEnd < slice.end {
                    nextRemaining.append(DateInterval(start: overlapEnd, end: slice.end))
                }
            }
            remaining = nextRemaining
            if remaining.isEmpty { break }
        }
        guard hitAny else { return nil }
        for slice in remaining {
            let subBlock = ActivityBlock(id: block.id, app: block.app, title: block.title,
                                         start: slice.start, end: slice.end)
            for share in automaticShares(for: subBlock, duration: slice.duration, namedProject: namedProject) {
                assignedSeconds[share.project, default: 0] += share.seconds
            }
        }
        return Self.ranked(assignedSeconds.filter { $0.value > 0 }.map { Share(project: $0.key, seconds: $0.value) })
    }

    private func automaticShares(for block: ActivityBlock, duration: TimeInterval,
                                 namedProject: String?) -> [Share] {
        if let ruleProject = matchingWindowRule(title: block.title, app: block.app) {
            return [Share(project: ruleProject, seconds: duration)]
        }
        if let namedProject { return [Share(project: namedProject, seconds: duration)] }
        return agentShares(for: block, duration: duration)
    }

    private func matchingWindowRule(title: String, app: String) -> String? {
        guard !windowRules.isEmpty else { return nil }
        let appNormalized = app.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleaned = TimelineWorkSession.cleanedTitle(title, app: app) ?? title
        let folded = cleaned.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
        guard !folded.isEmpty else { return nil }
        let titleWords = ProjectLinks.words(cleaned)
        for rule in windowRules {
            if let ruleApp = rule.appNormalized, ruleApp != appNormalized { continue }
            if folded.contains(rule.valueFolded) { return rule.projectName }
            if !rule.terms.isEmpty, ProjectLinks.matches([rule.terms], words: titleWords) {
                return rule.projectName
            }
        }
        return nil
    }

    private func namedProject(title: String, app: String) -> String? {
        guard !projects.isEmpty, let cleaned = TimelineWorkSession.cleanedTitle(title, app: app) else { return nil }
        let words = ProjectLinks.words(cleaned)
        return projects.first { ProjectLinks.matches($0.termSets, words: words) }?.name
    }

    private static func canonicalize(
        _ rawProject: String,
        agentRules: [String: String],
        matchers: [(id: UUID, name: String, normalizedNames: Set<String>, termSets: [Set<String>])]
    ) -> String? {
        #if LOKALBOT_TEST_HOOKS
        ProjectLinkingWork.current?.recordNameLookup()
        #endif
        let normalized = PeopleDirectory.normalized(rawProject)
        guard !normalized.isEmpty else { return nil }
        if let mapped = agentRules[normalized] { return mapped }
        if let exact = matchers.first(where: { $0.normalizedNames.contains(normalized) }) {
            return exact.name
        }
        let words = ProjectLinks.words(rawProject)
        if let matched = matchers.first(where: { ProjectLinks.matches($0.termSets, words: words) }) {
            return matched.name
        }
        return rawProject
    }

    private func firstBurst(endingAfter date: Date) -> Int {
        var low = 0, high = latestBurstEnds.count
        while low < high {
            let middle = (low + high) / 2
            if latestBurstEnds[middle] > date { high = middle } else { low = middle + 1 }
        }
        return low
    }

    private func agentShares(for block: ActivityBlock, duration: TimeInterval) -> [Share] {
        let hostedAgents = Set(CodingAgentKind.allCases.filter { Self.hosts(app: block.app, agent: $0) })
        guard !hostedAgents.isEmpty else { return [] }
        let window = DateInterval(start: block.start.addingTimeInterval(-Self.edgeMargin),
                                  end: block.end.addingTimeInterval(Self.edgeMargin))
        var weights: [String: TimeInterval] = [:]
        var covered: [DateInterval] = []
        for index in firstBurst(endingAfter: window.start.addingTimeInterval(-Self.edgeMargin))..<bursts.count {
            let burst = bursts[index]
            if burst.start.addingTimeInterval(-Self.edgeMargin) >= window.end { break }
            guard let project = burstProjects[index], hostedAgents.contains(burst.agent) else { continue }
            let start = max(burst.start.addingTimeInterval(-Self.edgeMargin), window.start)
            let end = min(burst.end.addingTimeInterval(Self.edgeMargin), window.end)
            guard end > start else { continue }
            weights[project, default: 0] += end.timeIntervalSince(start)
            let coveredStart = max(start, block.start), coveredEnd = min(end, block.end)
            if coveredEnd > coveredStart {
                covered.append(DateInterval(start: coveredStart, end: coveredEnd))
            }
        }
        let totalWeight = weights.values.reduce(0, +)
        let coveredSeconds = min(duration, Self.mergedDuration(covered))
        guard totalWeight > 0, coveredSeconds > 0 else { return [] }
        var shares: [Share] = []
        for (project, weight) in weights {
            let seconds: TimeInterval = coveredSeconds * weight / totalWeight
            shares.append(Share(project: project, seconds: seconds))
        }
        return Self.ranked(shares)
    }

    static func ranked(_ shares: [Share]) -> [Share] {
        shares.sorted(by: isRankedBefore)
    }

    private static func isRankedBefore(_ left: Share, _ right: Share) -> Bool {
        if left.seconds == right.seconds { return left.project < right.project }
        return left.seconds > right.seconds
    }

    private static func mergedDuration(_ intervals: [DateInterval]) -> TimeInterval {
        let ordered = intervals.sorted { $0.start < $1.start }
        guard var current = ordered.first else { return 0 }
        var total: TimeInterval = 0
        for interval in ordered.dropFirst() {
            if interval.start <= current.end {
                current = DateInterval(start: current.start, end: max(current.end, interval.end))
            } else {
                total += current.duration
                current = interval
            }
        }
        return total + current.duration
    }

    static func hosts(app: String, agent: CodingAgentKind) -> Bool {
        let name = app.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if agent == .t3Code { return name.hasPrefix("t3 code") }
        if sharedHosts.contains(name) || sharedHostPrefixes.contains(where: { name.hasPrefix($0) }) { return true }
        switch agent {
        case .claudeCode: return name == "claude"
        case .codex: return name == "codex" || name == "chatgpt"
        case .antigravity: return name == "antigravity" || name.hasPrefix("antigravity ")
        case .t3Code: return false
        }
    }

    private static let sharedHosts: Set<String> = [
        "terminal", "iterm", "iterm2", "ghostty", "warp", "wezterm", "kitty", "alacritty",
        "hyper", "tabby", "xcode", "code", "visual studio code", "cursor", "windsurf", "zed",
        "conductor", "herdr", "opencodex",
    ]

    private static let sharedHostPrefixes = ["t3 code", "zed "]
}

struct TimelineAgentOutcomes: Equatable, Sendable {
    var openedPullRequests: [String] = []
    var mergedPullRequests = 0
    var commits = 0

    init(_ bursts: [CodingAgentBurst]) {
        for burst in bursts {
            for action in burst.actions {
                switch action {
                case .openedPullRequest(let title): openedPullRequests.append(title)
                case .mergedPullRequest: mergedPullRequests += 1
                case .commit: commits += 1
                case .release, .pushed, .ranTests: continue
                }
            }
        }
    }

    var isEmpty: Bool { openedPullRequests.isEmpty && mergedPullRequests == 0 && commits == 0 }
}

struct TimelineAgentTask: Identifiable {
    let bursts: [CodingAgentBurst]
    var id: String { bursts[0].id }

    static func tasks(from bursts: [CodingAgentBurst]) -> [TimelineAgentTask] {
        var order: [String] = []
        var grouped: [String: [CodingAgentBurst]] = [:]
        for burst in bursts {
            let key = "\(burst.agent.rawValue):\(burst.sessionID)"
            if grouped[key] == nil { order.append(key) }
            grouped[key, default: []].append(burst)
        }
        return order.compactMap { key in grouped[key].map(TimelineAgentTask.init(bursts:)) }
    }

    var title: String { bursts[bursts.count - 1].workTitle }
    var project: String? { bursts.lazy.compactMap(\.workProject).first }
    var agent: CodingAgentKind { bursts[0].agent }
    var start: Date { bursts[0].start }
    var end: Date { bursts.map(\.end).max() ?? bursts[0].end }
    var request: String? { bursts.lazy.compactMap(\.prompts.first).first }
    var actions: [CodingAgentAction] { bursts.flatMap(\.actions) }
    var pullRequests: [String] { bursts.flatMap(\.pullRequests) }
}
