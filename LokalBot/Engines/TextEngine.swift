import Foundation

protocol TextEngine {
    var displayName: String { get }
    var checkpointIdentity: String { get }
    var accountsForGenerationRequests: Bool { get }
    var minimumStructuredOutputTokens: Int { get }
    var handlesTransientRetries: Bool { get }
    var structuredOutputEnumLimit: Int? { get }
    var maxConcurrentRequests: Int { get }
    var supportsVision: Bool { get }
    func tokenCount(_ text: String) async throws -> Int?
    func generate(system: String, prompt: String, context: [String]) async throws -> String
    func generate(system: String, prompt: String, context: [String],
                  options: TextGenerationOptions) async throws -> String
    func generateStreaming(system: String, prompt: String, context: [String],
                           options: TextGenerationOptions,
                           onPartial: @escaping @MainActor (String) -> Void) async throws -> String

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any]) async throws -> String
    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any],
                  options: TextGenerationOptions) async throws -> String

    func complete(_ request: CompletionRequest) async throws -> String

    func completeStreaming(_ request: CompletionRequest,
                           onPartial: @escaping @Sendable (String) -> Void) async throws -> String

    func reasoningAllowance(for options: TextGenerationOptions?) -> Int
}

struct ImageAttachment: Equatable, Sendable {
    var data: Data
    var mimeType: String
    var label: String?

    init(data: Data, mimeType: String = "image/jpeg", label: String? = nil) {
        self.data = data
        self.mimeType = mimeType
        self.label = label
    }

    var dataURI: String {
        "data:\(mimeType);base64,\(data.base64EncodedString())"
    }
}

struct LocalPromptPrefix: Equatable, Sendable {
    let id: UUID
    let userBytes: Int

    init(id: UUID, blocks: [String]) {
        self.id = id
        userBytes = blocks.reduce(0) { $0 + $1.utf8.count } + max(0, blocks.count - 1) * 2
    }
}

struct TextGenerationOptions: Equatable, Sendable {
    var maxTokens: Int?
    var reasoning: TaskReasoning
    var temperature: Double?
    var keepsTruncatedReply: Bool
    var images: [ImageAttachment]
    var localPrefix: LocalPromptPrefix?

    init(maxTokens: Int? = nil, reasoning: TaskReasoning = .modelDefault,
         temperature: Double? = nil, keepsTruncatedReply: Bool = false,
         images: [ImageAttachment] = [], localPrefix: LocalPromptPrefix? = nil) {
        self.maxTokens = maxTokens
        self.reasoning = reasoning
        self.temperature = temperature
        self.keepsTruncatedReply = keepsTruncatedReply
        self.images = images
        self.localPrefix = localPrefix
    }
}

struct ReasoningExhaustedReply: Error {}

enum ChatCompletionDialect: Equatable, Sendable {
    case llamaServer
    case openAI
    case openRouter
    case generic

    static func inferred(from baseURL: URL) -> Self {
        let host = baseURL.host?.lowercased()
        if host == "api.openai.com" { return .openAI }
        if host == "openrouter.ai" || host?.hasSuffix(".openrouter.ai") == true {
            return .openRouter
        }
        return .generic
    }
}

enum OpenRouterReasoningCompatibility: Equatable, Sendable {
    case native
    case effort
}

enum TextEngineError: LocalizedError, Sendable {
    case serverUnreachable(String, transportCode: Int?)
    case badResponse(String)
    case outputTruncated
    case httpStatus(code: Int, detail: String, retryAfter: TimeInterval?)
    case noModel
    case unavailable(String)

    var errorDescription: String? {
        switch self {
        case .serverUnreachable(let base, _):
            "Can't reach \(base). Verify that the configured LLM server is available."
        case .badResponse(let detail):
            "LLM server error: \(detail)"
        case .outputTruncated:
            "LLM server error: response was truncated at the model output limit"
        case .httpStatus(let code, let detail, _):
            "LLM server returned HTTP \(code): \(detail)"
        case .noModel:
            "No Think model is selected. Pick one in Settings → Models."
        case .unavailable(let detail):
            detail
        }
    }

    var isRetryable: Bool {
        switch self {
        case .serverUnreachable:
            true
        case .httpStatus(let code, _, _):
            code == 408 || code == 409 || code == 425 || code == 429 || (500...599).contains(code)
        case .badResponse, .outputTruncated, .noModel, .unavailable:
            false
        }
    }

    var retryAfter: TimeInterval? {
        guard case .httpStatus(_, _, let retryAfter) = self else { return nil }
        return retryAfter
    }

    var isRateLimit: Bool {
        guard case .httpStatus(let code, _, _) = self else { return false }
        return code == 429
    }

    static func fromHTTPResponse(_ response: HTTPURLResponse?, data: Data) -> TextEngineError {
        guard let response else { return .badResponse("missing HTTP response") }
        let detail = serverErrorDetail(data)
        let requestID = response.value(forHTTPHeaderField: "x-request-id")
            ?? response.value(forHTTPHeaderField: "request-id")
        let diagnostic = requestID.map { "\(detail) (request ID: \($0))" } ?? detail
        let retryAfter = Self.parseRetryAfter(
            retryAfterHeader: response.value(forHTTPHeaderField: "Retry-After"),
            retryAfterMsHeader: response.value(forHTTPHeaderField: "Retry-After-Ms"))
        return .httpStatus(code: response.statusCode,
                           detail: diagnostic,
                           retryAfter: retryAfter)
    }

    static func parseRetryAfter(
        retryAfterHeader: String?,
        retryAfterMsHeader: String?,
        now: Date = Date()
    ) -> TimeInterval? {
        if let value = retryAfterHeader?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty {
            if let seconds = Double(value) {
                if seconds.isFinite { return max(0, seconds) }
            } else if let date = parseHTTPDate(value, now: now) {
                return max(0, date.timeIntervalSince(now))
            }
        }
        if let value = retryAfterMsHeader?.trimmingCharacters(in: .whitespacesAndNewlines),
           !value.isEmpty,
           let milliseconds = Double(value),
           milliseconds.isFinite {
            return max(0, milliseconds / 1_000.0)
        }
        return nil
    }

    static func parseHTTPDate(_ value: String, now: Date = Date()) -> Date? {
        let normalized = value
            .split(whereSeparator: { $0 == " " || $0 == "\t" })
            .joined(separator: " ")
        var calendar = Calendar(identifier: .gregorian)
        guard let gmt = TimeZone(secondsFromGMT: 0) else { return nil }
        calendar.timeZone = gmt
        if let expanded = expandRFC850Date(normalized, now: now, calendar: calendar) {
            return parseDate(expanded, format: "EEEE, dd-MMM-yyyy HH:mm:ss 'GMT'", calendar: calendar)
        }
        for format in [
            "EEE, dd MMM yyyy HH:mm:ss 'GMT'",
            "EEE MMM d HH:mm:ss yyyy",
        ] {
            if let date = parseDate(normalized, format: format, calendar: calendar) {
                return date
            }
        }
        return nil
    }

