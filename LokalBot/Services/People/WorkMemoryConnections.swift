import Foundation

@MainActor
final class WorkMemoryConnections: ObservableObject {
    @Published private(set) var people: [PersonProfile] = []
    @Published private(set) var projects: [ProjectProfile] = []
    @Published private(set) var hasLoadedPeople = false
    @Published private(set) var hasLoaded = false

    nonisolated static let transcriptLookbackDays = 180
    nonisolated static let projectMeetingLookbackDays = 120

    struct Input: Sendable {
        var meetings: [Meeting]
        var projections: [MeetingOutcomeProjection]
        var memory: DreamMemory?
        var curation = ProjectCuration()
        var peopleCuration = PeopleCuration()
        var root: URL
        var activityDatabaseURL: URL
        var includeScreenText = true
        var evidenceEpoch: UInt64?
        var now = Date()
    }

    private struct CachedNames: Sendable {
        var modifiedAt: Date
        var names: MeetingAppliedSpeakerNames
    }

    private struct CachedTranscript: Sendable {
        var modifiedAt: Date
        var text: ProjectLinks.TranscriptText
    }

    private struct CachedSummary: Sendable {
        var text: String
        var lines: [PersonNotes.SummaryLine]
    }

    private struct Caches: Sendable {
        var names: [UUID: CachedNames] = [:]
        var transcripts: [UUID: CachedTranscript] = [:]
        var summaries: [UUID: CachedSummary] = [:]
        var digests: [String: ProjectLinks.PreparedDigest] = [:]
    }

    private struct Directory: Sendable {
        var people: [PersonProfile]
        var appliedNames: [UUID: MeetingAppliedSpeakerNames]
        var names: [UUID: CachedNames]
    }

    nonisolated static let maximumSummaryCharacters = 100_000

    private var pending: Input?
    private var build: Task<Void, Never>?
    private var generation = 0
    private var caches = Caches()

    var isLoading: Bool { build != nil }

    func refresh(_ input: Input) {
        pending = input
        guard build == nil else { return }
        let settling: Duration = hasLoaded ? .milliseconds(250) : .milliseconds(50)
        build = Task { [weak self, generation] in
            try? await Task.sleep(for: settling)
            while self?.generation == generation, let next = self?.takePending() { await self?.run(next) }
            if self?.generation == generation { self?.build = nil }
        }
    }

    func discard() {
        generation &+= 1
        build = nil
        pending = nil
        caches = Caches()
        if !people.isEmpty { people = [] }
        if !projects.isEmpty { projects = [] }
        if hasLoadedPeople { hasLoadedPeople = false }
        if hasLoaded { hasLoaded = false }
    }

    private func takePending() -> Input? {
        defer { pending = nil }
        return pending
    }

    private func run(_ input: Input) async {
        let started = generation, cache = caches
        let directory = await Task.detached(priority: .utility) { Self.directory(input, cache: cache) }.value
        guard started == generation else { return }
        if !hasLoaded {
            people = directory.people
            hasLoadedPeople = true
        }
        let result = await Task.detached(priority: .utility) {
            Self.compute(input, directory: directory, cache: cache)
        }.value
        guard started == generation else { return }
        caches = result.cache
        if people != result.people { people = result.people }
        if projects != result.projects { projects = result.projects }
        if !hasLoaded { hasLoaded = true }
    }

    nonisolated static func projects(for input: Input) -> [ProjectProfile] {
        profiles(for: input).projects
    }

    nonisolated static func profiles(for input: Input) -> (people: [PersonProfile], projects: [ProjectProfile]) {
        let result = compute(input, directory: directory(input, cache: Caches()), cache: Caches())
        return (result.people, result.projects)
    }

    private nonisolated static func directory(_ input: Input, cache: Caches) -> Directory {
        let cutoff = input.now.addingTimeInterval(-TimeInterval(transcriptLookbackDays) * 86_400)
        var cachedNames: [UUID: CachedNames] = [:]
        var appliedNames: [UUID: MeetingAppliedSpeakerNames] = [:]
        for meeting in input.meetings where meeting.startedAt >= cutoff && meeting.mergedIntoMeetingID == nil {
            let folder = input.root.appendingPathComponent(meeting.relativePath, isDirectory: true)
            let url = folder.appendingPathComponent("transcript.json")
            guard let modifiedAt = (try? FileManager.default.attributesOfItem(atPath: url.path))?[.modificationDate] as? Date else {
                continue
            }
            let names = cache.names[meeting.id].flatMap { $0.modifiedAt == modifiedAt ? $0.names : nil }
                ?? MeetingAppliedSpeakerNames.load(from: folder)
            cachedNames[meeting.id] = CachedNames(modifiedAt: modifiedAt, names: names)
            if !names.names.isEmpty { appliedNames[meeting.id] = names }
        }

        let people = PeopleDirectory.build(
            .init(meetings: input.meetings, projections: input.projections, appliedNames: appliedNames,
                  curation: input.peopleCuration),
            now: input.now)
        return Directory(people: people, appliedNames: appliedNames, names: cachedNames)
    }

