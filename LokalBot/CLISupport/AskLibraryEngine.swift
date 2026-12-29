import Darwin
import Foundation
import SQLite3

struct LocalLlamaServerMarker: Codable {
    var pid: pid_t
    var port: Int
    var binaryPath: String
    var modelPath: String
    var contextTokens: Int?
    var extraArgs: [String]?
    var authenticationToken: String?
    var ownerID: UUID?
    var ownerPID: pid_t?
    var ownerStartTime: UInt64?
    var processStartTime: UInt64?
}

enum LocalLlamaServerAuthentication {
    static func markerURL(port: Int) -> URL {
        AppDirectories.localServerSupport
            .appendingPathComponent("llama-server-\(port).pid.json")
    }

    static func readMarker(port: Int) -> LocalLlamaServerMarker? {
        guard let data = try? Data(contentsOf: markerURL(port: port)),
              let marker = try? JSONDecoder().decode(LocalLlamaServerMarker.self, from: data),
              marker.port == port else { return nil }
        return marker
    }

    static func isSupportedServerBinaryPath(_ path: String) -> Bool {
        path.hasSuffix("/llama-server") || path.hasSuffix("/lokalbot-inferd")
    }

    static func validatedMarker(port: Int) -> LocalLlamaServerMarker? {
        validatedMarker(
            marker: readMarker(port: port),
            port: port,
            processExists: { kill($0, 0) == 0 },
            processPath: processPath(for:),
            listeningPIDs: listeningPIDs(onPort:))
    }

    static func validatedMarker(
        marker: LocalLlamaServerMarker?,
        port: Int,
        processExists: (pid_t) -> Bool,
        processPath: (pid_t) -> String?,
        listeningPIDs: (Int) -> [pid_t]
    ) -> LocalLlamaServerMarker? {
        guard let marker,
              marker.port == port,
              marker.pid > 0,
              let token = marker.authenticationToken,
              token.count >= 32,
              processExists(marker.pid),
              processPath(marker.pid) == marker.binaryPath,
              isSupportedServerBinaryPath(marker.binaryPath),
              listeningPIDs(port).contains(marker.pid) else { return nil }
        return marker
    }

    static func validatedToken(port: Int) -> String? {
        validatedMarker(port: port)?.authenticationToken
    }

    static func validatedToken(
        marker: LocalLlamaServerMarker?,
        port: Int,
        processExists: (pid_t) -> Bool,
        processPath: (pid_t) -> String?,
        listeningPIDs: (Int) -> [pid_t]
    ) -> String? {
        validatedMarker(
            marker: marker,
            port: port,
            processExists: processExists,
            processPath: processPath,
            listeningPIDs: listeningPIDs)?.authenticationToken
    }

    static func apply(to request: inout URLRequest, token: String) {
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
    }

    private static func processPath(for pid: pid_t) -> String? {
        var buffer = [CChar](repeating: 0, count: 4_096)
        let result = buffer.withUnsafeMutableBufferPointer { pointer in
            proc_pidpath(pid, pointer.baseAddress, UInt32(pointer.count))
        }
        return result > 0 ? String(cString: buffer) : nil
    }

    static func ipv4LoopbackListeningPIDs(fromLsofOutput output: String, port: Int) -> [pid_t] {
        let expectedName = "127.0.0.1:\(port)"
        var currentPID: pid_t?
        var matched: [pid_t] = []
        for line in output.split(whereSeparator: \.isNewline) {
            guard let prefix = line.first else { continue }
            let value = String(line.dropFirst())
            switch prefix {
            case "p":
                currentPID = pid_t(value)
            case "n":
                if value == expectedName, let pid = currentPID, !matched.contains(pid) {
                    matched.append(pid)
                }
            default:
                break
            }
        }
        return matched
    }

    private static func listeningPIDs(onPort port: Int) -> [pid_t] {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
        process.arguments = ["-nP", "-i4TCP:\(port)", "-sTCP:LISTEN", "-F", "pn"]
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        guard (try? process.run()) != nil else { return [] }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return ipv4LoopbackListeningPIDs(fromLsofOutput: String(decoding: data, as: UTF8.self), port: port)
    }
}