    private static func parseDate(_ text: String, format: String, calendar: Calendar) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = calendar
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = format
        return formatter.date(from: text)
    }

    private static func expandRFC850Date(_ normalized: String, now: Date, calendar: Calendar) -> String? {
        guard let comma = normalized.range(of: ", ") else { return nil }
        let weekday = String(normalized[..<comma.lowerBound])
        let restParts = normalized[comma.upperBound...].split(separator: " ")
        guard restParts.count == 3, restParts[2] == "GMT" else { return nil }
        let dateParts = restParts[0].split(separator: "-", omittingEmptySubsequences: false)
        let timeParts = restParts[1].split(separator: ":", omittingEmptySubsequences: false)
        let months = ["Jan": 1, "Feb": 2, "Mar": 3, "Apr": 4, "May": 5, "Jun": 6,
                      "Jul": 7, "Aug": 8, "Sep": 9, "Oct": 10, "Nov": 11, "Dec": 12]
        guard dateParts.count == 3,
              timeParts.count == 3,
              dateParts[0].count == 2,
              dateParts[1].count == 3,
              dateParts[2].count == 2,
              dateParts[0].allSatisfy({ $0.isASCII && $0.isNumber }),
              dateParts[2].allSatisfy({ $0.isASCII && $0.isNumber }),
              timeParts.allSatisfy({ $0.count == 2 && $0.allSatisfy({ $0.isASCII && $0.isNumber }) }),
              let day = Int(dateParts[0]),
              let month = months[String(dateParts[1])],
              let twoDigitYear = Int(dateParts[2]),
              let hour = Int(timeParts[0]),
              let minute = Int(timeParts[1]),
              let second = Int(timeParts[2]),
              (1...31).contains(day),
              (0...23).contains(hour),
              (0...59).contains(minute),
              (0...59).contains(second) else { return nil }
        let nowComponents = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: now)
        guard let nowYear = nowComponents.year,
              let nowMonth = nowComponents.month,
              let nowDay = nowComponents.day,
              let nowHour = nowComponents.hour,
              let nowMinute = nowComponents.minute,
              let nowSecond = nowComponents.second else { return nil }
        let timeSeconds = hour * 3_600 + minute * 60 + second
        let nowTimeSeconds = nowHour * 3_600 + nowMinute * 60 + nowSecond
        let cutoff = (nowYear + 50, nowMonth, nowDay, nowTimeSeconds)
        var year = ((nowYear / 100) + 1) * 100 + twoDigitYear
        while (year, month, day, timeSeconds) > cutoff {
            year -= 100
        }
        let yearText = String(format: "%04d", year)
        return "\(weekday), \(dateParts[0])-\(dateParts[1])-\(yearText) \(restParts[1]) GMT"
    }

    private static func serverErrorDetail(_ data: Data) -> String {
        if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let error = json["error"] as? [String: Any],
           let message = error["message"] as? String {
            return clipped(ScreenContextPrivacy.redact(message).text)
        }
        guard let text = String(data: data, encoding: .utf8)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
              !text.isEmpty else {
            return "empty error response"
        }
        return clipped(ScreenContextPrivacy.redact(text).text)
    }

    private static func clipped(_ text: String) -> String {
        String(text.prefix(600))
    }
}

enum TextEngineRetryPolicy {
    static let maximumDelay: TimeInterval = 60

    static func delay(for error: Error, attempt: Int,
                      jitter: TimeInterval = Double.random(in: 0...0.5)) -> TimeInterval? {
        guard attempt == 0,
              let engineError = error as? TextEngineError,
              engineError.isRetryable else { return nil }
        if let retryAfter = engineError.retryAfter {
            return min(retryAfter, maximumDelay)
        }
        return min(pow(2, Double(attempt)) + max(0, jitter), maximumDelay)
    }
}

enum OpenAIStrictSchemaValidator {
    static func validationIssue(in schema: [String: Any]) -> String? {
        guard schema["type"] as? String == "object" else {
            return "$ must be an object schema"
        }
        return validationIssue(in: schema, path: "$")
    }

    private static func validationIssue(in node: [String: Any], path: String) -> String? {
        if let variants = node["anyOf"] as? [[String: Any]] {
            for (index, variant) in variants.enumerated() {
                if let issue = validationIssue(in: variant, path: "\(path).anyOf[\(index)]") {
                    return issue
                }
            }
        }

        let isObject = node["type"] as? String == "object"
            || (node["type"] as? [String])?.contains("object") == true
        if isObject {
            guard node["additionalProperties"] as? Bool == false else {
                return "\(path) must set additionalProperties to false"
            }
            guard let properties = node["properties"] as? [String: Any] else {
                return "\(path) must declare properties"
            }
            let required = Set(node["required"] as? [String] ?? [])
            let propertyNames = Set(properties.keys)
            guard required == propertyNames else {
                let missing = propertyNames.subtracting(required).sorted().joined(separator: ", ")
                return "\(path) must require every property; missing: \(missing)"
            }
            for name in properties.keys.sorted() {
                guard let property = properties[name] as? [String: Any] else {
                    return "\(path).properties.\(name) is not a schema object"
                }
                if let issue = validationIssue(in: property,
                                               path: "\(path).properties.\(name)") {
                    return issue
                }
            }
        }

        let isArray = node["type"] as? String == "array"
            || (node["type"] as? [String])?.contains("array") == true
        if isArray {
            guard let items = node["items"] as? [String: Any] else {
                return "\(path) must declare array items"
            }
            if let issue = validationIssue(in: items, path: "\(path).items") { return issue }
        }

        if let definitions = node["$defs"] as? [String: Any] {
            for name in definitions.keys.sorted() {
                guard let definition = definitions[name] as? [String: Any] else {
                    return "\(path).$defs.\(name) is not a schema object"
                }
                if let issue = validationIssue(in: definition,
                                               path: "\(path).$defs.\(name)") {
                    return issue
                }
            }
        }
        return nil
    }
}

let llmSession = InferenceURLSession.make(requestTimeout: 600, resourceTimeout: 900)

func strippingReasoning(_ text: String) -> String {
    var result = text
    while let open = result.range(of: "<think>"),
          let close = result.range(of: "</think>", range: open.upperBound..<result.endIndex) {
        result.removeSubrange(open.lowerBound..<close.upperBound)
    }
    return result.trimmingCharacters(in: .whitespacesAndNewlines)
}

struct CompletionRequest: Sendable {
    var prompt: String
    var maxTokens: Int
    var temperature: Double
    var topP: Double
    var topK: Int
    var minP: Double
    var repeatPenalty: Double
    var seed: Int
    var stop: [String]
    var requiredPrefix: String = ""
    var checkFirstWord = false
}

private let completionSession = InferenceURLSession.make(requestTimeout: 12, resourceTimeout: 15)

func cotypingCompletionSend(_ request: URLRequest, base: URL) async throws -> (Data, URLResponse) {
    let session = InferenceURLSession.select(
        for: request.url ?? base,
        direct: InferenceURLSession.loopbackCompletion,
        proxied: completionSession)
    do {
        return try await session.data(for: request)
    } catch let error as URLError where error.code == .cancelled {
        throw error
    } catch {
        let diagnostic = error as NSError
        lokalbotLog(
            "text engine transport failure host=\(base.host ?? "unknown") "
                + "domain=\(diagnostic.domain) code=\(diagnostic.code)")
        throw TextEngineError.serverUnreachable(
            base.absoluteString,
            transportCode: diagnostic.code)
    }
}

struct CotypingSSEEvent: Equatable {
    var delta: String?
    var isTerminal: Bool
    var probability: Float?
    var boundaryProbability: Float?

    func checkedDelta(confidence: inout CotypingConfidenceDecision?) throws -> String? {
        guard let delta else { return nil }
        if confidence?.needsEvaluation == true, let probability,
           confidence?.accept(piece: delta, probability: probability, boundaryProbability: boundaryProbability) == false {
            throw CotypingConfidenceError.lowConfidence
        }
        return delta.isEmpty ? nil : delta
    }
}

