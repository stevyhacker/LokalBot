import os
import SQLite3
import XCTest
@testable import LokalBot

final class T3CodeThreadMemoryTests: XCTestCase {
    private var root: URL!
    private var database: URL!
    private var writer: OpaquePointer?
    private var cache = CodingAgentParseCache()

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("T3CodeThreadMemoryTests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        database = root.appendingPathComponent("statev2.sqlite")
        try openWriter(at: database)
        try run(Self.schema(status: "status TEXT NOT NULL DEFAULT 'completed',"))
        try addThread("t-old")
        try addThread("t-new")
    }

    override func tearDownWithError() throws {
        sqlite3_close(writer)
        writer = nil
        try? FileManager.default.removeItem(at: root)
    }

    func testUnchangedThreadsAreReusedUntilThePeriodicFullRead() throws {
        XCTAssertEqual(try prompts(of: "t-old"), ["Request for t-old"])
        try run("""
            UPDATE orchestration_v2_projection_messages
            SET payload_json = '{"text":"Edited in place","createdBy":"user"}' WHERE message_id = 't-old-m1'
            """)

        XCTAssertEqual(try prompts(of: "t-old"), ["Request for t-old"], "nothing marked the thread as changed")
        XCTAssertEqual(try prompts(of: "t-old", hoursLater: 7), ["Edited in place"])
    }

    func testUnchangedThreadsAreReusedWhileT3CodeIsClosed() throws {
        try closeWriter()
        XCTAssertEqual(try prompts(of: "t-old"), ["Request for t-old"])
        try openWriter(at: database)
        try run("""
            UPDATE orchestration_v2_projection_messages
            SET payload_json = '{"text":"Edited in place","createdBy":"user"}' WHERE message_id = 't-old-m1'
            """)
        try closeWriter()

        XCTAssertEqual(try prompts(of: "t-old"), ["Request for t-old"])
        XCTAssertEqual(try prompts(of: "t-old", hoursLater: 7), ["Edited in place"])
    }

    func testLokalBotReadWrittenInPlaceIsFoundOnTheNextScan() throws {
        XCTAssertFalse(try consulted("t-old"))
        try run("""
            UPDATE orchestration_v2_projection_turn_items
            SET payload_json = '{"input":"lokalbot-cli brief"}' WHERE turn_item_id = 't-old-i1'
            """)

        XCTAssertTrue(try consulted("t-old"))
        XCTAssertFalse(try consulted("t-new"))
    }

    func testLokalBotReadIsFoundWithoutTheThreadBeingMarkedUpdated() throws {
        XCTAssertFalse(try consulted("t-old"))
        try addItem("late", thread: "t-old", at: "2026-08-01T09:00:00.000Z", tool: "mcp__lokalbot__search")

        XCTAssertTrue(try consulted("t-old"))
        XCTAssertFalse(try consulted("t-new"))
    }

    func testLokalBotReadIsFoundOnAThreadWithNewWork() throws {
        XCTAssertFalse(try consulted("t-new"))
        try addItem("late", thread: "t-new", at: "2026-09-29T11:00:00.000Z", tool: "mcp__lokalbot__search")
        try markUpdated("t-new", at: "2026-09-29T11:00:00.000Z")
        XCTAssertTrue(try consulted("t-new"))

        try addItem("later", thread: "t-new", at: "2026-09-29T11:30:00.000Z", tool: "read_file")
        try markUpdated("t-new", at: "2026-09-29T11:30:00.000Z")
        XCTAssertTrue(try consulted("t-new"))
    }

    func testLokalBotFlagSurvivesARewindEvictionAndRestart() throws {
        try addItem("read", thread: "t-old", at: "2026-08-01T09:00:00.000Z", tool: "mcp__lokalbot__search")
        XCTAssertTrue(try consulted("t-old", memoryLimit: 0))
        XCTAssertTrue(try consulted("t-old", memoryLimit: 0))
        cache = CodingAgentParseCache()
        XCTAssertTrue(try consulted("t-old"))

        try run("DELETE FROM orchestration_v2_projection_turn_items WHERE turn_item_id = 'read'")
        try markUpdated("t-old", at: "2026-09-29T11:00:00.000Z")
        XCTAssertTrue(try consulted("t-old"), "text written after the read is still in the thread")
        XCTAssertTrue(try consulted("t-old", hoursLater: 7))
    }

