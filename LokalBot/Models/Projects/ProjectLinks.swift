import Foundation

struct ProjectProfile: Identifiable, Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case tracked(UUID)
        case suggestedTopic
        case suggestedReview
        case suggestedWork
    }

    struct Mention: Equatable, Sendable {
        let text: String
        let seek: TimeInterval?
    }

    struct MeetingRef: Identifiable, Equatable, Sendable {
        let id: UUID
        let title: String
        let startedAt: Date
        var mentions: [Mention]

        var mention: Mention? { mentions.first }
    }

    struct ReviewNote: Identifiable, Equatable, Sendable {
        var id: String { name }
        let name: String
        let status: String
        let lastActiveDay: String
    }

    struct WindowTime: Identifiable, Equatable, Sendable {
        var id: String { app + "|" + title }
        let app: String
        let title: String
        let seconds: TimeInterval
    }

    struct DayTime: Identifiable, Equatable, Sendable {
        var id: String { dayKey }
        let dayKey: String
        let seconds: TimeInterval
    }

    struct AgentWorkRef: Identifiable, Equatable, Sendable {
        let id: String
        let dayKey: String
        let date: Date
        let agent: String
        let project: String
        let branch: String?
        let title: String
        let prompts: [String]
        let finalReply: String?
        let changedFileCount: Int
        let openedPullRequests: [String]
        let mergedPullRequests: Int
        let commits: Int
        let activeSeconds: TimeInterval
    }

    struct DigestRef: Identifiable, Equatable, Sendable {
        enum Kind: String, Equatable, Sendable {
            case focusBlock
            case decision
            case blocker
            case followUp
            case highlight
        }

        let id: String
        let dayKey: String
        let date: Date
        let kind: Kind
        let title: String?
        let text: String
        let status: String?
        let timeRange: String?
    }

    struct WorkSessionRef: Identifiable, Equatable, Sendable {
        let id: String
        let dayKey: String
        let start: Date
        let end: Date
        let duration: TimeInterval
        let title: String
        let apps: [String]
        let isAssigned: Bool
    }

    struct ScreenMomentRef: Identifiable, Equatable, Sendable {
        let id: Int64
        let dayKey: String
        let timestamp: Date
        let app: String
        let windowTitle: String
        let excerpt: String
        let isSaved: Bool
    }

    let id: String
    let name: String
    let kind: Kind
    let otherNames: [String]
    var meetings: [MeetingRef]
    var myActions: [ActionThread]
    var othersActions: [ActionThread]
    var olderOthersActions: [ActionThread]
    var decisions: [PersonProfile.DecisionRef]
    var reviewNotes: [ReviewNote]
    var days: [DayTime]
    var windows: [WindowTime]
    var people: [String]
    var lastActive: Date?
    var windowCount = 0
    var agentWork: [AgentWorkRef] = []
    var digestEntries: [DigestRef] = []
    var workSessions: [WorkSessionRef] = []
    var screenMoments: [ScreenMomentRef] = []
    var rules: [ProjectCuration.MatchRule] = []
    var evidenceEpoch: UInt64?

    var trackedID: UUID? {
        if case .tracked(let id) = kind { return id }
        return nil
    }
    var isTracked: Bool { trackedID != nil }
    var openActionCount: Int { myActions.count + othersActions.count }
    var trackedSeconds: TimeInterval { days.reduce(0) { $0 + $1.seconds } }
    var meetingIDs: Set<UUID> { Set(meetings.map(\.id)) }
    var hasTimelineWork: Bool {
        !agentWork.isEmpty || !digestEntries.isEmpty || !workSessions.isEmpty || !screenMoments.isEmpty
    }

    func tracked(as trackedID: UUID, selectionID: String) -> ProjectProfile {
        ProjectProfile(id: selectionID, name: name, kind: .tracked(trackedID), otherNames: otherNames,
                       meetings: meetings, myActions: myActions, othersActions: othersActions,
                       olderOthersActions: olderOthersActions, decisions: decisions, reviewNotes: reviewNotes,
                       days: days, windows: windows, people: people, lastActive: lastActive,
                       windowCount: windowCount, agentWork: agentWork, digestEntries: digestEntries,
                       workSessions: workSessions, screenMoments: screenMoments, rules: rules,
                       evidenceEpoch: evidenceEpoch)
    }
}

enum ProjectLinks {
    static let reviewDays = 7
    static let recentWorkDays = 30
    static let maximumWindows = 6
    static let maximumDecisions = 8
    static let maximumMentionCharacters = 180
    static let maximumMentionsPerMeeting = 3
    static let recentOthersActionDays = 14
    static let maximumAgentWork = 10
    static let maximumDigestEntries = 12
    static let maximumWorkSessions = 10
    static let maximumScreenMoments = 8
    static let minimumSuggestedWorkSeconds: TimeInterval = 15 * 60
    static let minimumSuggestedWorkSessions = 2
    static let maximumSuggestedWorkProjects = 6

    struct DayDigestInput: Equatable, Sendable {
        let dayKey: String
        let date: Date
        let markdown: String
    }

    struct TranscriptLine: Equatable, Sendable {
        let start: TimeInterval
        let text: String
    }

    struct TranscriptText: Equatable, Sendable {
        let lines: [TranscriptLine]
        let foldedLines: [String]
        let words: Set<String>

        init(lines: [TranscriptLine]) {
            self.lines = lines
            let folded: String = lines.map(\.text).joined(separator: "\n")
                .folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
            var foldedLines: [String] = folded.components(separatedBy: "\n")
            if foldedLines.count != lines.count { foldedLines = lines.map { $0.text.lowercased() } }
            self.foldedLines = foldedLines
            words = ProjectLinks.words(folded)
        }

        init(markdown: String) {
            self.init(lines: ProjectLinks.transcriptLines(fromMarkdown: markdown))
        }
    }

    struct Input: Sendable {
        var curation = ProjectCuration()
        var memory: DreamMemory?
        var meetings: [Meeting]
        var summaries: [UUID: String] = [:]
        var transcripts: [UUID: TranscriptText] = [:]
        var projections: [MeetingOutcomeProjection] = []
        var activity: [ActivityBlock] = []
        var agentBursts: [CodingAgentBurst] = []
        var digests: [DayDigestInput] = []
        var preparedDigests: [PreparedDigest] = []
        var savedMoments: [ActivityStore.SavedMoment] = []
        var screenExcerpts: [UUID: [ProjectProfile.ScreenMomentRef]] = [:]
        var people: [PersonProfile] = []
        var excludedTopicWords: Set<String> = []
    }

