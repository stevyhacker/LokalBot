import Foundation
import LokalBotInferFFI

enum UnifiedInferMode {
    static let legacyEnvVar = "LOKALBOT_INFER_LEGACY"
    static let unifiedEnvVar = "LOKALBOT_INFER_UNIFIED"
    static let inferdPathEnvVar = "LOKALBOT_INFERD_PATH"
    static let expectedLlamaBuild = "b13604"

    private static func isTruthy(_ raw: String?) -> Bool {
        guard let value = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return value == "1" || value == "true" || value == "yes" || value == "on"
    }

    static func isLegacyForced(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        isTruthy(environment[legacyEnvVar])
    }

    static func isEnvUnifiedForced(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Bool {
        !isLegacyForced(environment: environment) && isTruthy(environment[unifiedEnvVar])
    }

    static func isUnifiedEnabled(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        settingEnabled: @autoclosure () -> Bool = AppSettings.load().unifiedInferenceEnabled
    ) -> Bool {
        if isLegacyForced(environment: environment) {
            return false
        }
        if isTruthy(environment[unifiedEnvVar]) {
            return true
        }
        return settingEnabled()
    }

    static func findInferdBinary(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        bundleHelpersURL: URL? = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers")
    ) -> URL? {
        if let raw = environment[inferdPathEnvVar], !raw.isEmpty {
            let candidate = URL(fileURLWithPath: raw)
            if FileManager.default.isExecutableFile(atPath: candidate.path) {
                return candidate
            }
        }
        if let helpers = bundleHelpersURL {
            let bundled = helpers.appendingPathComponent("lokalbot-inferd")
            if FileManager.default.isExecutableFile(atPath: bundled.path) {
                return bundled
            }
        }
        return nil
    }

    static let bundledRuntimeAvailable: Bool = {
        guard findInferdBinary() != nil,
              let directory = Bundle.main.resourceURL?.appendingPathComponent("llama-cpp") else { return false }
        return ["llama-server", "libllama.dylib"].allSatisfy {
            FileManager.default.fileExists(atPath: directory.appendingPathComponent($0).path)
        }
    }()

    static func cliRoleName(for role: LlamaServerRole?) -> String? {
        switch role {
        case .main:
            return "think"
        case .cotyping:
            return "autocomplete"
        case .embedder:
            return "embedder"
        default:
            return nil
        }
    }

    static func launchPlan(
        role: LlamaServerRole?,
        llamaServerBinary: URL,
        modelURL: URL,
        modelID: String? = nil,
        projectorURL: URL?,
        draftModelURL: URL? = nil,
        port: Int,
        contextTokens: Int,
        authenticationTokenFileURL: URL,
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        settingEnabled: @autoclosure () -> Bool = AppSettings.load().unifiedInferenceEnabled,
        bundleHelpersURL: URL? = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers"),
        supportDirectory: URL = AppDirectories.localServerSupport
    ) -> UnifiedInferLaunchPlan? {
        guard isUnifiedEnabled(environment: environment, settingEnabled: settingEnabled()),
              let roleArg = cliRoleName(for: role),
              projectorURL == nil,
              let inferd = findInferdBinary(
                environment: environment,
                bundleHelpersURL: bundleHelpersURL) else {
            return nil
        }
        let libDir = llamaServerBinary.deletingLastPathComponent()
        let libllama = libDir.appendingPathComponent("libllama.dylib")
        guard FileManager.default.fileExists(atPath: libllama.path) else {
            return nil
        }
        let socketURL = supportDirectory.appendingPathComponent("lokalbot-inferd-\(port).sock")
        let markerURL = supportDirectory.appendingPathComponent("lokalbot-inferd-\(port).pid.json")
        let resolvedModelID = modelID
            ?? MainLLMRuntimePolicy.catalogModelID(forModelURL: modelURL)
            ?? modelURL.lastPathComponent
        if role == .main,
           let draftKind = MainLLMRuntimePolicy.draftSpecKind(
               forModelID: resolvedModelID,
               draftModelURL: draftModelURL),
           !draftKind.supportsUnifiedInferd {
            return nil
        }
        let ramMiB = max(1, physicalMemoryBytes / 1_048_576)
        var arguments = [
            "--socket", socketURL.path,
            "--marker", markerURL.path,
            "--http-port", String(port),
            "--owner-pid", String(getpid()),
            "--libllama", libllama.path,
            "--llama-build", expectedLlamaBuild,
            "--model", modelURL.path,
            "--model-id", resolvedModelID,
            "--role", roleArg,
            "--context-tokens", String(max(512, contextTokens)),
            "--ram-mib", String(ramMiB),
            "--token-file", authenticationTokenFileURL.path,
        ]
        if role == .main, let draftModelURL {
            arguments.append(contentsOf: ["--draft-model", draftModelURL.path])
        }
        var dyldPath = libDir.path
        if let existing = environment["DYLD_LIBRARY_PATH"], !existing.isEmpty {
            dyldPath += ":" + existing
        }
        var additions = ["DYLD_LIBRARY_PATH": dyldPath]
        #if arch(arm64)
        if role == .cotyping {
            additions["LLAMA_KV_ROWS_DISABLE"] = "1"
        }
        #endif
        return UnifiedInferLaunchPlan(
            executableURL: inferd,
            arguments: arguments,
            environmentAdditions: additions,
            markerURL: markerURL,
            socketURL: socketURL,
            tokenFileURL: authenticationTokenFileURL
        )
    }
}

struct UnifiedInferLaunchPlan: Equatable, Sendable {
    let executableURL: URL
    let arguments: [String]
    let environmentAdditions: [String: String]
    let markerURL: URL
    let socketURL: URL
    let tokenFileURL: URL
}

struct UnifiedDaemonMarker: Codable, Equatable, Sendable {
    let pid: UInt32
    let ownerPid: UInt32
    let abiVersion: UInt32
    let backendId: String
    let socketPath: String
    let httpPort: UInt16?
    let authenticationToken: String

