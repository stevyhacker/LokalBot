import Foundation

protocol ClaudeCodeRunning: Sendable {
    func run(arguments: [String], input: Data, files: [String: Data],
             onLine: (@Sendable (String) -> Void)?) async throws -> ClaudeCodeProcess.Output
}

struct LiveClaudeCodeRunner: ClaudeCodeRunning {
    func run(arguments: [String], input: Data, files: [String: Data],
             onLine: (@Sendable (String) -> Void)?) async throws -> ClaudeCodeProcess.Output {
        guard let executable = await ClaudeCodeLocator.shared.executable() else {
            throw ClaudePlanError.notInstalled
        }
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("LokalBot-claude-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        defer { try? FileManager.default.removeItem(at: directory) }
        for (name, data) in files {
            let url = directory.appendingPathComponent(name)
            guard FileManager.default.createFile(atPath: url.path, contents: data,
                                                 attributes: [.posixPermissions: 0o600]) else {
                throw ClaudePlanError.failed("LokalBot couldn't prepare the Claude Code request.")
            }
        }
        return try await ClaudeCodeProcess.run(
            executable: executable, arguments: arguments,
            environment: ClaudeCodeCLI.environment(for: executable),
            workingDirectory: directory, input: input, onLine: onLine)
    }
}

struct ClaudePlanEngine: TextEngine {
    var model: String
    var reasoningLevel: ThinkReasoningLevel = .automatic
    var runner: ClaudeCodeRunning = LiveClaudeCodeRunner()

    static let systemPromptFile = "system-prompt.txt"
    static let fallbackSystemPrompt = "You are a helpful assistant."

    var displayName: String {
        let label = ClaudeCodeModelCatalog.displayName(for: model)
            ?? (model.isEmpty ? "Claude Code default" : model)
        return "Claude plan — \(label)"
    }
    var checkpointIdentity: String {
        "Claude plan — \(model.isEmpty ? "Claude Code default" : model)|claude-plan|claude-code"
    }
    var accountsForGenerationRequests: Bool { true }
    var structuredOutputEnumLimit: Int? { 500 }
    var supportsVision: Bool { true }

    var traits: (support: ReasoningSupport, thinksByDefault: Bool) {
        if let entry = ClaudeCodeModelCatalog.entry(for: model) {
            let resolvedTraits = AnthropicModelTraits(model: entry.resolvedModel.replacingOccurrences(of: "[1m]", with: ""))
            if !entry.effortLevels.isEmpty {
                let thinksByDefault = entry.supportsThinkingOff.map { !$0 } ?? resolvedTraits.thinksByDefault
                return (ReasoningSupport(levels: entry.effortLevels, defaultLevel: resolvedTraits.defaultEffort),
                        thinksByDefault)
            }
            if entry.supportsThinkingOff == true {
                return (.unavailable, false)
            }
            if !entry.resolvedModel.isEmpty {
                return (resolvedTraits.reasoningSupport, resolvedTraits.thinksByDefault)
            }
        }
        let name = model.lowercased()
        if name.isEmpty || ["default", "opus", "sonnet", "haiku", "fable", "best", "opusplan"].contains(name)
            || name.hasSuffix("[1m]") && !name.hasPrefix("claude-") {
            return (ReasoningSupport(levels: [.low, .medium, .high, .xhigh, .max]), true)
        }
        let traits = AnthropicModelTraits(model: name.replacingOccurrences(of: "[1m]", with: ""))
        return (traits.reasoningSupport, traits.thinksByDefault)
    }

    func effort(for options: TextGenerationOptions?) -> ThinkReasoningLevel? {
        let (support, thinksByDefault) = traits
        let reasoning = options?.reasoning ?? .modelDefault
        if let level = support.requestLevel(reasoningLevel, reasoning: reasoning) { return level }
        guard thinksByDefault, reasoning == .off else { return nil }
        return support.clamp(.off)
    }

