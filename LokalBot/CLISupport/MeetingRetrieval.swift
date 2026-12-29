import Foundation
import LokalBotSync
import SQLite3

struct MeetingRetrieval: Sendable {
    struct Action: Sendable {
        let id: UUID
        let text: String
    }

    let allowed: Set<UUID>
    let actions: [Action]
    let projects: Set<UUID>
    let aliases: [String]
    let oldestFirst: Bool
    let hasDates: Bool
    let hasExclusions: Bool

    let requestsActions: Bool
    let mixed: Bool

    var actionOnly: Bool { !mixed && !actions.isEmpty }

    var scopedIDs: Set<UUID> {
        actionOnly ? Set(actions.map(\.id)) : allowed
    }

    func combined<Hit>(_ actionHits: [Hit], _ textHits: [Hit], limit: Int) -> [Hit] {
        guard limit > 0 else { return [] }
        let keep = min(actionHits.count, limit / 2 + limit % 2)
        var result = actionHits
        result.insert(contentsOf: textHits, at: keep)
        return Array(result.prefix(limit))
    }

    init(_ question: String, meetings: [Meeting], databaseURL: URL, timeZone: TimeZone = .current) {
        let intent = meetingIntent(raw: question)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let start = intent.sinceDay.flatMap { LibraryInputPolicy.localDay($0, calendar: calendar) }
        let end = intent.untilDay.flatMap { LibraryInputPolicy.localDay($0, calendar: calendar) }
        oldestFirst = intent.oldestFirst
        requestsActions = intent.requestsActions
        mixed = intent.mixed
        hasDates = start != nil || end != nil
        let eligible = meetings.filter { meeting in
            !meeting.isMergedSource && (start.map { meeting.startedAt >= $0 } ?? true)
                && (end.map { meeting.startedAt < $0 } ?? true)
        }
        let dates = Dictionary(eligible.map { ($0.id, $0.startedAt) }, uniquingKeysWith: max)
        let filter = meetingFilter(root: databaseURL.deletingLastPathComponent().path, raw: question)
        aliases = filter.aliases
        let evidence = try? Self.evidence(question, databaseURL: databaseURL, filter: filter,
                                          actions: intent.requestsActions, ids: dates.keys.map(\.uuidString))
        let excluded = Set((evidence?.excluded ?? []).compactMap(UUID.init(uuidString:)))
        hasExclusions = !excluded.isEmpty
        allowed = Set(dates.keys).subtracting(excluded)
        projects = Set((evidence?.projects ?? []).compactMap(UUID.init(uuidString:)))
        let matches = (evidence?.actions ?? []).compactMap { row -> Action? in
            guard let id = UUID(uuidString: row.meetingId), dates[id] != nil, !excluded.contains(id) else { return nil }
            return Action(id: id, text: String(row.text.prefix(600)))
        }.sorted {
            let left = dates[$0.id] ?? .distantPast
            let right = dates[$1.id] ?? .distantPast
            return left == right ? $0.id.uuidString < $1.id.uuidString : (intent.oldestFirst ? left < right : left > right)
        }
        var seen: Set<UUID> = []
        var first: [Action] = []
        var rest: [Action] = []
        for match in matches {
            if seen.insert(match.id).inserted { first.append(match) } else { rest.append(match) }
        }
        actions = first + rest
    }

    private struct Evidence {
        var projects: [String] = []
        var excluded: [String] = []
        var actions: [RetrievedAction] = []
    }

    private static func evidence(_ question: String, databaseURL: URL, filter: MeetingFilter,
                                 actions: Bool, ids: [String]) throws -> Evidence {
        guard !ids.isEmpty, actions || !filter.include.isEmpty || !filter.exclude.isEmpty,
              FileManager.default.fileExists(atPath: databaseURL.path) else { return Evidence() }
        let db = try ReadOnlySQLiteConnection(url: databaseURL)
        let scope = String(decoding: try JSONEncoder().encode(ids), as: UTF8.self)
        func column(_ statement: OpaquePointer, _ index: Int32) -> String? {
            sqlite3_column_text(statement, index).map { String(cString: $0) }
        }
        func projectIDs(_ clause: String) throws -> [String] {
            guard !clause.isEmpty else { return [] }
            return try db.query(filter.projectSql, bindings: [.text(clause), .text(scope)]) {
                column($0, 0) ?? ""
            }
        }
        var result = try Evidence(projects: projectIDs(filter.include), excluded: projectIDs(filter.exclude))
        if actions, try db.tableExists("meeting_retrieval") {
            let rows = try db.query(filter.facetsSql, bindings: [.text(scope)]) { statement in
                MeetingFacet(meetingId: column(statement, 0) ?? "", facet: column(statement, 1) ?? "",
                             value: column(statement, 2) ?? "", text: column(statement, 3))
            }
            result.actions = matchingMeetingActions(raw: question, rows: rows, projectRequested: !filter.include.isEmpty,
                                                     projects: result.projects, excluded: result.excluded)
        }
        return result
    }

    func actionHits(in meetings: [Meeting], limit: Int) -> [SessionFormatter.SearchHit] {
        let byID = Dictionary(meetings.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return actions.prefix(max(0, limit)).compactMap { action in
            guard let meeting = byID[action.id] else { return nil }
            return .init(meeting_id: SessionLookup.shortID(action.id), meeting_title: meeting.title,
                         match_kind: "outcome", snippet: action.text, sample: meeting.isSample ? true : nil)
        }
    }
}
