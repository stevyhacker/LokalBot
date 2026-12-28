import Foundation

enum PersonNotes {
    static let maximumPoints = 3
    static let maximumMeetingsSearched = 8
    static let projectMeetingsSearched = 20
    static let maximumProjects = 5

    struct SummaryLine: Equatable, Sendable {
        let section: String
        let speaker: String?
        let text: String
        let seek: TimeInterval?
        let words: Set<String>
        let isNamedSpeaker: Bool

        init(section: String, speaker: String?, text: String, seek: TimeInterval?) {
            self.section = section
            self.speaker = speaker
            self.text = text
            self.seek = seek
            words = ProjectLinks.words(text)
            isNamedSpeaker = speaker.map { !PeopleDirectory.isPlaceholder($0) && !isUserLabel($0) } ?? false
        }
    }

    struct Subject {
        private struct Name {
            let text: String
            let key: String
            let firstWord: String?
        }

        private let names: [Name]

        init(_ person: PersonProfile) {
            names = ([person.name] + person.otherNames).map { name in
                let key = PeopleDirectory.normalized(name)
                return Name(text: name, key: key, firstWord: key.split(separator: " ").first.map(String.init))
            }
        }

        func isSpeaker(_ speaker: String) -> Bool {
            let key = PeopleDirectory.normalized(PeopleDirectory.cleanedName(speaker))
            guard !key.isEmpty else { return false }
            return names.contains { name in
                name.key == key || (!key.contains(" ") && key.count >= 3 && name.firstWord == key)
            }
        }

        func isNamed(in line: SummaryLine) -> Bool {
            names.contains { name in
                guard let firstWord = name.firstWord, line.words.contains(firstWord),
                      let first = name.text.split(separator: " ").first,
                      line.text.range(of: first, options: [.caseInsensitive, .diacriticInsensitive]) != nil
                else { return false }
                return PeopleDirectory.isNamed(name.text, in: line.text)
            }
        }
    }

    private static let skippedSections: Set<String> = [
        "action items", "actions", "next steps", "decisions", "follow ups", "follow up",
    ]

    private static let overviewSections: Set<String> = ["tl dr", "tldr", "summary", "overview", "key points"]

