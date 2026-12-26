import SQLite3
import XCTest
@testable import LokalBot

@MainActor
final class OCRLookupTests: XCTestCase {
    private static let scannedPendingSQL = """
        SELECT CAST(ocr.snapshot_id AS INTEGER), CAST(ocr.ts AS REAL), ocr.app, ocr.text
        FROM ocr_fts AS ocr
        JOIN screenshots AS shot ON shot.id = CAST(ocr.snapshot_id AS INTEGER)
        WHERE CAST(ocr.snapshot_id AS INTEGER) > 0
          AND NOT EXISTS (
              SELECT 1 FROM screen_embeddings AS embedded
              WHERE embedded.snapshot_id = CAST(ocr.snapshot_id AS INTEGER)
                AND embedded.model_id = ?1
          )
        ORDER BY CAST(ocr.ts AS REAL), CAST(ocr.snapshot_id AS INTEGER)
        LIMIT 32
        """

    private static let scannedLiveSQL = """
        SELECT ocr.text FROM ocr_fts AS ocr
        JOIN screenshots AS shot ON shot.id = CAST(ocr.snapshot_id AS INTEGER)
        WHERE CAST(ocr.snapshot_id AS INTEGER) = ?1
        LIMIT 1
        """

    private struct Library {
        let root: URL
        let url: URL
        let store: ActivityStore
        let database: SQLiteDatabase
    }