    var httpBaseURL: URL? {
        guard let port = httpPort else { return nil }
        return URL(string: "http://127.0.0.1:\(port)/v1")
    }

    static func load(from url: URL) throws -> UnifiedDaemonMarker {
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(UnifiedDaemonMarker.self, from: data)
    }
}

struct UnifiedInferStats: Equatable, Sendable {
    let firstWordConfidence: Float
    let promptTokens: UInt32
    let cachedTokens: UInt32
    let generatedTokens: UInt32
    let draftAccepted: UInt32
    let draftProposed: UInt32
    let ttftMs: Double
    let decodeTps: Double

    static let zero = UnifiedInferStats(
        firstWordConfidence: 0,
        promptTokens: 0,
        cachedTokens: 0,
        generatedTokens: 0,
        draftAccepted: 0,
        draftProposed: 0,
        ttftMs: 0,
        decodeTps: 0
    )
}

enum UnifiedInferEventKind: UInt8, Equatable, Sendable {
    case thinkingDelta = 0
    case answerDelta = 1
    case stats = 2
    case done = 3
    case error = 4
}

struct UnifiedInferEvent: Equatable, Sendable {
    let kind: UnifiedInferEventKind
    let text: String
    let stats: UnifiedInferStats
}

enum UnifiedInferRole: UInt32, Sendable {
    case think = 0
    case autocomplete = 1
    case embedder = 2
    case mediaEmbedder = 3
    case asr = 4
    case vision = 5
}

enum UnifiedInferPriority: UInt32, Sendable {
    case autocomplete = 0
    case interactive = 1
    case processing = 2
    case background = 3
}

enum UnifiedInferGrammar: Equatable, Sendable {
    case none
    case jsonSchema(String)
    case tokenHealPrefix(String)
    case lark(String)

    var rawKind: lb_infer_grammar_kind_t {
        switch self {
        case .none:
            return LB_GRAMMAR_NONE
        case .jsonSchema:
            return LB_GRAMMAR_JSON_SCHEMA
        case .tokenHealPrefix:
            return LB_GRAMMAR_TOKEN_HEAL_PREFIX
        case .lark:
            return LB_GRAMMAR_LARK
        }
    }

    var payload: String? {
        switch self {
        case .none:
            return nil
        case .jsonSchema(let value), .tokenHealPrefix(let value), .lark(let value):
            return value
        }
    }
}

struct UnifiedInferRequest: Sendable {
    var role: UnifiedInferRole = .think
    var priority: UnifiedInferPriority = .interactive
    var modelPath: String
    var projectorPath: String?
    var prompt: String
    var sharedPrefixKey: String?
    var sharedPrefixBytes: UInt32 = 0
    var grammar: UnifiedInferGrammar = .none
    var maxAnswerTokens: Int32 = 1_024
    var maxThinkingTokens: Int32 = 0
    var temperature: Float = 0.2
    var topP: Float = 0.95
    var topK: Int32 = 40
    var minP: Float = 0.05
    var flags: UInt32 = 0
}

struct UnifiedInferCompletion: Equatable, Sendable {
    let requestID: UInt64
    let answer: String
    let thinking: String
    let stats: UnifiedInferStats
}

enum UnifiedInferError: Error, Equatable {
    case abiMismatch(expected: UInt32, actual: UInt32)
    case connectionFailed(String)
    case submitFailed
    case daemonError(String)
    case residencyFailed(Int32)
}

private final class UnifiedInferCallbackBox {
    var answer = ""
    var thinking = ""
    var stats = UnifiedInferStats.zero
    var failure: String?
    let onEvent: ((UnifiedInferEvent) -> Bool)?