protocol LlamaChatClient {
    func healthy() async -> Bool
    func complete(messages: [[String: String]]) async throws -> String
}

struct URLSessionLlamaChatClient: LlamaChatClient {
    private final class NoRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            completionHandler(nil)
        }
    }

    private static let noRedirectDelegate = NoRedirectDelegate()

    static let loopbackSession: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.connectionProxyDictionary = [:]
        configuration.httpShouldSetCookies = false
        configuration.httpCookieAcceptPolicy = .never
        configuration.urlCache = nil
        return URLSession(
            configuration: configuration,
            delegate: noRedirectDelegate,
            delegateQueue: nil)
    }()

    static var mainServerBaseURL: URL {
        URL(string: "http://127.0.0.1:\(LlamaServerRole.main.port)")!
    }

    var baseURL = URLSessionLlamaChatClient.mainServerBaseURL
    var session = URLSessionLlamaChatClient.loopbackSession
    var validatedMarker: () -> LocalLlamaServerMarker? = {
        LocalLlamaServerAuthentication.validatedMarker(port: LlamaServerRole.main.port)
    }
    var authenticationToken: (() -> String?)?

    private func resolvedCredentials() -> (token: String, modelPath: String?)? {
        if let authenticationToken {
            guard let token = authenticationToken() else { return nil }
            return (token, nil)
        }
        guard let marker = validatedMarker(), let token = marker.authenticationToken else {
            return nil
        }
        return (token, marker.modelPath)
    }

    func healthy() async -> Bool {
        guard let (token, _) = resolvedCredentials() else { return false }
        var request = URLRequest(url: baseURL.appendingPathComponent("health"))
        LocalLlamaServerAuthentication.apply(to: &request, token: token)
        request.timeoutInterval = 2
        guard let (_, response) = try? await session.data(for: request) else {
            return false
        }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }

    func complete(messages: [[String: String]]) async throws -> String {
        guard let (token, modelPath) = resolvedCredentials() else {
            throw URLError(.userAuthenticationRequired)
        }
        var request = URLRequest(url: baseURL.appendingPathComponent("v1/chat/completions"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        LocalLlamaServerAuthentication.apply(to: &request, token: token)
        request.timeoutInterval = 300
        request.httpBody = try JSONSerialization.data(
            withJSONObject: Self.body(messages: messages, modelPath: modelPath))

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse,
              (200...299).contains(http.statusCode) else {
            throw URLError(.badServerResponse)
        }
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choices = object["choices"] as? [[String: Any]],
              let message = choices.first?["message"] as? [String: Any],
              let content = message["content"] as? String else {
            throw URLError(.cannotParseResponse)
        }
        return content
    }

    static func body(messages: [[String: String]], modelPath: String? = nil) -> [String: Any] {
        let lowerModel = (modelPath ?? "").lowercased()
        var payload: [String: Any]
        if lowerModel.contains("muse-glimmer") {
            payload = [
                "messages": messages.map { $0.mapValues(ChatControlTokens.defused) },
                "temperature": 0.2,
                "max_tokens": 1536,
                "thinking_budget_tokens": 512,
                "chat_template_kwargs": ["reasoning_effort": "low"],
            ]
        } else if lowerModel.contains("inkling-2-mini") {
            payload = [
                "messages": messages.map { $0.mapValues(ChatControlTokens.defused) },
                "temperature": 0.2,
                "max_tokens": 1024,
                "thinking_budget_tokens": 0,
                "chat_template_kwargs": [
                    "enable_thinking": false,
                    "reasoning_effort": "none",
                ],
            ]
        } else {
            payload = [
                "messages": messages.map { $0.mapValues(ChatControlTokens.defused) },
                "temperature": 0.2,
                "max_tokens": 1024,
                "thinking_budget_tokens": 0,
                "chat_template_kwargs": ["enable_thinking": false],
            ]
        }
        if lowerModel.contains("qwen4-35b-a3b") {
            payload["min_p"] = 0.0
            payload["top_k"] = 20
        }
        return payload
    }
}

enum AskLibraryOutcome: Equatable {
    case answered(String, citations: [AskLibraryContext.Citation])
    case notFound(String)
    case failed(ToolErrorCode, String)

    var toolResult: ToolResult {
        switch self {
        case .answered(let text, let citations):
            guard !citations.isEmpty else { return .text(text) }
            let sources = citations.map {
                "- \($0.title) (\($0.date), id \($0.meeting_id))"
            }
            return .text(text + "\n\nSources:\n" + sources.joined(separator: "\n"))
        case .notFound(let text):
            return .text(text)
        case .failed(let code, let message):
            return .error(code, message)
        }
    }
}

struct AskLibraryEngine {
    var gate: AgentAccessGate
    var client: LlamaChatClient = URLSessionLlamaChatClient()
    var loadMeetings: () throws -> [Meeting] = SessionLookup.loadAllMeetings
    var pollDelay: () async -> Void = {
        try? await Task.sleep(nanoseconds: 1_000_000_000)
    }
    var maxPollAttempts = 60
    var appIsRunning: (() -> Bool)?

    private static let appNotRunningMessage =
        "ask_library needs the LokalBot app running (read tools still work without it). Open LokalBot and try again."

    func ask(_ question: String) async -> ToolResult {
        await answer(question).toolResult
    }

    func answer(_ question: String) async -> AskLibraryOutcome {
        guard gate.authorizationID() != nil else {
            return .failed(.accessDisabled, FileLibraryToolProvider.accessDisabledMessage)
        }
        let trimmed = question.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return .failed(
                .invalidArguments,
                "ask_library requires a non-empty \"question\" string.")
        }
        guard trimmed.count <= LibraryInputPolicy.maximumQuestionCharacters else {
            return .failed(
                .invalidArguments,
                "ask_library questions are limited to \(LibraryInputPolicy.maximumQuestionCharacters) characters.")
        }
        return await respond(
            retrievalText: trimmed,
            notFound: "I couldn't find anything in your meetings matching that question. Try search_meetings with a specific keyword."
        ) { contextText in
            AskLibraryContext.messages(question: trimmed, contextText: contextText)
        }
    }

    func draftReply(to message: String, instruction: String? = nil) async -> AskLibraryOutcome {
        guard gate.authorizationID() != nil else {
            return .failed(.accessDisabled, FileLibraryToolProvider.accessDisabledMessage)
        }
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        let extra = instruction?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !trimmed.isEmpty else {
            return .failed(.invalidArguments, "A reply needs the message being answered.")
        }
        guard trimmed.count + extra.count <= LibraryInputPolicy.maximumQuestionCharacters else {
            return .failed(
                .invalidArguments,
                "The message and instruction are limited to \(LibraryInputPolicy.maximumQuestionCharacters) characters together.")
        }
        return await respond(
            retrievalText: extra.isEmpty ? trimmed : trimmed + "\n" + extra,
            notFound: "Nothing in your meetings matches this message, so LokalBot did not draft a reply."
        ) { contextText in
            AskLibraryContext.replyMessages(
                message: trimmed,
                instruction: extra.isEmpty ? nil : extra,
                contextText: contextText)
        }
    }

    private func respond(
        retrievalText: String,
        notFound: String,
        messages: (String) -> [[String: String]]
    ) async -> AskLibraryOutcome {
        guard let authorization = gate.authorizationID() else {
            return .failed(.accessDisabled, FileLibraryToolProvider.accessDisabledMessage)
        }
        if await !client.healthy() {
            if let failure = authorizationFailure(authorization) { return failure }
            guard appIsRunning?() ?? AppControlClient(root: gate.root).isAppRunning else {
                return .failed(.appNotRunning, Self.appNotRunningMessage)
            }
            if let failure = await wakeAndWait(authorization: authorization) { return failure }
        }
        if let failure = authorizationFailure(authorization) { return failure }

        let meetings = (try? loadMeetings()) ?? []
        guard !meetings.isEmpty else {
            return .notFound("The meeting library is empty — record a meeting in LokalBot first.")
        }
        var bundle = AskLibraryContext.build(question: retrievalText, meetings: meetings)
        guard !bundle.contextText.isEmpty else {
            return .notFound(notFound)
        }
        if hasDeletedMeetings(bundle.meetingIDs) {
            let refreshed = (try? loadMeetings()) ?? []
            guard !refreshed.isEmpty else {
                return .notFound("The meeting library is empty — record a meeting in LokalBot first.")
            }
            bundle = AskLibraryContext.build(question: retrievalText, meetings: refreshed)
            guard !bundle.contextText.isEmpty, !hasDeletedMeetings(bundle.meetingIDs) else {
                return .notFound(notFound)
            }
        }

        let answer: String
        do {
            if let failure = authorizationFailure(authorization) { return failure }
            answer = try await client.complete(messages: messages(bundle.contextText))
        } catch {
            if let failure = authorizationFailure(authorization) { return failure }
            return .failed(
                .appNotRunning,
                "Lost the connection to LokalBot's model server mid-answer (\(error.localizedDescription)). Make sure the LokalBot app is running and try again.")
        }
        if let failure = authorizationFailure(authorization) { return failure }
        if hasDeletedMeetings(bundle.meetingIDs) {
            return .notFound(notFound)
        }
        return .answered(answer, citations: bundle.citations)
    }

    private func hasDeletedMeetings(_ ids: [UUID]) -> Bool {
        guard !ids.isEmpty else { return false }
        let sqliteURL = gate.root.appendingPathComponent("lokalbotv3.sqlite")
        if FileManager.default.fileExists(atPath: sqliteURL.path) {
            var db: OpaquePointer?
            if sqlite3_open_v2(sqliteURL.path, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX, nil) == SQLITE_OK,
               let db {
                defer { sqlite3_close(db) }
                sqlite3_busy_timeout(db, 5_000)
                var stmt: OpaquePointer?
                let sql = "SELECT 1 FROM deleted_meetings WHERE meeting_id = ?1 LIMIT 1"
                if sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK, let stmt {
                    defer { sqlite3_finalize(stmt) }
                    let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
                    for id in ids {
                        sqlite3_reset(stmt)
                        sqlite3_clear_bindings(stmt)
                        _ = id.uuidString.withCString { pointer in
                            sqlite3_bind_text(stmt, 1, pointer, -1, transient)
                        }
                        if sqlite3_step(stmt) == SQLITE_ROW {
                            return true
                        }
                    }
                }
            }
        }
        guard let live = try? loadMeetings() else { return true }
        let liveIDs = Set(live.map(\.id))
        return ids.contains { !liveIDs.contains($0) }
    }

    private func authorizationFailure(_ authorization: String) -> AskLibraryOutcome? {
        guard gate.authorizationID() == authorization else {
            return .failed(.accessDisabled, FileLibraryToolProvider.accessDisabledMessage)
        }
        if Task.isCancelled { return .failed(.appNotRunning, "ask_library was cancelled.") }
        return nil
    }

    private func wakeAndWait(authorization: String) async -> AskLibraryOutcome? {
        if let failure = authorizationFailure(authorization) { return failure }
        gate.clearWakeError()
        do {
            try gate.touchWake()
        } catch {
            return .failed(
                .appNotRunning,
                "Could not signal the LokalBot app (\(error.localizedDescription)). Open LokalBot and try again.")
        }

        for _ in 0..<max(0, maxPollAttempts) {
            if Task.isCancelled {
                return .failed(.appNotRunning, "ask_library was cancelled.")
            }
            await pollDelay()
            if let failure = authorizationFailure(authorization) { return failure }
            if await client.healthy() { return nil }
            if let failure = authorizationFailure(authorization) { return failure }
            if let reason = gate.readWakeError() {
                return .failed(.engineUnavailable, reason)
            }
        }
        if gate.pendingWake {
            return .failed(.appNotRunning, Self.appNotRunningMessage)
        }
        return .failed(
            .modelLoadingTimeout,
            "The model is still loading. Try again in a moment — the first question after a cold start takes the longest.")
    }
}