    private struct MeetingText {
        let meeting: Meeting
        let titleWords: Set<String>
        let words: Set<String>
        let summary: FoldedLines
        let outcomeTexts: [String]
        let transcript: TranscriptText?
    }

    struct FoldedLines: Sendable {
        let lines: [String]
        let folded: [String]

        init(_ text: String) {
            lines = text.components(separatedBy: "\n")
            let folded: [String] = text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
                .components(separatedBy: "\n")
            self.folded = folded.count == lines.count ? folded : lines.map { $0.lowercased() }
        }

        func mayMatch(_ termSets: [Set<String>], at index: Int) -> Bool {
            let line: String = folded[index]
            return termSets.contains { (terms: Set<String>) -> Bool in
                !terms.isEmpty && terms.allSatisfy { line.contains($0) }
            }
        }
    }

    private struct LinkedMeeting {
        let meeting: Meeting
        let mentions: [ProjectProfile.Mention]
    }

    struct DigestItem: Sendable {
        let key: String
        let kind: ProjectProfile.DigestRef.Kind
        let title: String?
        let text: String
        let words: Set<String>
        let folded: String
        let status: String?
        let timeRange: String?

        init(key: String, kind: ProjectProfile.DigestRef.Kind, title: String? = nil, text: String,
             matching searched: String? = nil, status: String? = nil, timeRange: String? = nil) {
            self.key = key
            self.kind = kind
            self.title = title
            self.text = text
            self.status = status
            self.timeRange = timeRange
            let searched = searched ?? text
            words = ProjectLinks.words(searched)
            folded = searched.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
        }
    }

    struct PreparedDigest: Sendable {
        let dayKey: String
        let date: Date
        let markdown: String
        let items: [DigestItem]

        init(_ input: DayDigestInput) {
            dayKey = input.dayKey
            date = input.date
            markdown = input.markdown
            items = ProjectLinks.digestItems(DayDigestPresentation(markdown: input.markdown))
        }
    }

    private struct DaySessionEntry {
        let dayKey: String
        let session: TimelineWorkSession
        let assignment: ProjectCuration.WorkAssignment?
        let shareKeys: [String]
        let titleWords: [Set<String>]
    }

    private struct AttributedBlock {
        let block: ActivityBlock
        let shares: [(projectKey: String, seconds: TimeInterval)]
        let dayKey: String
        let title: String
        let titleWords: Set<String>
    }

    private struct AgentBurstLinks {
        let burst: CodingAgentBurst
        let groupKey: String
        let assignment: ProjectCuration.WorkAssignment?
        let canonicalKey: String?
        let namesItself: Bool
        let repositoryWords: [Set<String>]
        let rawWords: Set<String>?
    }

    private final class AttributedActivity {
        private let activity: [ActivityBlock]
        private let attribution: TimelineProjectAttribution
        private let windowStart: Date
        private let now: Date
        private let calendar: Calendar

        private(set) lazy var blocks: [AttributedBlock] = attributed()

        init(_ activity: [ActivityBlock], attribution: TimelineProjectAttribution, windowStart: Date, now: Date,
             calendar: Calendar) {
            self.activity = activity
            self.attribution = attribution
            self.windowStart = windowStart
            self.now = now
            self.calendar = calendar
        }

        private func attributed() -> [AttributedBlock] {
            let clipped = activity.compactMap { block -> ActivityBlock? in
                guard block.end > windowStart, block.start < now,
                      !TimelineWorkSession.isSystemOnly(app: block.app) else { return nil }
                let start = max(block.start, windowStart), end = min(block.end, now)
                guard end > start else { return nil }
                return ActivityBlock(id: block.id, app: block.app, title: block.title, start: start, end: end)
            }
            let sharesByBlock = attribution.isEmpty ? Array(repeating: [], count: clipped.count)
                : attribution.shares(for: clipped)
            var keys: [String: String] = [:]
            var titles: [String: (title: String, words: Set<String>)] = [:]
            var dayKeys = DayKeys(calendar: calendar)
            return zip(clipped, sharesByBlock).map { block, shares in
                let title = titles[block.title]
                    ?? (TimelineWorkSession.strippingBrowserChrome(block.title), ProjectLinks.words(block.title))
                titles[block.title] = title
                let keyed = shares.map { share -> (projectKey: String, seconds: TimeInterval) in
                    let key = keys[share.project] ?? PeopleDirectory.normalized(share.project)
                    keys[share.project] = key
                    return (key, share.seconds)
                }
                return AttributedBlock(block: block, shares: keyed, dayKey: dayKeys.key(for: block.start),
                                       title: title.title, titleWords: title.words)
            }
        }
    }

    private struct Context {
        let input: Input
        let activity: AttributedActivity
        let texts: [MeetingText]
        let threads: [(thread: ActionThread, words: Set<String>)]
        let attribution: TimelineProjectAttribution
        let agentBursts: [AgentBurstLinks]
        let daySessions: [DaySessionEntry]
        let digests: [PreparedDigest]
        let windowStart: Date
        let recentWorkStart: Date
        let now: Date
        let calendar: Calendar
    }

