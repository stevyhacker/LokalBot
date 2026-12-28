import Foundation

struct MeetingRecallGroup: Identifiable, Sendable {
    let id: UUID
    let matches: [SearchIndex.Hit]
    var primary: SearchIndex.Hit {
        matches.first(where: { !$0.isSemantic && $0.kind == .segment })
            ?? matches.first(where: { !$0.isSemantic }) ?? matches[0]
    }
}

enum RecallSearch {
    static let displayLimit = 40

    static func readable(_ hits: [SearchIndex.Hit], query: String) -> [SearchIndex.Hit] {
        hits.compactMap { hit in
            guard let snippet = RecallPassage.excerpt(hit.snippet, query: query) else { return nil }
            return SearchIndex.Hit(meetingID: hit.meetingID, kind: hit.kind, start: hit.start,
                                   snippet: snippet, speaker: hit.speaker, isSemantic: hit.isSemantic)
        }
    }

    static func groups(_ hits: [SearchIndex.Hit], limit: Int = displayLimit) -> [MeetingRecallGroup] {
        var order: [UUID] = []
        var groups: [UUID: [SearchIndex.Hit]] = [:]
        for hit in hits {
            if groups[hit.meetingID] == nil { order.append(hit.meetingID) }
            groups[hit.meetingID, default: []].append(hit)
        }
        return order.prefix(limit).map { MeetingRecallGroup(id: $0, matches: groups[$0] ?? []) }
    }

    static func fusedMeetings(keyword: [SearchIndex.Hit], semantic: [SearchIndex.Hit],
                              limit: Int = displayLimit, dates: [UUID: Date] = [:],
                              oldestFirst: Bool = false, projects: Set<UUID> = []) -> [MeetingRecallGroup] {
        guard limit > 0 else { return [] }
        let lexical = groups(keyword, limit: Int.max)
        let conceptual = groups(semantic, limit: Int.max)
        var scores: [UUID: Double] = [:]
        var firstRanks: [UUID: Int] = [:]
        for list in [lexical, conceptual] {
            for (rank, group) in list.enumerated() {
                scores[group.id, default: 0] += 1 / (60 + Double(rank + 1))
                firstRanks[group.id] = min(firstRanks[group.id] ?? .max, rank)
            }
        }
        let matches = Dictionary(grouping: keyword + semantic, by: \.meetingID)
        let lexicalIDs = Set(lexical.map(\.id))
        let order = scores.keys.sorted {
            if projects.contains($0) != projects.contains($1) { return projects.contains($0) }
            if scores[$0] != scores[$1] { return scores[$0, default: 0] > scores[$1, default: 0] }
            if lexicalIDs.contains($0) != lexicalIDs.contains($1) { return lexicalIDs.contains($0) }
            if firstRanks[$0] != firstRanks[$1] { return firstRanks[$0, default: .max] < firstRanks[$1, default: .max] }
            if let left = dates[$0], let right = dates[$1], left != right {
                return oldestFirst ? left < right : left > right
            }
            return $0.uuidString < $1.uuidString
        }
        struct Passage: Hashable { let kind: String; let start: TimeInterval }
        return order.prefix(limit).map { id in
            var seen = Set<Passage>()
            let unique = (matches[id] ?? []).filter {
                seen.insert(Passage(kind: $0.kind.rawValue, start: $0.start)).inserted
            }
            return MeetingRecallGroup(id: id, matches: unique)
        }
    }
}
