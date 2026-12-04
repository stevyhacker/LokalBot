import Foundation
import SQLite3

enum ReviewDeskStoreError: LocalizedError, Equatable {
    case database(String)
    case documentNotFound(String)
    case revisionNotFound(documentID: String, revisionHash: String)
    case annotationConflict(id: String)
    case followUpNotFound(String)
    case openFollowUpSlotOccupied
    case invalidInput(String)

    var errorDescription: String? {
        switch self {
        case .database(let message): "Review Desk storage error: \(message)"
        case .documentNotFound(let id): "Review Desk document not found: \(id)"
        case .revisionNotFound(let doc, let hash):
            "Revision \(hash) not found on document \(doc); annotations are never moved onto a different revision."
        case .annotationConflict(let id):
            "Annotation \(id) already belongs to a different document or revision."
        case .followUpNotFound(let id): "Follow-up not found: \(id)"
        case .openFollowUpSlotOccupied:
            "Dismiss the current open follow-up before reopening another one."
        case .invalidInput(let message): message
        }
    }
}

struct ReviewUpsertOutcome: Equatable, Sendable {
    var document: ReviewDocument
    var revision: ReviewRevision
    var isNewDocument: Bool
    var isNewRevision: Bool
    var deduplicated: Bool
}

struct ReviewFollowUpUpsertReport: Equatable, Sendable {
    var added: [ReviewFollowUp]
    var merged: Int
    var discarded: Int = 0
    var resolved: Int = 0
    var skippedDismissed: Int
    var skippedLowConfidence: Int
    var cappedCount: Int
}

final class ReviewDeskStore: @unchecked Sendable {
    static let directoryName = "review-desk"
    static let databaseFileName = "review-desk.sqlite"
    static let blobsDirectoryName = "blobs"
    static let exportsDirectoryName = "exports"
    private static let sqliteTransient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    let rootURL: URL
    let directoryURL: URL
    let databaseURL: URL
    let blobsDirectoryURL: URL
    let exportsDirectoryURL: URL

    private let lock = NSLock()
    private var db: OpaquePointer?

    init(root: URL = SessionLookup.storageRootURL) {
        rootURL = root
        directoryURL = root.appendingPathComponent(Self.directoryName, isDirectory: true)
        databaseURL = directoryURL.appendingPathComponent(Self.databaseFileName)
        blobsDirectoryURL = directoryURL.appendingPathComponent(Self.blobsDirectoryName, isDirectory: true)
        exportsDirectoryURL = directoryURL.appendingPathComponent(Self.exportsDirectoryName, isDirectory: true)
    }

    deinit {
        if let db { sqlite3_close_v2(db) }
    }

    var databaseExists: Bool {
        FileManager.default.fileExists(atPath: databaseURL.path)
    }