    static func build(_ input: Input, now: Date = Date(), calendar: Calendar = .current) -> [ProjectProfile] {
        let meetings: [Meeting] = input.meetings.filter { $0.mergedIntoMeetingID == nil }
        let references: [OutcomeActionReference] = input.projections
            .filter { !$0.isArchived }
            .flatMap(\.actionReferences)
        let threads: [ActionThread] = ActionThreadClusterer.cluster(references)
            .filter { $0.status != .done }
        let windowStart: Date = calendar.date(byAdding: .day, value: -(reviewDays - 1),
                                              to: calendar.startOfDay(for: now)) ?? now
        let recentWorkStart: Date = calendar.date(byAdding: .day, value: -(recentWorkDays - 1),
                                                  to: calendar.startOfDay(for: now)) ?? now
        let attribution = TimelineProjectAttribution(bursts: input.agentBursts, curation: input.curation)
        let daySessions = buildDaySessions(
            activity: input.activity, attribution: attribution, since: recentWorkStart,
            now: now, calendar: calendar)
        let digests: [PreparedDigest] = (input.preparedDigests + input.digests.map(PreparedDigest.init))
            .filter { $0.date >= recentWorkStart }
            .sorted { $0.dayKey > $1.dayKey }
        let activity = AttributedActivity(
            input.activity, attribution: attribution, windowStart: windowStart, now: now, calendar: calendar)
        let agentBursts = agentBurstLinks(attribution: attribution, since: recentWorkStart, now: now, calendar: calendar)
        let context = Context(input: input, activity: activity, texts: meetingTexts(meetings, input: input),
                              threads: threads.map { ($0, words($0.text)) }, attribution: attribution,
                              agentBursts: agentBursts, daySessions: daySessions, digests: digests,
                              windowStart: windowStart, recentWorkStart: recentWorkStart, now: now, calendar: calendar)
        let curation: ProjectCuration = input.curation
        let reviewProjects: [DreamMemory.Project] = input.memory?.activeProjects ?? []

        var result: [ProjectProfile] = []
        var attachedReviewNames: Set<String> = []
        var trackedTermSets: [Set<String>] = []
        for project in curation.tracked {
            let termSets: [Set<String>] = project.allNames.map(significantTerms)
            trackedTermSets.append(contentsOf: termSets)
            let notes: [DreamMemory.Project] = reviewProjects.filter { matches(termSets, in: $0.name) }
            for note in notes { attachedReviewNames.insert(note.name) }
            result.append(profile(
                id: "tracked:" + project.id.uuidString, name: project.name, kind: .tracked(project.id),
                otherNames: project.otherNames, termSets: termSets, reviewNotes: notes,
                rules: curation.rules(for: project.id), context: context))
        }

        let reviewSuggestions: [DreamMemory.Project] = reviewProjects.filter { project in
            !attachedReviewNames.contains(project.name) && !curation.isHidden(project.name)
        }
        let reviewTerms: [Set<String>] = reviewSuggestions.map { significantTerms($0.name) }

        var excluded: Set<String> = input.excludedTopicWords
        for name in curation.hiddenNames where !name.contains(" ") { excluded.insert(name) }
        for terms in trackedTermSets where terms.count == 1 { excluded.formUnion(terms) }
        let topics: [ProjectTopicDetector.Topic] = ProjectTopicDetector.topics(
            meetings: meetings, summaries: input.summaries, projections: input.projections,
            excludedWords: excluded)
        var topicProfiles: [ProjectProfile] = []
        for topic in topics {
            let key: String = PeopleDirectory.normalized(topic.name)
            if trackedTermSets.contains(where: { $0.contains(key) }) { continue }
            if reviewTerms.contains(where: { $0.contains(key) }) { continue }
            topicProfiles.append(profile(
                id: "topic:" + key, name: topic.name, kind: .suggestedTopic,
                otherNames: [], termSets: [[key]], reviewNotes: [], rules: [], context: context))
        }
        result.append(contentsOf: topicProfiles.sorted { (lhs: ProjectProfile, rhs: ProjectProfile) -> Bool in
            if lhs.meetings.count != rhs.meetings.count { return lhs.meetings.count > rhs.meetings.count }
            return (lhs.lastActive ?? .distantPast) > (rhs.lastActive ?? .distantPast)
        })
        for project in reviewSuggestions {
            result.append(profile(
                id: "review:" + PeopleDirectory.normalized(project.name), name: project.name,
                kind: .suggestedReview, otherNames: [], termSets: [significantTerms(project.name)],
                reviewNotes: [project], rules: [], context: context))
        }
        let coveredKeys: Set<String> = Set(result.flatMap { [$0.name] + $0.otherNames }.map(PeopleDirectory.normalized))
        let coveredTerms: [Set<String>] = trackedTermSets + reviewTerms + topicProfiles.map { significantTerms($0.name) }
        for candidate in suggestedWorkProjects(
            bursts: attribution.bursts, attribution: attribution, curation: curation,
            coveredKeys: coveredKeys, coveredTerms: coveredTerms, since: recentWorkStart) {
            result.append(profile(
                id: "work:" + PeopleDirectory.normalized(candidate), name: candidate,
                kind: .suggestedWork, otherNames: [], termSets: [significantTerms(candidate)],
                reviewNotes: [], rules: [], context: context))
        }
        return result
    }

    private static func profile(
        id: String, name: String, kind: ProjectProfile.Kind, otherNames: [String],
        termSets: [Set<String>], reviewNotes: [DreamMemory.Project],
        rules: [ProjectCuration.MatchRule], context: Context
    ) -> ProjectProfile {
        let trackedID: UUID?
        if case .tracked(let id) = kind { trackedID = id } else { trackedID = nil }
        let linked: [LinkedMeeting] = linkedMeetings(termSets: termSets, texts: context.texts)
        let linkedIDs: Set<UUID> = Set(linked.map(\.meeting.id))
        var titledIDs: Set<UUID> = []
        for text in context.texts where matches(termSets, words: text.titleWords) { titledIDs.insert(text.meeting.id) }
        let actions: [ActionThread] = context.threads.compactMap { thread, words -> ActionThread? in
            matches(termSets, words: words) || thread.references.contains { titledIDs.contains($0.meetingID) }
                ? thread : nil
        }
        let ordered: [ActionThread] = ActionAttentionOrder.sorted(actions, now: context.now, calendar: context.calendar)
        var mine: [ActionThread] = []
        var others: [ActionThread] = []
        var older: [ActionThread] = []
        for thread in ordered {
            if thread.isForUser {
                mine.append(thread)
            } else if isRecent(thread, now: context.now, calendar: context.calendar) {
                others.append(thread)
            } else {
                older.append(thread)
            }
        }
        let time = trackedTime(projectName: name, trackedID: trackedID, termSets: termSets,
                               activity: context.activity.blocks, attribution: context.attribution)
        let workSessions = linkedWorkSessions(
            projectName: name, trackedID: trackedID, termSets: termSets, context: context)
        let agentWork = linkedAgentWork(
            projectName: name, trackedID: trackedID, termSets: termSets, context: context)
        let digestEntries = linkedDigestEntries(
            trackedID: trackedID, termSets: termSets, rules: rules, context: context)
        let screenMoments = linkedScreenMoments(
            trackedID: trackedID, termSets: termSets, rules: rules, context: context)
        let meetingRefs: [ProjectProfile.MeetingRef] = linked.map { (item: LinkedMeeting) -> ProjectProfile.MeetingRef in
            ProjectProfile.MeetingRef(id: item.meeting.id, title: item.meeting.displayTitle,
                                      startedAt: item.meeting.startedAt, mentions: item.mentions)
        }
        let notes: [ProjectProfile.ReviewNote] = reviewNotes.map { (note: DreamMemory.Project) -> ProjectProfile.ReviewNote in
            ProjectProfile.ReviewNote(name: note.name, status: note.status, lastActiveDay: note.lastActiveDay)
        }
        var lastActive: Date? = meetingRefs.first?.startedAt
        for note in notes {
            guard let day = AskDayScope.date(for: note.lastActiveDay) else { continue }
            lastActive = max(lastActive ?? day, day)
        }
        if let key = time.days.first?.dayKey, let day = AskDayScope.date(for: key) {
            lastActive = max(lastActive ?? day, day)
        }
        if let key = workSessions.first?.dayKey, let day = AskDayScope.date(for: key) {
            lastActive = max(lastActive ?? day, day)
        }
        if let key = agentWork.first?.dayKey, let day = AskDayScope.date(for: key) {
            lastActive = max(lastActive ?? day, day)
        }
        if let key = digestEntries.first?.dayKey, let day = AskDayScope.date(for: key) {
            lastActive = max(lastActive ?? day, day)
        }
        if let key = screenMoments.first?.dayKey, let day = AskDayScope.date(for: key) {
            lastActive = max(lastActive ?? day, day)
        }
        return ProjectProfile(
            id: id, name: name, kind: kind, otherNames: otherNames, meetings: meetingRefs,
            myActions: mine, othersActions: others, olderOthersActions: older,
            decisions: decisions(termSets: termSets, linkedIDs: linkedIDs, projections: context.input.projections),
            reviewNotes: notes, days: time.days, windows: time.windows,
            people: people(in: linkedIDs, from: context.input.people), lastActive: lastActive,
            windowCount: time.windowCount, agentWork: agentWork, digestEntries: digestEntries,
            workSessions: workSessions, screenMoments: screenMoments, rules: rules)
    }