    func reasoningAllowance(for options: TextGenerationOptions?) -> Int {
        let (_, thinksByDefault) = traits
        guard thinksByDefault else { return 0 }
        let reasoning = options?.reasoning ?? .modelDefault
        if reasoning == .off {
            if let chosen = effort(for: options), chosen > .off {
                return max(0, chosen.budgetTokens ?? 0)
            }
            return 0
        }
        if let chosen = effort(for: options) {
            return max(0, chosen.budgetTokens ?? 0)
        }
        let cap = MainLLMRuntimePolicy.highReasoningBudgetTokens
        return min(cap, options?.maxTokens.map { max(1, $0) } ?? cap)
    }

    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        try await request(system: system, prompt: prompt, context: context, schema: nil, options: nil, onPartial: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  options: TextGenerationOptions) async throws -> String {
        try await request(system: system, prompt: prompt, context: context, schema: nil, options: options,
                          onPartial: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any]) async throws -> String {
        try await request(system: system, prompt: prompt, context: context, schema: schema, options: nil,
                          onPartial: nil)
    }

    func generate(system: String, prompt: String, context: [String],
                  schema: [String: Any],
                  options: TextGenerationOptions) async throws -> String {
        try await request(system: system, prompt: prompt, context: context, schema: schema, options: options,
                          onPartial: nil)
    }

    func generateStreaming(system: String, prompt: String, context: [String],
                           options: TextGenerationOptions,
                           onPartial: @escaping @MainActor (String) -> Void) async throws -> String {
        let streamsPartials = MeetingGenerationBudget.current == nil
        let result = try await request(system: system, prompt: prompt, context: context, schema: nil,
                                       options: options, onPartial: streamsPartials ? onPartial : nil)
        await onPartial(result)
        return result
    }

    func arguments(structured: Bool, options: TextGenerationOptions?, streaming: Bool) -> [String] {
        let usesStreamInput = structured || !(options?.images.isEmpty ?? true)
        var arguments = ["-p"]
        if usesStreamInput { arguments += ["--input-format", "stream-json"] }
        arguments += ["--output-format", streaming || usesStreamInput ? "stream-json" : "json"]
        if streaming || usesStreamInput { arguments.append("--verbose") }
        if streaming { arguments.append("--include-partial-messages") }
        arguments += [
            "--no-session-persistence",
            "--safe-mode",
            "--tools", "",
            "--strict-mcp-config", "--mcp-config", #"{"mcpServers":{}}"#,
            "--disable-slash-commands",
            "--setting-sources", "",
            "--system-prompt-file", Self.systemPromptFile,
        ]
        let model = model.trimmingCharacters(in: .whitespacesAndNewlines)
        if !model.isEmpty { arguments += ["--model", model] }
        if let effort = effort(for: options) { arguments += ["--effort", effort.rawValue] }
        return arguments
    }

    static func input(prompt: String, context: [String]) -> Data {
        let parts = (context + [prompt]).filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        return Data(parts.joined(separator: "\n\n").utf8)
    }

    static func structuredInput(prompt: String, context: [String], schema: [String: Any],
                                images: [ImageAttachment] = []) throws -> Data {
        try streamInput(prompt: prompt, context: context, schema: schema, images: images)
    }

    static func streamInput(prompt: String, context: [String], schema: [String: Any]?,
                            images: [ImageAttachment] = []) throws -> Data {
        let text = String(decoding: input(prompt: prompt, context: context), as: UTF8.self)
        var lines: [[String: Any]] = []
        if let schema {
            lines.append([
                "type": "control_request",
                "request_id": "lokalbot-schema",
                "request": ["subtype": "initialize", "jsonSchema": schema] as [String: Any],
            ])
        }
        var content: [[String: Any]] = []
        for image in images {
            if let label = image.label?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
                content.append(["type": "text", "text": label])
            }
            content.append([
                "type": "image",
                "source": [
                    "type": "base64",
                    "media_type": image.mimeType,
                    "data": image.data.base64EncodedString(),
                ],
            ])
        }
        content.append(["type": "text", "text": text])
        lines.append([
            "type": "user",
            "message": ["role": "user", "content": content] as [String: Any],
        ])
        var data = Data()
        for line in lines {
            data.append(try JSONSerialization.data(withJSONObject: line, options: [.sortedKeys]))
            data.append(0x0A)
        }
        return data
    }

    struct Reply: Equatable {
        var text: String
        var truncated: Bool
        var inputTokens: Int?
        var outputTokens: Int?
        var cachedTokens: Int?
        var resolvedModel: String?
    }