    init(onEvent: ((UnifiedInferEvent) -> Bool)?) {
        self.onEvent = onEvent
    }
}

private func unifiedInferEventTrampoline(
    eventPtr: UnsafePointer<lb_infer_event_t>?,
    userData: UnsafeMutableRawPointer?
) -> Int32 {
    guard let eventPtr, let userData else { return 0 }
    let box = Unmanaged<UnifiedInferCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    let raw = eventPtr.pointee
    let text: String
    if let ptr = raw.text_utf8, raw.text_len > 0 {
        let buffer = UnsafeBufferPointer(
            start: UnsafeRawPointer(ptr).assumingMemoryBound(to: UInt8.self),
            count: raw.text_len
        )
        text = String(decoding: buffer, as: UTF8.self)
    } else {
        text = ""
    }
    let stats = UnifiedInferStats(
        firstWordConfidence: raw.first_word_confidence,
        promptTokens: raw.prompt_tokens,
        cachedTokens: raw.cached_tokens,
        generatedTokens: raw.generated_tokens,
        draftAccepted: raw.draft_accepted,
        draftProposed: raw.draft_proposed,
        ttftMs: raw.ttft_ms,
        decodeTps: raw.decode_tps
    )
    let kind = UnifiedInferEventKind(rawValue: raw.event_kind) ?? .error
    switch kind {
    case .thinkingDelta:
        box.thinking += text
    case .answerDelta:
        box.answer += text
    case .stats, .done:
        box.stats = stats
    case .error:
        box.failure = text.isEmpty ? "lokalbot-inferd returned an error" : text
    }
    if let handler = box.onEvent {
        let event = UnifiedInferEvent(kind: kind, text: text, stats: stats)
        return handler(event) ? 0 : 1
    }
    return 0
}

private func withOptionalCString<R>(_ value: String?, _ body: (UnsafePointer<CChar>?) throws -> R) rethrows -> R {
    guard let value else {
        return try body(nil)
    }
    return try value.withCString { try body($0) }
}

final class UnifiedInferClient: @unchecked Sendable {
    private let raw: OpaquePointer
    private let lock = NSLock()

    init(socketPath: String, bearerToken: String) throws {
        let handle = socketPath.withCString { cSocket in
            bearerToken.withCString { cToken in
                lb_infer_client_connect(cSocket, cToken)
            }
        }
        guard let handle else {
            throw UnifiedInferError.connectionFailed(socketPath)
        }
        self.raw = handle
    }

    convenience init(marker: UnifiedDaemonMarker) throws {
        if marker.abiVersion != LB_INFER_ABI_VERSION {
            throw UnifiedInferError.abiMismatch(expected: LB_INFER_ABI_VERSION, actual: marker.abiVersion)
        }
        try self.init(socketPath: marker.socketPath, bearerToken: marker.authenticationToken)
    }

    deinit {
        lb_infer_client_free(raw)
    }

    func submit(
        _ request: UnifiedInferRequest,
        onEvent: ((UnifiedInferEvent) -> Bool)? = nil
    ) throws -> UnifiedInferCompletion {
        lock.lock()
        defer { lock.unlock() }

        let box = UnifiedInferCallbackBox(onEvent: onEvent)
        let promptBytes = Array(request.prompt.utf8)

        let requestID: UInt64 = request.modelPath.withCString { cModel in
            withOptionalCString(request.projectorPath) { cProjector in
                withOptionalCString(request.sharedPrefixKey) { cPrefixKey in
                    withOptionalCString(request.grammar.payload) { cGrammar in
                        promptBytes.withUnsafeBytes { rawPrompt in
                            let promptPtr = rawPrompt.baseAddress?.assumingMemoryBound(to: CChar.self)
                            var cReq = lb_infer_request_t(
                                abi_version: LB_INFER_ABI_VERSION,
                                role: lb_infer_role_t(rawValue: request.role.rawValue),
                                priority: lb_infer_priority_t(rawValue: request.priority.rawValue),
                                model_path: cModel,
                                projector_path: cProjector,
                                prompt_utf8: promptPtr,
                                prompt_len: promptBytes.count,
                                shared_prefix_key: cPrefixKey,
                                shared_prefix_bytes: request.sharedPrefixBytes,
                                grammar_kind: request.grammar.rawKind,
                                grammar_payload: cGrammar,
                                max_answer_tokens: request.maxAnswerTokens,
                                max_thinking_tokens: request.maxThinkingTokens,
                                temperature: request.temperature,
                                top_p: request.topP,
                                top_k: request.topK,
                                min_p: request.minP,
                                flags: request.flags
                            )
                            let userData = Unmanaged.passUnretained(box).toOpaque()
                            return lb_infer_submit(raw, &cReq, unifiedInferEventTrampoline, userData)
                        }
                    }
                }
            }
        }

        if requestID == 0 {
            throw UnifiedInferError.submitFailed
        }
        if let failure = box.failure {
            throw UnifiedInferError.daemonError(failure)
        }
        return UnifiedInferCompletion(
            requestID: requestID,
            answer: box.answer,
            thinking: box.thinking,
            stats: box.stats
        )
    }

    func abort(requestID: UInt64) {
        lb_infer_abort(raw, requestID)
    }

    func residencySnapshotJSON() throws -> String {
        lock.lock()
        defer { lock.unlock() }
        var outPtr: UnsafeMutablePointer<CChar>?
        let rc = lb_infer_residency_snapshot(raw, &outPtr)
        guard rc == 0, let outPtr else {
            throw UnifiedInferError.residencyFailed(rc)
        }
        defer { lb_infer_string_free(outPtr) }
        return String(cString: outPtr)
    }
}