    static func isRecent(_ thread: ActionThread, now: Date, calendar: Calendar) -> Bool {
        let today: Date = calendar.startOfDay(for: now)
        if let due = thread.resolvedDueDate, due >= today { return true }
        let cutoff: Date = calendar.date(byAdding: .day, value: -recentOthersActionDays, to: today) ?? today
        return thread.latestReference.meetingStartedAt >= cutoff
    }

    private static func meetingTexts(_ meetings: [Meeting], input: Input) -> [MeetingText] {
        var outcomeTexts: [UUID: [String]] = [:]
        for projection in input.projections where !projection.isArchived {
            var texts: [String] = projection.actionReferences.map(\.text)
            texts.append(contentsOf: projection.outcomes.decisionRecords.map(\.text))
            outcomeTexts[projection.meeting.id, default: []].append(contentsOf: texts)
        }
        var result: [MeetingText] = []
        for meeting in meetings {
            let summary: String = input.summaries[meeting.id] ?? ""
            let outcomes: [String] = outcomeTexts[meeting.id] ?? []
            var titleWords: Set<String> = words(meeting.displayTitle)
            titleWords.formUnion(Self.words(meeting.calendarTitle ?? ""))
            let folded = FoldedLines(summary)
            var words: Set<String> = titleWords
            words.formUnion(Self.words(folded.folded.joined(separator: "\n")))
            for text in outcomes { words.formUnion(Self.words(text)) }
            result.append(MeetingText(meeting: meeting, titleWords: titleWords, words: words, summary: folded,
                                      outcomeTexts: outcomes, transcript: input.transcripts[meeting.id]))
        }
        return result
    }

    private static func linkedMeetings(termSets: [Set<String>], texts: [MeetingText]) -> [LinkedMeeting] {
        var linked: [LinkedMeeting] = []
        for text in texts {
            let inText: Bool = matches(termSets, words: text.words)
            let inTranscript: Bool = text.transcript.map { matches(termSets, words: $0.words) } ?? false
            guard inText || inTranscript else { continue }
            var mentions: [ProjectProfile.Mention] = summaryMentions(of: termSets, in: text.summary)
            if mentions.isEmpty, let transcript = text.transcript {
                mentions = transcriptMentions(of: termSets, in: transcript)
            }
            if mentions.isEmpty, let outcome = text.outcomeTexts.first(where: { matches(termSets, in: $0) }) {
                mentions = [ProjectProfile.Mention(text: excerpt(outcome, around: termSets), seek: nil)]
            }
            linked.append(LinkedMeeting(meeting: text.meeting, mentions: mentions))
        }
        return linked.sorted { $0.meeting.startedAt > $1.meeting.startedAt }
    }

    private static func decisions(termSets: [Set<String>], linkedIDs: Set<UUID>,
                                  projections: [MeetingOutcomeProjection]) -> [PersonProfile.DecisionRef] {
        var result: [PersonProfile.DecisionRef] = []
        for projection in projections where linkedIDs.contains(projection.meeting.id) && !projection.isArchived {
            for decision in projection.outcomes.decisionRecords where matches(termSets, in: decision.text) {
                result.append(PersonProfile.DecisionRef(
                    id: projection.meeting.id.uuidString + ":" + decision.id, text: decision.text,
                    meetingID: projection.meeting.id, meetingTitle: projection.meeting.displayTitle,
                    meetingDate: projection.meeting.startedAt))
            }
        }
        let sorted: [PersonProfile.DecisionRef] = result.sorted { $0.meetingDate > $1.meetingDate }
        return Array(sorted.prefix(maximumDecisions))
    }