    private nonisolated static func compute(
        _ input: Input, directory: Directory, cache: Caches
    ) -> (people: [PersonProfile], projects: [ProjectProfile], cache: Caches) {
        var people = directory.people
        let appliedNames = directory.appliedNames
        var nextCache = Caches()
        nextCache.names = directory.names
        let meetingCutoff = input.now.addingTimeInterval(-TimeInterval(projectMeetingLookbackDays) * 86_400)
        let recent = input.meetings.filter { $0.startedAt >= meetingCutoff }
        let recentIDs = Set(recent.map(\.id))
        var summaries: [UUID: String] = [:]
        var summaryLines: [UUID: [PersonNotes.SummaryLine]] = [:]
        var transcripts: [UUID: ProjectLinks.TranscriptText] = [:]
        for meeting in recent {
            let folder = input.root.appendingPathComponent(meeting.relativePath, isDirectory: true)
            if let markdown = try? String(contentsOf: folder.appendingPathComponent("summary.md"), encoding: .utf8) {
                let text = String(markdown.prefix(maximumSummaryCharacters))
                let cached = cache.summaries[meeting.id].flatMap { $0.text == text ? $0 : nil }
                    ?? CachedSummary(text: text, lines: PersonNotes.lines(fromSummary: text))
                nextCache.summaries[meeting.id] = cached
                summaries[meeting.id] = text
                summaryLines[meeting.id] = cached.lines
            }
            let transcriptURL = folder.appendingPathComponent("transcript.md")
            guard let modifiedAt = (try? FileManager.default.attributesOfItem(
                atPath: transcriptURL.path))?[.modificationDate] as? Date else { continue }
            let text: ProjectLinks.TranscriptText
            if let cached = cache.transcripts[meeting.id], cached.modifiedAt == modifiedAt {
                text = cached.text
            } else if let markdown = try? String(contentsOf: transcriptURL, encoding: .utf8) {
                text = ProjectLinks.TranscriptText(markdown: markdown)
            } else {
                continue
            }
            nextCache.transcripts[meeting.id] = CachedTranscript(modifiedAt: modifiedAt, text: text)
            transcripts[meeting.id] = text
        }
        let calendar = Calendar.current
        let recentStart = calendar.date(byAdding: .day, value: -(ProjectLinks.recentWorkDays - 1),
                                        to: calendar.startOfDay(for: input.now)) ?? input.now
        let recentInterval = DateInterval(start: recentStart, end: max(recentStart, input.now))
        let store = ActivityStore(databaseURL: input.activityDatabaseURL, readOnly: true)
        let activity = store.blocks(in: recentInterval)
        let agentBursts = store.codingAgentBursts(in: recentInterval)
        let savedMoments = store.savedMoments(in: recentInterval)
        let digests = loadRecentDigests(root: input.root, now: input.now, calendar: calendar).map { digest in
            cache.digests[digest.dayKey].flatMap { $0.markdown == digest.markdown && $0.date == digest.date ? $0 : nil }
                ?? ProjectLinks.PreparedDigest(digest)
        }
        for digest in digests { nextCache.digests[digest.dayKey] = digest }
        let screenExcerpts: [UUID: [ProjectProfile.ScreenMomentRef]] = input.includeScreenText
            ? loadScreenExcerpts(curation: input.curation, store: store, interval: recentInterval, calendar: calendar)
            : [:]
        var projects = ProjectLinks.build(.init(
            curation: input.curation, memory: input.memory, meetings: recent, summaries: summaries,
            transcripts: transcripts,
            projections: input.projections.filter { recentIDs.contains($0.meeting.id) },
            activity: activity, agentBursts: agentBursts, preparedDigests: digests,
            savedMoments: savedMoments, screenExcerpts: screenExcerpts, people: people,
            excludedTopicWords: excludedTopicWords(people: people, activity: activity)), now: input.now)
        if let evidenceEpoch = input.evidenceEpoch {
            for index in projects.indices {
                projects[index].evidenceEpoch = evidenceEpoch
            }
        }

        for index in people.indices {
            people[index].recentNotes = PersonNotes.recentNotes(
                for: people[index], lines: summaryLines, appliedNames: appliedNames)
            people[index].projects = PersonNotes.projects(
                for: people[index], lines: summaryLines, appliedNames: appliedNames, projects: projects)
        }
        return (people, projects, nextCache)
    }