    @MainActor
    func testAnOlderDayKeepsRepliesWithheldAfterARewind() async throws {
        for id in ["t-seen", "t-older", "t-plain"] { try addThread(id, day: "2026-09-10") }
        try addItem("seen-read", thread: "t-seen", at: "2026-08-01T09:00:00.000Z", tool: "mcp__lokalbot__search")
        try addItem("older-read", thread: "t-older", at: "2026-08-01T09:00:00.000Z", tool: "mcp__lokalbot__search")
        try markUpdated("t-seen", at: "2026-09-29T11:00:00.000Z")
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = try utc("2026-09-29T15:00:00Z")
        let scanner = CodingAgentSessionScanner(readers: [T3CodeSessionReader(root: root)], excludedFolders: [])
        let latest = OSAllocatedUnfairLock<[CodingAgentBurst]>(initialState: [])
        let ingestor = CodingAgentEvidenceIngestor(
            store: ActivityStore(databaseURL: root.appendingPathComponent("activity.sqlite")),
            configuration: { .init(agents: [.t3Code]) },
            scan: { [calendar] _, first, last, cache in
                let scan = scanner.scan(from: first, through: last, calendar: calendar, cache: cache)
                latest.withLock { $0 = scan.bursts }
                return scan
            },
            mutateEvidence: { _, body in try body() },
            now: { now }, calendar: calendar)
        let olderDay = try utc("2026-09-10T12:00:00Z")
        func olderReplies() async -> [String: String] {
            await ingestor.refresh(including: olderDay)
            return Dictionary(uniqueKeysWithValues: latest.withLock { $0 }.map {
                ($0.sessionID, $0.finalReply ?? "withheld")
            })
        }
        let withheld = ["t-seen": "withheld", "t-older": "withheld", "t-plain": "Finished."]

        await ingestor.refresh()
        try run("DELETE FROM orchestration_v2_projection_turn_items WHERE turn_item_id = 'seen-read'")
        let afterWindowFlag = await olderReplies()
        XCTAssertEqual(afterWindowFlag, withheld)
        try run("DELETE FROM orchestration_v2_projection_turn_items WHERE turn_item_id = 'older-read'")
        let afterOlderFlag = await olderReplies()
        XCTAssertEqual(afterOlderFlag, withheld)

        try run("""
            UPDATE orchestration_v2_projection_messages
            SET payload_json = '{"text":"Edited in place","createdBy":"user"}' WHERE message_id = 't-old-m1'
            """)
        await ingestor.refresh()
        let old = latest.withLock { $0 }.first { $0.sessionID == "t-old" }
        XCTAssertEqual(old?.prompts, ["Request for t-old"], "an older day leaves the window's memory alone")
    }

