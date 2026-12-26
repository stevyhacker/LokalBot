import Foundation
import SQLite3

struct T3CodeSessionReader: CodingAgentSessionReader {
    var agent: CodingAgentKind { .t3Code }
    var root: URL
    var now: @Sendable () -> Date
    var memoryLimit: Int

    init(
        root: URL = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".t3/userdata", isDirectory: true),
        now: @escaping @Sendable () -> Date = { Date() },
        memoryLimit: Int = T3ThreadMemory.byteLimit
    ) {
        self.root = root
        self.now = now
        self.memoryLimit = memoryLimit
    }

    func transcripts(in interval: DateInterval) -> CodingAgentReadResult {
        transcripts(in: interval, cache: nil)
    }

    func transcripts(in interval: DateInterval, cache: CodingAgentParseCache?) -> CodingAgentReadResult {
        var result = CodingAgentReadResult()
        var seenThreadIDs: Set<String> = []

        let v2URL = root.appendingPathComponent("statev2.sqlite")
        if let meta = Self.databaseMetadata(at: v2URL), meta.modified >= interval.start {
            do {
                let db = try T3ReadOnlyDatabase(url: v2URL)
                result.filesRead += 1
                result.bytesRead += meta.size
                if try db.tableExists("orchestration_v2_projection_threads") {
                    var memory: T3ThreadMemory? = cache?.value(for: v2URL.path)
                    let loaded = try Self.readV2(
                        db: db, in: interval, at: now(),
                        memoryLimit: memoryLimit, memory: &memory)
                    if let memory { cache?.store(memory, for: v2URL.path) }
                    result.claimedSessions.formUnion(loaded.claimed)
                    for transcript in loaded.transcripts where seenThreadIDs.insert(transcript.sessionID).inserted {
                        result.transcripts.append(transcript)
                    }
                }
            } catch {
                result.unreadableFiles.append(v2URL.path)
            }
        }

        let v1URL = root.appendingPathComponent("state.sqlite")
        if let meta = Self.databaseMetadata(at: v1URL), meta.modified >= interval.start {
            do {
                let db = try T3ReadOnlyDatabase(url: v1URL)
                result.filesRead += 1
                result.bytesRead += meta.size
                if try db.tableExists("projection_threads") {
                    let loaded = try Self.readV1(db: db, in: interval, skipping: seenThreadIDs)
                    result.claimedSessions.formUnion(loaded.claimed)
                    for transcript in loaded.transcripts where seenThreadIDs.insert(transcript.sessionID).inserted {
                        result.transcripts.append(transcript)
                    }
                }
            } catch {
                result.unreadableFiles.append(v1URL.path)
            }
        }

        result.transcripts.sort { $0.sessionID < $1.sessionID }
        return result
    }

    fileprivate struct ThreadHeader: Equatable, Sendable {
        var id: String
        var title: String?
        var workingDirectory: String?
        var branch: String?
        var createdAt: Date?
        var updatedAt: String?
        var pullRequestsJSON: String?
    }

    private static func readV2(
        db: T3ReadOnlyDatabase, in interval: DateInterval, at now: Date,
        memoryLimit: Int, memory: inout T3ThreadMemory?
    ) throws -> (transcripts: [CodingAgentTranscript], claimed: Set<CodingAgentSessionKey>) {
        let wideStart = isoUTC(interval.start.addingTimeInterval(-14 * 3_600))
        let wideEnd = isoUTC(interval.end.addingTimeInterval(14 * 3_600))

        var claimed: Set<CodingAgentSessionKey> = []
        if try db.tableExists("orchestration_v2_projection_provider_threads") {
            let sql = """
                SELECT driver, json_extract(payload_json, '$.nativeThreadRef.nativeId')
                FROM orchestration_v2_projection_provider_threads
                WHERE driver IN ('claudeAgent', 'codex')
                  AND updated_at >= ?1
                  AND (json_extract(payload_json, '$.createdAt') IS NULL
                       OR json_extract(payload_json, '$.createdAt') < ?2)
                  AND json_extract(payload_json, '$.nativeThreadRef.nativeId') IS NOT NULL
                """
            try db.forEachRow(sql, bind: [wideStart, wideEnd]) { stmt in
                guard let driver = Self.columnText(stmt, 0),
                      let nativeID = Self.columnText(stmt, 1), !nativeID.isEmpty,
                      let kind = Self.nativeAgentKind(for: driver) else { return }
                claimed.insert(CodingAgentSessionKey(agent: kind, sessionID: nativeID))
            }
        }

        let hasProjects = try db.tableExists("projection_projects")
        let threadsSQL = hasProjects
            ? """
                SELECT t.thread_id, t.title, t.created_at,
                       json_extract(t.payload_json, '$.branch'),
                       json_extract(t.payload_json, '$.worktreePath'),
                       json_extract(t.payload_json, '$.lineage.parentThreadId'),
                       json_extract(t.payload_json, '$.lineage.relationshipToParent'),
                       json_extract(t.payload_json, '$.pullRequests'),
                       p.workspace_root, t.updated_at
                FROM orchestration_v2_projection_threads t
                LEFT JOIN projection_projects p ON t.project_id = p.project_id
                WHERE t.deleted_at IS NULL
                  AND t.updated_at >= ?1
                  AND t.created_at < ?2
                """
            : """
                SELECT t.thread_id, t.title, t.created_at,
                       json_extract(t.payload_json, '$.branch'),
                       json_extract(t.payload_json, '$.worktreePath'),
                       json_extract(t.payload_json, '$.lineage.parentThreadId'),
                       json_extract(t.payload_json, '$.lineage.relationshipToParent'),
                       json_extract(t.payload_json, '$.pullRequests'),
                       NULL, t.updated_at
                FROM orchestration_v2_projection_threads t
                WHERE t.deleted_at IS NULL
                  AND t.updated_at >= ?1
                  AND t.created_at < ?2
                """

        var threads: [String: ThreadHeader] = [:]
        try db.forEachRow(threadsSQL, bind: [wideStart, wideEnd]) { stmt in
            guard let id = Self.columnText(stmt, 0), !id.isEmpty else { return }
            let parentID = Self.columnText(stmt, 5)
            let relationship = Self.columnText(stmt, 6)
            guard !Self.isSubagentThread(id: id, parentThreadID: parentID, relationship: relationship) else {
                return
            }
            let workspaceRoot = Self.nonEmpty(Self.columnText(stmt, 8))
            let worktreePath = Self.nonEmpty(Self.columnText(stmt, 4))
            let rawBranch = Self.nonEmpty(Self.columnText(stmt, 3))
            let branch = rawBranch == "HEAD" ? nil : rawBranch
            threads[id] = ThreadHeader(
                id: id,
                title: Self.columnText(stmt, 1).flatMap(CodingAgentText.title),
                workingDirectory: workspaceRoot ?? worktreePath,
                branch: branch,
                createdAt: CodingAgentTimestamp.date(Self.columnText(stmt, 2)),
                updatedAt: Self.columnText(stmt, 9),
                pullRequestsJSON: Self.columnText(stmt, 7))
        }
        guard !threads.isEmpty else { return ([], claimed) }

        var eventsByThread: [String: [CodingAgentEvent]] = [:]
        var consultedByThread: Set<String> = []

        for (threadID, header) in threads {
            for pr in Self.linkedPullRequests(in: header.pullRequestsJSON, fallback: header.createdAt)
            where interval.contains(pr.at) {
                eventsByThread[threadID, default: []].append(CodingAgentEvent(at: pr.at, kind: .pullRequest(pr.url)))
            }
        }
        if try db.tableExists("projection_thread_pull_requests") {
            let prSQL = """
                SELECT thread_id, url, linked_at
                FROM projection_thread_pull_requests
                WHERE linked_at >= ?1 AND linked_at < ?2
                """
            try db.forEachRow(prSQL, bind: [wideStart, wideEnd]) { stmt in
                guard let threadID = Self.columnText(stmt, 0), threads[threadID] != nil,
                      let url = Self.columnText(stmt, 1),
                      let at = CodingAgentTimestamp.date(Self.columnText(stmt, 2)),
                      interval.contains(at) else { return }
                for valid in CodingAgentText.pullRequestURLs(in: url) {
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .pullRequest(valid)))
                }
            }
        }

        let source = T3ThreadMemory.Source(
            database: db.identity ?? "", schemaVersion: try db.schemaVersion(), interval: interval, timeZone: .current)
        let activity = db.identity != nil ? Self.threadActivity(db: db, threadIDs: threads.keys.sorted()) : [:]
        let stamps = activity.reduce(into: [String: T3ThreadMemory.Stamp]()) { stamps, entry in
            guard let header = threads[entry.key] else { return }
            stamps[entry.key] = T3ThreadMemory.Stamp(
                header: header, pullRequests: eventsByThread[entry.key] ?? [], activity: entry.value)
        }
        let remembered = memory?.entries(from: source, at: now) ?? [:]
        let changed = threads.keys.sorted().filter { id in
            guard let stamp = stamps[id] else { return true }
            return remembered[id]?.stamp != stamp
        }
        let changedIDs = try Self.jsonArray(changed)
        consultedByThread.formUnion(memory?.consultedThreadIDs ?? [])

        if !changed.isEmpty, try db.tableExists("orchestration_v2_projection_messages") {
            let msgSQL = """
                SELECT thread_id, role, created_at, updated_at,
                       json_extract(payload_json, '$.text'),
                       json_extract(payload_json, '$.createdBy'),
                       json_extract(payload_json, '$.creationSource')
                FROM orchestration_v2_projection_messages
                WHERE created_at >= ?1 AND created_at < ?2
                  AND thread_id IN (SELECT value FROM json_each(?3))
                ORDER BY thread_id, created_at, message_id
                """
            try db.forEachRow(msgSQL, bind: [wideStart, wideEnd, changedIDs]) { stmt in
                guard let threadID = Self.columnText(stmt, 0), threads[threadID] != nil,
                      let role = Self.columnText(stmt, 1),
                      let createdAt = CodingAgentTimestamp.date(Self.columnText(stmt, 2)) else { return }
                let updatedAt = CodingAgentTimestamp.date(Self.columnText(stmt, 3))
                let text = Self.columnText(stmt, 4) ?? ""
                let createdBy = Self.columnText(stmt, 5)
                let creationSource = Self.columnText(stmt, 6)

                if role == "user" {
                    guard interval.contains(createdAt) else { return }
                    if createdBy == "agent" {
                        if creationSource == "schedule" {
                            let label = CodingAgentText.sanitized(text, maxCharacters: 80)
                            let prompt = label.isEmpty ? "Scheduled task: unnamed" : "Scheduled task: \(label)"
                            eventsByThread[threadID, default: []].append(
                                CodingAgentEvent(at: createdAt, kind: .prompt(prompt)))
                        } else {
                            eventsByThread[threadID, default: []].append(
                                CodingAgentEvent(at: createdAt, kind: .activity))
                        }
                    } else if let prompt = CodingAgentText.prompt(text) {
                        eventsByThread[threadID, default: []].append(
                            CodingAgentEvent(at: createdAt, kind: .prompt(prompt)))
                    } else {
                        eventsByThread[threadID, default: []].append(
                            CodingAgentEvent(at: createdAt, kind: .activity))
                    }
                } else if role == "assistant" {
                    let at = updatedAt.flatMap { interval.contains($0) ? $0 : nil } ?? createdAt
                    guard interval.contains(at) else { return }
                    if let reply = CodingAgentText.reply(text) {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .reply(reply)))
                    } else {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .activity))
                    }
                }
            }
        }

        if !changed.isEmpty, try db.tableExists("orchestration_v2_projection_turn_items") {
            let itemSQL = """
                SELECT thread_id, type, updated_at,
                       json_extract(payload_json, '$.startedAt'),
                       json_extract(payload_json, '$.completedAt'),
                       CASE type
                           WHEN 'command_execution' THEN json_extract(payload_json, '$.input')
                           ELSE NULL
                       END,
                       CASE type
                           WHEN 'file_change' THEN json_extract(payload_json, '$.fileName')
                           ELSE NULL
                       END,
                       CASE type
                           WHEN 'file_change' THEN json_extract(payload_json, '$.changes')
                           ELSE NULL
                       END,
                       CASE type
                           WHEN 'dynamic_tool' THEN json_extract(payload_json, '$.toolName')
                           ELSE NULL
                       END,
                       CASE type
                           WHEN 'dynamic_tool' THEN json_extract(payload_json, '$.input')
                           ELSE NULL
                       END
                FROM orchestration_v2_projection_turn_items
                WHERE updated_at >= ?1
                  AND COALESCE(json_extract(payload_json, '$.startedAt'), updated_at) < ?2
                  AND type NOT IN ('user_message', 'assistant_message')
                  AND thread_id IN (SELECT value FROM json_each(?3))
                ORDER BY thread_id, ordinal, turn_item_id
                """
            try db.forEachRow(itemSQL, bind: [wideStart, wideEnd, changedIDs]) { stmt in
                guard let threadID = Self.columnText(stmt, 0),
                      let header = threads[threadID],
                      let type = Self.columnText(stmt, 1) else { return }
                let updatedAt = CodingAgentTimestamp.date(Self.columnText(stmt, 2))
                let startedAt = CodingAgentTimestamp.date(Self.columnText(stmt, 3))
                let completedAt = CodingAgentTimestamp.date(Self.columnText(stmt, 4))
                let rawAt = (type == "file_change" ? (completedAt ?? startedAt) : (startedAt ?? completedAt))
                    ?? updatedAt
                guard let at = rawAt, interval.contains(at) else { return }

                switch type {
                case "command_execution":
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .toolCall))
                    if let command = Self.columnText(stmt, 5), !command.isEmpty {
                        if CodingAgentText.readsLokalBot(command: command) {
                            consultedByThread.insert(threadID)
                        }
                        for action in CodingAgentText.actions(inCommand: command) {
                            eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .action(action)))
                        }
                        for url in CodingAgentText.pullRequestURLs(in: command) {
                            eventsByThread[threadID, default: []].append(
                                CodingAgentEvent(at: at, kind: .pullRequest(url)))
                        }
                    }
                case "file_change":
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .toolCall))
                    let paths = Self.fileChangePaths(
                        fileName: Self.columnText(stmt, 6), changesJSON: Self.columnText(stmt, 7))
                    for path in paths {
                        let named = CodingAgentText.displayPath(path, workingDirectory: header.workingDirectory)
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .fileChange(named)))
                    }
                case "dynamic_tool":
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .toolCall))
                    let toolName = Self.columnText(stmt, 8) ?? ""
                    if CodingAgentText.readsLokalBot(toolName: toolName) {
                        consultedByThread.insert(threadID)
                    }
                    let inputObject = Self.jsonObject(Self.columnText(stmt, 9))
                    let prEvents = CodingAgentText.pullRequestEvents(
                        toolName: toolName,
                        title: inputObject?["title"] as? String,
                        number: inputObject?["number"] as? Int,
                        url: inputObject?["url"] as? String,
                        urls: inputObject?["urls"] as? [String] ?? [])
                    for kind in prEvents {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: kind))
                    }
                case "file_search", "web_search", "subagent":
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .toolCall))
                default:
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .activity))
                }
            }
        }

        if try db.tableExists("orchestration_v2_projection_turn_items") {
            let checkSQL = """
                SELECT DISTINCT thread_id, type,
                       CASE type
                           WHEN 'command_execution' THEN json_extract(payload_json, '$.input')
                           WHEN 'dynamic_tool' THEN json_extract(payload_json, '$.toolName')
                           ELSE NULL
                       END
                FROM orchestration_v2_projection_turn_items
                WHERE rowid IN (
                    SELECT rowid FROM orchestration_v2_projection_turn_items
                    WHERE type IN ('command_execution', 'dynamic_tool')
                      AND thread_id IN (SELECT value FROM json_each(?1)))
                  AND payload_json LIKE '%lokalbot%'
                """
            let unflagged = try Self.jsonArray(threads.keys.filter { !consultedByThread.contains($0) })
            try db.forEachRow(checkSQL, bind: [unflagged]) { stmt in
                guard let threadID = Self.columnText(stmt, 0),
                      threads[threadID] != nil,
                      !consultedByThread.contains(threadID),
                      let type = Self.columnText(stmt, 1),
                      let value = Self.columnText(stmt, 2) else { return }
                if (type == "command_execution" && CodingAgentText.readsLokalBot(command: value))
                    || (type == "dynamic_tool" && CodingAgentText.readsLokalBot(toolName: value)) {
                    consultedByThread.insert(threadID)
                }
            }
        }

        var next = T3ThreadMemory(
            source: source, fullReadAt: remembered.isEmpty ? now : memory?.fullReadAt ?? now,
            consultedThreadIDs: consultedByThread)
        let changedThreads = Set(changed)
        var transcripts: [CodingAgentTranscript] = []
        for (threadID, header) in threads.sorted(by: { $0.key < $1.key }) {
            var transcript = remembered[threadID]?.transcript
            if changedThreads.contains(threadID) {
                let rawEvents = eventsByThread[threadID] ?? []
                transcript = rawEvents.contains(where: { !$0.isAnnotation })
                    ? CodingAgentTranscript(
                        agent: .t3Code,
                        sessionID: threadID,
                        title: header.title,
                        workingDirectory: header.workingDirectory,
                        branch: header.branch,
                        events: CodingAgentBurstBuilder.compactingActivity(rawEvents))
                    : nil
            }
            if consultedByThread.contains(threadID) { transcript?.consultedLokalBot = true }
            if let stamp = stamps[threadID] {
                next.remember(.init(stamp: stamp, transcript: transcript), for: threadID, limit: memoryLimit)
            }
            if let transcript { transcripts.append(transcript) }
        }
        memory = next
        return (transcripts, claimed)
    }

    private static func threadActivity(db: T3ReadOnlyDatabase, threadIDs: [String]) -> [String: String] {
        let itemsSQL = """
            SELECT thread_id, type || ' ' || status || ' ' || COUNT(*) || ' ' || SUM(rowid)
            FROM orchestration_v2_projection_turn_items
            WHERE thread_id IN (SELECT value FROM json_each(?1))
            GROUP BY thread_id, type, status
            """
        let messagesSQL = """
            SELECT thread_id, COUNT(*) || ' ' || SUM(rowid) || ' ' || MAX(created_at)
            FROM orchestration_v2_projection_messages
            WHERE thread_id IN (SELECT value FROM json_each(?1))
            GROUP BY thread_id
            """
        var activity = Dictionary(uniqueKeysWithValues: threadIDs.map { ($0, "") })
        do {
            let ids = try jsonArray(threadIDs)
            for sql in [itemsSQL, messagesSQL] {
                try db.forEachRow(sql, bind: [ids]) { stmt in
                    guard let id = columnText(stmt, 0), let summary = columnText(stmt, 1) else { return }
                    activity[id, default: ""] += summary + "\n"
                }
            }
            return activity
        } catch {
            return [:]
        }
    }

    private static func readV1(
        db: T3ReadOnlyDatabase, in interval: DateInterval, skipping existingIDs: Set<String>
    ) throws -> (transcripts: [CodingAgentTranscript], claimed: Set<CodingAgentSessionKey>) {
        let wideStart = isoUTC(interval.start.addingTimeInterval(-14 * 3_600))
        let wideEnd = isoUTC(interval.end.addingTimeInterval(14 * 3_600))

        var claimed: Set<CodingAgentSessionKey> = []
        if try db.tableExists("projection_thread_sessions") {
            let sql = """
                SELECT provider_name, provider_session_id, provider_thread_id
                FROM projection_thread_sessions
                WHERE updated_at >= ?1
                """
            try db.forEachRow(sql, bind: [wideStart]) { stmt in
                guard let provider = Self.columnText(stmt, 0),
                      let kind = Self.nativeAgentKind(for: provider) else { return }
                for col: Int32 in [1, 2] {
                    if let id = Self.nonEmpty(Self.columnText(stmt, col)) {
                        claimed.insert(CodingAgentSessionKey(agent: kind, sessionID: id))
                    }
                }
            }
        }

        let hasProjects = try db.tableExists("projection_projects")
        let threadsSQL = hasProjects
            ? """
                SELECT t.thread_id, t.title, t.branch, t.worktree_path, p.workspace_root
                FROM projection_threads t
                LEFT JOIN projection_projects p ON t.project_id = p.project_id
                WHERE t.deleted_at IS NULL AND t.updated_at >= ?1 AND t.created_at < ?2
                """
            : """
                SELECT t.thread_id, t.title, t.branch, t.worktree_path, NULL
                FROM projection_threads t
                WHERE t.deleted_at IS NULL AND t.updated_at >= ?1 AND t.created_at < ?2
                """

        var threads: [String: ThreadHeader] = [:]
        try db.forEachRow(threadsSQL, bind: [wideStart, wideEnd]) { stmt in
            guard let id = Self.columnText(stmt, 0), !id.isEmpty,
                  !existingIDs.contains(id),
                  !Self.isSubagentThread(id: id, parentThreadID: nil, relationship: nil) else { return }
            let workspaceRoot = Self.nonEmpty(Self.columnText(stmt, 4))
            let worktreePath = Self.nonEmpty(Self.columnText(stmt, 3))
            let rawBranch = Self.nonEmpty(Self.columnText(stmt, 2))
            threads[id] = ThreadHeader(
                id: id,
                title: Self.columnText(stmt, 1).flatMap(CodingAgentText.title),
                workingDirectory: workspaceRoot ?? worktreePath,
                branch: rawBranch == "HEAD" ? nil : rawBranch)
        }
        guard !threads.isEmpty else { return ([], claimed) }

        var eventsByThread: [String: [CodingAgentEvent]] = [:]
        if try db.tableExists("projection_thread_messages") {
            let sql = """
                SELECT thread_id, role, text, created_at, updated_at
                FROM projection_thread_messages
                WHERE created_at >= ?1 AND created_at < ?2
                ORDER BY created_at, message_id
                """
            try db.forEachRow(sql, bind: [wideStart, wideEnd]) { stmt in
                guard let threadID = Self.columnText(stmt, 0), threads[threadID] != nil,
                      let role = Self.columnText(stmt, 1),
                      let createdAt = CodingAgentTimestamp.date(Self.columnText(stmt, 3)) else { return }
                let text = Self.columnText(stmt, 2) ?? ""
                let updatedAt = CodingAgentTimestamp.date(Self.columnText(stmt, 4))
                if role == "user", interval.contains(createdAt) {
                    if let prompt = CodingAgentText.prompt(text) {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: createdAt, kind: .prompt(prompt)))
                    } else {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: createdAt, kind: .activity))
                    }
                } else if role == "assistant" {
                    let at = updatedAt.flatMap { interval.contains($0) ? $0 : nil } ?? createdAt
                    guard interval.contains(at) else { return }
                    if let reply = CodingAgentText.reply(text) {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .reply(reply)))
                    } else {
                        eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .activity))
                    }
                }
            }
        }

        if try db.tableExists("projection_thread_pull_requests") {
            let sql = """
                SELECT thread_id, url, linked_at
                FROM projection_thread_pull_requests
                WHERE linked_at >= ?1 AND linked_at < ?2
                """
            try db.forEachRow(sql, bind: [wideStart, wideEnd]) { stmt in
                guard let threadID = Self.columnText(stmt, 0), threads[threadID] != nil,
                      let url = Self.columnText(stmt, 1),
                      let at = CodingAgentTimestamp.date(Self.columnText(stmt, 2)),
                      interval.contains(at) else { return }
                for valid in CodingAgentText.pullRequestURLs(in: url) {
                    eventsByThread[threadID, default: []].append(CodingAgentEvent(at: at, kind: .pullRequest(valid)))
                }
            }
        }

        var transcripts: [CodingAgentTranscript] = []
        for (threadID, header) in threads {
            let rawEvents = eventsByThread[threadID] ?? []
            guard rawEvents.contains(where: { !$0.isAnnotation }) else { continue }
            transcripts.append(CodingAgentTranscript(
                agent: .t3Code,
                sessionID: threadID,
                title: header.title,
                workingDirectory: header.workingDirectory,
                branch: header.branch,
                events: CodingAgentBurstBuilder.compactingActivity(rawEvents)))
        }
        return (transcripts, claimed)
    }

    private static func databaseMetadata(at url: URL) -> (modified: Date, size: Int)? {
        guard let values = try? url.resourceValues(forKeys: [
            .isRegularFileKey, .contentModificationDateKey, .fileSizeKey,
        ]), values.isRegularFile == true, let modified = values.contentModificationDate else { return nil }
        var latest = modified
        var totalSize = values.fileSize ?? 0
        let wal = URL(fileURLWithPath: url.path + "-wal")
        if let walValues = try? wal.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]) {
            if let walModified = walValues.contentModificationDate, walModified > latest {
                latest = walModified
            }
            totalSize += walValues.fileSize ?? 0
        }
        return (latest, totalSize)
    }

    private static func isSubagentThread(id: String, parentThreadID: String?, relationship: String?) -> Bool {
        if let parentThreadID, !parentThreadID.isEmpty { return true }
        if relationship == "subagent" { return true }
        return id.hasPrefix("thread:delegated-task:") || id.hasPrefix("thread:subagent:")
    }

    private static func nativeAgentKind(for driver: String) -> CodingAgentKind? {
        switch driver.lowercased() {
        case "claudeagent", "claude", "claude-code": .claudeCode
        case "codex": .codex
        default: nil
        }
    }

    private static func linkedPullRequests(
        in json: String?, fallback: Date?
    ) -> [(url: String, at: Date)] {
        guard let json, let data = json.data(using: .utf8),
              let array = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] else { return [] }
        var result: [(url: String, at: Date)] = []
        for entry in array {
            guard let rawURL = entry["url"] as? String,
                  let at = CodingAgentTimestamp.date(entry["linkedAt"] as? String) ?? fallback else { continue }
            for url in CodingAgentText.pullRequestURLs(in: rawURL) {
                result.append((url, at))
            }
        }
        return result
    }

    private static func fileChangePaths(fileName: String?, changesJSON: String?) -> [String] {
        var paths: [String] = []
        if let changesJSON, let data = changesJSON.data(using: .utf8),
           let array = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] {
            for entry in array {
                if let path = entry["path"] as? String, !path.isEmpty, !paths.contains(path) {
                    paths.append(path)
                }
            }
        }
        if paths.isEmpty, let fileName, !fileName.isEmpty {
            paths.append(fileName)
        }
        return paths
    }

    private static func jsonArray(_ values: [String]) throws -> String {
        String(decoding: try JSONEncoder().encode(values), as: UTF8.self)
    }

    private static func jsonObject(_ raw: String?) -> [String: Any]? {
        guard let raw, raw.hasPrefix("{"), let data = raw.data(using: .utf8) else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }

    private static func columnText(_ stmt: OpaquePointer, _ index: Int32) -> String? {
        guard sqlite3_column_type(stmt, index) != SQLITE_NULL,
              let pointer = sqlite3_column_text(stmt, index) else { return nil }
        return String(cString: pointer)
    }

    private static func nonEmpty(_ value: String?) -> String? {
        guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }

    private static func isoUTC(_ date: Date) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        return formatter.string(from: date)
    }
}

