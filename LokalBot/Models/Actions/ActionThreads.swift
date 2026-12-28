import Foundation

struct ActionThread: Identifiable, Equatable, Sendable {
    let id: String
    let references: [OutcomeActionReference]
    let text: String
    let owner: String?
    let due: String?
    let dueSourceMeetingDate: Date?
    let dueReferenceDate: Date?
    let resolvedDueDate: Date?

    var latestReference: OutcomeActionReference { references[0] }
    var meetingCount: Int { Set(references.map(\.meetingID)).count }
    var mentionCount: Int { references.count }
    var hasMultipleMeetings: Bool { meetingCount > 1 }
    var hasMixedStatus: Bool { Set(references.map(\.status)).count > 1 }
    var isForUser: Bool {
        let correction = references.filter(\.ownerWasCorrected).max {
            ($0.ownerCorrectedAt ?? $0.stateUpdatedAt) < ($1.ownerCorrectedAt ?? $1.stateUpdatedAt)
        }
        return correction?.isForUser ?? references.allSatisfy(\.isForUser)
    }
    var statusLabel: String { hasMixedStatus ? "Mixed" : status.label }

    func isOverdue(now: Date = Date(), calendar: Calendar = .current) -> Bool {
        guard status == .open, let resolvedDueDate else { return false }
        return resolvedDueDate < calendar.startOfDay(for: now)
    }

    func isDueSoon(now: Date = Date(), calendar: Calendar = .current) -> Bool {
        guard status == .open, let resolvedDueDate else { return false }
        let today = calendar.startOfDay(for: now)
        let soon = calendar.date(byAdding: .day, value: ActionAttentionOrder.dueSoonWindowDays, to: today) ?? today
        return resolvedDueDate >= today && resolvedDueDate <= soon
    }

    static let staleAfterDays = 21

    func daysSinceLastMention(now: Date = Date(), calendar: Calendar = .current) -> Int {
        calendar.dateComponents([.day], from: calendar.startOfDay(for: latestReference.meetingStartedAt),
                                to: calendar.startOfDay(for: now)).day ?? 0
    }

    func isStale(now: Date = Date(), calendar: Calendar = .current) -> Bool {
        guard status == .open else { return false }
        if let resolvedDueDate, resolvedDueDate >= calendar.startOfDay(for: now) { return false }
        return daysSinceLastMention(now: now, calendar: calendar) >= Self.staleAfterDays
    }

    var status: OutcomeStatus {
        if references.contains(where: { $0.status == .open }) { return .open }
        if references.contains(where: { $0.status == .deferred }) { return .deferred }
        return .done
    }

    var dueHistory: [String] {
        references.compactMap(\.due).reduce(into: [String]()) { result, due in
            if !result.contains(where: {
                $0.caseInsensitiveCompare(due) == .orderedSame
            }) {
                result.append(due)
            }
        }
    }

    fileprivate init(references: [OutcomeActionReference], memo: inout ActionThreadMemo) {
        precondition(!references.isEmpty)
        let sorted = references.sorted {
            if $0.meetingStartedAt != $1.meetingStartedAt {
                return $0.meetingStartedAt > $1.meetingStartedAt
            }
            return $0.id < $1.id
        }
        self.references = sorted

        let correctedText = sorted
            .filter(\.textWasCorrected)
            .max { ($0.textCorrectedAt ?? $0.stateUpdatedAt) < ($1.textCorrectedAt ?? $1.stateUpdatedAt) }
        let descriptiveText = sorted.max {
            if $0.text.count != $1.text.count { return $0.text.count < $1.text.count }
            return $0.meetingStartedAt < $1.meetingStartedAt
        }
        text = (correctedText ?? descriptiveText ?? sorted[0]).text
        let correctedOwner = sorted
            .filter(\.ownerWasCorrected)
            .max { ($0.ownerCorrectedAt ?? $0.stateUpdatedAt) < ($1.ownerCorrectedAt ?? $1.stateUpdatedAt) }
        owner = correctedOwner.map(\.owner) ?? sorted.compactMap(\.owner).first
        let correctedDue = sorted
            .filter(\.dueWasCorrected)
            .max { ($0.dueCorrectedAt ?? $0.stateUpdatedAt) < ($1.dueCorrectedAt ?? $1.stateUpdatedAt) }
        let dueReference = correctedDue ?? sorted.first { $0.due != nil }
        due = dueReference?.due
        dueSourceMeetingDate = dueReference?.meetingStartedAt
        dueReferenceDate = dueReference?.dueReferenceDate
        resolvedDueDate = dueReference.flatMap { memo.dueDate(for: $0) }
        id = Self.stableID(for: sorted)
    }