    private func openIfNeeded() throws -> OpaquePointer {
        if let db { return db }
        try FileManager.default.createDirectory(
            at: directoryURL,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try FileManager.default.createDirectory(
            at: blobsDirectoryURL,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        var handle: OpaquePointer?
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX
        let code = sqlite3_open_v2(databaseURL.path, &handle, flags, nil)
        guard code == SQLITE_OK, let opened = handle else {
            let message = handle.flatMap { String(cString: sqlite3_errmsg($0)) } ?? "code \(code)"
            if let handle { sqlite3_close_v2(handle) }
            throw ReviewDeskStoreError.database(message)
        }
        try? FileManager.default.setAttributes(
            [.posixPermissions: 0o600],
            ofItemAtPath: databaseURL.path)
        do {
            sqlite3_busy_timeout(opened, 5_000)
            try execute(opened, sql: """
                PRAGMA journal_mode = WAL;
                PRAGMA foreign_keys = ON;
                CREATE TABLE IF NOT EXISTS documents (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    source_kind TEXT NOT NULL,
                    source_id TEXT NOT NULL,
                    source_label TEXT NOT NULL,
                    source_deep_link TEXT,
                    project_name TEXT,
                    status TEXT NOT NULL,
                    current_revision_hash TEXT NOT NULL,
                    created_at REAL NOT NULL,
                    updated_at REAL NOT NULL,
                    archived_at REAL
                );
                CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_source
                    ON documents(source_kind, source_id);
                CREATE TABLE IF NOT EXISTS revisions (
                    document_id TEXT NOT NULL,
                    revision_hash TEXT NOT NULL,
                    short_hash TEXT NOT NULL,
                    source_markdown TEXT NOT NULL,
                    pdf_relative_path TEXT,
                    page_preset TEXT NOT NULL,
                    pages_json TEXT NOT NULL,
                    laid_out_page_count INTEGER NOT NULL,
                    truncated INTEGER NOT NULL,
                    remainder_hash TEXT,
                    over_one_page_warning INTEGER NOT NULL,
                    created_at REAL NOT NULL,
                    PRIMARY KEY (document_id, revision_hash),
                    FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS annotations (
                    id TEXT PRIMARY KEY,
                    document_id TEXT NOT NULL,
                    revision_hash TEXT NOT NULL,
                    page_index INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    rect_json TEXT,
                    strokes_json TEXT NOT NULL,
                    pencil_kit_data_base64 TEXT,
                    text_range_json TEXT,
                    excerpt TEXT,
                    typed_text TEXT,
                    transcribed_text TEXT,
                    transcription_accepted INTEGER NOT NULL DEFAULT 0,
                    created_at REAL NOT NULL,
                    updated_at REAL NOT NULL,
                    source_device TEXT,
                    FOREIGN KEY (document_id, revision_hash)
                        REFERENCES revisions(document_id, revision_hash) ON DELETE CASCADE
                );
                CREATE INDEX IF NOT EXISTS idx_annotations_doc_rev
                    ON annotations(document_id, revision_hash, page_index);
                CREATE TABLE IF NOT EXISTS follow_ups (
                    id TEXT PRIMARY KEY,
                    dedup_key TEXT NOT NULL UNIQUE,
                    source_kind TEXT NOT NULL,
                    source_id TEXT NOT NULL,
                    source_hash TEXT NOT NULL,
                    source_label TEXT NOT NULL,
                    source_deep_link TEXT,
                    kind TEXT NOT NULL,
                    title TEXT NOT NULL,
                    reason TEXT NOT NULL,
                    excerpt TEXT NOT NULL,
                    confidence REAL NOT NULL,
                    status TEXT NOT NULL,
                    dismissed_source_hash TEXT,
                    handed_off_to TEXT,
                    handed_off_at REAL,
                    note TEXT,
                    created_at REAL NOT NULL,
                    updated_at REAL NOT NULL
                );
                CREATE TABLE IF NOT EXISTS follow_up_scan_state (
                    source_id TEXT PRIMARY KEY,
                    source_hash TEXT NOT NULL,
                    scanned_at REAL NOT NULL
                );
                CREATE TABLE IF NOT EXISTS submit_log (
                    id TEXT PRIMARY KEY,
                    timestamp REAL NOT NULL,
                    agent_id TEXT NOT NULL,
                    agent_label TEXT NOT NULL,
                    title TEXT NOT NULL,
                    content_hash TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    outcome TEXT NOT NULL,
                    laid_out_page_count INTEGER NOT NULL,
                    rejection_reason TEXT
                );
                CREATE INDEX IF NOT EXISTS idx_submit_log_timestamp
                    ON submit_log(timestamp DESC);
                """)
            let schemaVersion = try countLocked(opened, sql: "PRAGMA user_version;")
            if schemaVersion < 1 {
                try migrateV0FollowUpsLocked(opened)
            }
            db = opened
            return opened
        } catch {
            sqlite3_close_v2(opened)
            throw error
        }
    }

    private func migrateV0FollowUpsLocked(_ db: OpaquePointer) throws {
        try inTransactionLocked(db) {
            guard try countLocked(db, sql: "PRAGMA user_version;") < 1 else { return }
            let openItems = try query(db, sql: """
                SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                       kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                       handed_off_to, handed_off_at, note, created_at, updated_at
                FROM follow_ups
                WHERE status = 'open'
                """, row: Self.decodeFollowUp)

            var survivingUnnoted: [ReviewFollowUp] = []
            var protectedCount = 0
            var idsToDelete: [String] = []

            for item in openItems {
                if item.hasUserNote {
                    protectedCount += 1
                    continue
                }
                let isLegacySpam = item.sourceKind == .agentNote
                    || (item.sourceKind == .session && ReviewFollowUp.isLegacyBurstSourceID(item.sourceID))
                    || item.confidence < ReviewFollowUp.minimumConfidence
                if isLegacySpam {
                    idsToDelete.append(item.id)
                } else {
                    survivingUnnoted.append(item)
                }
            }

            let allowedUnnoted = max(0, ReviewFollowUp.maxOpenItems - protectedCount)
            let rankedUnnoted = survivingUnnoted.sorted { ReviewFollowUp.isMoreImportant($0, than: $1) }
            for item in rankedUnnoted.dropFirst(allowedUnnoted) {
                idsToDelete.append(item.id)
            }

            for id in idsToDelete {
                try runStatement(db, sql: "DELETE FROM follow_ups WHERE id = ?1", params: [.text(id)])
            }
            try execute(db, sql: "PRAGMA user_version = 1;")
        }
    }

    private func withDatabase<T>(_ body: (OpaquePointer) throws -> T) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        let handle = try openIfNeeded()
        return try body(handle)
    }

    private func execute(_ db: OpaquePointer, sql: String) throws {
        var errorPtr: UnsafeMutablePointer<CChar>?
        let rc = sqlite3_exec(db, sql, nil, nil, &errorPtr)
        guard rc == SQLITE_OK else {
            let message = errorPtr.map { String(cString: $0) } ?? "SQLite error \(rc)"
            if let errorPtr { sqlite3_free(errorPtr) }
            throw ReviewDeskStoreError.database(message)
        }
    }

    private func inTransactionLocked<T>(_ db: OpaquePointer, _ body: () throws -> T) throws -> T {
        try execute(db, sql: "BEGIN IMMEDIATE;")
        do {
            let result = try body()
            try execute(db, sql: "COMMIT;")
            return result
        } catch {
            try? execute(db, sql: "ROLLBACK;")
            throw error
        }
    }

    private enum SQLParam {
        case text(String)
        case optionalText(String?)
        case int(Int)
        case double(Double)
        case optionalDouble(Double?)
    }

    private func runStatement(_ db: OpaquePointer, sql: String, params: [SQLParam]) throws {
        var stmt: OpaquePointer?
        guard sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK, let stmt else {
            throw ReviewDeskStoreError.database(String(cString: sqlite3_errmsg(db)))
        }
        defer { sqlite3_finalize(stmt) }
        bind(stmt, params: params)
        let rc = sqlite3_step(stmt)
        guard rc == SQLITE_DONE else {
            throw ReviewDeskStoreError.database(String(cString: sqlite3_errmsg(db)))
        }
    }

    private func query<T>(
        _ db: OpaquePointer,
        sql: String,
        params: [SQLParam] = [],
        row: (OpaquePointer) throws -> T
    ) throws -> [T] {
        var stmt: OpaquePointer?
        guard sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK, let stmt else {
            throw ReviewDeskStoreError.database(String(cString: sqlite3_errmsg(db)))
        }
        defer { sqlite3_finalize(stmt) }
        bind(stmt, params: params)
        var results: [T] = []
        while true {
            let rc = sqlite3_step(stmt)
            if rc == SQLITE_ROW {
                results.append(try row(stmt))
            } else if rc == SQLITE_DONE {
                break
            } else {
                throw ReviewDeskStoreError.database(String(cString: sqlite3_errmsg(db)))
            }
        }
        return results
    }

    private func bind(_ stmt: OpaquePointer, params: [SQLParam]) {
        for (idx, param) in params.enumerated() {
            let col = Int32(idx + 1)
            switch param {
            case .text(let value):
                sqlite3_bind_text(stmt, col, value, -1, Self.sqliteTransient)
            case .optionalText(let value):
                if let value {
                    sqlite3_bind_text(stmt, col, value, -1, Self.sqliteTransient)
                } else {
                    sqlite3_bind_null(stmt, col)
                }
            case .int(let value):
                sqlite3_bind_int64(stmt, col, Int64(value))
            case .double(let value):
                sqlite3_bind_double(stmt, col, value)
            case .optionalDouble(let value):
                if let value {
                    sqlite3_bind_double(stmt, col, value)
                } else {
                    sqlite3_bind_null(stmt, col)
                }
            }
        }
    }

    private static func text(_ stmt: OpaquePointer, _ col: Int32) -> String {
        sqlite3_column_text(stmt, col).map { String(cString: $0) } ?? ""
    }

    private static func optionalText(_ stmt: OpaquePointer, _ col: Int32) -> String? {
        guard sqlite3_column_type(stmt, col) != SQLITE_NULL else { return nil }
        return sqlite3_column_text(stmt, col).map { String(cString: $0) }
    }

    private static func optionalDate(_ stmt: OpaquePointer, _ col: Int32) -> Date? {
        guard sqlite3_column_type(stmt, col) != SQLITE_NULL else { return nil }
        return Date(timeIntervalSince1970: sqlite3_column_double(stmt, col))
    }

    func upsertMarkdownDocument(
        title: String? = nil,
        markdown: String,
        kind: ReviewDocumentKind,
        sourceKind: ReviewSourceKind,
        sourceID: String,
        sourceLabel: String,
        sourceDeepLink: String? = nil,
        projectName: String? = nil,
        preset: ReviewPagePreset = .a5,
        enforcePlanBudget: Bool = false,
        now: Date = Date()
    ) throws -> ReviewUpsertOutcome {
        let trimmedBody = markdown.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedBody.isEmpty else {
            throw ReviewDeskStoreError.invalidInput("Document content cannot be empty.")
        }
        let paginated = ReviewDeskPaginator.paginateMarkdown(
            markdown,
            fallbackTitle: title ?? sourceLabel,
            preset: preset,
            enforcePlanBudget: enforcePlanBudget)
        let resolvedTitle = (title?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            ? title!.trimmingCharacters(in: .whitespacesAndNewlines)
            : paginated.title
        let resolvedProject = projectName ?? paginated.frontMatter.project
        return try persistPaginatedDocument(
            title: resolvedTitle,
            kind: kind,
            sourceKind: sourceKind,
            sourceID: sourceID,
            sourceLabel: sourceLabel,
            sourceDeepLink: sourceDeepLink,
            projectName: resolvedProject,
            sourceMarkdown: markdown,
            pdfData: nil,
            preset: preset,
            paginated: paginated,
            now: now)
    }

    func upsertPDFDocument(
        title: String,
        pdfData: Data,
        sourceID: String,
        sourceLabel: String,
        sourceDeepLink: String? = nil,
        projectName: String? = nil,
        preset: ReviewPagePreset = .a5,
        now: Date = Date()
    ) throws -> ReviewUpsertOutcome {
        guard let paginated = ReviewDeskPaginator.paginatePDF(
            data: pdfData,
            fallbackTitle: title,
            preset: preset) else {
            throw ReviewDeskStoreError.invalidInput("Could not read PDF pages.")
        }
        return try persistPaginatedDocument(
            title: paginated.title,
            kind: .file,
            sourceKind: .file,
            sourceID: sourceID,
            sourceLabel: sourceLabel,
            sourceDeepLink: sourceDeepLink,
            projectName: projectName,
            sourceMarkdown: paginated.frontMatter.body,
            pdfData: pdfData,
            preset: preset,
            paginated: paginated,
            now: now)
    }

    private func persistPaginatedDocument(
        title: String,
        kind: ReviewDocumentKind,
        sourceKind: ReviewSourceKind,
        sourceID: String,
        sourceLabel: String,
        sourceDeepLink: String?,
        projectName: String?,
        sourceMarkdown: String,
        pdfData: Data?,
        preset: ReviewPagePreset,
        paginated: ReviewPaginationResult,
        now: Date
    ) throws -> ReviewUpsertOutcome {
        try withDatabase { db in
            let existing = try findDocumentLocked(db, sourceKind: sourceKind, sourceID: sourceID)
            let docID = existing?.id ?? UUID().uuidString.lowercased()
            let existingRev = try revisionLocked(db, documentID: docID, revisionHash: paginated.revisionHash)

            if let existing, let existingRev, existing.currentRevisionHash == paginated.revisionHash {
                return ReviewUpsertOutcome(
                    document: existing,
                    revision: existingRev,
                    isNewDocument: false,
                    isNewRevision: false,
                    deduplicated: true)
            }

            let pdfRelPath: String?
            if let pdfData {
                pdfRelPath = try storePDFBlobLocked(
                    data: pdfData,
                    documentID: docID,
                    revisionHash: paginated.revisionHash)
            } else {
                pdfRelPath = existingRev?.pdfRelativePath
            }

            let revision = existingRev ?? ReviewRevision(
                documentID: docID,
                revisionHash: paginated.revisionHash,
                shortHash: paginated.shortHash,
                sourceMarkdown: sourceMarkdown,
                pdfRelativePath: pdfRelPath,
                pagePreset: preset,
                pages: paginated.pages,
                laidOutPageCount: paginated.laidOutPageCount,
                truncated: paginated.truncated,
                remainderHash: paginated.remainderHash,
                overOnePageWarning: paginated.overOnePageWarning,
                createdAt: now)

            let doc = ReviewDocument(
                id: docID,
                title: title,
                kind: kind,
                sourceKind: sourceKind,
                sourceID: sourceID,
                sourceLabel: sourceLabel,
                sourceDeepLink: sourceDeepLink ?? existing?.sourceDeepLink,
                projectName: projectName ?? existing?.projectName,
                status: existingRev == nil ? .ready : (existing?.status ?? .ready),
                currentRevisionHash: paginated.revisionHash,
                createdAt: existing?.createdAt ?? now,
                updatedAt: now,
                archivedAt: existingRev == nil ? nil : existing?.archivedAt)

            try inTransactionLocked(db) {
                try runStatement(db, sql: """
                    INSERT INTO documents (
                        id, title, kind, source_kind, source_id, source_label, source_deep_link,
                        project_name, status, current_revision_hash, created_at, updated_at, archived_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                    ON CONFLICT(id) DO UPDATE SET
                        title = excluded.title,
                        kind = excluded.kind,
                        source_label = excluded.source_label,
                        source_deep_link = excluded.source_deep_link,
                        project_name = excluded.project_name,
                        status = excluded.status,
                        current_revision_hash = excluded.current_revision_hash,
                        updated_at = excluded.updated_at,
                        archived_at = excluded.archived_at
                    """, params: [
                        .text(doc.id),
                        .text(doc.title),
                        .text(doc.kind.rawValue),
                        .text(doc.sourceKind.rawValue),
                        .text(doc.sourceID),
                        .text(doc.sourceLabel),
                        .optionalText(doc.sourceDeepLink),
                        .optionalText(doc.projectName),
                        .text(doc.status.rawValue),
                        .text(doc.currentRevisionHash),
                        .double(doc.createdAt.timeIntervalSince1970),
                        .double(doc.updatedAt.timeIntervalSince1970),
                        .optionalDouble(doc.archivedAt?.timeIntervalSince1970),
                    ])

                if existingRev == nil {
                    let pagesData = try JSONEncoder().encode(revision.pages)
                    let pagesJSON = String(decoding: pagesData, as: UTF8.self)
                    try runStatement(db, sql: """
                        INSERT INTO revisions (
                            document_id, revision_hash, short_hash, source_markdown, pdf_relative_path,
                            page_preset, pages_json, laid_out_page_count, truncated, remainder_hash,
                            over_one_page_warning, created_at
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                        """, params: [
                            .text(revision.documentID),
                            .text(revision.revisionHash),
                            .text(revision.shortHash),
                            .text(revision.sourceMarkdown),
                            .optionalText(revision.pdfRelativePath),
                            .text(revision.pagePreset.rawValue),
                            .text(pagesJSON),
                            .int(revision.laidOutPageCount),
                            .int(revision.truncated ? 1 : 0),
                            .optionalText(revision.remainderHash),
                            .int(revision.overOnePageWarning ? 1 : 0),
                            .double(revision.createdAt.timeIntervalSince1970),
                        ])
                }
            }

            return ReviewUpsertOutcome(
                document: doc,
                revision: revision,
                isNewDocument: existing == nil,
                isNewRevision: existingRev == nil,
                deduplicated: false)
        }
    }

    func findExistingAgentSubmission(agentID: String, contentHash: String) throws -> ReviewDocumentRecord? {
        try withDatabase { db in
            let prefix = "\(agentID.lowercased()):"
            let rows = try query(db, sql: """
                SELECT d.id FROM documents d
                JOIN revisions r ON r.document_id = d.id
                WHERE (d.source_kind = 'agentPlan' OR d.source_kind = 'agentResult')
                  AND LOWER(d.source_id) LIKE ?1
                  AND r.revision_hash = ?2
                LIMIT 1
                """, params: [.text("\(prefix)%"), .text(contentHash)]) {
                    Self.text($0, 0)
                }
            guard let id = rows.first else { return nil }
            return try documentRecordLocked(db, id: id)
        }
    }

    func listDocumentRecords(
        kind: ReviewDocumentKind? = nil,
        status: ReviewDocumentStatus? = nil,
        includeArchived: Bool = true
    ) throws -> [ReviewDocumentRecord] {
        try withDatabase { db in
            var clauses: [String] = []
            var params: [SQLParam] = []
            if let kind {
                params.append(.text(kind.rawValue))
                clauses.append("kind = ?\(params.count)")
            }
            if let status {
                params.append(.text(status.rawValue))
                clauses.append("status = ?\(params.count)")
            } else if !includeArchived {
                clauses.append("status != 'archived'")
            }
            let whereClause = clauses.isEmpty ? "" : "WHERE " + clauses.joined(separator: " AND ")
            let docs = try query(
                db,
                sql: """
                    SELECT id, title, kind, source_kind, source_id, source_label, source_deep_link,
                           project_name, status, current_revision_hash, created_at, updated_at, archived_at
                    FROM documents
                    \(whereClause)
                    ORDER BY updated_at DESC
                    """,
                params: params,
                row: Self.decodeDocument)
            return try docs.compactMap { doc in
                try buildRecordLocked(db, document: doc)
            }
        }
    }

    func documentRecord(id: String) throws -> ReviewDocumentRecord? {
        try withDatabase { db in
            try documentRecordLocked(db, id: id)
        }
    }

    func findDocumentRecord(sourceKind: ReviewSourceKind, sourceID: String) throws -> ReviewDocumentRecord? {
        try withDatabase { db in
            guard let doc = try findDocumentLocked(db, sourceKind: sourceKind, sourceID: sourceID) else {
                return nil
            }
            return try buildRecordLocked(db, document: doc)
        }
    }

    func revision(documentID: String, revisionHash: String) throws -> ReviewRevision? {
        try withDatabase { db in
            try revisionLocked(db, documentID: documentID, revisionHash: revisionHash)
        }
    }

    func revision(documentID: String, shortOrFullHash: String) throws -> ReviewRevision? {
        try withDatabase { db in
            if let exact = try revisionLocked(db, documentID: documentID, revisionHash: shortOrFullHash) {
                return exact
            }
            let rows = try query(db, sql: """
                SELECT document_id, revision_hash, short_hash, source_markdown, pdf_relative_path,
                       page_preset, pages_json, laid_out_page_count, truncated, remainder_hash,
                       over_one_page_warning, created_at
                FROM revisions
                WHERE document_id = ?1 AND (short_hash = ?2 OR revision_hash LIKE ?3)
                LIMIT 1
                """, params: [.text(documentID), .text(shortOrFullHash), .text("\(shortOrFullHash)%")],
                row: Self.decodeRevision)
            return rows.first
        }
    }

    func allRevisions(documentID: String) throws -> [ReviewRevision] {
        try withDatabase { db in
            try query(db, sql: """
                SELECT document_id, revision_hash, short_hash, source_markdown, pdf_relative_path,
                       page_preset, pages_json, laid_out_page_count, truncated, remainder_hash,
                       over_one_page_warning, created_at
                FROM revisions
                WHERE document_id = ?1
                ORDER BY created_at DESC
                """, params: [.text(documentID)], row: Self.decodeRevision)
        }
    }

    func allRevisionsAcrossLibrary() throws -> [(document: ReviewDocument, revision: ReviewRevision)] {
        try withDatabase { db in
            let docs = try query(db, sql: """
                SELECT id, title, kind, source_kind, source_id, source_label, source_deep_link,
                       project_name, status, current_revision_hash, created_at, updated_at, archived_at
                FROM documents
                """, row: Self.decodeDocument)
            var out: [(ReviewDocument, ReviewRevision)] = []
            for doc in docs {
                let revs = try query(db, sql: """
                    SELECT document_id, revision_hash, short_hash, source_markdown, pdf_relative_path,
                           page_preset, pages_json, laid_out_page_count, truncated, remainder_hash,
                           over_one_page_warning, created_at
                    FROM revisions WHERE document_id = ?1
                    """, params: [.text(doc.id)], row: Self.decodeRevision)
                for rev in revs {
                    out.append((doc, rev))
                }
            }
            return out
        }
    }

    func setDocumentStatus(documentID: String, status: ReviewDocumentStatus, now: Date = Date()) throws -> ReviewDocument {
        try withDatabase { db in
            guard var doc = try documentLocked(db, id: documentID) else {
                throw ReviewDeskStoreError.documentNotFound(documentID)
            }
            doc.status = status
            doc.updatedAt = now
            doc.archivedAt = status == .archived ? now : nil
            try runStatement(db, sql: """
                UPDATE documents
                SET status = ?1, updated_at = ?2, archived_at = ?3
                WHERE id = ?4
                """, params: [
                    .text(doc.status.rawValue),
                    .double(doc.updatedAt.timeIntervalSince1970),
                    .optionalDouble(doc.archivedAt?.timeIntervalSince1970),
                    .text(doc.id),
                ])
            return doc
        }
    }

    func deleteDocument(id: String) throws {
        try withDatabase { db in
            try runStatement(db, sql: "DELETE FROM documents WHERE id = ?1", params: [.text(id)])
            let blobDir = blobsDirectoryURL.appendingPathComponent(id, isDirectory: true)
            try? FileManager.default.removeItem(at: blobDir)
        }
    }

    func upsertAnnotation(_ annotation: ReviewAnnotation) throws -> ReviewAnnotation {
        try withDatabase { db in
            try inTransactionLocked(db) {
                try upsertAnnotationLocked(db, annotation: annotation)
            }
        }
    }

    func upsertAnnotationsBatch(_ annotations: [ReviewAnnotation]) throws -> [ReviewAnnotation] {
        guard !annotations.isEmpty else { return [] }
        return try withDatabase { db in
            try inTransactionLocked(db) {
                var saved: [ReviewAnnotation] = []
                saved.reserveCapacity(annotations.count)
                for annotation in annotations {
                    saved.append(try upsertAnnotationLocked(db, annotation: annotation))
                }
                return saved
            }
        }
    }

    private func upsertAnnotationLocked(
        _ db: OpaquePointer,
        annotation: ReviewAnnotation
    ) throws -> ReviewAnnotation {
        guard try revisionLocked(
            db,
            documentID: annotation.documentID,
            revisionHash: annotation.revisionHash) != nil else {
            throw ReviewDeskStoreError.revisionNotFound(
                documentID: annotation.documentID,
                revisionHash: annotation.revisionHash)
        }
        let existingOwner = try query(db, sql: """
            SELECT document_id, revision_hash FROM annotations WHERE id = ?1 LIMIT 1
            """, params: [.text(annotation.id)]) { stmt in
                (Self.text(stmt, 0), Self.text(stmt, 1))
            }.first
        if let (existingDocID, existingRevHash) = existingOwner,
           existingDocID != annotation.documentID || existingRevHash != annotation.revisionHash {
            throw ReviewDeskStoreError.annotationConflict(id: annotation.id)
        }
        let encoder = JSONEncoder()
        let rectJSON = try annotation.rect.map { String(decoding: try encoder.encode($0), as: UTF8.self) }
        let strokesJSON = String(decoding: try encoder.encode(annotation.strokes), as: UTF8.self)
        let rangeJSON = try annotation.textRange.map { String(decoding: try encoder.encode($0), as: UTF8.self) }

        try runStatement(db, sql: """
            INSERT INTO annotations (
                id, document_id, revision_hash, page_index, kind, rect_json, strokes_json,
                pencil_kit_data_base64, text_range_json, excerpt, typed_text, transcribed_text,
                transcription_accepted, created_at, updated_at, source_device
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(id) DO UPDATE SET
                page_index = excluded.page_index,
                kind = excluded.kind,
                rect_json = excluded.rect_json,
                strokes_json = excluded.strokes_json,
                pencil_kit_data_base64 = excluded.pencil_kit_data_base64,
                text_range_json = excluded.text_range_json,
                excerpt = excluded.excerpt,
                typed_text = excluded.typed_text,
                transcribed_text = excluded.transcribed_text,
                transcription_accepted = excluded.transcription_accepted,
                updated_at = excluded.updated_at,
                source_device = excluded.source_device
            """, params: [
                .text(annotation.id),
                .text(annotation.documentID),
                .text(annotation.revisionHash),
                .int(annotation.pageIndex),
                .text(annotation.kind.rawValue),
                .optionalText(rectJSON),
                .text(strokesJSON),
                .optionalText(annotation.pencilKitDataBase64),
                .optionalText(rangeJSON),
                .optionalText(annotation.excerpt),
                .optionalText(annotation.typedText),
                .optionalText(annotation.transcribedText),
                .int(annotation.transcriptionAccepted ? 1 : 0),
                .double(annotation.createdAt.timeIntervalSince1970),
                .double(annotation.updatedAt.timeIntervalSince1970),
                .optionalText(annotation.sourceDevice),
            ])

        try runStatement(db, sql: """
            UPDATE documents SET updated_at = ?1 WHERE id = ?2
            """, params: [
                .double(annotation.updatedAt.timeIntervalSince1970),
                .text(annotation.documentID),
            ])
        return annotation
    }

    func deleteAnnotation(id: String) throws {
        try withDatabase { db in
            try runStatement(db, sql: "DELETE FROM annotations WHERE id = ?1", params: [.text(id)])
        }
    }

    func annotations(documentID: String, revisionHash: String) throws -> [ReviewAnnotation] {
        try withDatabase { db in
            try annotationsLocked(db, documentID: documentID, revisionHash: revisionHash)
        }
    }

    func allAnnotations(documentID: String) throws -> [ReviewAnnotation] {
        try withDatabase { db in
            try query(db, sql: """
                SELECT id, document_id, revision_hash, page_index, kind, rect_json, strokes_json,
                       pencil_kit_data_base64, text_range_json, excerpt, typed_text, transcribed_text,
                       transcription_accepted, created_at, updated_at, source_device
                FROM annotations
                WHERE document_id = ?1
                ORDER BY page_index ASC, created_at ASC
                """, params: [.text(documentID)], row: Self.decodeAnnotation)
        }
    }

    func listFollowUps(status: ReviewFollowUpStatus? = nil) throws -> [ReviewFollowUp] {
        try withDatabase { db in
            let sql: String
            let params: [SQLParam]
            if let status {
                sql = """
                    SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                           kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                           handed_off_to, handed_off_at, note, created_at, updated_at
                    FROM follow_ups
                    WHERE status = ?1
                    ORDER BY confidence DESC, updated_at DESC
                    """
                params = [.text(status.rawValue)]
            } else {
                sql = """
                    SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                           kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                           handed_off_to, handed_off_at, note, created_at, updated_at
                    FROM follow_ups
                    ORDER BY CASE status WHEN 'open' THEN 0 WHEN 'handedOff' THEN 1 ELSE 2 END,
                             confidence DESC, updated_at DESC
                    """
                params = []
            }
            return try query(db, sql: sql, params: params, row: Self.decodeFollowUp)
        }
    }

    func followUp(id: String) throws -> ReviewFollowUp? {
        try withDatabase { db in
            try followUpLocked(db, id: id)
        }
    }

    func scannedSourceHashes() throws -> [String: String] {
        try withDatabase { db in
            let rows = try query(db, sql: """
                SELECT source_id, source_hash FROM follow_up_scan_state
                """) { (Self.text($0, 0), Self.text($0, 1)) }
            return Dictionary(uniqueKeysWithValues: rows)
        }
    }

    func recordScannedSources(_ hashes: [String: String], now: Date = Date()) throws {
        guard !hashes.isEmpty else { return }
        try withDatabase { db in
            try inTransactionLocked(db) {
                try recordScannedSourcesLocked(db, hashes: hashes, now: now)
            }
        }
    }

    private func recordScannedSourcesLocked(
        _ db: OpaquePointer,
        hashes: [String: String],
        now: Date
    ) throws {
        guard !hashes.isEmpty else { return }
        let timestamp = now.timeIntervalSince1970
        for (sourceID, sourceHash) in hashes {
            try runStatement(db, sql: """
                INSERT INTO follow_up_scan_state (source_id, source_hash, scanned_at)
                VALUES (?1, ?2, ?3)
                ON CONFLICT(source_id) DO UPDATE SET
                    source_hash = excluded.source_hash,
                    scanned_at = excluded.scanned_at
                """, params: [
                    .text(sourceID),
                    .text(sourceHash),
                    .double(timestamp),
                ])
        }
    }

    func dismissedSessionSourceHashes() throws -> [String: String] {
        try withDatabase { db in
            let rows = try query(db, sql: """
                SELECT source_id,
                       CASE status WHEN 'dismissed' THEN dismissed_source_hash ELSE source_hash END
                FROM follow_ups
                WHERE source_kind = 'session'
                  AND ((status = 'dismissed' AND dismissed_source_hash IS NOT NULL) OR status = 'handedOff')
                ORDER BY updated_at DESC
                """) { (Self.text($0, 0), Self.text($0, 1)) }
            var map: [String: String] = [:]
            for (sourceID, hash) in rows where map[sourceID] == nil {
                map[sourceID] = hash
            }
            return map
        }
    }

    func upsertFollowUps(
        _ candidates: [ReviewFollowUp],
        maxNewPerScan: Int = ReviewFollowUp.maxNewItemsPerScan,
        maxOpen: Int = ReviewFollowUp.maxOpenItems,
        resolvedSourceHashes: [String: String] = [:],
        scannedSourceHashes: [String: String] = [:],
        now: Date = Date()
    ) throws -> ReviewFollowUpUpsertReport {
        try withDatabase { db in
            try inTransactionLocked(db) {
                var existing = try query(db, sql: """
                    SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                           kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                           handed_off_to, handed_off_at, note, created_at, updated_at
                    FROM follow_ups
                    """, row: Self.decodeFollowUp)

                var added: [ReviewFollowUp] = []
                var merged = 0
                var discarded = 0
                var skippedDismissed = 0
                var skippedLowConfidence = 0
                var cappedCount = 0
                var matchedExistingIDs: Set<String> = []
                var freshCandidates: [ReviewFollowUp] = []

                let sorted = candidates.sorted { ReviewFollowUp.isMoreImportant($0, than: $1) }
                for raw in sorted {
                    guard raw.confidence >= ReviewFollowUp.minimumConfidence else {
                        skippedLowConfidence += 1
                        continue
                    }
                    if let doc = try documentLocked(db, id: raw.sourceID),
                       doc.status == .archived || doc.currentRevisionHash != raw.sourceHash {
                        continue
                    }
                    let dedupKey = raw.dedupKey.isEmpty
                        ? ReviewFollowUp.makeDedupKey(sourceID: raw.sourceID, kind: raw.kind, claim: raw.title)
                        : raw.dedupKey

                    if let matchIdx = existing.firstIndex(where: { item in
                        Self.matchesExisting(item, candidate: raw, dedupKey: dedupKey)
                    }) {
                        var current = existing[matchIdx]
                        if current.status == .dismissed, current.dismissedSourceHash == raw.sourceHash {
                            skippedDismissed += 1
                            continue
                        }
                        if current.status == .dismissed, current.dismissedSourceHash != raw.sourceHash {
                            current.status = .open
                            current.dismissedSourceHash = nil
                        }
                        let sourceChanged = current.sourceHash != raw.sourceHash
                        current.sourceID = raw.sourceID
                        current.sourceHash = raw.sourceHash
                        current.confidence = max(current.confidence, raw.confidence)
                        if sourceChanged {
                            current.excerpt = raw.excerpt
                            current.reason = raw.reason
                            current.sourceDeepLink = raw.sourceDeepLink
                        } else if raw.excerpt.count > current.excerpt.count {
                            current.excerpt = raw.excerpt
                        }
                        current.updatedAt = now
                        try saveFollowUpLocked(db, current)
                        existing[matchIdx] = current
                        matchedExistingIDs.insert(current.id)
                        merged += 1
                        continue
                    }

                    if freshCandidates.contains(where: { item in
                        Self.matchesExisting(item, candidate: raw, dedupKey: dedupKey)
                    }) {
                        merged += 1
                        continue
                    }

                    var fresh = raw
                    fresh.dedupKey = dedupKey
                    fresh.createdAt = now
                    fresh.updatedAt = now
                    freshCandidates.append(fresh)
                }

                let protectedOpen = existing.filter { $0.status == .open && $0.hasUserNote }
                let unnotedOpen = existing.filter { $0.status == .open && !$0.hasUserNote }

                var resolvedOpenIDs: Set<String> = []
                var survivingUnnotedOpen: [ReviewFollowUp] = []
                for item in unnotedOpen {
                    var resolvedByRescan = false
                    let evaluatedHash = resolvedSourceHashes[item.sourceID]
                        ?? (item.sourceKind == .session
                            ? ReviewFollowUp.sessionFamilyID(from: item.sourceID).flatMap { resolvedSourceHashes[$0] }
                            : nil)
                    if !matchedExistingIDs.contains(item.id),
                       let evaluatedHash,
                       evaluatedHash != item.sourceHash {
                        if let doc = try documentLocked(db, id: item.sourceID) {
                            resolvedByRescan = doc.status != .archived
                                && doc.currentRevisionHash == evaluatedHash
                        } else if item.sourceKind == .session {
                            resolvedByRescan = true
                        }
                    }
                    if resolvedByRescan {
                        resolvedOpenIDs.insert(item.id)
                    } else {
                        survivingUnnotedOpen.append(item)
                    }
                }

                enum RankedEntry {
                    case existing(ReviewFollowUp)
                    case fresh(ReviewFollowUp)

                    var item: ReviewFollowUp {
                        switch self {
                        case .existing(let value): value
                        case .fresh(let value): value
                        }
                    }

                    var isExisting: Bool {
                        if case .existing = self { return true }
                        return false
                    }
                }

                let openBudget = max(0, maxOpen - protectedOpen.count)
                let newBudget = max(0, maxNewPerScan)
                let combinedPool: [RankedEntry] = survivingUnnotedOpen.map { .existing($0) }
                    + freshCandidates.map { .fresh($0) }
                let rankedPool = combinedPool.sorted { lhs, rhs in
                    if ReviewFollowUp.hasEqualImportanceTier(lhs.item, rhs.item),
                       lhs.isExisting != rhs.isExisting {
                        return lhs.isExisting
                    }
                    return ReviewFollowUp.isMoreImportant(lhs.item, than: rhs.item)
                }

                var keptExistingIDs: Set<String> = []
                var cappedSourceIDs: Set<String> = []
                var keptCount = 0
                for entry in rankedPool {
                    switch entry {
                    case .existing(let item):
                        if keptCount < openBudget {
                            keptExistingIDs.insert(item.id)
                            keptCount += 1
                        }
                    case .fresh(let item):
                        if keptCount < openBudget && added.count < newBudget {
                            try saveFollowUpLocked(db, item)
                            added.append(item)
                            keptCount += 1
                        } else {
                            cappedCount += 1
                            cappedSourceIDs.insert(item.sourceID)
                        }
                    }
                }

                var resolved = 0
                var evictedItems: [ReviewFollowUp] = []
                for item in unnotedOpen {
                    if resolvedOpenIDs.contains(item.id) || !keptExistingIDs.contains(item.id) {
                        try runStatement(db, sql: "DELETE FROM follow_ups WHERE id = ?1", params: [.text(item.id)])
                        discarded += 1
                        if resolvedOpenIDs.contains(item.id) {
                            resolved += 1
                        } else {
                            evictedItems.append(item)
                        }
                    }
                }

                let keptCurrentSourceIDs = Set(added.map(\.sourceID)).union(
                    unnotedOpen.compactMap { item in
                        keptExistingIDs.contains(item.id) && matchedExistingIDs.contains(item.id)
                            ? item.sourceID
                            : nil
                    })
                let deferredSourceIDs = cappedSourceIDs.subtracting(keptCurrentSourceIDs)
                var evictedSourceHashesByID: [String: Set<String>] = [:]
                for item in evictedItems where !keptCurrentSourceIDs.contains(item.sourceID) {
                    evictedSourceHashesByID[item.sourceID, default: []].insert(item.sourceHash)
                }

                var scannedHashesToRecord: [String: String] = [:]
                for (sourceID, sourceHash) in scannedSourceHashes {
                    guard !deferredSourceIDs.contains(sourceID) else { continue }
                    if evictedSourceHashesByID[sourceID]?.contains(sourceHash) == true {
                        continue
                    }
                    if let doc = try documentLocked(db, id: sourceID),
                       doc.status == .archived || doc.currentRevisionHash != sourceHash {
                        continue
                    }
                    scannedHashesToRecord[sourceID] = sourceHash
                }
                try recordScannedSourcesLocked(db, hashes: scannedHashesToRecord, now: now)
                for sourceID in deferredSourceIDs {
                    guard let scannedHash = scannedSourceHashes[sourceID] else { continue }
                    try runStatement(
                        db,
                        sql: "DELETE FROM follow_up_scan_state WHERE source_id = ?1 AND source_hash = ?2",
                        params: [.text(sourceID), .text(scannedHash)])
                }
                for (sourceID, hashes) in evictedSourceHashesByID {
                    for sourceHash in hashes {
                        try runStatement(
                            db,
                            sql: "DELETE FROM follow_up_scan_state WHERE source_id = ?1 AND source_hash = ?2",
                            params: [.text(sourceID), .text(sourceHash)])
                    }
                }

                return ReviewFollowUpUpsertReport(
                    added: added,
                    merged: merged,
                    discarded: discarded,
                    resolved: resolved,
                    skippedDismissed: skippedDismissed,
                    skippedLowConfidence: skippedLowConfidence,
                    cappedCount: cappedCount)
            }
        }
    }

    private static func matchesExisting(
        _ existingItem: ReviewFollowUp,
        candidate: ReviewFollowUp,
        dedupKey: String
    ) -> Bool {
        if existingItem.dedupKey == dedupKey {
            return true
        }
        let titleSimilarity = ReviewFollowUp.significantTokenSimilarity(existingItem.title, candidate.title)
        let sameNormalizedExcerpt: Bool = {
            let lhs = ReviewFollowUp.normalizeClaim(existingItem.excerpt)
            let rhs = ReviewFollowUp.normalizeClaim(candidate.excerpt)
            return lhs.count >= 12 && lhs == rhs
        }()
        if existingItem.sourceID == candidate.sourceID,
           titleSimilarity >= 0.55 || sameNormalizedExcerpt {
            return true
        }
        if let existingFamily = ReviewFollowUp.sessionFamilyID(from: existingItem.sourceID),
           let candidateFamily = ReviewFollowUp.sessionFamilyID(from: candidate.sourceID),
           existingFamily == candidateFamily,
           titleSimilarity >= 0.55 || sameNormalizedExcerpt {
            return true
        }
        return false
    }

    func updateFollowUp(
        id: String,
        status: ReviewFollowUpStatus? = nil,
        note: String?? = nil,
        handedOffTo: String? = nil,
        now: Date = Date()
    ) throws -> ReviewFollowUp {
        try withDatabase { db in
            try inTransactionLocked(db) {
                guard var item = try followUpLocked(db, id: id) else {
                    throw ReviewDeskStoreError.followUpNotFound(id)
                }
                if let note {
                    let cleaned = note?.trimmingCharacters(in: .whitespacesAndNewlines)
                    item.note = (cleaned?.isEmpty == false) ? cleaned : nil
                }
                let isReopening = status == .open && item.status != .open && handedOffTo == nil
                if isReopening {
                    let openOthers = try query(db, sql: """
                        SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                               kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                               handed_off_to, handed_off_at, note, created_at, updated_at
                        FROM follow_ups
                        WHERE status = 'open' AND id != ?1
                        """, params: [.text(id)], row: Self.decodeFollowUp)
                    let notedOpen = openOthers.filter(\.hasUserNote).count + (item.hasUserNote ? 1 : 0)
                    let unnotedOpen = openOthers.filter { !$0.hasUserNote }.count + (item.hasUserNote ? 0 : 1)
                    if unnotedOpen > max(0, ReviewFollowUp.maxOpenItems - notedOpen) {
                        throw ReviewDeskStoreError.openFollowUpSlotOccupied
                    }
                }
                if let status {
                    item.status = status
                    if status == .dismissed {
                        item.dismissedSourceHash = item.sourceHash
                    } else if status == .open {
                        item.dismissedSourceHash = nil
                    }
                }
                if let handedOffTo {
                    item.handedOffTo = handedOffTo
                    item.handedOffAt = now
                    item.status = .handedOff
                }
                item.updatedAt = now
                try saveFollowUpLocked(db, item)
                return item
            }
        }
    }

    func appendSubmitLog(_ entry: ReviewSubmitLogEntry) throws {
        try withDatabase { db in
            try runStatement(db, sql: """
                INSERT INTO submit_log (
                    id, timestamp, agent_id, agent_label, title, content_hash,
                    kind, outcome, laid_out_page_count, rejection_reason
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                """, params: [
                    .text(entry.id),
                    .double(entry.timestamp.timeIntervalSince1970),
                    .text(entry.agentID),
                    .text(entry.agentLabel),
                    .text(entry.title),
                    .text(entry.contentHash),
                    .text(entry.kind.rawValue),
                    .text(entry.outcome.rawValue),
                    .int(entry.laidOutPageCount),
                    .optionalText(entry.rejectionReason),
                ])
        }
    }

    func listSubmitLog(limit: Int = 100) throws -> [ReviewSubmitLogEntry] {
        try withDatabase { db in
            try query(db, sql: """
                SELECT id, timestamp, agent_id, agent_label, title, content_hash,
                       kind, outcome, laid_out_page_count, rejection_reason
                FROM submit_log
                ORDER BY timestamp DESC
                LIMIT ?1
                """, params: [.int(max(1, limit))]) { stmt in
                    ReviewSubmitLogEntry(
                        id: Self.text(stmt, 0),
                        timestamp: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 1)),
                        agentID: Self.text(stmt, 2),
                        agentLabel: Self.text(stmt, 3),
                        title: Self.text(stmt, 4),
                        contentHash: Self.text(stmt, 5),
                        kind: ReviewDocumentKind(rawValue: Self.text(stmt, 6)) ?? .plan,
                        outcome: ReviewSubmitOutcome(rawValue: Self.text(stmt, 7)) ?? .accepted,
                        laidOutPageCount: Int(sqlite3_column_int64(stmt, 8)),
                        rejectionReason: Self.optionalText(stmt, 9))
                }
        }
    }