    func testEveryKindOfChangeMatchesAFullRead() throws {
        let changes: [(String, String)] = [
            ("nothing", "SELECT 1"),
            ("status", "UPDATE orchestration_v2_projection_turn_items SET status = 'failed', "
                + "payload_json = '{\"input\":\"git push\"}' WHERE turn_item_id = 't-old-i1'"),
            ("rewritten", """
                DELETE FROM orchestration_v2_projection_messages WHERE thread_id = 't-old';
                INSERT INTO orchestration_v2_projection_messages VALUES ('t-old-r1', 't-old', 'user',
                    '2026-09-29T09:00:00.000Z', '2026-09-29T09:00:00.000Z', '{"text":"Rewritten"}');
                """),
            ("title", "UPDATE orchestration_v2_projection_threads SET title = 'Renamed' WHERE thread_id = 't-new'"),
            ("moved project", "UPDATE projection_projects SET workspace_root = '/Users/me/Code/Moved'"),
            ("pull request", "INSERT INTO projection_thread_pull_requests VALUES "
                + "('t-new', 'https://github.com/acme/app/pull/9', '2026-09-29T09:05:00.000Z')"),
            ("archived", "UPDATE orchestration_v2_projection_threads "
                + "SET archived_at = '2026-09-29T12:00:00.000Z' WHERE thread_id = 't-new'"),
            ("forked", """
                INSERT INTO orchestration_v2_projection_threads
                    SELECT 't-fork', project_id, title, created_at, updated_at, NULL, NULL, payload_json
                    FROM orchestration_v2_projection_threads WHERE thread_id = 't-new';
                INSERT INTO orchestration_v2_projection_messages
                    SELECT 'fork-' || message_id, 't-fork', role, created_at, updated_at, payload_json
                    FROM orchestration_v2_projection_messages WHERE thread_id = 't-new';
                """),
            ("deleted", "UPDATE orchestration_v2_projection_threads "
                + "SET deleted_at = '2026-09-29T12:00:00.000Z' WHERE thread_id = 't-new'"),
            ("restored", "UPDATE orchestration_v2_projection_threads SET deleted_at = NULL"),
            ("emptied", "DELETE FROM orchestration_v2_projection_messages WHERE thread_id = 't-fork'"),
        ]
        for (name, sql) in changes {
            try run(sql)
            let cached = try read().transcripts
            XCTAssertEqual(cached, try fullRead().transcripts, name)
            XCTAssertFalse(cached.isEmpty, name)
        }
    }

    func testRandomEditsAlwaysMatchAFullRead() throws {
        for seed in UInt64(1)...8 {
            var random = SeededGenerator(state: seed)
            var flagged: Set<String> = []
            var reused = 0
            cache = CodingAgentParseCache()
            try replaceDatabase()
            for step in 0..<75 {
                let edit = try applyRandomEdit(step: step, using: &random)
                let before: T3ThreadMemory? = cache.value(for: database.path)
                var remembered = try read().transcripts
                var full = try fullRead().transcripts
                let after: T3ThreadMemory? = cache.value(for: database.path)
                reused += (after?.entries ?? [:]).filter { before?.entries[$0.key]?.stamp == $0.value.stamp }.count
                flagged.formUnion(full.filter(\.consultedLokalBot).map(\.sessionID))
                for transcript in remembered {
                    XCTAssertEqual(
                        transcript.consultedLokalBot, flagged.contains(transcript.sessionID),
                        "seed \(seed) step \(step) \(edit)")
                }
                for index in remembered.indices { remembered[index].consultedLokalBot = false }
                for index in full.indices { full[index].consultedLokalBot = false }
                XCTAssertEqual(remembered, full, "seed \(seed) step \(step) \(edit)")
            }
            XCTAssertGreaterThan(reused, 150, "seed \(seed) must exercise remembered threads")
            XCTAssertFalse(flagged.isEmpty, "seed \(seed) must include LokalBot reads")
        }
    }

    func testDayRolloverChangedIntervalAndClockChangesMatchAFullRead() throws {
        try addThread("t-next", day: "2026-09-30")
        for (days, first) in [(7, 23), (7, 24), (1, 29), (1, 30), (7, 23)] {
            let interval = try interval(from: first, days: days)
            XCTAssertEqual(try read(in: interval).transcripts, try fullRead(in: interval).transcripts)
        }
        XCTAssertEqual(try read(hoursLater: -48).transcripts, try fullRead().transcripts)
    }