struct T3ThreadMemory: Sendable {
    struct Source: Equatable, Sendable {
        var database: String
        var schemaVersion: String
        var interval: DateInterval
        var timeZone: TimeZone
    }

    struct Stamp: Equatable, Sendable {
        fileprivate var header: T3CodeSessionReader.ThreadHeader
        fileprivate var pullRequests: [CodingAgentEvent]
        fileprivate var activity: String
    }

    struct Entry: Sendable {
        var stamp: Stamp
        var transcript: CodingAgentTranscript?

        var approximateBytes: Int {
            let events = (transcript?.events ?? []) + stamp.pullRequests
            return events.reduce(stamp.activity.utf8.count + (stamp.header.pullRequestsJSON?.utf8.count ?? 0) + 512) {
                $0 + MemoryLayout<CodingAgentEvent>.stride + $1.kind.textBytes
            }
        }
    }

    static let byteLimit = 32 * 1_024 * 1_024
    static let fullReadInterval: TimeInterval = 6 * 3_600

    let source: Source
    let fullReadAt: Date
    let consultedThreadIDs: Set<String>
    private(set) var entries: [String: Entry] = [:]
    private(set) var approximateBytes = 0

    init(source: Source, fullReadAt: Date, consultedThreadIDs: Set<String>) {
        self.source = source
        self.fullReadAt = fullReadAt
        self.consultedThreadIDs = consultedThreadIDs
    }