    private static func stableID(for references: [OutcomeActionReference]) -> String {
        let value = references.map(\.id).sorted().joined(separator: "|")
        var hash: UInt64 = 14_695_981_039_346_656_037
        for byte in value.utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 1_099_511_628_211
        }
        return String(format: "thread-%016llx", hash)
    }
}

enum ActionAttentionOrder {
    static let dueSoonWindowDays = 7

    enum Bucket: Int, Comparable, Sendable {
        case overdue, soon, later

        static func < (lhs: Self, rhs: Self) -> Bool { lhs.rawValue < rhs.rawValue }
    }

    static func bucket(for thread: ActionThread, now: Date = Date(),
                       calendar: Calendar = .current) -> Bucket {
        guard let due = thread.resolvedDueDate else { return .later }
        let today = calendar.startOfDay(for: now)
        if due < today { return .overdue }
        let soon = calendar.date(byAdding: .day, value: dueSoonWindowDays, to: today) ?? today
        return due <= soon ? .soon : .later
    }

    static func sorted(_ threads: [ActionThread], now: Date = Date(),
                       calendar: Calendar = .current) -> [ActionThread] {
        let buckets = threads.map { bucket(for: $0, now: now, calendar: calendar) }
        return threads.enumerated().sorted { lhs, rhs in
            let left = buckets[lhs.offset], right = buckets[rhs.offset]
            if left != right { return left < right }
            if left < .later, let first = lhs.element.resolvedDueDate,
               let second = rhs.element.resolvedDueDate, first != second {
                return first < second
            }
            return lhs.offset < rhs.offset
        }.map(\.element)
    }
}

struct ActionThreadMemo: Sendable {
    fileprivate struct SourceKey: Hashable, Sendable {
        var text: String
        var owner: String
        var isForUser: Bool
    }

    private struct Source: Hashable, Sendable {
        let text: String
        let owner: String?
        let isForUser: Bool
        let isRequest: Bool
    }

    private struct Due: Hashable, Sendable {
        let phrase: String
        let spokenAt: Date
    }

    private(set) var computations = 0
    private var calendar: Calendar?
    private var savedKeys: [Source: SourceKey?] = [:]
    private var savedDues: [Due: Date?] = [:]
    private var usedKeys: [Source: SourceKey?] = [:]
    private var usedDues: [Due: Date?] = [:]

    fileprivate mutating func begin(calendar: Calendar) {
        if self.calendar != calendar { savedDues = [:] }
        self.calendar = calendar
    }

    fileprivate mutating func finish() {
        savedKeys = usedKeys
        savedDues = usedDues
        usedKeys = [:]
        usedDues = [:]
    }

    fileprivate mutating func sourceKey(for reference: OutcomeActionReference) -> SourceKey? {
        guard !reference.isThreadExcluded else { return nil }
        let action = reference.action
        let source = Source(text: action.text, owner: action.owner, isForUser: action.isForUser,
                            isRequest: action.attribution?.basis == .request)
        if let used = usedKeys[source] { return used }
        let key: SourceKey?
        if let saved = savedKeys[source] {
            key = saved
        } else {
            key = ActionThreadClusterer.sourceKey(action)
            computations += 1
        }
        usedKeys[source] = .some(key)
        return key
    }

    fileprivate mutating func dueDate(for reference: OutcomeActionReference) -> Date? {
        guard let phrase = reference.due, let calendar else { return nil }
        let due = Due(phrase: phrase, spokenAt: reference.dueReferenceDate)
        if let used = usedDues[due] { return used }
        let date: Date?
        if let saved = savedDues[due] {
            date = saved
        } else {
            date = ActionDueResolver.resolve(phrase, spokenAt: due.spokenAt, calendar: calendar)
            computations += 1
        }
        usedDues[due] = .some(date)
        return date
    }
}

enum ActionThreadClusterer {
    static let maximumMeetingSpan: TimeInterval = 30 * 86_400

    private struct Group {
        var references: [OutcomeActionReference]
        var meetingIDs: Set<UUID>
        var latestDate: Date
    }