    nonisolated static func excludedTopicWords(
        people: [PersonProfile], activity: [ActivityBlock]
    ) -> Set<String> {
        let names = people.flatMap { [$0.name] + $0.otherNames } + PeopleDirectory.defaultSelfNames
        var words: Set<String> = []
        for name in names {
            for word in ProjectTopicDetector.tokens(name).map({ $0.lowercased() }) {
                words.insert(word)
                if word.count >= 5 { words.formUnion([String(word.prefix(3)), String(word.prefix(4))]) }
            }
        }
        for app in activity.map(\.app) {
            for word in ProjectTopicDetector.tokens(app) { words.insert(word.lowercased()) }
        }
        return words
    }

    private nonisolated static func loadRecentDigests(
        root: URL, now: Date, calendar: Calendar
    ) -> [ProjectLinks.DayDigestInput] {
        let today = calendar.startOfDay(for: now)
        let journalDir = root.appendingPathComponent("journal", isDirectory: true)
        var result: [ProjectLinks.DayDigestInput] = []
        for offset in 0..<ProjectLinks.recentWorkDays {
            guard let date = calendar.date(byAdding: .day, value: -offset, to: today) else { continue }
            let key = ProjectLinks.dayKey(date, calendar: calendar)
            let url = journalDir.appendingPathComponent("\(key).md")
            guard let raw = try? String(contentsOf: url, encoding: .utf8),
                  !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
            result.append(ProjectLinks.DayDigestInput(dayKey: key, date: date, markdown: raw))
        }
        return result
    }

    private nonisolated static func loadScreenExcerpts(
        curation: ProjectCuration,
        store: ActivityStore,
        interval: DateInterval,
        calendar: Calendar
    ) -> [UUID: [ProjectProfile.ScreenMomentRef]] {
        guard !curation.tracked.isEmpty else { return [:] }
        var result: [UUID: [ProjectProfile.ScreenMomentRef]] = [:]
        let filter = ScreenSearchFilter(interval: interval)
        for project in curation.tracked {
            var byID: [Int64: ProjectProfile.ScreenMomentRef] = [:]
            for name in project.allNames {
                let query = name.trimmingCharacters(in: .whitespacesAndNewlines)
                guard query.count >= 3 else { continue }
                let hits = store.searchOCR(query, limit: 4, matchAll: true, filter: filter)
                for hit in hits where byID[hit.snapshotID] == nil {
                    let snippet = hit.snippet
                        .replacingOccurrences(of: "«", with: "")
                        .replacingOccurrences(of: "»", with: "")
                        .replacingOccurrences(of: "\n", with: " ")
                        .split(whereSeparator: \.isWhitespace)
                        .joined(separator: " ")
                    let redacted = ScreenContextPrivacy.redact(snippet).text.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !redacted.isEmpty else { continue }
                    let title = TimelineWorkSession.strippingBrowserChrome(hit.windowTitle)
                    byID[hit.snapshotID] = ProjectProfile.ScreenMomentRef(
                        id: hit.snapshotID,
                        dayKey: ProjectLinks.dayKey(hit.ts, calendar: calendar),
                        timestamp: hit.ts,
                        app: hit.app,
                        windowTitle: ScreenContextPrivacy.redact(title).text,
                        excerpt: String(redacted.prefix(200)),
                        isSaved: false)
                    if byID.count >= 4 { break }
                }
                if byID.count >= 4 { break }
            }
            let recentAssignments = curation.assignments(for: project.id)
                .filter { $0.end > interval.start && $0.start < interval.end }
                .sorted { $0.start > $1.start }
                .prefix(4)
            for assignment in recentAssignments {
                let alreadyCovered = byID.values.contains {
                    $0.timestamp >= assignment.start && $0.timestamp <= assignment.end
                }
                if alreadyCovered { continue }
                let text = store.ocrText(from: assignment.start, to: assignment.end, maxChars: 240)
                guard !text.isEmpty else { continue }
                let cleaned = ScreenContextPrivacy.redact(text).text
                    .replacingOccurrences(of: "\n", with: " ")
                    .split(whereSeparator: \.isWhitespace)
                    .joined(separator: " ")
                guard cleaned.count >= 16 else { continue }
                let shots = store.screenshots(
                    in: DateInterval(start: assignment.start, end: assignment.end),
                    includingMissingFiles: true)
                let representative = shots.first
                let snapshotID = representative?.id ?? -Int64(assignment.start.timeIntervalSince1970)
                let title = representative.map { TimelineWorkSession.strippingBrowserChrome($0.windowTitle) } ?? ""
                byID[snapshotID] = ProjectProfile.ScreenMomentRef(
                    id: snapshotID,
                    dayKey: assignment.dayKey,
                    timestamp: representative?.ts ?? assignment.start,
                    app: representative?.app ?? "",
                    windowTitle: ScreenContextPrivacy.redact(title).text,
                    excerpt: String(cleaned.prefix(200)),
                    isSaved: false)
            }
            if !byID.isEmpty {
                result[project.id] = Array(byID.values.sorted { $0.timestamp > $1.timestamp })
            }
        }
        return result
    }
}
