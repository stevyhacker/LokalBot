import SQLite3
import XCTest
@testable import LokalBot

@MainActor
final class MeetingContentLookupTests: XCTestCase {
    private var root: URL!
    private var url: URL { root.appendingPathComponent("lokalbotv3.sqlite") }

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("content-lookup-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    private static let liveCondition = """
        NOT EXISTS (SELECT 1 FROM deleted_meetings AS deleted WHERE deleted.meeting_id = docs.meeting_id)
        """

    private static let queries = [
        "a", "p", "pri", "pricing", "pricing plan", "plan pricing", "pricing pla", "PRICING", "missing",
        "čet", "cet", "četvrtak", "Četvrtak sastanak", "ponuda", "četvrtak ponuda", "понуда", "пон", "Састанак понуда",
        "café", "cafe", "cafe\u{301}", "naïve", "\"pricing\"", "\"pricing plan\"", "pricing\"", "\"", "\"\"",
        "pricing AND plan", "pricing OR plan", "NOT pricing", "NEAR(pricing plan)", "text:pricing", "-pricing",
        "pric*", "*", "^pricing", "(pricing", "pricing)", "50%", "%", "_", "a_b", "\\", "'", "pricing'; --",
        "", " ", "\n\t", "。", "、", "对比度", "三台设备", "logo", "ogo", "logo 对比度", "メモ", "・", "회의",
        "pricing 对比度", String(repeating: "pricing ", count: 400), String(repeating: "x", count: 20_000),
        String(repeating: "对比度", count: 500),
    ]

    private static let texts = [
        "Pricing plan for the spring launch", "The plan changes pricing", "A separate topic, 50% done",
        "Sastanak je u četvrtak, ponuda ide sutra", "Cetvrtak bez kvačica", "Састанак о понуди: понуда је спремна",
        "Café naïve résumé", "cafe\u{301} decomposed", "pricing AND plan NEAR(topic)", "a_b path\\name isn't here",
        "深色模式下设置页面有几行字对比度太低", "比如logo再大一点", "回归测试我们在三台设备上都跑完了", "メモ・リスト", "회의 요약",
        String(repeating: "long summary about pricing ", count: 2_000),
    ]

    private func addDocument(_ text: String, meeting: String, to database: SQLiteDatabase, mapped: String?) {
        XCTAssertTrue(database.run(
            "INSERT INTO docs (text, meeting_id, kind, start, speaker) VALUES (?1, ?2, 'segment', 0.0, 'Me')",
            bind: [text, meeting]))
        guard let mapped else { return }
        XCTAssertTrue(database.run("INSERT INTO search_document_rows (doc_rowid, meeting_id) VALUES (?1, ?2)",
                                   bind: [database.lastInsertRowID(), mapped]))
    }

    private func fullTextAnswer(_ query: String, in database: SQLiteDatabase) -> Set<UUID> {
        func ids(_ sql: String, _ values: [Any]) -> Set<UUID> {
            Set(database.query(sql, bind: values) { statement in
                sqlite3_column_text(statement, 0).flatMap { UUID(uuidString: String(cString: $0)) }
            })
        }
        func substring(cjkRowsOnly: Bool) -> Set<UUID> {
            let terms = SearchIndex.substringTerms(query, matchAll: true, dropStopWords: false)
            guard !terms.isEmpty else { return [] }
            var values: [Any] = terms.map { CJKSearch.likePattern(for: $0) }
            var conditions = values.indices.map { "text LIKE ?\($0 + 1) \(CJKSearch.likeEscapeClause)" }
            if cjkRowsOnly {
                values.append(CJKSearch.rowGlobPattern)
                conditions.append("text GLOB ?\(values.count)")
            }
            conditions.append(Self.liveCondition)
            return ids("SELECT DISTINCT meeting_id FROM docs WHERE \(conditions.joined(separator: " AND "))", values)
        }
        if CJKSearch.containsCJK(query) { return substring(cjkRowsOnly: false) }
        guard let match = SearchIndex.ftsQuery(from: query) else { return [] }
        let found = ids("SELECT DISTINCT meeting_id FROM docs WHERE docs MATCH ?1 AND \(Self.liveCondition)", [match])
        return found.isEmpty ? substring(cjkRowsOnly: true) : found
    }

    func testEveryQueryFindsTheMeetingsStoredWithTheTextWhateverTheRowMappingSays() throws {
        let index = SearchIndex(databaseURL: url)
        let database = try XCTUnwrap(SQLiteDatabase(url: url))
        let meetings = (0..<12).map { _ in UUID().uuidString }
        for (row, text) in (Self.texts + Self.texts.reversed() + Self.texts).enumerated() {
            let owner = meetings[row % meetings.count]
            let mapped: String? = switch row % 3 {
            case 0: owner
            case 1: nil
            default: meetings[(row + 1) % meetings.count]
            }
            addDocument(text, meeting: owner, to: database, mapped: mapped)
        }
        addDocument("pricing without a meeting", meeting: "", to: database, mapped: nil)
        for id in meetings.prefix(2) {
            XCTAssertTrue(database.run("INSERT INTO deleted_meetings (meeting_id, deleted_at) VALUES (?1, 1.0)",
                                       bind: [id]))
        }

        var answered = 0
        for query in Self.queries {
            let expected = fullTextAnswer(query, in: database)
            XCTAssertEqual(index.matchingMeetingIDs(query), expected, String(query.prefix(40)))
            XCTAssertTrue(expected.isDisjoint(with: meetings.prefix(2).compactMap(UUID.init(uuidString:))))
            answered += expected.isEmpty ? 0 : 1
        }
        XCTAssertGreaterThan(answered, 30)
    }

    func testDeletionAndRewritesAreSeenByTheNextLookup() throws {
        let index = SearchIndex(databaseURL: url)
        let writer = try XCTUnwrap(SQLiteDatabase(url: url))
        let kept = UUID(), removed = UUID(), marked = UUID()
        for id in [kept, removed, marked] {
            addDocument("pricing 对比度", meeting: id.uuidString, to: writer, mapped: id.uuidString)
        }
        XCTAssertEqual(index.matchingMeetingIDs("pricing"), [kept, removed, marked])

        XCTAssertTrue(index.remove(removed))
        XCTAssertTrue(writer.run("INSERT INTO deleted_meetings (meeting_id, deleted_at) VALUES (?1, 1.0)",
                                 bind: [marked.uuidString]))
        for query in ["pricing", "对比度"] {
            XCTAssertEqual(index.matchingMeetingIDs(query), [kept], query)
        }

        try writer.withTransaction {
            try writer.runChecked("DELETE FROM docs")
            XCTAssertEqual(index.matchingMeetingIDs("pricing"), [kept], "an unfinished rebuild is not visible")
        }
        XCTAssertEqual(index.matchingMeetingIDs("pricing"), [])
    }

    private func plan(_ sql: String, _ values: [Any], in database: SQLiteDatabase) throws -> [String] {
        try database.queryChecked("EXPLAIN QUERY PLAN \(sql)", bind: values) { statement in
            sqlite3_column_text(statement, 3).map { String(cString: $0) }
        }
    }

    private func assertSubstringLookupIsOnePass(in database: SQLiteDatabase) throws {
        let steps = try plan(SearchIndex.substringMeetingIDsSQL(conditions: ["text LIKE ?1", Self.liveCondition]),
                             ["%a%"], in: database)
        XCTAssertEqual(steps.filter { $0.hasPrefix("SCAN") }, ["SCAN docs_content"], "\(steps)")
    }

    func testLookupsReadStoredRowsDirectlyWithAndWithoutPlannerStatistics() throws {
        let index = SearchIndex(databaseURL: url)
        let database = try XCTUnwrap(SQLiteDatabase(url: url))
        for text in Self.texts { addDocument(text, meeting: UUID().uuidString, to: database, mapped: nil) }
        XCTAssertFalse(index.matchingMeetingIDs("pricing").isEmpty)

        let match = "\"a\" *"
        for analyzed in [false, true] {
            if analyzed { XCTAssertTrue(database.exec("ANALYZE")) }
            XCTAssertEqual(database.hasRow("SELECT 1 FROM sqlite_master WHERE name = 'sqlite_stat1'"), analyzed)
            let steps = try plan(SearchIndex.matchingMeetingIDsSQL(for: match, in: database), [match], in: database)
            XCTAssertTrue(steps.contains("SEARCH stored USING INTEGER PRIMARY KEY (rowid=?)"), "\(steps)")
            try assertSubstringLookupIsOnePass(in: database)
        }
    }

    func testStaleStatisticsNeverScanTheStoredRowsForEveryMatch() throws {
        let writer = SearchIndex(databaseURL: url)
        var meetings: Set<UUID> = [UUID()]
        do {
            let database = try XCTUnwrap(SQLiteDatabase(url: url))
            addDocument("pricing 对比度", meeting: try XCTUnwrap(meetings.first).uuidString, to: database, mapped: nil)
            XCTAssertTrue(database.exec("ANALYZE"))
            for _ in 0..<500 {
                let id = UUID()
                meetings.insert(id)
                addDocument("pricing 对比度", meeting: id.uuidString, to: database, mapped: nil)
            }
        }
        XCTAssertEqual(writer.matchingMeetingIDs("pricing"), meetings)

        let match = "\"pricing\" *"
        for readOnly in [false, true] {
            let reopened = try XCTUnwrap(SQLiteDatabase(url: url, readOnly: readOnly))
            let steps = try plan(SearchIndex.matchingMeetingIDsSQL(for: match, in: reopened), [match], in: reopened)
            XCTAssertEqual(steps.filter { $0.hasPrefix("SCAN") && !$0.contains("VIRTUAL TABLE") && $0 != "SCAN matched" },
                           [], "\(steps)")
            try assertSubstringLookupIsOnePass(in: reopened)
            let index = SearchIndex(databaseURL: url, readOnly: readOnly)
            for query in ["pricing", "对比度"] {
                XCTAssertEqual(index.matchingMeetingIDs(query), meetings, query)
            }
        }
    }
}