    private struct Randomness: RandomNumberGenerator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return state ^ (state >> 29)
        }
    }

    private var roots: [URL] = []

    override func tearDown() {
        for root in roots { try? FileManager.default.removeItem(at: root) }
        roots = []
        super.tearDown()
    }

    private func makeLibrary() throws -> Library {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("ocr-lookup-\(UUID())")
        roots.append(root)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let url = root.appendingPathComponent("library.sqlite")
        let store = ActivityStore(databaseURL: url)
        _ = makeIndex(url: url, root: root) { texts in texts.map { _ in [1, 0] } }
        let database = try XCTUnwrap(SQLiteDatabase(url: url))
        try database.execute("""
            CREATE TABLE screen_image_embeddings (
                snapshot_id INTEGER PRIMARY KEY, vec BLOB NOT NULL, model_id TEXT NOT NULL DEFAULT '');
            """)
        return Library(root: root, url: url, store: store, database: database)
    }

    private func makeIndex(url: URL, root: URL,
                           embed: @escaping ([String]) throws -> [[Float]]) -> EmbeddingIndex {
        EmbeddingIndex(databaseURL: url, storage: StorageManager(rootURL: root),
                       embedder: { texts, _, _ in try embed(texts) })
    }

    private func fillRandomly(_ library: Library, seed: UInt64) throws {
        var random = Randomness(state: seed)
        let database = library.database
        try database.withTransaction {
            try database.execute("DROP TABLE ocr_metadata")
            for id in 1...60 where Int.random(in: 0..<8, using: &random) > 0 {
                try database.runChecked(
                    "INSERT INTO screenshots (id, ts, path, app) VALUES (?1, ?2, '', 'App')",
                    bind: [id, Double(Int.random(in: 0..<20, using: &random))])
                if Int.random(in: 0..<4, using: &random) == 0 {
                    let model = Bool.random(using: &random) ? EmbeddingIndex.indexVersion : "older"
                    try insertVector(id, model: model, database)
                }
                if Int.random(in: 0..<9, using: &random) == 0 {
                    try database.runChecked(
                        "INSERT INTO screen_bookmarks (snapshot_id, created_at) VALUES (?1, 1)", bind: [id])
                }
            }
            for row in 1...90 {
                let id = Int.random(in: -1...66, using: &random)
                let snapshot: Any = switch Int.random(in: 0..<8, using: &random) {
                case 0: "\(id)"
                case 1: "\(id)x"
                case 2: "none"
                default: id
                }
                let time = Double(Int.random(in: 0..<20, using: &random)) + 0.25
                let stored: Any = Bool.random(using: &random) ? time : "\(time)"
                try insertText("text \(row)", snapshot: snapshot, ts: stored,
                               rowID: row * 3 % 97, database)
            }
        }
        _ = ActivityStore(databaseURL: library.url)
    }

    private func insertVector(_ id: Int, model: String, _ database: SQLiteDatabase) throws {
        try database.runChecked("""
            INSERT INTO screen_embeddings (snapshot_id, ts, app, text, vec, model_id)
            VALUES (?1, 1, 'App', 'vector', ?2, ?3)
            """, bind: [id, Data([0]), model])
    }

    private func insertText(_ text: String, snapshot: Any, ts: Any, rowID: Int,
                            _ database: SQLiteDatabase) throws {
        try database.runChecked("""
            INSERT INTO ocr_fts (rowid, text, window_title, ts, app, text_source, snapshot_id)
            VALUES (?1, ?2, '', ?3, 'App', 'ocr', ?4)
            """, bind: [rowID, text, ts, snapshot])
    }

    private func rows(_ sql: String, _ bindings: [Any] = [], in database: SQLiteDatabase) throws -> [String] {
        try database.queryChecked(sql, bind: bindings) { statement in
            (0..<sqlite3_column_count(statement)).map { column in
                sqlite3_column_text(statement, column).map { String(cString: $0) } ?? "NULL"
            }.joined(separator: "|")
        }
    }

    private func contents(of database: SQLiteDatabase) throws -> [[String]] {
        try [
            "SELECT rowid, text, snapshot_id FROM ocr_fts ORDER BY rowid",
            "SELECT rowid, snapshot_id, ts FROM ocr_metadata ORDER BY rowid",
            "SELECT snapshot_id, model_id FROM screen_embeddings ORDER BY 1",
            "SELECT snapshot_id FROM screen_image_embeddings ORDER BY 1",
            "SELECT snapshot_id FROM screen_bookmarks ORDER BY 1",
            "SELECT id FROM screenshots ORDER BY 1",
        ].map { try rows($0, in: database) }
    }

    func testIndexedLookupsReturnTheScannedRowsInTheSameOrder() throws {
        var compared = 0
        for seed in 1...40 {
            let library = try makeLibrary()
            try fillRandomly(library, seed: UInt64(seed))
            let bindings: [Any] = [EmbeddingIndex.indexVersion]
            let expected = try rows(Self.scannedPendingSQL, bindings, in: library.database)
            XCTAssertEqual(
                try rows(EmbeddingIndex.screenTextWithoutVectorsSQL, bindings, in: library.database),
                expected, "seed \(seed)")
            compared += expected.count
            for id in -1...66 {
                XCTAssertEqual(
                    try rows(EmbeddingIndex.liveScreenTextSQL, [id], in: library.database),
                    try rows(Self.scannedLiveSQL, [id], in: library.database), "seed \(seed), id \(id)")
            }
        }
        XCTAssertGreaterThan(compared, 400)
    }

    func testBackfillLookupsNeverScanTheTextTable() throws {
        let library = try makeLibrary()
        for sql in [EmbeddingIndex.screenTextWithoutVectorsSQL, EmbeddingIndex.liveScreenTextSQL] {
            let plan = try library.database.queryChecked("EXPLAIN QUERY PLAN \(sql)", bind: [1]) {
                sqlite3_column_text($0, 3).map { String(cString: $0) }
            }
            XCTAssertTrue(plan.contains { $0.contains("SCAN ocr VIRTUAL TABLE INDEX 0:=") }, "\(plan)")
            XCTAssertFalse(plan.contains { $0.hasSuffix("VIRTUAL TABLE INDEX 0:") }, "\(plan)")
            XCTAssertFalse(plan.contains { $0.contains("TEMP B-TREE") }, "\(plan)")
        }
    }

    func testTextWrittenByAVersionWithoutTheIndexIsNeverAttachedToAnotherCapture() async throws {
        let library = try makeLibrary()
        let stale = try library.store.insertScreenshot(ts: Date(), path: "", app: "Notes", ocr: "first")
        let unindexed = try library.store.insertScreenshot(ts: Date(), path: "", app: "Notes", ocr: "")
        try library.database.execute("DELETE FROM ocr_fts")
        try insertText("second", snapshot: unindexed, ts: 1.0, rowID: 1, library.database)
        var embedded: [String] = []
        await makeIndex(url: library.url, root: library.root) { texts in
            embedded += texts
            return texts.map { _ in [1, 0] }
        }.reindexScreenText()
        XCTAssertEqual(embedded, [])
        XCTAssertFalse(library.database.hasRow(
            "SELECT 1 FROM screen_embeddings WHERE snapshot_id IN (?1, ?2)", bind: [stale, unindexed]))
    }

    func testTextChangedWhileEmbeddingIsNotStoredAndNewTextIsPickedUp() async throws {
        let library = try makeLibrary()
        let ids = try (0..<40).map { number in
            try library.store.insertScreenshot(
                ts: Date(timeIntervalSince1970: Double(number)), path: "", app: "Notes", ocr: "text \(number)")
        }
        let writer = ActivityStore(databaseURL: library.url)
        let url = library.url
        var late: Int64 = 0
        var batches = 0
        let readers = (0..<3).map { _ in
            Task.detached {
                var failures = 0
                for _ in 0..<100 {
                    let reader = ActivityStore(databaseURL: url, readOnly: true)
                    if reader.ocrText(snapshotID: ids[39]) != "text 39" { failures += 1 }
                }
                return failures
            }
        }
        await makeIndex(url: library.url, root: library.root) { texts in
            batches += 1
            if batches == 1 {
                try writer.clearRetainedText(ids: [ids[0]])
                try writer.deleteScreenshot(id: ids[1])
                late = try writer.insertScreenshot(
                    ts: Date(timeIntervalSince1970: 100), path: "", app: "Notes", ocr: "late")
            }
            return texts.map { _ in [1, 0] }
        }.reindexScreenText()
        let stored = try library.database.queryChecked(
            "SELECT snapshot_id FROM screen_embeddings ORDER BY 1") { sqlite3_column_int64($0, 0) }
        XCTAssertEqual(stored, Array(ids[2...]) + [late])
        for reader in readers {
            let failures = await reader.value
            XCTAssertEqual(failures, 0)
        }
    }

    func testCancellingABackfillStoresNothingFromItsBatch() async throws {
        let library = try makeLibrary()
        _ = try library.store.insertScreenshot(ts: Date(), path: "", app: "Notes", ocr: "text")
        var index: EmbeddingIndex?
        index = makeIndex(url: library.url, root: library.root) { texts in
            index?.stopScreenBackfill()
            return texts.map { _ in [1, 0] }
        }
        await index?.reindexScreenText()
        XCTAssertFalse(library.database.hasRow("SELECT 1 FROM screen_embeddings"))
        index = nil
    }

    func testRangeDeletionLeavesWhatDeletingWithASweepPerCaptureLeft() throws {
        for seed in 1...25 {
            let library = try makeLibrary()
            try fillRandomly(library, seed: UInt64(seed))
            try library.database.execute("""
                INSERT INTO screen_image_embeddings (snapshot_id, vec, model_id) SELECT id, x'00', 'm' FROM screenshots;
                DELETE FROM ocr_metadata WHERE rowid % 11 = 0;
                INSERT INTO ocr_metadata (rowid, snapshot_id, ts) VALUES (900, 4, 1), (901, 5000, 1);
                """)
            let copy = library.root.appendingPathComponent("copy.sqlite")
            try library.database.backup(to: copy)
            let expected = try XCTUnwrap(SQLiteDatabase(url: copy))
            let ids = (1...30).map(Int64.init)
            for id in ids {
                try expected.withTransaction {
                    try expected.runChecked("""
                        DELETE FROM ocr_fts WHERE rowid IN (SELECT rowid FROM ocr_metadata WHERE snapshot_id = ?1)
                        """, bind: [id])
                    for table in ["screen_bookmarks", "screen_embeddings", "screen_image_embeddings"] {
                        try expected.runChecked("DELETE FROM \(table) WHERE snapshot_id = ?1", bind: [id])
                    }
                    try expected.runChecked("DELETE FROM screenshots WHERE id = ?1", bind: [id])
                    try OCRMetadataIndex.removeDeletedRows(expected)
                }
            }
            for id in ids { try library.store.deleteScreenshots(ids: [id], sweepsOrphanedMetadata: false) }
            XCTAssertFalse(library.database.hasRow("SELECT 1 FROM ocr_metadata WHERE snapshot_id BETWEEN 1 AND 30"))
            XCTAssertTrue(library.database.hasRow("SELECT 1 FROM ocr_metadata WHERE rowid = 901"))
            try library.store.removeOrphanedOCRMetadata()
            XCTAssertEqual(try contents(of: library.database), try contents(of: expected), "seed \(seed)")
        }
    }

    func testRangeReviewSweepsOrphanedMetadataOnce() throws {
        let library = try makeLibrary()
        let sampler = ActivitySampler(store: library.store, notificationCenter: NotificationCenter())
        let service = ScreenshotService(store: library.store, storage: StorageManager(rootURL: library.root),
                                        sampler: sampler, settings: { AppSettings() })
        let now = Date()
        for number in 0..<5 {
            _ = try library.store.insertScreenshot(ts: now, path: "", app: "Notes", ocr: "text \(number)")
        }
        try library.database.execute("INSERT INTO ocr_metadata (rowid, snapshot_id, ts) VALUES (901, 5000, 1)")
        let review = try library.store.captureDeletionReview(
            in: DateInterval(start: now.addingTimeInterval(-1), duration: 2), includesSaved: false)
        XCTAssertEqual(try service.applyCaptureDeletionReview(review), [])
        XCTAssertEqual(try contents(of: library.database), Array(repeating: [], count: 6))
    }

    func testSavedMomentTextReadsTheSameWithAndWithoutTheIndex() throws {
        for seed in 1...10 {
            let library = try makeLibrary()
            try fillRandomly(library, seed: UInt64(seed))
            try library.database.execute("DELETE FROM ocr_metadata WHERE snapshot_id % 3 = 0")
            func excerpts() throws -> [String] {
                try SQLiteScreenMemoryReader(databaseURL: library.url)
                    .savedMoments(from: .distantPast, to: .distantFuture, limit: 200)
                    .map { "\($0.snapshotID)|\($0.ocrExcerpt)" }.sorted()
            }
            let indexed = try excerpts()
            try library.database.execute("DROP TABLE ocr_metadata")
            XCTAssertEqual(indexed, try excerpts(), "seed \(seed)")
        }
    }
}