    static func lines(fromSummary markdown: String) -> [SummaryLine] {
        var result: [SummaryLine] = []
        var section = ""
        for rawLine in markdown.components(separatedBy: .newlines) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("## ") {
                section = PeopleDirectory.normalized(String(line.dropFirst(3)))
                continue
            }
            guard !skippedSections.contains(section),
                  line.hasPrefix("- ") || line.hasPrefix("* ") else { continue }
            var body = String(line.dropFirst(2)).trimmingCharacters(in: .whitespaces)
            guard !body.hasPrefix("["), !body.isEmpty else { continue }
            let seek = trailingTimestamp(&body)
            let speaker = leadingSpeaker(&body)
            let text = shortened(body.replacingOccurrences(of: "**", with: "")
                .trimmingCharacters(in: .whitespacesAndNewlines))
            guard text.count >= 12, PeopleDirectory.normalized(text) != "none" else { continue }
            result.append(SummaryLine(section: section, speaker: speaker, text: text, seek: seek))
        }
        return result
    }

    private static let stamp = #"\[\d{1,2}(?::\d{2}){1,2}\]"#

    private static func trailingTimestamp(_ body: inout String) -> TimeInterval? {
        guard body.utf8.contains(UInt8(ascii: "[")) else { return nil }
        var first: TimeInterval?
        if let range = body.range(of: stamp, options: .regularExpression) {
            let numbers = body[range].dropFirst().dropLast().split(separator: ":").compactMap { Double($0) }
            first = numbers.reduce(0) { $0 * 60 + $1 }
        }
        let trailing: String = #"\s*(?:[—–-]\s*)?\(?\s*\#(stamp)(?:\s*[,–—-]?\s*\#(stamp))*\s*\)?\s*$"#
        if let range = body.range(of: trailing, options: .regularExpression) { body.removeSubrange(range) }
        let inline: String = #"\s*\(?\#(stamp)(?:\s*[–—-]\s*\#(stamp))?\)?"#
        body = body.replacingOccurrences(of: inline, with: "", options: .regularExpression)
        return first
    }

    static let maximumCharacters = 280

    private static func shortened(_ text: String) -> String {
        guard text.count > maximumCharacters else { return text }
        let cut = text.prefix(maximumCharacters)
        let end = cut.lastIndex(of: " ") ?? cut.endIndex
        return cut[..<end].trimmingCharacters(in: .punctuationCharacters.union(.whitespaces)) + "…"
    }

    private static func leadingSpeaker(_ body: inout String) -> String? {
        if let range = body.range(of: #"^\*\*[^*]{1,48}?:\*\*\s*"#, options: .regularExpression) {
            let label = body[range].replacingOccurrences(of: "**", with: "")
                .trimmingCharacters(in: .whitespaces).dropLast()
            body.removeSubrange(range)
            return String(label).trimmingCharacters(in: .whitespaces)
        }
        if let range = body.range(of: #"^[A-Za-z]+(?: \d+)?:\s+"#, options: .regularExpression) {
            let label = body[range].trimmingCharacters(in: .whitespaces).dropLast()
            let candidate = String(label)
            guard PeopleDirectory.isPlaceholder(candidate) || isUserLabel(candidate) else { return nil }
            body.removeSubrange(range)
            return candidate
        }
        return nil
    }

    private static func isUserLabel(_ label: String) -> Bool {
        ["you", "me"].contains(PeopleDirectory.normalized(label))
    }

    static func point(_ line: SummaryLine, meetingID: UUID, subject: Subject,
                      applied: MeetingAppliedSpeakerNames?) -> PersonProfile.NotePoint? {
        let speakerName = line.speaker.flatMap { label -> String? in
            applied?.name(forSpeaker: label) ?? (line.isNamedSpeaker ? label : nil)
        }
        if let speakerName, subject.isSpeaker(speakerName) {
            return .init(text: line.text, speaker: nil, meetingID: meetingID, seek: line.seek)
        }
        guard subject.isNamed(in: line) else { return nil }
        let speaker = line.speaker.map(isUserLabel) == true ? "You" : speakerName
        return .init(text: line.text, speaker: speaker, meetingID: meetingID, seek: line.seek)
    }

    static func recentNotes(for person: PersonProfile, lines: [UUID: [SummaryLine]],
                            appliedNames: [UUID: MeetingAppliedSpeakerNames]) -> PersonProfile.RecentNotes? {
        let occasions = person.occasions
        let subject = Subject(person)
        for (index, occasion) in occasions.prefix(maximumMeetingsSearched).enumerated() {
            let recordings = [occasion.primary] + occasion.recordings.filter { $0.id != occasion.primary.id }
            var points: [PersonProfile.NotePoint] = []
            var overview: [PersonProfile.NotePoint] = []
            var seen: Set<String> = []
            for recording in recordings {
                for line in lines[recording.id] ?? [] {
                    let key = PeopleDirectory.normalized(line.text)
                    if let point = point(line, meetingID: recording.id, subject: subject,
                                         applied: appliedNames[recording.id]) {
                        if seen.insert(key).inserted { points.append(point) }
                    } else if overviewSections.contains(line.section), !seen.contains(key) {
                        overview.append(.init(text: line.text, speaker: nil, meetingID: recording.id, seek: line.seek))
                    }
                }
            }
            let isOneOnOne = (1...PeopleDirectory.smallMeetingSize).contains(occasion.primary.participantCount)
            if points.isEmpty && isOneOnOne { points = uniqued(overview) }
            guard !points.isEmpty else { continue }
            return .init(meetingID: occasion.primary.id, meetingTitle: occasion.title,
                         meetingDate: occasion.startedAt, isLatestMeeting: index == 0,
                         points: Array(points.prefix(maximumPoints)))
        }
        return nil
    }

    static func projects(for person: PersonProfile, lines: [UUID: [SummaryLine]],
                         appliedNames: [UUID: MeetingAppliedSpeakerNames],
                         projects: [ProjectProfile]) -> [PersonProfile.ProjectLink] {
        guard !projects.isEmpty else { return [] }
        let subject = Subject(person)
        var words: [Set<String>] = []
        for occasion in person.occasions.prefix(projectMeetingsSearched) {
            for recording in occasion.recordings {
                for line in lines[recording.id] ?? [] {
                    if point(line, meetingID: recording.id, subject: subject, applied: appliedNames[recording.id]) != nil {
                        words.append(line.words)
                    }
                }
            }
        }
        for thread in person.theirActions { words.append(ProjectLinks.words(thread.text)) }
        for thread in person.myActions { words.append(ProjectLinks.words(thread.text)) }
        for decision in person.decisions { words.append(ProjectLinks.words(decision.text)) }
        guard !words.isEmpty else { return [] }

        var links: [PersonProfile.ProjectLink] = []
        for project in projects {
            let termSets: [Set<String>] = ([project.name] + project.otherNames).map(ProjectLinks.significantTerms)
            let mentions = words.filter { ProjectLinks.matches(termSets, words: $0) }.count
            guard mentions > 0 else { continue }
            links.append(.init(id: project.id, name: project.name, isTracked: project.isTracked, mentions: mentions))
        }
        let sorted = links.sorted {
            if $0.isTracked != $1.isTracked { return $0.isTracked }
            if $0.mentions != $1.mentions { return $0.mentions > $1.mentions }
            return $0.name < $1.name
        }
        return Array(sorted.prefix(maximumProjects))
    }

    private static func uniqued(_ points: [PersonProfile.NotePoint]) -> [PersonProfile.NotePoint] {
        var seen: Set<String> = []
        return points.filter { seen.insert(PeopleDirectory.normalized($0.text)).inserted }
    }
}