func cotypingParseSSEEvent(_ line: String, localProbabilities: Bool = false) -> CotypingSSEEvent? {
    let trimmed = line.trimmingCharacters(in: .whitespaces)
    guard trimmed.hasPrefix("data:") else { return nil }
    let payload = trimmed.dropFirst("data:".count).trimmingCharacters(in: .whitespaces)
    guard !payload.isEmpty else { return nil }
    if payload == "[DONE]" { return CotypingSSEEvent(delta: nil, isTerminal: true) }
    guard let data = payload.data(using: .utf8),
          let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
    if localProbabilities, let content = json["content"] as? String {
        let step = (json["completion_probabilities"] as? [[String: Any]])?.first
        let candidates = step?["top_probs"] as? [[String: Any]]
        let boundary = candidates?.reduce(Float.zero) { total, token in
            guard let bytes = token["bytes"] as? [UInt8],
                  bytes.isEmpty || CotypingFirstWordConfidence.tokenStartsBoundary(bytes) else { return total }
            return total + ((token["prob"] as? NSNumber)?.floatValue ?? 0)
        }
        return CotypingSSEEvent(delta: content, isTerminal: json["stop"] as? Bool == true,
                                probability: (step?["prob"] as? NSNumber)?.floatValue,
                                boundaryProbability: boundary)
    }
    guard let choice = (json["choices"] as? [[String: Any]])?.first else { return nil }
    let finishReason = choice["finish_reason"] as? String
    return CotypingSSEEvent(delta: choice["text"] as? String,
                            isTerminal: finishReason != nil)
}

func cotypingParseSSEDelta(_ line: String) -> String? {
    cotypingParseSSEEvent(line)?.delta
}

extension TextEngine {
    func generateStreaming(system: String, prompt: String, context: [String],
                           options: TextGenerationOptions,
                           onPartial: @escaping @MainActor (String) -> Void) async throws -> String {
        let result = try await generate(system: system, prompt: prompt, context: context, options: options)
        await onPartial(result)
        return result
    }
    var checkpointIdentity: String { displayName }
    var accountsForGenerationRequests: Bool { false }
    var minimumStructuredOutputTokens: Int { 512 }
    var handlesTransientRetries: Bool { false }
    var structuredOutputEnumLimit: Int? { nil }
    var maxConcurrentRequests: Int { 1 }
    var supportsVision: Bool { false }
    func tokenCount(_ text: String) async throws -> Int? { nil }
    func reasoningAllowance(for options: TextGenerationOptions?) -> Int { 0 }
    func generate(system: String, prompt: String, context: [String],
                  options: TextGenerationOptions) async throws -> String {
        try await generate(system: system, prompt: prompt, context: context)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any]) async throws -> String {
        try await generate(system: system, prompt: prompt, context: context)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any],
                  options: TextGenerationOptions) async throws -> String {
        try await generate(system: system, prompt: prompt, context: context,
                           schema: schema)
    }

    func complete(_ request: CompletionRequest) async throws -> String {
        try await generate(system: PromptTemplates.autocompleteSystem,
                           prompt: request.prompt, context: [])
    }

    func completeStreaming(_ request: CompletionRequest,
                           onPartial: @escaping @Sendable (String) -> Void) async throws -> String {
        let result = try await complete(request)
        onPartial(result)
        return result
    }
}

struct OllamaEngine: TextEngine {
    var baseURL: URL
    var model: String
    var reasoningLevel: ThinkReasoningLevel = .automatic
    var reasoningSupport: ReasoningSupport?
    var visionSupported: Bool?