    func entries(from source: Source, at now: Date) -> [String: Entry] {
        let age = now.timeIntervalSince(fullReadAt)
        return self.source == source && age >= 0 && age < Self.fullReadInterval ? entries : [:]
    }

    mutating func remember(_ entry: Entry, for threadID: String, limit: Int) {
        let bytes = entry.approximateBytes
        guard approximateBytes + bytes <= limit else { return }
        approximateBytes += bytes
        entries[threadID] = entry
    }
}

private extension CodingAgentEvent.Kind {
    var textBytes: Int {
        switch self {
        case .prompt(let text), .reply(let text), .fileChange(let text), .pullRequest(let text): text.utf8.count
        case .action(let action): action.summary.utf8.count
        case .toolCall, .activity: 0
        }
    }
}

private final class T3ReadOnlyDatabase {
    enum ReadError: Error {
        case open(Int32)
        case query(Int32)
    }

    private static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
    private let handle: OpaquePointer
    private let snapshotDirectory: URL?
    let identity: String?

    init(url: URL) throws {
        if let staged = Self.stageSnapshot(of: url) {
            let live = Self.open(url: staged.databaseURL, immutable: false)
            if let opened = live ?? Self.open(url: staged.databaseURL, immutable: true) {
                handle = opened
                snapshotDirectory = staged.directory
                identity = live != nil || !staged.hasLog ? staged.identity : nil
                return
            }
        }
        if let opened = Self.open(url: url, immutable: true) {
            handle = opened
            snapshotDirectory = nil
            identity = nil
            return
        }
        throw ReadError.open(SQLITE_CANTOPEN)
    }