    func summaryCounts() throws -> ReviewDeskSummaryCounts {
        guard databaseExists else { return .zero }
        return try withDatabase { db in
            let plans = try countLocked(db, sql: """
                SELECT COUNT(*) FROM documents WHERE kind = 'plan' AND status = 'ready'
                """)
            let results = try countLocked(db, sql: """
                SELECT COUNT(*) FROM documents WHERE kind = 'result' AND status = 'ready'
                """)
            let followUps = try countLocked(db, sql: """
                SELECT COUNT(*) FROM follow_ups WHERE status = 'open'
                """)
            return ReviewDeskSummaryCounts(
                plansAwaitingSignOff: plans,
                resultsToCheck: results,
                openFollowUps: followUps)
        }
    }

    func loadPDFBlob(relativePath: String?) -> Data? {
        guard let relativePath, !relativePath.isEmpty else { return nil }
        let url = blobsDirectoryURL.appendingPathComponent(relativePath)
        return try? Data(contentsOf: url)
    }

    private func storePDFBlobLocked(data: Data, documentID: String, revisionHash: String) throws -> String {
        let docDir = blobsDirectoryURL.appendingPathComponent(documentID, isDirectory: true)
        try FileManager.default.createDirectory(
            at: docDir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        let relative = "\(documentID)/\(revisionHash).pdf"
        let url = blobsDirectoryURL.appendingPathComponent(relative)
        try data.write(to: url, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        return relative
    }

    private func countLocked(_ db: OpaquePointer, sql: String, params: [SQLParam] = []) throws -> Int {
        let rows = try query(db, sql: sql, params: params) { Int(sqlite3_column_int64($0, 0)) }
        return rows.first ?? 0
    }

    private func documentLocked(_ db: OpaquePointer, id: String) throws -> ReviewDocument? {
        try query(db, sql: """
            SELECT id, title, kind, source_kind, source_id, source_label, source_deep_link,
                   project_name, status, current_revision_hash, created_at, updated_at, archived_at
            FROM documents WHERE id = ?1 LIMIT 1
            """, params: [.text(id)], row: Self.decodeDocument).first
    }

    private func findDocumentLocked(
        _ db: OpaquePointer,
        sourceKind: ReviewSourceKind,
        sourceID: String
    ) throws -> ReviewDocument? {
        try query(db, sql: """
            SELECT id, title, kind, source_kind, source_id, source_label, source_deep_link,
                   project_name, status, current_revision_hash, created_at, updated_at, archived_at
            FROM documents WHERE source_kind = ?1 AND source_id = ?2 LIMIT 1
            """, params: [.text(sourceKind.rawValue), .text(sourceID)], row: Self.decodeDocument).first
    }

    private func documentRecordLocked(_ db: OpaquePointer, id: String) throws -> ReviewDocumentRecord? {
        guard let doc = try documentLocked(db, id: id) else { return nil }
        return try buildRecordLocked(db, document: doc)
    }

    private func buildRecordLocked(_ db: OpaquePointer, document: ReviewDocument) throws -> ReviewDocumentRecord? {
        guard let currentRev = try revisionLocked(
            db,
            documentID: document.id,
            revisionHash: document.currentRevisionHash) else { return nil }
        let summaries = try query(db, sql: """
            SELECT r.revision_hash, r.short_hash, r.pages_json, r.laid_out_page_count,
                   r.truncated, r.remainder_hash, r.over_one_page_warning, r.created_at,
                   (SELECT COUNT(*) FROM annotations a
                    WHERE a.document_id = r.document_id AND a.revision_hash = r.revision_hash)
            FROM revisions r
            WHERE r.document_id = ?1
            ORDER BY r.created_at DESC
            """, params: [.text(document.id)]) { stmt -> ReviewRevisionSummary in
                let pagesData = Data(Self.text(stmt, 2).utf8)
                let pages = (try? JSONDecoder().decode([ReviewRenderedPage].self, from: pagesData)) ?? []
                return ReviewRevisionSummary(
                    revisionHash: Self.text(stmt, 0),
                    shortHash: Self.text(stmt, 1),
                    pageCount: pages.count,
                    laidOutPageCount: Int(sqlite3_column_int64(stmt, 3)),
                    truncated: sqlite3_column_int64(stmt, 4) != 0,
                    remainderHash: Self.optionalText(stmt, 5),
                    overOnePageWarning: sqlite3_column_int64(stmt, 6) != 0,
                    createdAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 7)),
                    annotationCount: Int(sqlite3_column_int64(stmt, 8)))
            }
        let currentCount = summaries.first(where: { $0.revisionHash == currentRev.revisionHash })?.annotationCount ?? 0
        return ReviewDocumentRecord(
            document: document,
            currentRevision: currentRev,
            revisionSummaries: summaries,
            annotationCount: currentCount)
    }