    static func cluster(_ references: [OutcomeActionReference]) -> [ActionThread] {
        var memo = ActionThreadMemo()
        return cluster(references, memo: &memo)
    }

    static func cluster(_ references: [OutcomeActionReference], memo: inout ActionThreadMemo,
                        calendar: Calendar = .current) -> [ActionThread] {
        memo.begin(calendar: calendar)
        defer { memo.finish() }
        let sorted = references.sorted {
            if $0.meetingStartedAt != $1.meetingStartedAt {
                return $0.meetingStartedAt > $1.meetingStartedAt
            }
            return $0.id < $1.id
        }
        var groups: [Group] = []
        var candidates: [ActionThreadMemo.SourceKey: [Int]] = [:]

        for reference in sorted {
            let key = memo.sourceKey(for: reference)
            var matching = key.flatMap { candidates[$0] } ?? []
            matching.removeAll {
                groups[$0].latestDate.timeIntervalSince(reference.meetingStartedAt) > maximumMeetingSpan
            }
            if let index = matching.first(where: { !groups[$0].meetingIDs.contains(reference.meetingID) }) {
                groups[index].references.append(reference)
                groups[index].meetingIDs.insert(reference.meetingID)
            } else {
                matching.append(groups.count)
                groups.append(Group(references: [reference], meetingIDs: [reference.meetingID],
                                    latestDate: reference.meetingStartedAt))
            }
            if let key { candidates[key] = matching }
        }

        return groups.map { ActionThread(references: $0.references, memo: &memo) }.sorted {
            if $0.latestReference.meetingStartedAt != $1.latestReference.meetingStartedAt {
                return $0.latestReference.meetingStartedAt > $1.latestReference.meetingStartedAt
            }
            return $0.id < $1.id
        }
    }

    fileprivate static func sourceKey(_ action: MeetingOutcomes.ActionItem) -> ActionThreadMemo.SourceKey? {
        let text = canonicalSourceText(action.displayText)
        guard OutcomeTextSimilarity.significantTokens(text).count >= 3 else { return nil }
        if action.isForUser { return .init(text: text, owner: "", isForUser: true) }
        guard let owner = action.owner.map(OutcomeTextSimilarity.normalized), !owner.isEmpty else {
            return nil
        }
        return .init(text: text, owner: owner, isForUser: false)
    }

    private static func canonicalSourceText(_ text: String) -> String {
        let normalized = text.folding(options: [.caseInsensitive, .diacriticInsensitive],
                                      locale: Locale(identifier: "en_US_POSIX"))
            .replacingOccurrences(of: "’", with: "'")
            .trimmingCharacters(in: .whitespacesAndNewlines.union(CharacterSet(charactersIn: ".!?")))
        var words = normalized.split(whereSeparator: \.isWhitespace).map(String.init)
        for prefix in [["i", "will"], ["i'll"], ["we", "will"], ["please"]]
            where words.starts(with: prefix) {
            words.removeFirst(prefix.count)
            break
        }
        return words.joined(separator: " ")
    }

}

enum ActionCorrectionFieldIntent {
    static func persistedValue(
        _ value: String,
        wasCorrected: Bool,
        wasEdited: Bool
    ) -> String? {
        wasCorrected || wasEdited ? value : nil
    }
}

enum OutcomeTextSimilarity {
    private static let leadingNoise: Set<String> = [
        "a", "an", "i", "ill", "me", "my", "need", "please", "the", "to", "we", "will",
    ]

    static func normalized(_ text: String) -> String {
        text.folding(
            options: [.caseInsensitive, .diacriticInsensitive],
            locale: Locale(identifier: "en_US_POSIX"))
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }

    static func tokens(_ text: String) -> Set<String> {
        Set(normalized(text).split(separator: " ").map(String.init))
    }

    static func significantTokens(_ text: String) -> Set<String> {
        tokens(text).subtracting(leadingNoise)
    }

    static func identifierTokens(_ text: String) -> Set<String> {
        Set(tokens(text).filter { token in token.contains(where: \.isNumber) })
    }

    static func isSimilar(_ lhs: String, _ rhs: String, threshold: Double) -> Bool {
        let left = tokens(lhs)
        let right = tokens(rhs)
        let union = left.union(right)
        guard !union.isEmpty else { return false }
        return Double(left.intersection(right).count) / Double(union.count) >= threshold
    }
}