    deinit {
        sqlite3_close(handle)
        if let snapshotDirectory {
            try? FileManager.default.removeItem(at: snapshotDirectory)
        }
    }

    private static func stageSnapshot(of url: URL) -> (directory: URL, databaseURL: URL, identity: String?, hasLog: Bool)? {
        let fm = FileManager.default
        guard fm.fileExists(atPath: url.path) else { return nil }
        let dir = fm.temporaryDirectory.appendingPathComponent("lokalbot-t3-\(UUID().uuidString)", isDirectory: true)
        do {
            try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            let copied = dir.appendingPathComponent(url.lastPathComponent)
            let before = fileVersion(of: url)
            try fm.copyItem(at: url, to: copied)
            for suffix in ["-wal", "-shm"] {
                let sidecar = URL(fileURLWithPath: url.path + suffix)
                if fm.fileExists(atPath: sidecar.path) {
                    try? fm.copyItem(at: sidecar, to: URL(fileURLWithPath: copied.path + suffix))
                }
            }
            let log = fileVersion(of: URL(fileURLWithPath: copied.path + "-wal"))
            let missedLog = log == nil && fm.fileExists(atPath: url.path + "-wal")
            let isStable = before == fileVersion(of: url) && !missedLog
            return (dir, copied, isStable ? before?.identity : nil, log.map { $0.size > 0 } ?? false)
        } catch {
            try? fm.removeItem(at: dir)
            return nil
        }
    }