    var displayName: String { "Ollama — \(model)" }
    var checkpointIdentity: String { "\(displayName)|\(baseURL.scheme ?? "")|\(baseURL.host ?? "")|\(baseURL.port ?? 0)|\(baseURL.path)" }
    var accountsForGenerationRequests: Bool { true }
    var supportsVision: Bool { visionSupported ?? Self.knownSupportsVision(model) }

    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context, schema: nil, options: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  options: TextGenerationOptions) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: nil, options: options)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any]) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: schema, options: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any],
                  options: TextGenerationOptions) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: schema, options: options)
    }

    private func chat(system: String, prompt: String, context: [String],
                      schema: [String: Any]?,
                      options: TextGenerationOptions?) async throws -> String {
        guard !model.isEmpty else { throw TextEngineError.noModel }
        var request = URLRequest(url: baseURL.appendingPathComponent("api/chat"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")

        let user = (context + [prompt]).joined(separator: "\n\n")
        let body = Self.chatBody(model: model, system: system, user: user, schema: schema, options: options,
                                 requestLevel: resolvedReasoningSupport.requestLevel(
                                    reasoningLevel, reasoning: options?.reasoning ?? .modelDefault),
                                 reasoningAllowance: reasoningAllowance(for: options))
        request.httpBody = try JSONSerialization.data(withJSONObject: body, options: schema == nil ? [] : [.sortedKeys])

        let budget = MeetingGenerationBudget.current
        let reservation = try await budget?.reserve(input: MeetingGenerationBudget.promptTokens,
                                                    output: (options?.maxTokens ?? 4_096)
                                                        + reasoningAllowance(for: options))
        let started = ProcessInfo.processInfo.systemUptime
        var metric = GenerationCallTelemetry(stage: MeetingGenerationBudget.stage, outcome: "failed", wallSeconds: 0)
        do {
            let (data, response) = try await sendInferenceRequest(request, base: baseURL)
            let httpResponse = response as? HTTPURLResponse
            guard let status = httpResponse?.statusCode, (200...299).contains(status) else {
                throw TextEngineError.fromHTTPResponse(httpResponse, data: data)
            }
            guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let message = json["message"] as? [String: Any],
                  let content = message["content"] as? String else {
                throw TextEngineError.badResponse("unexpected /api/chat payload")
            }
            metric.inputTokens = json["prompt_eval_count"] as? Int
            metric.outputTokens = json["eval_count"] as? Int
            let truncated = json["done_reason"] as? String == "length"
            metric.outcome = truncated ? "truncated" : "complete"
            var reply = strippingReasoning(content)
            if truncated {
                let visible = OpenAICompatibleEngine.visibleText(ofTruncatedReply: reply)
                if visible.isEmpty,
                   options?.reasoning != .off,
                   reasoningAllowance(for: options) > 0 {
                    throw ReasoningExhaustedReply()
                }
                if budget != nil { throw TruncatedStructuredResponse(content: reply) }
                guard options?.keepsTruncatedReply == true, !visible.isEmpty else {
                    throw TextEngineError.outputTruncated
                }
                reply = visible
            }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            return reply
        } catch is ReasoningExhaustedReply {
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            lokalbotLog("reasoning used the whole output; retrying without it dialect=ollama model=\(model)")
            return try await chat(system: system, prompt: prompt, context: context, schema: schema,
                                  options: OpenAICompatibleEngine.withoutReasoning(options))
        } catch {
            if error is CancellationError { metric.outcome = "cancelled" }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            throw error
        }
    }

    var resolvedReasoningSupport: ReasoningSupport {
        reasoningSupport ?? .known(provider: .ollama, model: model)
    }

    func reasoningAllowance(for options: TextGenerationOptions?) -> Int {
        resolvedReasoningSupport.reasoningAllowance(
            reasoningLevel, reasoning: options?.reasoning ?? .modelDefault, answerTokens: options?.maxTokens)
    }

    static func chatBody(model: String, system: String, user: String,
                         schema: [String: Any]?, options: TextGenerationOptions?,
                         requestLevel: ThinkReasoningLevel? = nil,
                         reasoningAllowance: Int = 0) -> [String: Any] {
        let images = options?.images ?? []
        let labels = images.compactMap { image -> String? in
            guard let label = image.label?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !label.isEmpty else { return nil }
            return label
        }
        let content = ChatControlTokens.defused(labels.isEmpty ? user : (labels + [user]).joined(separator: "\n\n"))
        var userMessage: [String: Any] = ["role": "user", "content": content]
        if !images.isEmpty {
            userMessage["images"] = images.map { $0.data.base64EncodedString() }
        }
        var body: [String: Any] = [
            "model": model,
            "stream": false,
            "messages": [
                ["role": "system", "content": ChatControlTokens.defused(system)],
                userMessage,
            ],
        ]
        if let schema { body["format"] = schema }
        if let requestLevel, requestLevel != .off {
            body["think"] = requestLevel.effortValue
        } else if requestLevel == .off || options?.reasoning == .off {
            body["think"] = false
        }
        var generationOptions: [String: Any] = [
            "num_ctx": MeetingSummaryGenerator.conservativeExternalContextTokens,
        ]
        if let maxTokens = options?.maxTokens {
            generationOptions["num_predict"] = max(1, maxTokens) + max(0, reasoningAllowance)
        }
        if let temperature = options?.temperature {
            generationOptions["temperature"] = max(0, temperature)
        }
        body["options"] = generationOptions
        return body
    }

    static func knownSupportsVision(_ model: String) -> Bool {
        let lower = model.lowercased()
        let markers = [
            "qwen3.5", "qwen3.6", "qwen2.5vl", "qwen2-vl", "qwen-vl",
            "gemma4", "gemma-4", "gemma3", "gemma-3",
            "llava", "bakllava", "minicpm-v", "pixtral", "moondream",
            "llama3.2-vision", "llama4", "vision", "vl",
        ]
        return markers.contains { lower.contains($0) }
    }

    private final class CapabilitiesCache: @unchecked Sendable {
        private let lock = NSLock()
        private let ttl: TimeInterval = 600
        private var entries: [String: (fetchedAt: TimeInterval, capabilities: [String])] = [:]

        func get(key: String, now: TimeInterval) -> [String]? {
            lock.lock()
            defer { lock.unlock() }
            guard let entry = entries[key], now - entry.fetchedAt < ttl else { return nil }
            return entry.capabilities
        }

        func set(_ capabilities: [String], for key: String, now: TimeInterval) {
            lock.lock()
            entries[key] = (now, capabilities)
            lock.unlock()
        }
    }

    private static let capabilitiesCache = CapabilitiesCache()

    static func isEmbeddingModel(_ model: String) -> Bool {
        let lower = model.lowercased()
        let markers = [
            "embed", "minilm", "bge-", "bge:", "e5-", "gte-", "nomic-embed", "mxbai-embed",
            "snowflake-arctic-embed", "paraphrase-multilingual",
        ]
        return markers.contains { lower.contains($0) }
    }

    static func modelCapabilities(baseURL: URL, model: String) async -> [String]? {
        let key = "\(baseURL.absoluteString)|\(model)"
        let now = ProcessInfo.processInfo.systemUptime
        if let cached = capabilitiesCache.get(key: key, now: now) {
            return cached
        }
        var request = URLRequest(url: baseURL.appendingPathComponent("api/show"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.timeoutInterval = 3
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["model": model])
        let session = InferenceURLSession.select(
            for: request.url ?? baseURL,
            direct: InferenceURLSession.loopbackHealth,
            proxied: llmSession)
        guard let (data, response) = try? await session.data(for: request),
              (response as? HTTPURLResponse)?.statusCode == 200,
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let capabilities = json["capabilities"] as? [String] else { return nil }
        capabilitiesCache.set(capabilities, for: key, now: ProcessInfo.processInfo.systemUptime)
        return capabilities
    }

    static func listModels(baseURL: URL) async -> [String] {
        var request = URLRequest(url: baseURL.appendingPathComponent("api/tags"))
        request.timeoutInterval = 3
        let session = InferenceURLSession.select(
            for: request.url ?? baseURL,
            direct: InferenceURLSession.loopbackHealth,
            proxied: llmSession)
        guard let (data, _) = try? await session.data(for: request),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let models = json["models"] as? [[String: Any]] else { return [] }
        return models.compactMap { $0["name"] as? String }.sorted()
    }

    static func reasoningSupport(baseURL: URL, model: String) async -> ReasoningSupport? {
        guard let capabilities = await modelCapabilities(baseURL: baseURL, model: model) else { return nil }
        return reasoningSupport(model: model, capabilities: capabilities)
    }

    static func visionSupport(baseURL: URL, model: String) async -> Bool? {
        guard let capabilities = await modelCapabilities(baseURL: baseURL, model: model) else { return nil }
        return capabilities.contains("vision")
    }

    static func reasoningSupport(model: String, capabilities: [String]) -> ReasoningSupport {
        guard capabilities.contains("thinking") else { return .unavailable }
        return .known(provider: .ollama, model: model)
    }
}

struct OpenAICompatibleEngine: TextEngine {
    var baseURL: URL
    var model: String
    var apiKey: String?
    var apiKeyProvider: (@Sendable () async -> String?)?
    var extraBody: [String: Any] = [:]
    var sendsLlamaSamplingExtensions = true
    var chatDialect: ChatCompletionDialect = .generic
    var openRouterDataPolicy: OpenRouterDataPolicy = .privateOnly
    var reasoningLevel: ThinkReasoningLevel = .automatic
    var reasoningSupport: ReasoningSupport?
    var displayNameOverride: String?
    var visionSupported: Bool?
    var localServer: LlamaServer?
    var onDeviceOnly = false

    var displayName: String { displayNameOverride ?? "OpenAI-compatible — \(model)" }
    var checkpointIdentity: String { "\(displayName)|\(baseURL.scheme ?? "")|\(baseURL.host ?? "")|\(baseURL.port ?? 0)|\(baseURL.path)|\(chatDialect)" }
    var accountsForGenerationRequests: Bool { true }
    var supportsVision: Bool {
        if let visionSupported { return visionSupported }
        switch chatDialect {
        case .llamaServer: return false
        case .openAI, .openRouter, .generic: return true
        }
    }
    var minimumStructuredOutputTokens: Int {
        reasoningCompatibility(options: .init(reasoning: .off)) == .effort ? 2_048 : 512
    }
    var structuredOutputEnumLimit: Int? {
        switch chatDialect {
        case .llamaServer: nil
        case .openAI: 1_000
        case .openRouter: 500
        case .generic: InferenceEndpointPolicy.isLoopback(baseURL) ? nil : 500
        }
    }
    var maxConcurrentRequests: Int {
        chatDialect == .llamaServer ? MainLLMRuntimePolicy.maxConcurrentRequests : 1
    }

    private func resolvedAPIKey() async -> String? {
        if let apiKeyProvider {
            return await apiKeyProvider()
        }
        return apiKey
    }

    func tokenCount(_ text: String) async throws -> Int? {
        guard chatDialect == .llamaServer else { return nil }
        var request = URLRequest(url: baseURL.deletingLastPathComponent().appendingPathComponent("tokenize"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = await resolvedAPIKey(), !key.isEmpty {
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        request.httpBody = try JSONSerialization.data(withJSONObject: ["content": text, "add_special": false])
        let (data, response) = try await sendInferenceRequest(request, base: baseURL, onDevice: onDeviceOnly)
        guard let status = (response as? HTTPURLResponse)?.statusCode, (200...299).contains(status),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let tokens = object["tokens"] as? [Int] else {
            throw TextEngineError.badResponse("the local tokenizer returned an invalid response")
        }
        return tokens.count
    }

    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context, schema: nil, options: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  options: TextGenerationOptions) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: nil, options: options)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any]) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: schema, options: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any],
                  options: TextGenerationOptions) async throws -> String {
        try await chat(system: system, prompt: prompt, context: context,
                       schema: schema, options: options)
    }

    private func chat(system: String, prompt: String, context: [String],
                      schema: [String: Any]?,
                      options: TextGenerationOptions?) async throws -> String {
        try await chat(
            system: system, prompt: prompt, context: context,
            schema: schema, options: options, openRouterReasoning: reasoningCompatibility(options: options),
            reasoningFallback: false)
    }

    var resolvedReasoningSupport: ReasoningSupport {
        reasoningSupport ?? .known(provider: .init(dialect: chatDialect, baseURL: baseURL), model: model)
    }

    func requestLevel(for options: TextGenerationOptions?) -> ThinkReasoningLevel? {
        resolvedReasoningSupport.requestLevel(reasoningLevel, reasoning: options?.reasoning ?? .modelDefault)
    }

    func reasoningAllowance(for options: TextGenerationOptions?) -> Int {
        resolvedReasoningSupport.reasoningAllowance(
            reasoningLevel, reasoning: options?.reasoning ?? .modelDefault, answerTokens: options?.maxTokens)
    }

    func canRetryWithoutReasoning(_ options: TextGenerationOptions?) -> Bool {
        options?.reasoning != .off && reasoningAllowance(for: options) > 0
    }

    static func withoutReasoning(_ options: TextGenerationOptions?) -> TextGenerationOptions {
        var fallback = options ?? TextGenerationOptions()
        fallback.reasoning = .off
        return fallback
    }

    private func reasoningCompatibility(options: TextGenerationOptions?) -> OpenRouterReasoningCompatibility {
        let name = model.lowercased().split(separator: ":").first.map(String.init) ?? ""
        if chatDialect == .openRouter, options?.reasoning == .off,
           ["z-ai/glm-5.3", "z-ai/glm-5.3-flash"].contains(name) { return .effort }
        return .native
    }

    private func chat(system: String, prompt: String, context: [String],
                      schema: [String: Any]?,
                      options: TextGenerationOptions?,
                      openRouterReasoning: OpenRouterReasoningCompatibility,
                      reasoningFallback: Bool) async throws -> String {
        guard !model.isEmpty else { throw TextEngineError.noModel }
        var request = try makeChatRequest(system: system, prompt: prompt, context: context,
                                          schema: schema, options: options,
                                          openRouterReasoning: openRouterReasoning,
                                          reasoningFallback: reasoningFallback,
                                          unifiedRuntime: await localServer?.usesUnifiedRuntime == true)
        if let key = await resolvedAPIKey(), !key.isEmpty {
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        do {
            return try await completeChat(request, options: options)
        } catch is ReasoningExhaustedReply {
            lokalbotLog("reasoning used the whole output; retrying without it dialect=\(chatDialect) model=\(model)")
            return try await chat(
                system: system, prompt: prompt, context: context,
                schema: schema, options: Self.withoutReasoning(options),
                openRouterReasoning: reasoningCompatibility(options: Self.withoutReasoning(options)),
                reasoningFallback: false)
        } catch {
            let level = requestLevel(for: options)
            if level == nil, Self.shouldFallbackToReasoningEffort(
                dialect: chatDialect,
                error: error,
                usedFallback: openRouterReasoning == .effort,
                requestsReasoningOff: options?.reasoning == .off) {
                lokalbotLog("openrouter reasoning fallback dialect=effort model=\(model)")
                return try await chat(
                    system: system, prompt: prompt, context: context,
                    schema: schema, options: options, openRouterReasoning: .effort,
                    reasoningFallback: reasoningFallback)
            }
            if Self.shouldRetryRejectedReasoningLevel(
                dialect: chatDialect,
                requestLevel: level,
                error: error,
                usedFallback: reasoningFallback) {
                lokalbotLog("reasoning level fallback dialect=\(chatDialect) level=\(level?.rawValue ?? "") model=\(model)")
                return try await chat(
                    system: system, prompt: prompt, context: context,
                    schema: schema, options: options, openRouterReasoning: openRouterReasoning,
                    reasoningFallback: true)
            }
            throw error
        }
    }

    func generateStreaming(system: String, prompt: String, context: [String],
                           options: TextGenerationOptions,
                           onPartial: @escaping @MainActor (String) -> Void) async throws -> String {
        guard MeetingGenerationBudget.current == nil else {
            let result = try await generate(system: system, prompt: prompt, context: context, options: options)
            await onPartial(result)
            return result
        }
        guard !model.isEmpty else { throw TextEngineError.noModel }
        let initialReasoning = reasoningCompatibility(options: options)
        var request = try makeChatRequest(system: system, prompt: prompt, context: context,
                                          schema: nil, options: options,
                                          openRouterReasoning: initialReasoning,
                                          unifiedRuntime: await localServer?.usesUnifiedRuntime == true)
        if let key = await resolvedAPIKey(), !key.isEmpty {
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        var body = try JSONSerialization.jsonObject(with: request.httpBody ?? Data()) as? [String: Any] ?? [:]
        body["stream"] = true
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let session = onDeviceOnly
            ? try InferenceURLSession.local(for: request, base: baseURL)
            : InferenceURLSession.select(
                for: request.url ?? baseURL,
                direct: InferenceURLSession.loopbackInference,
                proxied: llmSession)
        let bytes: URLSession.AsyncBytes
        let response: URLResponse
        do {
            (bytes, response) = try await session.bytes(for: request)
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as URLError where error.code == .cancelled {
            throw CancellationError()
        } catch {
            let diagnostic = error as NSError
            lokalbotLog(
                "text engine stream transport failure host=\(baseURL.host ?? "unknown") "
                    + "domain=\(diagnostic.domain) code=\(diagnostic.code)")
            throw TextEngineError.serverUnreachable(
                baseURL.absoluteString,
                transportCode: diagnostic.code)
        }
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            var errorBody = Data()
            for try await byte in bytes {
                errorBody.append(byte)
                if errorBody.count >= 65_536 { break }
            }
            let httpResponse = response as? HTTPURLResponse
            let error = TextEngineError.fromHTTPResponse(httpResponse, data: errorBody)
            if let httpResponse, [405, 501].contains(httpResponse.statusCode) {
                let result = try await generate(system: system, prompt: prompt, context: context, options: options)
                await onPartial(result)
                return result
            }
            let level = requestLevel(for: options)
            if level == nil, Self.shouldFallbackToReasoningEffort(
                dialect: chatDialect,
                error: error,
                usedFallback: initialReasoning == .effort,
                requestsReasoningOff: options.reasoning == .off) {
                lokalbotLog("openrouter reasoning fallback dialect=effort model=\(model)")
                let result = try await chat(
                    system: system, prompt: prompt, context: context,
                    schema: nil, options: options, openRouterReasoning: .effort,
                    reasoningFallback: false)
                await onPartial(result)
                return result
            }
            if Self.shouldRetryRejectedReasoningLevel(
                dialect: chatDialect,
                requestLevel: level,
                error: error,
                usedFallback: false) {
                lokalbotLog("reasoning level fallback dialect=\(chatDialect) level=\(level?.rawValue ?? "") model=\(model)")
                let result = try await chat(
                    system: system, prompt: prompt, context: context,
                    schema: nil, options: options, openRouterReasoning: initialReasoning,
                    reasoningFallback: true)
                await onPartial(result)
                return result
            }
            throw error
        }
        var content = "", nonStreaming = ""
        var terminal = false
        var lastEmission = -Double.infinity
        for try await line in bytes.lines {
            try Task.checkCancellation()
            guard line.hasPrefix("data:") else {
                if nonStreaming.utf8.count < 1_048_576 { nonStreaming += line }
                continue
            }
            let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
            if payload == "[DONE]" { terminal = true; break }
            guard let data = payload.data(using: .utf8),
                  let event = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { continue }
            if event["error"] != nil { throw TextEngineError.badResponse("chat stream reported an error") }
            guard let choice = (event["choices"] as? [[String: Any]])?.first else { continue }
            if let delta = choice["delta"] as? [String: Any], let text = delta["content"] as? String {
                content += text
                let now = ProcessInfo.processInfo.systemUptime
                if now - lastEmission >= 0.033 {
                    await onPartial(content)
                    lastEmission = now
                }
            }
            if let reason = choice["finish_reason"] as? String {
                if reason == "length" {
                    let visible = Self.visibleText(ofTruncatedReply: strippingReasoning(content))
                    if visible.isEmpty,
                       canRetryWithoutReasoning(options) {
                        lokalbotLog("reasoning used the whole streamed output; retrying without it model=\(model)")
                        return try await generateStreaming(system: system, prompt: prompt, context: context,
                                                           options: Self.withoutReasoning(options),
                                                           onPartial: onPartial)
                    }
                    if options.keepsTruncatedReply, !visible.isEmpty {
                        await onPartial(visible)
                        return visible
                    }
                    throw TextEngineError.outputTruncated
                }
                terminal = true
                break
            }
        }
        if !terminal, content.isEmpty, let data = nonStreaming.data(using: .utf8), !data.isEmpty {
            let parsed = try Self.parseChatCompletion(data, allowTruncation: true)
            if parsed.truncated {
                let visible = Self.visibleText(ofTruncatedReply: strippingReasoning(parsed.content))
                if visible.isEmpty, canRetryWithoutReasoning(options) {
                    lokalbotLog("reasoning used the whole streamed output; retrying without it model=\(model)")
                    return try await generateStreaming(system: system, prompt: prompt, context: context,
                                                       options: Self.withoutReasoning(options),
                                                       onPartial: onPartial)
                }
                if options.keepsTruncatedReply, !visible.isEmpty {
                    await onPartial(visible)
                    return visible
                }
                throw TextEngineError.outputTruncated
            }
            content = parsed.content
            terminal = true
        }
        guard terminal else { throw TextEngineError.badResponse("chat stream ended before completion") }
        await onPartial(content)
        return strippingReasoning(content)
    }

    private func completeChat(_ request: URLRequest, options: TextGenerationOptions?) async throws -> String {
        let budget = MeetingGenerationBudget.current
        let reservation = try await budget?.reserve(input: MeetingGenerationBudget.promptTokens,
                                                    output: (options?.maxTokens ?? 4_096)
                                                        + reasoningAllowance(for: options))
        let started = ProcessInfo.processInfo.systemUptime
        var metric = GenerationCallTelemetry(stage: MeetingGenerationBudget.stage, outcome: "failed", wallSeconds: 0)
        do {
            let (data, response) = try await sendInferenceRequest(
                request, base: baseURL, onDevice: onDeviceOnly)
            let httpResponse = response as? HTTPURLResponse
            guard let status = httpResponse?.statusCode, (200...299).contains(status) else {
                let error = TextEngineError.fromHTTPResponse(httpResponse, data: data)
                if Self.shouldFallbackToReasoningEffort(dialect: chatDialect, error: error,
                    usedFallback: false, requestsReasoningOff: options?.reasoning == .off)
                    || Self.shouldRetryRejectedReasoningLevel(dialect: chatDialect,
                        requestLevel: requestLevel(for: options), error: error, usedFallback: false) {
                    metric.outcome = "rejected"
                    metric.outputTokens = 0
                }
                throw error
            }
            let parsed = try Self.parseChatCompletion(data, allowTruncation: true)
            metric.inputTokens = parsed.usage?.inputTokens
            metric.outputTokens = parsed.usage?.outputTokens
            metric.cachedTokens = parsed.usage?.cachedInputTokens
            metric.reasoningTokens = parsed.usage?.reasoningOutputTokens
            metric.prefillSeconds = parsed.prefillSeconds
            metric.generationSeconds = parsed.generationSeconds
            metric.outcome = parsed.truncated ? "truncated" : "complete"
            var reply = strippingReasoning(parsed.content)
            if parsed.truncated {
                if Self.visibleText(ofTruncatedReply: reply).isEmpty, canRetryWithoutReasoning(options) {
                    throw ReasoningExhaustedReply()
                }
                if budget != nil { throw TruncatedStructuredResponse(content: reply) }
                reply = Self.visibleText(ofTruncatedReply: reply)
                guard options?.keepsTruncatedReply == true, !reply.isEmpty else {
                    throw TextEngineError.outputTruncated
                }
            }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            return reply
        } catch {
            if error is CancellationError { metric.outcome = "cancelled" }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            throw error
        }
    }

    func makeChatRequest(system: String, prompt: String, context: [String],
                         schema: [String: Any]?,
                         options: TextGenerationOptions?,
                         openRouterReasoning: OpenRouterReasoningCompatibility? = nil,
                         reasoningFallback: Bool = false,
                         unifiedRuntime: Bool = false) throws -> URLRequest {
        let level = requestLevel(for: options)
        let openRouterReasoning = openRouterReasoning ?? reasoningCompatibility(options: options)
        if chatDialect == .openAI || chatDialect == .openRouter,
           let schema,
           let issue = OpenAIStrictSchemaValidator.validationIssue(in: schema) {
            throw TextEngineError.badResponse("invalid strict JSON schema: \(issue)")
        }
        var request = URLRequest(url: baseURL.appendingPathComponent("chat/completions"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let apiKey, !apiKey.isEmpty {
            request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        }

        let original = (context + [prompt]).joined(separator: "\n\n")
        let user = ChatControlTokens.defused(original)
        let images = options?.images ?? []
        let systemText = ChatControlTokens.defused(system)
        let usesOpenRouterAnthropicCache = chatDialect == .openRouter
            && model.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().hasPrefix("anthropic/")
        let systemContent: Any
        let userContent: Any
        if usesOpenRouterAnthropicCache {
            if systemText.isEmpty {
                systemContent = ""
            } else {
                systemContent = [[
                    "type": "text",
                    "text": systemText,
                    "cache_control": ["type": "ephemeral"],
                ] as [String: Any]]
            }
            var parts: [[String: Any]] = []
            for text in context where !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                parts.append(["type": "text", "text": ChatControlTokens.defused(text)])
            }
            if !parts.isEmpty {
                parts[parts.count - 1]["cache_control"] = ["type": "ephemeral"]
            }
            for image in images {
                if let label = image.label?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
                    parts.append(["type": "text", "text": ChatControlTokens.defused(label)])
                }
                parts.append(["type": "image_url", "image_url": ["url": image.dataURI]])
            }
            if parts.isEmpty || !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                parts.append(["type": "text", "text": ChatControlTokens.defused(prompt)])
            }
            userContent = parts
        } else {
            systemContent = systemText
            if images.isEmpty {
                userContent = user
            } else {
                var parts: [[String: Any]] = []
                for image in images {
                    if let label = image.label?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
                        parts.append(["type": "text", "text": ChatControlTokens.defused(label)])
                    }
                    parts.append(["type": "image_url", "image_url": ["url": image.dataURI]])
                }
                parts.append(["type": "text", "text": user])
                userContent = parts
            }
        }
        var body: [String: Any] = [
            "model": model,
            "messages": [
                ["role": "system", "content": systemContent],
                ["role": "user", "content": userContent],
            ],
        ]
        if unifiedRuntime, chatDialect == .llamaServer, InferenceEndpointPolicy.isLoopback(baseURL),
           images.isEmpty, user == original, let prefix = options?.localPrefix, prefix.userBytes > 0, prefix.userBytes <= user.utf8.count {
            body["x_lokalbot_prefix_key"] = prefix.id.uuidString
            body["x_lokalbot_user_prefix_bytes"] = prefix.userBytes
        }
        if let schema {
            body["response_format"] = [
                "type": "json_schema",
                "json_schema": ["name": "response", "strict": true, "schema": schema],
            ]
        }
        Self.applyGenerationOptions(
            to: &body,
            options: options,
            reasoningAllowance: reasoningAllowance(for: options),
            templateThinksByDefault: resolvedReasoningSupport.thinksByDefault,
            templateTakesEffort: resolvedReasoningSupport.templateTakesEffort,
            dialect: chatDialect,
            model: model,
            openRouterReasoning: openRouterReasoning,
            requestLevel: level,
            reasoningFallback: reasoningFallback)
        if chatDialect == .openRouter {
            var provider: [String: Any] = [
                "data_collection": openRouterDataPolicy.providerDataCollectionValue,
            ]
            if schema != nil || options?.reasoning == .off || level != nil {
                provider["require_parameters"] = true
            }
            body["provider"] = provider
        }
        body.merge(extraBody) { _, new in new }
        request.httpBody = try JSONSerialization.data(withJSONObject: body, options: schema == nil ? [] : [.sortedKeys])
        return request
    }

    struct ChatUsage: Equatable {
        var inputTokens: Int?
        var outputTokens: Int?
        var cachedInputTokens: Int?
        var reasoningOutputTokens: Int?
    }

    struct ParsedChatCompletion: Equatable {
        var content: String
        var usage: ChatUsage?
        var truncated = false
        var prefillSeconds: Double?
        var generationSeconds: Double?
    }

    static func visibleText(ofTruncatedReply reply: String) -> String {
        guard let open = reply.range(of: "<think>") else { return reply }
        return reply[..<open.lowerBound].trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func parseChatCompletion(_ data: Data, allowTruncation: Bool = false) throws -> ParsedChatCompletion {
        guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choice = (json["choices"] as? [[String: Any]])?.first,
              let message = choice["message"] as? [String: Any] else {
            throw TextEngineError.badResponse("unexpected /chat/completions payload")
        }
        if let refusal = (message["refusal"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !refusal.isEmpty {
            throw TextEngineError.badResponse("model refusal: \(String(refusal.prefix(600)))")
        }
        switch choice["finish_reason"] as? String {
        case "length" where !allowTruncation:
            throw TextEngineError.outputTruncated
        case "content_filter":
            throw TextEngineError.badResponse("response was stopped by the content filter")
        default:
            break
        }
        let truncated = choice["finish_reason"] as? String == "length"
        guard let content = (message["content"] as? String) ?? (truncated ? "" : nil) else {
            throw TextEngineError.badResponse("chat completion contained no text")
        }

        let usageObject = json["usage"] as? [String: Any]
        let inputDetails = usageObject?["prompt_tokens_details"] as? [String: Any]
        let outputDetails = usageObject?["completion_tokens_details"] as? [String: Any]
        let usage = usageObject.map {
            ChatUsage(inputTokens: $0["prompt_tokens"] as? Int,
                      outputTokens: $0["completion_tokens"] as? Int,
                      cachedInputTokens: inputDetails?["cached_tokens"] as? Int,
                      reasoningOutputTokens: outputDetails?["reasoning_tokens"] as? Int)
        }
        let timings = json["timings"] as? [String: Any]
        return ParsedChatCompletion(content: content, usage: usage,
            truncated: choice["finish_reason"] as? String == "length",
            prefillSeconds: (timings?["prompt_ms"] as? Double).map { $0 / 1_000 },
            generationSeconds: (timings?["predicted_ms"] as? Double).map { $0 / 1_000 })
    }

    nonisolated static func applyGenerationOptions(
        to body: inout [String: Any],
        options: TextGenerationOptions?,
        reasoningAllowance: Int = 0,
        templateThinksByDefault: Bool = true,
        templateTakesEffort: Bool = false,
        dialect: ChatCompletionDialect,
        model: String,
        openRouterReasoning: OpenRouterReasoningCompatibility = .native,
        requestLevel: ThinkReasoningLevel? = nil,
        reasoningFallback: Bool = false
    ) {
        let allowance = max(0, reasoningAllowance)
        let maxTokens = options?.maxTokens.map { max(1, $0) + allowance }
        let isReasoningModel = supportsOpenAIReasoningEffort(model: model)
        let off = options?.reasoning == .off

        switch dialect {
        case .llamaServer:
            if let maxTokens { body["max_tokens"] = maxTokens }
            if let temperature = options?.temperature {
                body["temperature"] = max(0, temperature)
            }
            var template = body["chat_template_kwargs"] as? [String: Any] ?? [:]
            let offBudget = off && (!templateTakesEffort || requestLevel == nil || requestLevel == .off)
            if offBudget {
                body["thinking_budget_tokens"] = 0
                template["enable_thinking"] = false
            } else if let requestLevel {
                let budget = max(0, requestLevel.budgetTokens ?? 0)
                body["thinking_budget_tokens"] = budget
                if budget == 0 {
                    template["enable_thinking"] = false
                } else if !templateThinksByDefault {
                    template["enable_thinking"] = true
                }
            } else if allowance > 0 {
                body["thinking_budget_tokens"] = allowance
            } else if !templateThinksByDefault {
                template["enable_thinking"] = false
            }
            if templateTakesEffort, let effort = requestLevel ?? (off ? .off : nil) {
                template["reasoning_effort"] = effort.effortValue
            }
            if !template.isEmpty { body["chat_template_kwargs"] = template }

        case .generic:
            if let maxTokens { body["max_tokens"] = maxTokens }
            if let temperature = options?.temperature {
                body["temperature"] = max(0, temperature)
            }
            if let requestLevel {
                if !reasoningFallback {
                    body["reasoning_effort"] = requestLevel.effortValue
                } else if requestLevel == .off {
                    body["reasoning_effort"] = "low"
                }
            }

        case .openRouter:
            if let maxTokens { body["max_tokens"] = maxTokens }
            if let requestLevel {
                body["reasoning"] = requestLevel == .off
                    ? ["effort": "none"] : ["effort": requestLevel.effortValue, "exclude": true]
                if requestLevel == .off, let temperature = options?.temperature {
                    body["temperature"] = max(0, temperature)
                }
                return
            }
            if openRouterReasoning == .effort {
                body["reasoning"] = ["effort": "low", "exclude": true]
            } else if off {
                body["reasoning"] = ["effort": "none"]
            }
            if openRouterReasoning != .effort, let temperature = options?.temperature {
                body["temperature"] = max(0, temperature)
            }

        case .openAI:
            if let maxTokens { body["max_completion_tokens"] = maxTokens }
            if !isReasoningModel, let temperature = options?.temperature {
                body["temperature"] = max(0, temperature)
            }
            if let requestLevel {
                body["reasoning_effort"] = reasoningFallback && requestLevel == .off
                    ? "low" : requestLevel.effortValue
            }
        }
    }

    nonisolated static func shouldFallbackToReasoningEffort(
        dialect: ChatCompletionDialect,
        error: Error,
        usedFallback: Bool,
        requestsReasoningOff: Bool
    ) -> Bool {
        guard dialect == .openRouter,
              !usedFallback,
              requestsReasoningOff,
              case .httpStatus(let code, let detail, _) = error as? TextEngineError
        else { return false }

        if code == 404 {
            return detail.localizedCaseInsensitiveContains(
                "no endpoints found that can handle the requested parameters")
        }
        guard code == 400 else { return false }
        return detail.localizedCaseInsensitiveContains("reasoning is mandatory")
            && detail.localizedCaseInsensitiveContains("cannot be disabled")
    }

    nonisolated static func supportsOpenAIReasoningEffort(model: String) -> Bool {
        let name = model.lowercased()
        return name.hasPrefix("o1") || name.hasPrefix("o3") || name.hasPrefix("o4")
            || name.hasPrefix("gpt-5") || name.hasPrefix("gpt-6")
    }

    nonisolated static func shouldRetryRejectedReasoningLevel(
        dialect: ChatCompletionDialect,
        requestLevel: ThinkReasoningLevel?,
        error: Error,
        usedFallback: Bool
    ) -> Bool {
        guard let requestLevel,
              !usedFallback,
              case .httpStatus(let code, let detail, _) = error as? TextEngineError,
              code == 400 || code == 422,
              detail.localizedCaseInsensitiveContains("reasoning")
        else { return false }
        switch dialect {
        case .generic: return true
        case .openAI: return requestLevel == .off
        case .llamaServer, .openRouter: return false
        }
    }

    func completionBody(_ request: CompletionRequest, stream: Bool) -> [String: Any] {
        var body: [String: Any] = [
            "model": model,
            "prompt": request.prompt,
            "max_tokens": request.maxTokens,
            "temperature": request.temperature,
            "top_p": request.topP,
            "seed": request.seed,
            "stream": stream,
        ]
        if sendsLlamaSamplingExtensions {
            body["top_k"] = request.topK
            body["min_p"] = request.minP
            body["repeat_penalty"] = request.repeatPenalty
        }
        if localServer?.role == .cotyping, !request.requiredPrefix.isEmpty, request.maxTokens > 0 {
            let prefix = request.requiredPrefix.unicodeScalars.map {
                String(format: $0.value <= 0xffff ? "\\u%04X" : "\\U%08X", $0.value)
            }.joined()
            body["grammar"] = "root ::= \"\(prefix)\" [^\\x00]*"
        }
        if !request.stop.isEmpty { body["stop"] = request.stop }
        if chatDialect == .openRouter {
            body["provider"] = ["data_collection": openRouterDataPolicy.providerDataCollectionValue]
        }
        body.merge(extraBody) { _, new in new }
        return body
    }

    func complete(_ request: CompletionRequest) async throws -> String {
        guard !model.isEmpty else { throw TextEngineError.noModel }
        var urlRequest = URLRequest(url: baseURL.appendingPathComponent("completions"))
        urlRequest.httpMethod = "POST"
        urlRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = await resolvedAPIKey(), !key.isEmpty {
            urlRequest.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        urlRequest.httpBody = try JSONSerialization.data(withJSONObject: completionBody(request, stream: false))

        let (data, response) = try await cotypingCompletionSend(urlRequest, base: baseURL)
        let httpResponse = response as? HTTPURLResponse
        guard let status = httpResponse?.statusCode, (200...299).contains(status) else {
            throw TextEngineError.fromHTTPResponse(httpResponse, data: data)
        }
        guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choices = json["choices"] as? [[String: Any]],
              let text = choices.first?["text"] as? String else {
            throw TextEngineError.badResponse("unexpected /completions payload")
        }
        return text
    }

    private enum StreamingCompatibilityError: Error {
        case unsupportedPayload
    }

    func completeStreaming(_ request: CompletionRequest,
                           onPartial: @escaping @Sendable (String) -> Void) async throws -> String {
        guard !model.isEmpty else { throw TextEngineError.noModel }
        var endpoint = baseURL.appendingPathComponent("completions")
        var body = completionBody(request, stream: true)
        var confidence: CotypingConfidenceDecision?
        if request.checkFirstWord, let localServer, localServer.role == .cotyping,
           baseURL == localServer.baseURL, await localServer.usesUnifiedRuntime {
            endpoint = baseURL.deletingLastPathComponent().appendingPathComponent("completion")
            body["n_probs"] = 20
            confidence = CotypingConfidenceDecision(
                minimum: CotypingFirstWordConfidence.minimumProbability,
                boundaryMode: .selectedToken, selectiveOneWordHybrid: true)
        }
        var urlRequest = URLRequest(url: endpoint)
        urlRequest.httpMethod = "POST"
        urlRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = await resolvedAPIKey(), !key.isEmpty {
            urlRequest.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        urlRequest.httpBody = try JSONSerialization.data(withJSONObject: body)

        var accumulated = ""
        var tokenLikeChunks = 0
        var receivedEvent = false
        var receivedTerminalEvent = false
        var stoppedByPolicy = false
        do {
            let session = InferenceURLSession.select(
                for: urlRequest.url ?? baseURL,
                direct: InferenceURLSession.loopbackCompletion,
                proxied: completionSession)
            let bytes: URLSession.AsyncBytes
            let response: URLResponse
            do {
                (bytes, response) = try await session.bytes(for: urlRequest)
            } catch is CancellationError {
                throw CancellationError()
            } catch let error as URLError where error.code == .cancelled {
                throw CancellationError()
            } catch {
                let diagnostic = error as NSError
                lokalbotLog(
                    "text engine transport failure host=\(baseURL.host ?? "unknown") "
                        + "domain=\(diagnostic.domain) code=\(diagnostic.code)")
                throw TextEngineError.serverUnreachable(
                    baseURL.absoluteString,
                    transportCode: diagnostic.code)
            }
            let httpResponse = response as? HTTPURLResponse
            guard let status = httpResponse?.statusCode, (200...299).contains(status) else {
                var errorBody = Data()
                for try await byte in bytes {
                    errorBody.append(byte)
                    if errorBody.count >= 65_536 { break }
                }
                throw TextEngineError.fromHTTPResponse(httpResponse, data: errorBody)
            }
            for try await line in bytes.lines {
                guard let event = cotypingParseSSEEvent(line, localProbabilities: confidence != nil) else { continue }
                receivedEvent = true
                if let delta = try event.checkedDelta(confidence: &confidence) {
                    accumulated += delta
                    tokenLikeChunks += 1
                    if confidence == nil { onPartial(accumulated) }
                    if CotypingDecodeStopPolicy.verdict(
                        accumulated: accumulated,
                        tokensGenerated: tokenLikeChunks
                    ) != nil {
                        stoppedByPolicy = true
                        break
                    }
                }
                if event.isTerminal {
                    receivedTerminalEvent = true
                    break
                }
            }
            if !stoppedByPolicy, !receivedTerminalEvent {
                if !receivedEvent && accumulated.isEmpty {
                    throw StreamingCompatibilityError.unsupportedPayload
                }
                throw TextEngineError.badResponse(
                    "stream ended before a terminal completion event")
            }
        } catch let error as URLError where error.code == .cancelled {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch is StreamingCompatibilityError where accumulated.isEmpty {
            let full = try await complete(request)
            onPartial(full)
            return full
        }
        if confidence?.usesFallback == true {
            accumulated = LocalLlamaCotypingEngine.oneWordFallback(.init(text: accumulated, suppression: nil)).text
        }
        if confidence != nil { onPartial(accumulated) }
        return accumulated
    }
}

func sendInferenceRequest(
    _ request: URLRequest, base: URL, onDevice: Bool = false
) async throws -> (Data, URLResponse) {
    let session = onDevice
        ? try InferenceURLSession.local(for: request, base: base)
        : InferenceURLSession.select(
            for: request.url ?? base,
            direct: InferenceURLSession.loopbackInference,
            proxied: llmSession)
    do {
        return try await session.data(for: request)
    } catch is CancellationError {
        throw CancellationError()
    } catch let error as URLError where error.code == .cancelled {
        throw CancellationError()
    } catch {
        let diagnostic = error as NSError
        lokalbotLog(
            "text engine transport failure host=\(base.host ?? "unknown") "
                + "domain=\(diagnostic.domain) code=\(diagnostic.code)")
        throw TextEngineError.serverUnreachable(
            base.absoluteString,
            transportCode: diagnostic.code)
    }
}