    private static func trackedTime(
        projectName: String,
        trackedID: UUID?,
        termSets: [Set<String>],
        activity: [AttributedBlock],
        attribution: TimelineProjectAttribution
    ) -> (days: [ProjectProfile.DayTime], windows: [ProjectProfile.WindowTime], windowCount: Int) {
        var perDay: [String: TimeInterval] = [:]
        var perWindow: [String: ProjectProfile.WindowTime] = [:]
        let projectKey = PeopleDirectory.normalized(projectName)
        for entry in activity {
            let block = entry.block, start = block.start, end = block.end
            let attributedSeconds: TimeInterval
            if !attribution.isEmpty {
                let matchedShare = entry.shares.first { $0.projectKey == projectKey }?.seconds ?? 0
                if matchedShare > 0 {
                    attributedSeconds = matchedShare
                } else if trackedID == nil,
                          entry.shares.isEmpty,
                          matches(termSets, words: entry.titleWords),
                          attribution.explicitAssignment(for: start, end: end) == nil {
                    attributedSeconds = end.timeIntervalSince(start)
                } else {
                    continue
                }
            } else {
                guard matches(termSets, words: entry.titleWords) else { continue }
                attributedSeconds = end.timeIntervalSince(start)
            }
            guard attributedSeconds > 0 else { continue }
            perDay[entry.dayKey, default: 0] += attributedSeconds
            let key: String = block.app + "|" + entry.title
            let previous: TimeInterval = perWindow[key]?.seconds ?? 0
            perWindow[key] = ProjectProfile.WindowTime(app: block.app, title: entry.title,
                                                       seconds: previous + attributedSeconds)
        }
        let days: [ProjectProfile.DayTime] = perDay
            .map { ProjectProfile.DayTime(dayKey: $0.key, seconds: $0.value) }
            .sorted { $0.dayKey > $1.dayKey }
        let windows: [ProjectProfile.WindowTime] = perWindow.values.sorted {
            $0.seconds == $1.seconds ? $0.title < $1.title : $0.seconds > $1.seconds
        }
        return (days, Array(windows.prefix(maximumWindows)), windows.count)
    }

    private static func buildDaySessions(
        activity: [ActivityBlock],
        attribution: TimelineProjectAttribution,
        since: Date,
        now: Date,
        calendar: Calendar
    ) -> [DaySessionEntry] {
        var blocksByDay: [String: [ActivityBlock]] = [:]
        var dayKeys = DayKeys(calendar: calendar)
        for block in activity where block.end > since && block.start < now && !TimelineWorkSession.isSystemOnly(app: block.app) {
            let start = max(block.start, since)
            let end = min(block.end, now)
            guard end > start else { continue }
            let key = dayKeys.key(for: start)
            blocksByDay[key, default: []].append(
                ActivityBlock(id: block.id, app: block.app, title: block.title, start: start, end: end))
        }
        var entries: [DaySessionEntry] = []
        for key in blocksByDay.keys.sorted(by: >) {
            guard let blocks = blocksByDay[key] else { continue }
            let sessions = TimelineWorkSession.sessions(from: blocks, attribution: attribution)
            for session in sessions {
                let assignment = attribution.explicitAssignment(for: session.start, end: session.end)
                let isUnattributed = assignment == nil && session.projectShares.isEmpty
                entries.append(DaySessionEntry(
                    dayKey: key, session: session, assignment: assignment,
                    shareKeys: session.projectShares.map { PeopleDirectory.normalized($0.project) },
                    titleWords: isUnattributed ? session.notableTitles.map(words) : []))
            }
        }
        return entries.sorted { $0.session.start > $1.session.start }
    }

    private static func linkedWorkSessions(
        projectName: String,
        trackedID: UUID?,
        termSets: [Set<String>],
        context: Context
    ) -> [ProjectProfile.WorkSessionRef] {
        let projectKey = PeopleDirectory.normalized(projectName)
        var result: [ProjectProfile.WorkSessionRef] = []
        for entry in context.daySessions {
            let session = entry.session
            let isAssigned = trackedID != nil && entry.assignment?.projectID == trackedID
            let matchedByShare = zip(session.projectShares, entry.shareKeys).contains { share, key in
                key == projectKey && (share.seconds >= 60 || isAssigned)
            }
            let matchedByTitle = trackedID == nil
                && entry.titleWords.contains { matches(termSets, words: $0) }
            guard isAssigned || matchedByShare || matchedByTitle else { continue }
            guard isAssigned || session.activeDuration >= 60 else { continue }
            let displayTitle: String
            if let task = session.taskTitle, !task.isEmpty {
                displayTitle = task
            } else if !session.title.isEmpty {
                displayTitle = session.title
            } else {
                displayTitle = TimelineWorkSession.appSummary(session.usedApps)
            }
            result.append(ProjectProfile.WorkSessionRef(
                id: "\(entry.dayKey):\(session.id)",
                dayKey: entry.dayKey,
                start: session.start,
                end: session.end,
                duration: session.activeDuration,
                title: ScreenContextPrivacy.redact(displayTitle).text,
                apps: Array(session.usedApps.prefix(4)),
                isAssigned: isAssigned))
            if result.count == maximumWorkSessions { break }
        }
        return result
    }

    private static func linkedAgentWork(
        projectName: String,
        trackedID: UUID?,
        termSets: [Set<String>],
        context: Context
    ) -> [ProjectProfile.AgentWorkRef] {
        let projectKey = PeopleDirectory.normalized(projectName)
        var groupedOrder: [String] = []
        var grouped: [String: [CodingAgentBurst]] = [:]
        for links in context.agentBursts {
            if let assignment = links.assignment {
                guard trackedID != nil && assignment.projectID == trackedID else { continue }
            } else if links.canonicalKey != projectKey {
                guard trackedID == nil || links.namesItself,
                      links.repositoryWords.contains(where: { matches(termSets, words: $0) })
                        || links.rawWords.map({ matches(termSets, words: $0) }) == true else { continue }
            }
            if grouped[links.groupKey] == nil { groupedOrder.append(links.groupKey) }
            grouped[links.groupKey, default: []].append(links.burst)
        }
        let latestGroups = groupedOrder
            .map { key in (key: key, bursts: grouped[key] ?? [], end: grouped[key]?.map(\.end).max() ?? .distantPast) }
            .sorted { $0.end > $1.end }
            .prefix(maximumAgentWork)
        var refs: [ProjectProfile.AgentWorkRef] = []
        for (key, bursts, end) in latestGroups {
            guard let first = bursts.first else { continue }
            let day = dayKey(first.start, calendar: context.calendar)
            let outcomes = TimelineAgentOutcomes(bursts)
            let latest = bursts.last ?? first
            var prompts: [String] = []
            for burst in bursts {
                for prompt in burst.prompts where prompts.count < 3 {
                    let cleaned = ScreenContextPrivacy.redact(prompt).text
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !cleaned.isEmpty, !prompts.contains(cleaned) else { continue }
                    prompts.append(excerpt(cleaned, around: termSets, limit: 180))
                }
            }
            let reply = bursts.reversed().compactMap(\.finalReply).first.map { raw -> String in
                let cleaned = ScreenContextPrivacy.redact(raw).text
                    .replacingOccurrences(of: "\n", with: " ")
                    .split(whereSeparator: \.isWhitespace)
                    .joined(separator: " ")
                return String(cleaned.prefix(240))
            }
            let branch = bursts.reversed().compactMap(\.branch).first { !$0.isEmpty }
            let changedFiles = bursts.map(\.changedFileCount).max() ?? 0
            let active = bursts.reduce(0) { $0 + $1.activeDuration }
            refs.append(ProjectProfile.AgentWorkRef(
                id: key,
                dayKey: day,
                date: end,
                agent: first.agent.displayName,
                project: first.workProject ?? first.project,
                branch: branch,
                title: ScreenContextPrivacy.redact(latest.workTitle).text,
                prompts: prompts,
                finalReply: reply?.isEmpty == true ? nil : reply,
                changedFileCount: changedFiles,
                openedPullRequests: outcomes.openedPullRequests.map { ScreenContextPrivacy.redact($0).text },
                mergedPullRequests: outcomes.mergedPullRequests,
                commits: outcomes.commits,
                activeSeconds: active))
        }
        return refs
    }