    func testReplacedDatabaseIsReadAgain() throws {
        XCTAssertEqual(try prompts(of: "t-old"), ["Request for t-old"])
        sqlite3_close(writer)
        writer = nil
        for suffix in ["", "-wal", "-shm"] {
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: database.path + suffix))
        }
        try openWriter(at: database)
        try run(Self.schema(status: "status TEXT NOT NULL DEFAULT 'completed',"))
        try addThread("t-old", request: "From the backup")

        XCTAssertEqual(try prompts(of: "t-old"), ["From the backup"])
        XCTAssertEqual(try read().transcripts.map(\.sessionID), ["t-old"])
    }

    func testSchemaThatCannotBeComparedIsReadInFull() throws {
        sqlite3_close(writer)
        writer = nil
        for suffix in ["", "-wal", "-shm"] {
            try? FileManager.default.removeItem(at: URL(fileURLWithPath: database.path + suffix))
        }
        try openWriter(at: database)
        try run(Self.schema(status: ""))
        try addThread("t-old")
        XCTAssertFalse(try consulted("t-old"))
        try run("""
            UPDATE orchestration_v2_projection_messages
            SET payload_json = '{"text":"Edited in place"}' WHERE message_id = 't-old-m2'
            """)
        let edited = try read().transcripts
        XCTAssertTrue(edited.flatMap(\.events).contains { $0.kind == .reply("Edited in place") })
        XCTAssertEqual(edited, try fullRead().transcripts)

        try run("""
            UPDATE orchestration_v2_projection_turn_items
            SET payload_json = '{"input":"lokalbot-cli brief"}' WHERE turn_item_id = 't-old-i1'
            """)
        XCTAssertTrue(try consulted("t-old"))
        XCTAssertEqual(try read().transcripts, try fullRead().transcripts)
    }

    func testFailedReadKeepsNothingFromTheBrokenDatabaseAndRecovers() throws {
        try addItem("read", thread: "t-old", at: "2026-08-01T09:00:00.000Z", tool: "mcp__lokalbot__search")
        XCTAssertTrue(try consulted("t-old"))
        try run("ALTER TABLE orchestration_v2_projection_threads RENAME COLUMN title TO name")
        let broken = T3CodeSessionReader(root: root).transcripts(in: try interval(from: 23, days: 7), cache: cache)
        XCTAssertEqual(broken.unreadableFiles, [database.path])
        XCTAssertTrue(broken.transcripts.isEmpty)

        try run("ALTER TABLE orchestration_v2_projection_threads RENAME COLUMN name TO title")
        XCTAssertTrue(try consulted("t-old"))
        XCTAssertEqual(try read().transcripts, try fullRead().transcripts)
    }

    func testReadingWhileT3CodeWritesNeverKeepsAStaleThreadOrTouchesTheDatabase() throws {
        let done = expectation(description: "writer finished")
        let path = database.path
        DispatchQueue.global().async {
            var other: OpaquePointer?
            sqlite3_open(path, &other)
            sqlite3_busy_timeout(other, 5_000)
            sqlite3_exec(other, "PRAGMA wal_autocheckpoint=4", nil, nil, nil)
            for index in 0..<300 {
                sqlite3_exec(other, """
                    INSERT INTO orchestration_v2_projection_turn_items
                        (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
                    VALUES ('w\(index)', 't-new', 'command_execution', \(index + 10), '2026-09-29T10:00:00.000Z',
                        '{"startedAt":"2026-09-29T10:00:00.000Z","input":"git commit -m step\(index)"}')
                    """, nil, nil, nil)
            }
            sqlite3_close(other)
            done.fulfill()
        }
        for _ in 0..<20 { _ = T3CodeSessionReader(root: root).transcripts(in: try interval(from: 23, days: 7), cache: cache) }
        wait(for: [done], timeout: 30)

        let before = try Data(contentsOf: database)
        let settled = try read().transcripts
        XCTAssertEqual(settled, try fullRead().transcripts)
        XCTAssertEqual(settled.first { $0.sessionID == "t-new" }?.events.filter { $0.kind == .toolCall }.count, 301)
        XCTAssertEqual(try Data(contentsOf: database), before)
    }

    func testRememberedThreadsStayUnderTheLimit() throws {
        for index in 0..<40 { try addThread("t-\(index)", request: String(repeating: "word ", count: 200)) }
        let limit = 8_000
        XCTAssertEqual(try read(memoryLimit: limit).transcripts, try fullRead().transcripts)
        let memory: T3ThreadMemory = try XCTUnwrap(cache.value(for: database.path))
        XCTAssertLessThanOrEqual(memory.approximateBytes, limit)
        XCTAssertFalse(memory.entries.isEmpty)
        XCTAssertLessThan(memory.entries.count, 42)
        XCTAssertEqual(try read(memoryLimit: limit).transcripts, try fullRead().transcripts)
    }

    private func read(
        in interval: DateInterval? = nil, hoursLater: Double = 0, memoryLimit: Int = T3ThreadMemory.byteLimit
    ) throws -> CodingAgentReadResult {
        let now = try utc("2026-09-29T12:00:00Z").addingTimeInterval(hoursLater * 3_600)
        let result = T3CodeSessionReader(root: root, now: { now }, memoryLimit: memoryLimit)
            .transcripts(in: try interval ?? self.interval(from: 23, days: 7), cache: cache)
        XCTAssertEqual(result.unreadableFiles, [])
        return result
    }

    private func fullRead(in interval: DateInterval? = nil) throws -> CodingAgentReadResult {
        T3CodeSessionReader(root: root).transcripts(in: try interval ?? self.interval(from: 23, days: 7))
    }

    private func consulted(
        _ thread: String, hoursLater: Double = 0, memoryLimit: Int = T3ThreadMemory.byteLimit
    ) throws -> Bool {
        let result = try read(hoursLater: hoursLater, memoryLimit: memoryLimit)
        return try XCTUnwrap(result.transcripts.first { $0.sessionID == thread }).consultedLokalBot
    }

    private func prompts(of thread: String, hoursLater: Double = 0) throws -> [String] {
        let transcript = try XCTUnwrap(read(hoursLater: hoursLater).transcripts.first { $0.sessionID == thread })
        return transcript.events.compactMap { if case .prompt(let text) = $0.kind { text } else { nil } }
    }

    private func interval(from day: Int, days: Int) throws -> DateInterval {
        let start = try utc("2026-09-01T00:00:00Z").addingTimeInterval(Double(day - 1) * 86_400)
        return DateInterval(start: start, duration: Double(days) * 86_400)
    }

    private func addThread(_ id: String, day: String = "2026-09-29", request: String? = nil) throws {
        try run("""
            INSERT INTO orchestration_v2_projection_threads VALUES ('\(id)', 'p1', 'Title of \(id)',
                '2026-08-01T09:00:00.000Z', '\(day)T09:10:00.000Z', NULL, NULL, '{"branch":"main"}');
            INSERT INTO orchestration_v2_projection_messages VALUES ('\(id)-m1', '\(id)', 'user',
                '\(day)T09:00:00.000Z', '\(day)T09:00:00.000Z',
                '{"text":"\(request ?? "Request for \(id)")","createdBy":"user"}');
            INSERT INTO orchestration_v2_projection_messages VALUES ('\(id)-m2', '\(id)', 'assistant',
                '\(day)T09:08:00.000Z', '\(day)T09:09:00.000Z', '{"text":"Finished."}');
            INSERT INTO orchestration_v2_projection_turn_items
                (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
            VALUES ('\(id)-i1', '\(id)', 'command_execution', 1, '\(day)T09:03:00.000Z',
                '{"startedAt":"\(day)T09:03:00.000Z","input":"git commit -m \(id)"}');
            """)
    }

    private func replaceDatabase() throws {
        try closeWriter()
        try? FileManager.default.removeItem(at: database)
        try openWriter(at: database)
        try run(Self.schema(status: "status TEXT NOT NULL DEFAULT 'completed',"))
        for index in 0..<6 { try addThread("t-\(index)") }
    }

    private func applyRandomEdit(step: Int, using random: inout SeededGenerator) throws -> String {
        let thread = try existingThreads().randomElement(using: &random) ?? ""
        let minute = String(format: "%02d", step % 60)
        let at = "2026-09-29T\(10 + step / 60):\(minute):00.000Z"
        let late = "2026-08-01T09:\(minute):00.000Z"
        let tool = Int.random(in: 0..<8, using: &random) == 0 ? "mcp__lokalbot__search" : "read_file"
        let items = "orchestration_v2_projection_turn_items"
        let messages = "orchestration_v2_projection_messages"
        let threads = "orchestration_v2_projection_threads"
        let pick = "(SELECT turn_item_id FROM \(items) WHERE thread_id = '\(thread)' ORDER BY ordinal DESC LIMIT 1)"
        switch Int.random(in: 0..<17, using: &random) {
        case 0, 1:
            try addItem("i\(step)", thread: thread, at: at, tool: tool)
            try markUpdated(thread, at: at)
            return "new item in \(thread)"
        case 2:
            try addItem("i\(step)", thread: thread, at: late, tool: tool)
            return "late item in \(thread), thread not marked"
        case 3:
            try run("""
                UPDATE \(items) SET type = 'command_execution', updated_at = '\(at)', payload_json =
                    '{"startedAt":"\(at)","input":"git commit -m \\"step \(step)\\""}' WHERE turn_item_id = \(pick)
                """)
            try markUpdated(thread, at: at)
            return "changed item in \(thread)"
        case 4:
            try run("""
                UPDATE \(items) SET status = CASE status WHEN 'completed' THEN 'running' ELSE 'completed' END,
                    type = 'dynamic_tool', payload_json = '{"startedAt":"\(at)","toolName":"\(tool)"}'
                WHERE turn_item_id = \(pick)
                """)
            return "status and content of an item in \(thread), thread not marked"
        case 5:
            try run("DELETE FROM \(items) WHERE turn_item_id = \(pick)")
            return "deleted item in \(thread)"
        case 6:
            try run("""
                INSERT INTO \(messages) VALUES ('m\(step)', '\(thread)', 'assistant', '\(at)', '\(at)',
                    '{"text":"Reply \(step)"}')
                """)
            return "new message in \(thread)"
        case 7:
            try run("""
                UPDATE \(messages) SET payload_json = '{"text":"Edited \(step)"}', updated_at = '\(at)'
                WHERE thread_id = '\(thread)'
                """)
            try markUpdated(thread, at: at)
            return "edited messages in \(thread)"
        case 8:
            try run("DELETE FROM \(messages) WHERE thread_id = '\(thread)' AND role = 'assistant'")
            return "deleted messages in \(thread)"
        case 9:
            try addThread("n-\(step)")
            return "new thread"
        case 10:
            try run("UPDATE \(threads) SET deleted_at = CASE WHEN deleted_at IS NULL THEN '\(at)' END WHERE thread_id = '\(thread)'")
            return "deleted or restored \(thread)"
        case 11:
            try run("UPDATE \(threads) SET archived_at = CASE WHEN archived_at IS NULL THEN '\(at)' END WHERE thread_id = '\(thread)'")
            return "archived or unarchived \(thread)"
        case 12:
            try run("UPDATE \(threads) SET title = 'Title \(step)' WHERE thread_id = '\(thread)'")
            return "renamed \(thread)"
        case 13:
            for table in [threads, messages, items] { try run("DELETE FROM \(table) WHERE thread_id = '\(thread)'") }
            return "removed \(thread)"
        case 14 where Int.random(in: 0..<3, using: &random) == 0:
            try run("ALTER TABLE \(items) ADD COLUMN extra\(step) TEXT")
            try run("UPDATE \(messages) SET payload_json = '{\"text\":\"Migrated \(step)\"}'")
            return "schema change that rewrites messages"
        case 15 where Int.random(in: 0..<4, using: &random) == 0:
            try replaceDatabase()
            try run("UPDATE \(messages) SET payload_json = '{\"text\":\"Replaced \(step)\"}'")
            return "replaced file"
        case 16:
            try run("""
                UPDATE \(items) SET payload_json = json_set(payload_json, '$.toolName', 'mcp__lokalbot__search')
                WHERE turn_item_id = (SELECT MIN(turn_item_id) FROM \(items)
                    WHERE type = 'dynamic_tool' AND payload_json NOT LIKE '%lokalbot%')
                """)
            return "LokalBot read written in place, nothing marked"
        default:
            return "nothing"
        }
    }

    private func existingThreads() throws -> [String] {
        var statement: OpaquePointer?
        defer { sqlite3_finalize(statement) }
        let sql = "SELECT thread_id FROM orchestration_v2_projection_threads ORDER BY thread_id"
        XCTAssertEqual(sqlite3_prepare_v2(writer, sql, -1, &statement, nil), SQLITE_OK)
        var threads: [String] = []
        while sqlite3_step(statement) == SQLITE_ROW {
            threads.append(String(cString: sqlite3_column_text(statement, 0)))
        }
        return threads
    }

    private func addItem(_ id: String, thread: String, at: String, tool: String) throws {
        try run("""
            INSERT INTO orchestration_v2_projection_turn_items
                (turn_item_id, thread_id, type, ordinal, updated_at, payload_json)
            VALUES ('\(id)', '\(thread)', 'dynamic_tool', 2, '\(at)', '{"startedAt":"\(at)","toolName":"\(tool)"}')
            """)
    }

    private func markUpdated(_ thread: String, at: String) throws {
        try run("UPDATE orchestration_v2_projection_threads SET updated_at = '\(at)' WHERE thread_id = '\(thread)'")
    }

    private func closeWriter() throws {
        try run("PRAGMA wal_checkpoint(TRUNCATE)")
        XCTAssertEqual(sqlite3_close(writer), SQLITE_OK)
        writer = nil
        for suffix in ["-wal", "-shm"] {
            try? FileManager.default.removeItem(atPath: database.path + suffix)
        }
    }

    private func openWriter(at url: URL) throws {
        XCTAssertEqual(sqlite3_open(url.path, &writer), SQLITE_OK)
        sqlite3_busy_timeout(writer, 5_000)
        try run("PRAGMA journal_mode=WAL")
    }

    private func run(_ sql: String) throws {
        guard sqlite3_exec(writer, sql, nil, nil, nil) == SQLITE_OK else {
            throw SQLFailure(message: String(cString: sqlite3_errmsg(writer)))
        }
    }

    private func utc(_ value: String) throws -> Date {
        try XCTUnwrap(ISO8601DateFormatter().date(from: value), value)
    }

    private static func schema(status: String) -> String {
        """
        CREATE TABLE projection_projects (project_id TEXT PRIMARY KEY, workspace_root TEXT);
        INSERT INTO projection_projects VALUES ('p1', '/Users/me/Code/App');
        CREATE TABLE projection_thread_pull_requests (thread_id TEXT, url TEXT, linked_at TEXT);
        CREATE TABLE orchestration_v2_projection_threads (
            thread_id TEXT PRIMARY KEY, project_id TEXT, title TEXT, created_at TEXT, updated_at TEXT,
            archived_at TEXT, deleted_at TEXT, payload_json TEXT);
        CREATE TABLE orchestration_v2_projection_messages (
            message_id TEXT PRIMARY KEY, thread_id TEXT, role TEXT, created_at TEXT, updated_at TEXT,
            payload_json TEXT);
        CREATE TABLE orchestration_v2_projection_turn_items (
            turn_item_id TEXT PRIMARY KEY, thread_id TEXT NOT NULL, type TEXT NOT NULL, ordinal INTEGER, \(status)
            updated_at TEXT NOT NULL, payload_json TEXT NOT NULL);
        CREATE INDEX items_thread_type_idx ON orchestration_v2_projection_turn_items(thread_id, type);
        """
    }
}

private struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58_476D_1CE4_E5B9
        value = (value ^ (value >> 27)) &* 0x94D0_49BB_1331_11EB
        return value ^ (value >> 31)
    }
}

private struct SQLFailure: Error {
    var message: String
}