    private func revisionLocked(
        _ db: OpaquePointer,
        documentID: String,
        revisionHash: String
    ) throws -> ReviewRevision? {
        try query(db, sql: """
            SELECT document_id, revision_hash, short_hash, source_markdown, pdf_relative_path,
                   page_preset, pages_json, laid_out_page_count, truncated, remainder_hash,
                   over_one_page_warning, created_at
            FROM revisions WHERE document_id = ?1 AND revision_hash = ?2 LIMIT 1
            """, params: [.text(documentID), .text(revisionHash)], row: Self.decodeRevision).first
    }

    private func annotationsLocked(
        _ db: OpaquePointer,
        documentID: String,
        revisionHash: String
    ) throws -> [ReviewAnnotation] {
        try query(db, sql: """
            SELECT id, document_id, revision_hash, page_index, kind, rect_json, strokes_json,
                   pencil_kit_data_base64, text_range_json, excerpt, typed_text, transcribed_text,
                   transcription_accepted, created_at, updated_at, source_device
            FROM annotations
            WHERE document_id = ?1 AND revision_hash = ?2
            ORDER BY page_index ASC, created_at ASC
            """, params: [.text(documentID), .text(revisionHash)], row: Self.decodeAnnotation)
    }

    private func followUpLocked(_ db: OpaquePointer, id: String) throws -> ReviewFollowUp? {
        try query(db, sql: """
            SELECT id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                   kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                   handed_off_to, handed_off_at, note, created_at, updated_at
            FROM follow_ups WHERE id = ?1 LIMIT 1
            """, params: [.text(id)], row: Self.decodeFollowUp).first
    }