    static func parseResult(_ json: [String: Any], wantsStructured: Bool) throws -> Reply {
        let message = (json["result"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if json["is_error"] as? Bool == true || (json["subtype"] as? String)?.hasPrefix("error") == true {
            throw failure(message: message, apiStatus: json["api_error_status"] as? Int)
        }
        let stopReason = json["stop_reason"] as? String
        if stopReason == "refusal" {
            throw TextEngineError.badResponse("model refusal: Claude declined this request")
        }
        var text = message
        var isStructured = false
        if wantsStructured, let structured = json["structured_output"],
           JSONSerialization.isValidJSONObject(structured),
           let data = try? JSONSerialization.data(withJSONObject: structured, options: [.sortedKeys]) {
            text = String(decoding: data, as: UTF8.self)
            isStructured = true
        }
        let truncated = stopReason == "max_tokens" || stopReason == "model_context_window_exceeded"
        guard truncated || !text.isEmpty else { throw TextEngineError.badResponse("Claude returned no text") }
        if wantsStructured, !isStructured, !truncated {
            guard let object = Self.jsonText(in: text) else {
                throw TextEngineError.badResponse("Claude returned no structured output")
            }
            text = object
        }
        let usage = json["usage"] as? [String: Any]
        let uncached = usage?["input_tokens"] as? Int
        let cacheWrite = usage?["cache_creation_input_tokens"] as? Int ?? 0
        let cacheRead = usage?["cache_read_input_tokens"] as? Int
        let modelUsage = json["modelUsage"] as? [String: Any]
        let resolvedModel = modelUsage?.count == 1 ? modelUsage?.keys.first : nil
        return Reply(text: text, truncated: truncated,
                     inputTokens: uncached.map { $0 + cacheWrite + (cacheRead ?? 0) },
                     outputTokens: usage?["output_tokens"] as? Int,
                     cachedTokens: cacheRead,
                     resolvedModel: resolvedModel)
    }

    static func jsonText(in text: String) -> String? {
        func parses(_ candidate: String) -> Bool {
            (try? JSONSerialization.jsonObject(with: Data(candidate.utf8))) != nil
        }
        if parses(text) { return text }
        guard let object = ChatPrompt.extractJSONObject(text), parses(object) else { return nil }
        return object
    }

    static func failure(message: String, apiStatus: Int?) -> Error {
        let lowered = message.lowercased()
        if lowered.contains("not logged in") || lowered.contains("/login") || lowered.contains("invalid api key")
            || lowered.contains("oauth token") || apiStatus == 401 {
            return ClaudePlanError.signInRequired
        }
        if apiStatus == 429 || lowered.contains("usage limit") || lowered.contains("limit reached") {
            return ClaudePlanError.usageLimitReached(String(message.prefix(300)))
        }
        if let apiStatus, (400...599).contains(apiStatus) {
            let detail = message.isEmpty ? "the request failed" : String(message.prefix(600))
            return TextEngineError.httpStatus(code: apiStatus, detail: detail, retryAfter: nil)
        }
        let detail = message.isEmpty ? "the request failed" : String(message.prefix(600))
        return TextEngineError.badResponse("Claude Code: \(detail)")
    }

    static func parseStreamLine(_ line: String) -> (delta: String?, result: [String: Any]?) {
        guard let data = line.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return (nil, nil) }
        switch json["type"] as? String {
        case "stream_event":
            guard let event = json["event"] as? [String: Any],
                  event["type"] as? String == "content_block_delta",
                  let delta = event["delta"] as? [String: Any],
                  delta["type"] as? String == "text_delta",
                  let text = delta["text"] as? String else { return (nil, nil) }
            return (text, nil)
        case "result":
            return (nil, json)
        default:
            return (nil, nil)
        }
    }

    private func request(system: String, prompt: String, context: [String],
                         schema: [String: Any]?, options: TextGenerationOptions?,
                         onPartial: (@MainActor (String) -> Void)?) async throws -> String {
        let streaming = onPartial != nil
        let images = options?.images ?? []
        let usesStreamInput = schema != nil || !images.isEmpty
        let arguments = arguments(structured: schema != nil, options: options, streaming: streaming)
        let input = usesStreamInput
            ? try Self.streamInput(prompt: prompt, context: context, schema: schema, images: images)
            : Self.input(prompt: prompt, context: context)
        let systemPrompt = system.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? Self.fallbackSystemPrompt : system
        let budget = MeetingGenerationBudget.current
        let reservation = try await budget?.reserve(input: MeetingGenerationBudget.promptTokens,
                                                    output: (options?.maxTokens ?? 4_096)
                                                        + reasoningAllowance(for: options))
        let started = ProcessInfo.processInfo.systemUptime
        var metric = GenerationCallTelemetry(stage: MeetingGenerationBudget.stage, outcome: "failed", wallSeconds: 0)
        do {
            let partials = onPartial.map(PartialForwarder.init)
            let output: ClaudeCodeProcess.Output
            do {
                output = try await runner.run(
                    arguments: arguments,
                    input: input,
                    files: [Self.systemPromptFile: Data(systemPrompt.utf8)],
                    onLine: partials.map { forwarder in { @Sendable line in forwarder.consume(line) } })
                partials?.finish()
            } catch {
                partials?.finish()
                throw error
            }
            let reply = try Self.reply(from: output, streaming: streaming || usesStreamInput,
                                       wantsStructured: schema != nil)
            if let resolvedModel = reply.resolvedModel, !resolvedModel.isEmpty {
                ClaudeCodeModelCatalog.recordResolvedModel(requested: model, resolved: resolvedModel)
            }
            metric.inputTokens = reply.inputTokens
            metric.outputTokens = reply.outputTokens
            metric.cachedTokens = reply.cachedTokens
            metric.outcome = reply.truncated ? "truncated" : "complete"
            var text = strippingReasoning(reply.text)
            if reply.truncated {
                if budget != nil { throw TruncatedStructuredResponse(content: text) }
                let visible = OpenAICompatibleEngine.visibleText(ofTruncatedReply: text)
                guard options?.keepsTruncatedReply == true, !visible.isEmpty else {
                    throw TextEngineError.outputTruncated
                }
                text = visible
            }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            return text
        } catch {
            if error is CancellationError { metric.outcome = "cancelled" }
            metric.wallSeconds = ProcessInfo.processInfo.systemUptime - started
            metric.log()
            if let reservation { await budget?.finish(reservation, metric: metric) }
            throw error
        }
    }

    static func parseInitModel(_ line: String) -> String? {
        guard let data = line.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              json["type"] as? String == "system",
              json["subtype"] as? String == "init",
              let model = (json["model"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !model.isEmpty else { return nil }
        return model
    }

    static func reply(from output: ClaudeCodeProcess.Output, streaming: Bool, wantsStructured: Bool) throws -> Reply {
        var result: [String: Any]?
        var initModel: String?
        if streaming {
            for line in String(decoding: output.stdout, as: UTF8.self).split(separator: "\n") {
                let text = String(line)
                if initModel == nil, let found = parseInitModel(text) { initModel = found }
                if let parsed = parseStreamLine(text).result { result = parsed }
            }
        } else {
            result = try? JSONSerialization.jsonObject(with: output.stdout) as? [String: Any]
        }
        guard let result else {
            let stderr = output.stderrTail.trimmingCharacters(in: .whitespacesAndNewlines)
            lokalbotLog("claude plan run failed status=\(output.status) stderrBytes=\(stderr.utf8.count)")
            let lowered = stderr.lowercased()
            if lowered.contains("not logged in") || lowered.contains("/login") {
                throw ClaudePlanError.signInRequired
            }
            throw ClaudePlanError.failed(
                "Claude Code exited without a result (status \(output.status)). Update Claude Code and try again.")
        }
        var reply = try parseResult(result, wantsStructured: wantsStructured)
        if let initModel { reply.resolvedModel = initModel }
        return reply
    }

    private final class PartialForwarder: @unchecked Sendable {
        private let onPartial: @MainActor (String) -> Void
        private let lock = NSLock()
        private var text = ""
        private var lastEmission = -Double.infinity
        private var finished = false

        init(_ onPartial: @escaping @MainActor (String) -> Void) {
            self.onPartial = onPartial
        }

        func consume(_ line: String) {
            guard let delta = ClaudePlanEngine.parseStreamLine(line).delta else { return }
            let snapshot: String? = lock.withLock {
                text += delta
                let now = ProcessInfo.processInfo.systemUptime
                guard now - lastEmission >= 0.033 else { return nil }
                lastEmission = now
                return text
            }
            guard let snapshot else { return }
            let onPartial = onPartial
            Task { @MainActor in
                if !self.isFinished { onPartial(snapshot) }
            }
        }

        var isFinished: Bool { lock.withLock { finished } }

        func finish() {
            lock.withLock { finished = true }
        }
    }
}