    private struct FileVersion: Equatable {
        var identity: String
        var modified: Date
        var size: Int
    }

    private static func fileVersion(of url: URL) -> FileVersion? {
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              let device = attributes[.systemNumber] as? Int,
              let inode = attributes[.systemFileNumber] as? Int, inode != 0,
              let created = attributes[.creationDate] as? Date,
              let modified = attributes[.modificationDate] as? Date,
              let size = attributes[.size] as? Int else { return nil }
        return FileVersion(
            identity: "\(device) \(inode) \(created.timeIntervalSince1970)", modified: modified, size: size)
    }

    func schemaVersion() throws -> String {
        var version = ""
        try forEachRow("PRAGMA schema_version") { version = String(sqlite3_column_int64($0, 0)) }
        return version
    }

    func tableExists(_ name: String) throws -> Bool {
        var exists = false
        try forEachRow(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            bind: [name]
        ) { _ in exists = true }
        return exists
    }

    func forEachRow(_ sql: String, bind values: [String] = [], _ body: (OpaquePointer) -> Void) throws {
        var stmt: OpaquePointer?
        let prepared = sqlite3_prepare_v2(handle, sql, -1, &stmt, nil)
        guard prepared == SQLITE_OK, let stmt else { throw ReadError.query(prepared) }
        defer { sqlite3_finalize(stmt) }
        for (index, value) in values.enumerated() {
            let bound = sqlite3_bind_text(stmt, Int32(index + 1), value, -1, Self.transient)
            guard bound == SQLITE_OK else { throw ReadError.query(bound) }
        }
        var step = sqlite3_step(stmt)
        while step == SQLITE_ROW {
            body(stmt)
            step = sqlite3_step(stmt)
        }
        guard step == SQLITE_DONE else { throw ReadError.query(step) }
    }

    private static func open(url: URL, immutable: Bool) -> OpaquePointer? {
        let query = immutable ? "?mode=ro&immutable=1" : "?mode=ro"
        let uri = URL(fileURLWithPath: url.path).absoluteString + query
        var opened: OpaquePointer?
        let status = sqlite3_open_v2(uri, &opened, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, nil)
        guard status == SQLITE_OK, let opened else {
            if let opened { sqlite3_close(opened) }
            return nil
        }
        sqlite3_busy_timeout(opened, 2_000)
        var stmt: OpaquePointer?
        let probe = sqlite3_prepare_v2(opened, "SELECT 1 FROM sqlite_master LIMIT 1", -1, &stmt, nil)
        if probe == SQLITE_OK, let stmt {
            let step = sqlite3_step(stmt)
            sqlite3_finalize(stmt)
            if step == SQLITE_ROW || step == SQLITE_DONE { return opened }
        } else if let stmt {
            sqlite3_finalize(stmt)
        }
        sqlite3_close(opened)
        return nil
    }
}