    private static func agentBurstLinks(attribution: TimelineProjectAttribution, since: Date, now: Date,
                                        calendar: Calendar) -> [AgentBurstLinks] {
        var dayKeys = DayKeys(calendar: calendar)
        return attribution.bursts.filter { $0.end > since && $0.start < now }.map { burst in
            let raw = burst.workProject
            let canonical = attribution.canonicalProject(for: burst)
            return AgentBurstLinks(
                burst: burst,
                groupKey: "\(dayKeys.key(for: burst.start)):\(burst.agent.rawValue):\(burst.sessionID)",
                assignment: attribution.explicitAssignment(for: burst.start, end: burst.end),
                canonicalKey: canonical.map(PeopleDirectory.normalized),
                namesItself: canonical == raw,
                repositoryWords: burst.pullRequestReferences.map { words($0.repository) },
                rawWords: raw.map(words))
        }
    }

    private static func digestItems(_ digest: DayDigestPresentation) -> [DigestItem] {
        var items: [DigestItem] = []
        for block in digest.focusBlocks {
            let title = block.title.map(stripScreenTokens)
            let summary = stripScreenTokens(block.summaryMarkdown)
            let nextStep = block.nextStep.map(stripScreenTokens)
            let status: String? = block.status.map {
                switch $0 {
                case .completed: "completed"
                case .inProgress: "in_progress"
                case .blocked: "blocked"
                }
            }
            items.append(DigestItem(
                key: "focus:\(block.id)", kind: .focusBlock, title: title,
                text: buildDigestBlockText(title: title, summary: summary, nextStep: nextStep),
                matching: [title ?? "", summary, nextStep ?? ""].joined(separator: " "),
                status: status, timeRange: block.timeRange))
        }
        for (index, decision) in digest.decisions.enumerated() {
            items.append(DigestItem(key: "decision:\(index)", kind: .decision, text: stripScreenTokens(decision)))
        }
        for (index, blocker) in digest.blockers.enumerated() {
            items.append(DigestItem(key: "blocker:\(index)", kind: .blocker, text: stripScreenTokens(blocker),
                                    status: "blocked"))
        }
        for block in digest.followUps {
            let title = block.title.map(stripScreenTokens)
            let summary = stripScreenTokens(block.summaryMarkdown)
            items.append(DigestItem(
                key: "followup:\(block.id)", kind: .followUp, title: title,
                text: buildDigestBlockText(title: title, summary: summary, nextStep: nil),
                matching: [title ?? "", summary].joined(separator: " "), timeRange: block.timeRange))
        }
        let highlights = digest.atAGlanceMarkdown
            .components(separatedBy: "\n")
            .map { cleanedLine(stripScreenTokens($0)) }
            .filter { $0.count >= 12 }
        for (index, line) in highlights.enumerated() {
            items.append(DigestItem(key: "highlight:\(index)", kind: .highlight, text: line))
        }
        return items.filter { !$0.text.isEmpty }
    }

    private static func linkedDigestEntries(
        trackedID: UUID?,
        termSets: [Set<String>],
        rules: [ProjectCuration.MatchRule],
        context: Context
    ) -> [ProjectProfile.DigestRef] {
        let assignments = trackedID.map { context.input.curation.assignments(for: $0) } ?? []
        var result: [ProjectProfile.DigestRef] = []
        var seen: Set<String> = []

        let needles = rules
            .map { $0.value.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil) }
            .filter { !$0.isEmpty }

        func matchesText(_ item: DigestItem) -> Bool {
            matches(termSets, words: item.words) || needles.contains { item.folded.contains($0) }
        }

        func overlapsAssignment(timeRange: String?, dayKey: String, date: Date) -> Bool {
            guard let timeRange, !assignments.isEmpty,
                  let interval = TimelineDayList.interval(fromTimeRange: timeRange, day: date, calendar: context.calendar)
            else { return false }
            return assignments.contains {
                $0.dayKey == dayKey && $0.end > interval.start && $0.start < interval.end
            }
        }

        func append(_ entry: ProjectProfile.DigestRef) {
            guard result.count < maximumDigestEntries else { return }
            let dedup = entry.dayKey + "|" + entry.kind.rawValue + "|" + PeopleDirectory.normalized(entry.text)
            guard seen.insert(dedup).inserted else { return }
            result.append(entry)
        }