    private func saveFollowUpLocked(_ db: OpaquePointer, _ item: ReviewFollowUp) throws {
        try runStatement(db, sql: """
            INSERT INTO follow_ups (
                id, dedup_key, source_kind, source_id, source_hash, source_label, source_deep_link,
                kind, title, reason, excerpt, confidence, status, dismissed_source_hash,
                handed_off_to, handed_off_at, note, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
            ON CONFLICT(id) DO UPDATE SET
                source_id = excluded.source_id,
                source_hash = excluded.source_hash,
                source_label = excluded.source_label,
                source_deep_link = excluded.source_deep_link,
                title = excluded.title,
                reason = excluded.reason,
                excerpt = excluded.excerpt,
                confidence = excluded.confidence,
                status = excluded.status,
                dismissed_source_hash = excluded.dismissed_source_hash,
                handed_off_to = excluded.handed_off_to,
                handed_off_at = excluded.handed_off_at,
                note = excluded.note,
                updated_at = excluded.updated_at
            """, params: [
                .text(item.id),
                .text(item.dedupKey),
                .text(item.sourceKind.rawValue),
                .text(item.sourceID),
                .text(item.sourceHash),
                .text(item.sourceLabel),
                .optionalText(item.sourceDeepLink),
                .text(item.kind.rawValue),
                .text(item.title),
                .text(item.reason),
                .text(item.excerpt),
                .double(item.confidence),
                .text(item.status.rawValue),
                .optionalText(item.dismissedSourceHash),
                .optionalText(item.handedOffTo),
                .optionalDouble(item.handedOffAt?.timeIntervalSince1970),
                .optionalText(item.note),
                .double(item.createdAt.timeIntervalSince1970),
                .double(item.updatedAt.timeIntervalSince1970),
            ])
    }

    private static func decodeDocument(_ stmt: OpaquePointer) -> ReviewDocument {
        ReviewDocument(
            id: text(stmt, 0),
            title: text(stmt, 1),
            kind: ReviewDocumentKind(rawValue: text(stmt, 2)) ?? .plan,
            sourceKind: ReviewSourceKind(rawValue: text(stmt, 3)) ?? .file,
            sourceID: text(stmt, 4),
            sourceLabel: text(stmt, 5),
            sourceDeepLink: optionalText(stmt, 6),
            projectName: optionalText(stmt, 7),
            status: ReviewDocumentStatus(rawValue: text(stmt, 8)) ?? .ready,
            currentRevisionHash: text(stmt, 9),
            createdAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 10)),
            updatedAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 11)),
            archivedAt: optionalDate(stmt, 12))
    }

    private static func decodeRevision(_ stmt: OpaquePointer) throws -> ReviewRevision {
        let pagesData = Data(text(stmt, 6).utf8)
        let pages = try JSONDecoder().decode([ReviewRenderedPage].self, from: pagesData)
        return ReviewRevision(
            documentID: text(stmt, 0),
            revisionHash: text(stmt, 1),
            shortHash: text(stmt, 2),
            sourceMarkdown: text(stmt, 3),
            pdfRelativePath: optionalText(stmt, 4),
            pagePreset: ReviewPagePreset(rawValue: text(stmt, 5)) ?? .a5,
            pages: pages,
            laidOutPageCount: Int(sqlite3_column_int64(stmt, 7)),
            truncated: sqlite3_column_int64(stmt, 8) != 0,
            remainderHash: optionalText(stmt, 9),
            overOnePageWarning: sqlite3_column_int64(stmt, 10) != 0,
            createdAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 11)))
    }

    private static func decodeAnnotation(_ stmt: OpaquePointer) throws -> ReviewAnnotation {
        let decoder = JSONDecoder()
        let rect: ReviewNormalizedRect? = optionalText(stmt, 5).flatMap {
            try? decoder.decode(ReviewNormalizedRect.self, from: Data($0.utf8))
        }
        let strokes = (try? decoder.decode([ReviewInkStroke].self, from: Data(text(stmt, 6).utf8))) ?? []
        let textRange: ReviewTextRange? = optionalText(stmt, 8).flatMap {
            try? decoder.decode(ReviewTextRange.self, from: Data($0.utf8))
        }
        return ReviewAnnotation(
            id: text(stmt, 0),
            documentID: text(stmt, 1),
            revisionHash: text(stmt, 2),
            pageIndex: Int(sqlite3_column_int64(stmt, 3)),
            kind: ReviewAnnotationKind(rawValue: text(stmt, 4)) ?? .ink,
            rect: rect,
            strokes: strokes,
            pencilKitDataBase64: optionalText(stmt, 7),
            textRange: textRange,
            excerpt: optionalText(stmt, 9),
            typedText: optionalText(stmt, 10),
            transcribedText: optionalText(stmt, 11),
            transcriptionAccepted: sqlite3_column_int64(stmt, 12) != 0,
            createdAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 13)),
            updatedAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 14)),
            sourceDevice: optionalText(stmt, 15))
    }

    private static func decodeFollowUp(_ stmt: OpaquePointer) -> ReviewFollowUp {
        ReviewFollowUp(
            id: text(stmt, 0),
            dedupKey: text(stmt, 1),
            sourceKind: ReviewFollowUpSourceKind(rawValue: text(stmt, 2)) ?? .plan,
            sourceID: text(stmt, 3),
            sourceHash: text(stmt, 4),
            sourceLabel: text(stmt, 5),
            sourceDeepLink: optionalText(stmt, 6),
            kind: ReviewFollowUpKind(rawValue: text(stmt, 7)) ?? .unfinished,
            title: text(stmt, 8),
            reason: text(stmt, 9),
            excerpt: text(stmt, 10),
            confidence: sqlite3_column_double(stmt, 11),
            status: ReviewFollowUpStatus(rawValue: text(stmt, 12)) ?? .open,
            dismissedSourceHash: optionalText(stmt, 13),
            handedOffTo: optionalText(stmt, 14),
            handedOffAt: optionalDate(stmt, 15),
            note: optionalText(stmt, 16),
            createdAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 17)),
            updatedAt: Date(timeIntervalSince1970: sqlite3_column_double(stmt, 18)))
    }
}