        for digest in context.digests {
            for item in digest.items where matchesText(item)
                || overlapsAssignment(timeRange: item.timeRange, dayKey: digest.dayKey, date: digest.date) {
                let text = item.kind == .highlight ? excerpt(item.text, around: termSets, limit: 220) : item.text
                append(ProjectProfile.DigestRef(
                    id: "\(digest.dayKey):\(item.key)",
                    dayKey: digest.dayKey,
                    date: digest.date,
                    kind: item.kind,
                    title: item.title.map { ScreenContextPrivacy.redact($0).text },
                    text: ScreenContextPrivacy.redact(text).text,
                    status: item.status,
                    timeRange: item.timeRange))
            }
            if result.count == maximumDigestEntries { break }
        }
        return result
    }

    private static func linkedScreenMoments(
        trackedID: UUID?,
        termSets: [Set<String>],
        rules: [ProjectCuration.MatchRule],
        context: Context
    ) -> [ProjectProfile.ScreenMomentRef] {
        var byID: [Int64: ProjectProfile.ScreenMomentRef] = [:]

        func matchesRule(app: String, title: String) -> Bool {
            let appNorm = app.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let folded = title.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
            for rule in rules where rule.kind == .windowTitle {
                if let ruleApp = rule.app?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                   !ruleApp.isEmpty, ruleApp != appNorm { continue }
                let needle = rule.value.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
                if !needle.isEmpty && folded.contains(needle) { return true }
            }
            return false
        }

        for moment in context.input.savedMoments where moment.ts >= context.recentWorkStart && moment.ts <= context.now {
            let assignment = context.attribution.explicitAssignment(
                for: moment.ts, end: moment.ts.addingTimeInterval(1))
            if let assignment {
                guard trackedID != nil && assignment.projectID == trackedID else { continue }
            } else {
                let text = moment.note + " " + moment.windowTitle
                guard matches(termSets, in: text) || matchesRule(app: moment.app, title: moment.windowTitle) else { continue }
            }
            let note = ScreenContextPrivacy.redact(moment.note).text.trimmingCharacters(in: .whitespacesAndNewlines)
            let title = TimelineWorkSession.strippingBrowserChrome(moment.windowTitle)
            let excerptText = note.isEmpty ? ScreenContextPrivacy.redact(title.isEmpty ? moment.app : title).text : note
            byID[moment.snapshotID] = ProjectProfile.ScreenMomentRef(
                id: moment.snapshotID,
                dayKey: dayKey(moment.ts, calendar: context.calendar),
                timestamp: moment.ts,
                app: moment.app,
                windowTitle: ScreenContextPrivacy.redact(title).text,
                excerpt: String(excerptText.prefix(200)),
                isSaved: true)
        }
        if let trackedID, let excerpts = context.input.screenExcerpts[trackedID] {
            for item in excerpts where item.timestamp >= context.recentWorkStart && item.timestamp <= context.now {
                if let assignment = context.attribution.explicitAssignment(
                    for: item.timestamp, end: item.timestamp.addingTimeInterval(1)),
                   assignment.projectID != trackedID {
                    continue
                }
                if byID[item.id] == nil {
                    byID[item.id] = item
                }
            }
        }
        return Array(byID.values.sorted { lhs, rhs in
            if lhs.isSaved != rhs.isSaved { return lhs.isSaved }
            return lhs.timestamp > rhs.timestamp
        }.prefix(maximumScreenMoments))
    }

    private static func suggestedWorkProjects(
        bursts: [CodingAgentBurst],
        attribution: TimelineProjectAttribution,
        curation: ProjectCuration,
        coveredKeys: Set<String>,
        coveredTerms: [Set<String>],
        since: Date
    ) -> [String] {
        var secondsByKey: [String: TimeInterval] = [:]
        var sessionsByKey: [String: Set<String>] = [:]
        var displayName: [String: String] = [:]
        for burst in bursts where burst.end > since {
            guard let raw = burst.workProject else { continue }
            let canonical = attribution.canonicalProject(for: burst) ?? raw
            if attribution.trackedProjectID(named: canonical) != nil { continue }
            let key = PeopleDirectory.normalized(canonical)
            guard !key.isEmpty, !curation.isHidden(canonical), !coveredKeys.contains(key) else { continue }
            let terms = significantTerms(canonical)
            if !terms.isEmpty, coveredTerms.contains(where: { !$0.isEmpty && ($0 == terms || $0.isSubset(of: terms)) }) {
                continue
            }
            secondsByKey[key, default: 0] += burst.activeDuration
            sessionsByKey[key, default: []].insert("\(burst.agent.rawValue):\(burst.sessionID)")
            displayName[key] = displayName[key] ?? canonical
        }
        return secondsByKey.keys
            .filter { key in
                (secondsByKey[key] ?? 0) >= minimumSuggestedWorkSeconds
                    || (sessionsByKey[key]?.count ?? 0) >= minimumSuggestedWorkSessions
            }
            .sorted { lhs, rhs in
                let left = secondsByKey[lhs] ?? 0, right = secondsByKey[rhs] ?? 0
                if left != right { return left > right }
                return (displayName[lhs] ?? lhs) < (displayName[rhs] ?? rhs)
            }
            .prefix(maximumSuggestedWorkProjects)
            .compactMap { displayName[$0] }
    }

    private static func stripScreenTokens(_ text: String) -> String {
        let stripped = text.replacingOccurrences(
            of: #"\s*\[screen:\d+\]"#, with: "", options: .regularExpression)
        return cleanedLine(stripped)
    }

    private static func buildDigestBlockText(title: String?, summary: String, nextStep: String?) -> String {
        var parts: [String] = []
        if let title, !title.isEmpty { parts.append(title) }
        if !summary.isEmpty && summary != title { parts.append(summary) }
        if let nextStep, !nextStep.isEmpty { parts.append("Next: " + nextStep) }
        let joined = parts.joined(separator: " — ")
        return String(joined.prefix(260))
    }

    private static func people(in linkedIDs: Set<UUID>, from people: [PersonProfile]) -> [String] {
        let related: [PersonProfile] = people.filter { !$0.meetingIDs.isDisjoint(with: linkedIDs) }
        let ranked: [PersonProfile] = related.sorted { (lhs: PersonProfile, rhs: PersonProfile) -> Bool in
            lhs.meetingIDs.intersection(linkedIDs).count > rhs.meetingIDs.intersection(linkedIDs).count
        }
        return Array(ranked.prefix(8)).map(\.name)
    }

    static func mention(of terms: Set<String>, in summary: String) -> String? {
        summaryMentions(of: [terms], in: summary).first?.text
    }

    static func summaryMentions(of termSets: [Set<String>], in summary: String) -> [ProjectProfile.Mention] {
        summaryMentions(of: termSets, in: FoldedLines(summary))
    }

    static func summaryMentions(of termSets: [Set<String>], in summary: FoldedLines) -> [ProjectProfile.Mention] {
        var result: [ProjectProfile.Mention] = []
        for (index, rawLine) in summary.lines.enumerated() where summary.mayMatch(termSets, at: index) {
            guard !rawLine.hasPrefix("# "), matches(termSets, words: words(rawLine)) else { continue }
            let line: String = cleanedLine(rawLine)
            guard line.count >= 12, matches(termSets, in: line) else { continue }
            result.append(ProjectProfile.Mention(text: excerpt(line, around: termSets), seek: nil))
            if result.count == maximumMentionsPerMeeting { break }
        }
        return result
    }

    static func transcriptMentions(of termSets: [Set<String>],
                                   in transcript: TranscriptText) -> [ProjectProfile.Mention] {
        var result: [ProjectProfile.Mention] = []
        let lines: [TranscriptLine] = transcript.lines
        var index: Int = 0
        while index < lines.count, result.count < maximumMentionsPerMeeting {
            let folded: String = transcript.foldedLines[index]
            let possible: Bool = termSets.contains { (terms: Set<String>) -> Bool in
                !terms.isEmpty && terms.allSatisfy { folded.contains($0) }
            }
            guard possible, matches(termSets, words: words(lines[index].text)) else {
                index += 1
                continue
            }
            var text: String = lines[index].text
            var next: Int = index + 1
            while text.count < 100, next < lines.count, next <= index + 2 {
                text += " " + lines[next].text
                next += 1
            }
            result.append(ProjectProfile.Mention(text: excerpt(text, around: termSets), seek: lines[index].start))
            index = next
        }
        return result
    }

    private static func cleanedLine(_ rawLine: String) -> String {
        var line: String = rawLine
        line = line.replacingOccurrences(of: #"^\s*(#+|[-*•]|\d+\.)\s*"#, with: "", options: .regularExpression)
        line = line.replacingOccurrences(of: #"^\[[ xX]\]\s*"#, with: "", options: .regularExpression)
        line = line.replacingOccurrences(of: "**", with: "")
        line = line.replacingOccurrences(of: "`", with: "")
        line = line.replacingOccurrences(of: #"\s*[—–-]?\s*\[\d{1,2}:\d{2}(:\d{2})?\]"#, with: "",
                                         options: .regularExpression)
        line = line.replacingOccurrences(of: #"^(Them|Me|Local|Remote|Speaker)( \d+)?( · source \d+)?:\s*"#,
                                         with: "", options: [.regularExpression, .caseInsensitive])
        return line.trimmingCharacters(in: .whitespaces)
    }

    static func excerpt(_ line: String, around termSets: [Set<String>],
                        limit: Int = maximumMentionCharacters) -> String {
        let text: String = line.trimmingCharacters(in: .whitespacesAndNewlines)
        guard text.count > limit else { return text }
        var allTerms: Set<String> = []
        for terms in termSets { allTerms.formUnion(terms) }
        var anchor: Int = 0
        text.enumerateSubstrings(in: text.startIndex..<text.endIndex, options: .byWords) { word, range, _, stop in
            guard let word, !words(word).isDisjoint(with: allTerms) else { return }
            anchor = text.distance(from: text.startIndex, to: range.lowerBound)
            stop = true
        }
        let characters: [Character] = Array(text)
        let count: Int = characters.count
        var start: Int = max(0, min(anchor - 50, count - (limit - 2)))
        if start > 0, characters[start - 1] != " " {
            var next: Int = start
            while next < anchor, characters[next] != " " { next += 1 }
            start = next < anchor ? next + 1 : anchor
        }
        let budget: Int = limit - (start > 0 ? 1 : 0) - 1
        var end: Int = min(count, start + budget)
        if end < count, characters[end] != " " {
            var previous: Int = end - 1
            while previous > anchor, characters[previous] != " " { previous -= 1 }
            if previous > anchor { end = previous }
        }
        var result: String = String(characters[start..<end]).trimmingCharacters(in: .whitespaces)
        if start > 0 { result = "…" + result }
        if end < count { result += "…" }
        return result
    }

    static func transcriptLines(fromMarkdown markdown: String) -> [TranscriptLine] {
        var result: [TranscriptLine] = []
        for rawLine in markdown.split(separator: "\n", omittingEmptySubsequences: true) {
            guard rawLine.hasPrefix("**["), let close = rawLine.firstIndex(of: "]") else { continue }
            let stamp: Substring = rawLine[rawLine.index(rawLine.startIndex, offsetBy: 3)..<close]
            let parts: [Substring] = stamp.split(separator: ":", omittingEmptySubsequences: false)
            let numbers: [Double] = parts.compactMap { Double($0) }
            guard parts.count == 2 || parts.count == 3, numbers.count == parts.count,
                  let labelEnd = rawLine[close...].range(of: "**") else { continue }
            let start: TimeInterval = numbers.reduce(0) { $0 * 60 + $1 }
            let text: String = rawLine[labelEnd.upperBound...].trimmingCharacters(in: .whitespaces)
            guard !text.isEmpty else { continue }
            result.append(TranscriptLine(start: start, text: text))
        }
        return result
    }

    static func significantTerms(_ name: String) -> Set<String> {
        let words = PeopleDirectory.normalized(name).split(separator: " ").map(String.init)
        let significant = words.filter { $0.count >= 3 && !genericWords.contains($0) }
        return Set(significant.isEmpty ? words.filter { $0.count >= 2 } : significant)
    }

    static func words(_ text: String) -> Set<String> {
        Set(PeopleDirectory.normalized(text).split(separator: " ").map(String.init))
    }

    static func matches(_ terms: Set<String>, in text: String) -> Bool {
        matches([terms], in: text)
    }

    static func matches(_ termSets: [Set<String>], in text: String) -> Bool {
        let possible: Bool = termSets.contains { (terms: Set<String>) -> Bool in
            !terms.isEmpty && terms.allSatisfy { text.range(of: $0, options: [.caseInsensitive, .diacriticInsensitive]) != nil }
        }
        return possible && matches(termSets, words: words(text))
    }

    static func matches(_ termSets: [Set<String>], words: Set<String>) -> Bool {
        termSets.contains { !$0.isEmpty && $0.isSubset(of: words) }
    }

    private static let genericWords: Set<String> = [
        "the", "and", "for", "with", "project", "work", "team", "new", "update", "updates",
        "review", "plan", "planning", "launch", "release", "meeting", "sync", "weekly",
        "migration", "improvements", "support", "feature", "features", "app",
    ]

    struct DayKeys {
        let calendar: Calendar
        private var day: DateInterval?
        private var key = ""

        init(calendar: Calendar) {
            self.calendar = calendar
        }

        mutating func key(for date: Date) -> String {
            if let day, date >= day.start, date < day.end { return key }
            day = calendar.dateInterval(of: .day, for: date)
            key = dayKey(date, calendar: calendar)
            return key
        }
    }

    static func dayKey(_ date: Date, calendar: Calendar) -> String {
        let parts = calendar.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", parts.year ?? 0, parts.month ?? 0, parts.day ?? 0)
    }
}
