import XCTest
@testable import LokalBot

final class ClaudePlanEngineTests: XCTestCase {
    final class FakeRunner: ClaudeCodeRunning, @unchecked Sendable {
        struct Call {
            var arguments: [String]
            var input: String
            var files: [String: String]
        }

        private let lock = NSLock()
        private var recorded: [Call] = []
        private let stdout: (Int) -> String
        private let lines: [String]

        init(lines: [String] = [], stdout: @escaping (Int) -> String) {
            self.stdout = stdout
            self.lines = lines
        }

        var calls: [Call] { lock.withLock { recorded } }

        func run(arguments: [String], input: Data, files: [String: Data],
                 onLine: (@Sendable (String) -> Void)?) async throws -> ClaudeCodeProcess.Output {
            let count: Int = lock.withLock {
                recorded.append(Call(arguments: arguments, input: String(decoding: input, as: UTF8.self),
                                     files: files.mapValues { String(decoding: $0, as: UTF8.self) }))
                return recorded.count
            }
            let output = stdout(count)
            if let onLine { output.split(separator: "\n").forEach { onLine(String($0)) } }
            return ClaudeCodeProcess.Output(status: 0, stdout: Data(output.utf8), stderrTail: "")
        }
    }

    static func jsonLine(_ object: Any) -> String {
        let data = (try? JSONSerialization.data(withJSONObject: object)) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    static func result(_ fields: [String: Any]) -> String {
        var object: [String: Any] = ["type": "result", "subtype": "success", "is_error": false,
                                     "stop_reason": "end_turn", "result": "",
                                     "usage": ["input_tokens": 10, "cache_creation_input_tokens": 100,
                                               "cache_read_input_tokens": 50, "output_tokens": 7]]
        object.merge(fields) { _, new in new }
        return jsonLine(object)
    }

    private func value(after flag: String, in arguments: [String]) -> String? {
        arguments.firstIndex(of: flag).flatMap { $0 + 1 < arguments.count ? arguments[$0 + 1] : nil }
    }

    func testArgumentsKeepClaudeCodeToAPlainTextModel() throws {
        let engine = ClaudePlanEngine(model: "sonnet")
        let arguments = engine.arguments(structured: false, options: nil, streaming: false)

        XCTAssertEqual(Array(arguments.prefix(3)), ["-p", "--output-format", "json"])
        XCTAssertTrue(arguments.contains("--no-session-persistence"),
                      "prompts must never land in ~/.claude/projects, which LokalBot reads as evidence")
        XCTAssertTrue(arguments.contains("--safe-mode"))
        XCTAssertTrue(arguments.contains("--disable-slash-commands"))
        XCTAssertTrue(arguments.contains("--strict-mcp-config"))
        XCTAssertEqual(value(after: "--tools", in: arguments), "")
        XCTAssertEqual(value(after: "--setting-sources", in: arguments), "")
        XCTAssertEqual(value(after: "--mcp-config", in: arguments), #"{"mcpServers":{}}"#)
        XCTAssertEqual(value(after: "--system-prompt-file", in: arguments), ClaudePlanEngine.systemPromptFile)
        XCTAssertEqual(value(after: "--model", in: arguments), "sonnet")
        XCTAssertFalse(arguments.contains("--bare"), "--bare ignores the Claude plan sign-in")
        XCTAssertFalse(arguments.contains("--dangerously-skip-permissions"))
        XCTAssertNil(value(after: "--effort", in: arguments), "Automatic leaves open tasks at the default")
    }

    func testStreamingAndStructuredArguments() throws {
        let arguments = ClaudePlanEngine(model: "").arguments(
            structured: true, options: .init(reasoning: .off), streaming: true)

        XCTAssertEqual(value(after: "--input-format", in: arguments), "stream-json")
        XCTAssertEqual(value(after: "--output-format", in: arguments), "stream-json")
        XCTAssertTrue(arguments.contains("--verbose"))
        XCTAssertTrue(arguments.contains("--include-partial-messages"))
        XCTAssertNil(value(after: "--model", in: arguments), "empty uses Claude Code's default")
        XCTAssertEqual(value(after: "--effort", in: arguments), "low")
        XCTAssertFalse(arguments.contains("--json-schema"), "a schema can hold meeting text")

        let plain = ClaudePlanEngine(model: "").arguments(structured: true, options: nil, streaming: false)
        XCTAssertEqual(value(after: "--output-format", in: plain), "stream-json",
                       "stream-json input needs stream-json output")
        XCTAssertTrue(plain.contains("--verbose"))
        XCTAssertFalse(plain.contains("--include-partial-messages"))
    }

    func testSchemaTravelsOnStdinNeverInTheArguments() async throws {
        let runner = FakeRunner { _ in
            Self.result(["stop_reason": "tool_use", "structured_output": ["text": "Send Marko the Q3 budget"]])
        }
        let schema: [String: Any] = [
            "type": "object",
            "properties": ["text": ["type": "string", "enum": ["Send Marko the Q3 budget"]],
                           "items": ["type": "array", "maxItems": 3]],
        ]
        let reply = try await ClaudePlanEngine(model: "haiku", runner: runner)
            .generate(system: "Repair.", prompt: "Which action?", context: ["Transcript"], schema: schema)

        XCTAssertEqual(reply, #"{"text":"Send Marko the Q3 budget"}"#)
        let call = try XCTUnwrap(runner.calls.first)
        XCTAssertFalse(call.arguments.contains { $0.contains("Marko") || $0.contains("enum") },
                       "\(call.arguments)")
        XCTAssertFalse(call.arguments.contains("--json-schema"))
        XCTAssertEqual(value(after: "--input-format", in: call.arguments), "stream-json")
        let lines = try call.input.split(separator: "\n").map {
            try XCTUnwrap(JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any])
        }
        XCTAssertEqual(lines.count, 2)
        XCTAssertEqual(lines[0]["type"] as? String, "control_request")
        let request = try XCTUnwrap(lines[0]["request"] as? [String: Any])
        XCTAssertEqual(request["subtype"] as? String, "initialize")
        XCTAssertEqual(request["jsonSchema"] as? NSDictionary, schema as NSDictionary,
                       "Claude Code gets the schema unchanged")
        XCTAssertEqual(lines[1]["type"] as? String, "user")
        let message = try XCTUnwrap(lines[1]["message"] as? [String: Any])
        let content = try XCTUnwrap(message["content"] as? [[String: Any]])
        XCTAssertEqual(content.first?["text"] as? String, "Transcript\n\nWhich action?")
    }

    func testChosenEffortAppliesToEveryTaskThatIsNotOff() throws {
        let engine = ClaudePlanEngine(model: "claude-opus-5-5", reasoningLevel: .max)
        XCTAssertEqual(engine.effort(for: nil), .max)
        XCTAssertEqual(engine.effort(for: .init(maxTokens: 4_096)), .max)
        XCTAssertEqual(engine.effort(for: .init(reasoning: .off)), .low)
        XCTAssertEqual(ClaudePlanEngine(model: "opus", reasoningLevel: .xhigh).effort(for: nil), .xhigh)
    }

    func testRequestWritesSystemPromptToAFileAndContextToStdin() async throws {
        let runner = FakeRunner { _ in Self.result(["result": "Done."]) }
        let reply = try await ClaudePlanEngine(model: "haiku", runner: runner)
            .generate(system: "Write notes.", prompt: "Summarize.", context: ["Transcript", " "])

        XCTAssertEqual(reply, "Done.")
        let call = try XCTUnwrap(runner.calls.first)
        XCTAssertEqual(call.files, [ClaudePlanEngine.systemPromptFile: "Write notes."])
        XCTAssertEqual(call.input, "Transcript\n\nSummarize.")
        XCTAssertFalse(call.arguments.contains { $0.contains("Write notes.") || $0.contains("Transcript") },
                       "content never appears in the process arguments")
    }

    func testEmptySystemPromptReplacesClaudeCodesCodingPrompt() async throws {
        let runner = FakeRunner { _ in Self.result(["result": "Hi"]) }
        _ = try await ClaudePlanEngine(model: "", runner: runner).generate(system: " ", prompt: "Hi", context: [])
        XCTAssertEqual(runner.calls.first?.files[ClaudePlanEngine.systemPromptFile],
                       ClaudePlanEngine.fallbackSystemPrompt)
    }

    func testStructuredOutputIsReturnedAsJSON() async throws {
        let runner = FakeRunner { _ in
            Self.result(["result": "Here you go", "stop_reason": "tool_use",
                         "structured_output": ["title": "Weekly sync", "count": 2]])
        }
        let reply = try await ClaudePlanEngine(model: "sonnet", runner: runner)
            .generate(system: "s", prompt: "p", context: [], schema: ["type": "object"])
        let parsed = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(reply.utf8)) as? [String: Any])
        XCTAssertEqual(parsed["title"] as? String, "Weekly sync")
        XCTAssertEqual(parsed["count"] as? Int, 2)
    }

    func testAProseReplyToASchemaRequestFails() throws {
        XCTAssertThrowsError(try ClaudePlanEngine.parseResult(
            ["type": "result", "result": "Here are the notes: the launch moved to Friday.", "stop_reason": "end_turn"],
            wantsStructured: true)) { error in
            guard case TextEngineError.badResponse = error else { return XCTFail("\(error)") }
        }
        XCTAssertEqual(try ClaudePlanEngine.parseResult(
            ["type": "result", "result": #"{"a": 1}"#, "stop_reason": "end_turn"], wantsStructured: true).text,
                       #"{"a": 1}"#)
        XCTAssertEqual(try ClaudePlanEngine.parseResult(
            ["type": "result", "result": "```json\n{\"a\": 1}\n```", "stop_reason": "end_turn"],
            wantsStructured: true).text, #"{"a": 1}"#)
        XCTAssertEqual(try ClaudePlanEngine.parseResult(
            ["type": "result", "result": "The launch moved to Friday.", "stop_reason": "end_turn"],
            wantsStructured: false).text, "The launch moved to Friday.")
        XCTAssertTrue(try ClaudePlanEngine.parseResult(
            ["type": "result", "result": #"{"a":"#, "stop_reason": "max_tokens"], wantsStructured: true).truncated)
    }

    @MainActor
    func testStreamingForwardsTextAndReturnsTheResult() async throws {
        let deltas = ["Hel", "lo"].map { text in
            Self.jsonLine([
                "type": "stream_event",
                "event": ["type": "content_block_delta", "delta": ["type": "text_delta", "text": text]],
            ])
        }
        let runner = FakeRunner { _ in
            (["{\"type\":\"system\",\"subtype\":\"init\"}"] + deltas + [Self.result(["result": "Hello"])])
                .joined(separator: "\n")
        }
        let partials = PartialLog()
        let reply = try await ClaudePlanEngine(model: "sonnet", runner: runner).generateStreaming(
            system: "s", prompt: "p", context: [], options: .init()) { partials.append($0) }

        XCTAssertEqual(reply, "Hello")
        XCTAssertEqual(partials.values.last, "Hello")
        XCTAssertEqual(value(after: "--output-format", in: runner.calls[0].arguments), "stream-json")
    }

    @MainActor final class PartialLog {
        private(set) var values: [String] = []
        func append(_ value: String) { values.append(value) }
    }

    func testSignedOutClaudeCodeAsksForSignIn() {
        let error = ClaudePlanEngine.failure(message: "Not logged in · Please run /login", apiStatus: nil)
        XCTAssertEqual(error as? ClaudePlanError, .signInRequired)
        XCTAssertThrowsError(try ClaudePlanEngine.parseResult([
            "type": "result", "subtype": "success", "is_error": true, "terminal_reason": "api_error",
            "result": "Not logged in · Please run /login",
        ], wantsStructured: false)) { error in
            XCTAssertEqual(error as? ClaudePlanError, .signInRequired)
        }
    }

    func testUsageLimitStopsAndOverloadRetries() {
        let limit = ClaudePlanEngine.failure(message: "Claude AI usage limit reached|1760000000", apiStatus: 429)
        guard case .usageLimitReached? = limit as? ClaudePlanError else { return XCTFail("\(limit)") }

        let overloaded = ClaudePlanEngine.failure(message: "API Error: 529 Overloaded", apiStatus: 529)
        XCTAssertEqual((overloaded as? TextEngineError)?.isRetryable, true)

        let forbidden = ClaudePlanEngine.failure(message: "API Error: 403 Forbidden", apiStatus: 403)
        guard case TextEngineError.httpStatus(403, let forbiddenDetail, nil) = forbidden else {
            return XCTFail("expected HTTP 403, got \(forbidden)")
        }
        XCTAssertTrue(forbiddenDetail.contains("403 Forbidden"))
        XCTAssertEqual((forbidden as? TextEngineError)?.isRetryable, false)

        let other = ClaudePlanEngine.failure(message: "Something odd", apiStatus: nil)
        XCTAssertEqual((other as? TextEngineError)?.isRetryable, false)
    }

    func testUsageLimitIsNotReplayedThroughTheGate() async throws {
        let runner = FakeRunner { _ in
            Self.result(["is_error": true, "result": "Claude AI usage limit reached", "api_error_status": 429])
        }
        let gated = GatedTextEngine(base: ClaudePlanEngine(model: "sonnet", runner: runner),
                                    origin: SubscriptionPlan.claude.consentKey, priority: .background,
                                    purpose: "test", gate: RemoteInferenceGate(), sleep: { _ in })
        do {
            _ = try await gated.generate(system: "", prompt: "p", context: [])
            XCTFail("expected usage limit")
        } catch let error as ClaudePlanError {
            guard case .usageLimitReached = error else { return XCTFail("\(error)") }
        }
        XCTAssertEqual(runner.calls.count, 1)
    }

    func testTruncationAndMissingResult() throws {
        XCTAssertTrue(try ClaudePlanEngine.parseResult(
            ["result": "{\"a\":", "stop_reason": "max_tokens"], wantsStructured: false).truncated)
        XCTAssertThrowsError(try ClaudePlanEngine.reply(
            from: .init(status: 1, stdout: Data("not json".utf8), stderrTail: "boom"),
            streaming: false, wantsStructured: false))
        XCTAssertThrowsError(try ClaudePlanEngine.reply(
            from: .init(status: 1, stdout: Data(), stderrTail: "Not logged in · Please run /login"),
            streaming: false, wantsStructured: false)) { error in
            XCTAssertEqual(error as? ClaudePlanError, .signInRequired)
        }
    }

    func testLocatePrefersPathThenKnownInstallLocations() {
        let home = "/Users/test"
        let onPath = ClaudeCodeCLI.locate(
            environment: ["PATH": "/usr/bin:/custom/bin"], home: home,
            isExecutable: { $0 == "/custom/bin/claude" || $0 == "\(home)/.local/bin/claude" })
        XCTAssertEqual(onPath?.path, "/custom/bin/claude")

        let installer = ClaudeCodeCLI.locate(environment: ["PATH": "/usr/bin"], home: home,
                                             isExecutable: { $0 == "\(home)/.local/bin/claude" })
        XCTAssertEqual(installer?.path, "\(home)/.local/bin/claude")

        XCTAssertNil(ClaudeCodeCLI.locate(environment: ["PATH": "relative/bin"], home: home,
                                          isExecutable: { $0 == "relative/bin/claude" }),
                     "a relative PATH entry is never executed")
    }

    func testChildEnvironmentFindsNodeBesideClaudeAndIsNotNested() {
        let environment = ClaudeCodeCLI.environment(
            for: URL(fileURLWithPath: "/Users/test/.nvm/versions/node/v24/bin/claude"),
            base: ["PATH": "/usr/bin:/bin", "CLAUDECODE": "1", "HOME": "/Users/test"])
        XCTAssertEqual(environment["PATH"],
                       "/Users/test/.nvm/versions/node/v24/bin:/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin")
        XCTAssertNil(environment["CLAUDECODE"])
        XCTAssertEqual(environment["HOME"], "/Users/test")
    }

    func testAuthStatusParsing() throws {
        let status = try XCTUnwrap(ClaudeCodeCLI.AuthStatus(json: Data(#"""
        {"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
         "email": "ana@example.com", "subscriptionType": "max"}
        """#.utf8)))
        XCTAssertTrue(status.loggedIn)
        XCTAssertTrue(status.usesSubscription)
        XCTAssertEqual(status.planName, "Max")
        let signedOut = try XCTUnwrap(ClaudeCodeCLI.AuthStatus(json: Data(#"{"loggedIn": false, "authMethod": "none"}"#.utf8)))
        XCTAssertFalse(signedOut.loggedIn)
        XCTAssertNil(ClaudeCodeCLI.AuthStatus(json: Data("Usage: claude".utf8)))
    }

    func testProcessRunnerPipesStdinAndSplitsLines() async throws {
        let lines = LineLog()
        let output = try await ClaudeCodeProcess.run(
            executable: URL(fileURLWithPath: "/bin/cat"), arguments: [], environment: [:],
            input: Data("first\nsecond".utf8), timeout: .seconds(10)) { lines.append($0) }
        XCTAssertEqual(output.status, 0)
        XCTAssertEqual(String(decoding: output.stdout, as: UTF8.self), "first\nsecond")
        XCTAssertEqual(lines.values, ["first", "second"])
    }

    func testLargeInputToAnEarlyExitingChildDoesNotCrash() async throws {
        let output = try await ClaudeCodeProcess.run(
            executable: URL(fileURLWithPath: "/usr/bin/true"), arguments: [], environment: [:],
            input: Data(repeating: 0x61, count: 4 * 1_024 * 1_024), timeout: .seconds(10))
        XCTAssertEqual(output.status, 0)
    }

    func testCancellationStopsTheChild() async throws {
        let started = ProcessInfo.processInfo.systemUptime
        let task = Task {
            try await ClaudeCodeProcess.run(executable: URL(fileURLWithPath: "/bin/sleep"), arguments: ["30"],
                                            environment: [:], timeout: .seconds(60))
        }
        try await Task.sleep(for: .milliseconds(200))
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("expected cancellation")
        } catch is CancellationError {}
        XCTAssertLessThan(ProcessInfo.processInfo.systemUptime - started, 10)
    }

    func testMissingExecutableIsNotInstalled() async {
        do {
            _ = try await ClaudeCodeProcess.run(executable: URL(fileURLWithPath: "/nonexistent/claude"),
                                                arguments: [], environment: [:])
            XCTFail("expected notInstalled")
        } catch {
            XCTAssertEqual(error as? ClaudePlanError, .notInstalled)
        }
    }

    func testFormatModelIDHandlesCanonicalDated1MAndLegacyIDs() {
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-opus-5-5"), "Opus 5.5")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-sonnet-5"), "Sonnet 5")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-haiku-4-5-20251001"), "Haiku 4.5")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-opus-4-7"), "Opus 4.7")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-opus-5-5[1m]"), "Opus 5.5 (1M)")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-3-5-sonnet-20241022"), "Sonnet 3.5")
        XCTAssertEqual(ClaudeCodeCLI.formatModelID("claude-3-opus-20240229"), "Opus 3")
        XCTAssertNil(ClaudeCodeCLI.formatModelID("opus"))
        XCTAssertNil(ClaudeCodeCLI.formatModelID(""))
    }

    private func sampleInitializeOutput() -> Data {
        let payload: [String: Any] = [
            "type": "control_response",
            "response": [
                "subtype": "success",
                "request_id": "lokalbot-models",
                "response": [
                    "models": [
                        [
                            "value": "default",
                            "resolvedModel": "claude-opus-5-5",
                            "displayName": "Default (recommended)",
                            "description": "Opus 5.5 · For complex work",
                            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                            "supportsThinkingOff": false,
                        ],
                        [
                            "value": "opus",
                            "resolvedModel": "claude-opus-5-5",
                            "displayName": "Opus 5.5",
                            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                            "supportsThinkingOff": false,
                        ],
                        [
                            "value": "sonnet",
                            "resolvedModel": "claude-sonnet-5-5",
                            "displayName": "Sonnet 5.5",
                            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                            "supportsThinkingOff": false,
                        ],
                        [
                            "value": "fable",
                            "resolvedModel": "claude-fable-5-2",
                            "displayName": "Fable 5.2",
                            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                            "supportsThinkingOff": false,
                        ],
                        [
                            "value": "claude-haiku-4-5-20251001",
                            "resolvedModel": "claude-haiku-4-5-20251001",
                            "displayName": "Haiku 4.5",
                            "overflow": true,
                            "supportsThinkingOff": true,
                        ],
                        [
                            "value": "claude-opus-4-6",
                            "resolvedModel": "claude-opus-4-6",
                            "displayName": "Opus 4.6",
                            "overflow": true,
                            "supportedEffortLevels": ["low", "medium", "high", "max"],
                            "supportsThinkingOff": true,
                        ],
                    ],
                ],
            ],
        ]
        return Data((Self.jsonLine(payload) + "\n").utf8)
    }

    func testParseModelsOutputExtractsVersionsOverflowAndEffortLevels() {
        let entries = ClaudeCodeCLI.parseModelsOutput(sampleInitializeOutput())
        XCTAssertEqual(entries.count, 6)
        XCTAssertEqual(entries[0].slug, "")
        XCTAssertEqual(entries[0].resolvedModel, "claude-opus-5-5")
        XCTAssertEqual(entries[0].displayName, "Claude Code default (Opus 5.5)")
        XCTAssertEqual(entries[0].modelLabel, "Opus 5.5")
        XCTAssertEqual(entries[1].slug, "opus")
        XCTAssertEqual(entries[1].displayName, "Opus 5.5")
        XCTAssertEqual(entries[4].slug, "claude-haiku-4-5-20251001")
        XCTAssertEqual(entries[4].displayName, "Haiku 4.5")
        XCTAssertTrue(entries[4].overflow)
        XCTAssertEqual(entries[4].supportsThinkingOff, true)
        XCTAssertTrue(entries[4].effortLevels.isEmpty)
        XCTAssertEqual(entries[5].effortLevels, [.low, .medium, .high, .max])
        XCTAssertEqual(ClaudeCodeCLI.parseModelsOutput(Data("not json".utf8)), [])
    }

    func testPickerChoicesAndDisplayNameShowVersionsAndFallbackCleanly() {
        let entries = ClaudeCodeCLI.parseModelsOutput(sampleInitializeOutput())
        let choices = ClaudeCodeCLI.pickerChoices(models: entries, selection: "claude-opus-4-7")
        XCTAssertEqual(choices.first, .init(slug: "", displayName: "Claude Code default (Opus 5.5)"))
        XCTAssertEqual(choices[1], .init(slug: "opus", displayName: "Opus 5.5"))
        XCTAssertEqual(choices[2], .init(slug: "sonnet", displayName: "Sonnet 5.5"))
        XCTAssertEqual(choices[3], .init(slug: "fable", displayName: "Fable 5.2"))
        XCTAssertEqual(choices.last, .init(slug: "claude-opus-4-7", displayName: "Opus 4.7"))

        XCTAssertEqual(ClaudeCodeCLI.displayName(for: "", in: entries), "Opus 5.5 (default)")
        XCTAssertEqual(ClaudeCodeCLI.displayName(for: "opus", in: entries), "Opus 5.5")
        XCTAssertEqual(ClaudeCodeCLI.displayName(for: "opus[1m]", in: entries), "Opus 5.5 (1M)")
        XCTAssertEqual(ClaudeCodeCLI.displayName(for: "claude-opus-4-7", in: []), "Opus 4.7")
        XCTAssertNil(ClaudeCodeCLI.displayName(for: "", in: []))
        XCTAssertEqual(ClaudeCodeCLI.displayName(for: "sonnet", in: []), "sonnet")
    }

    @MainActor
    func testCatalogUpdatesThinkAndEngineDisplayNamesWithoutChangingCheckpointIdentity() {
        defer { ClaudeCodeModelCatalog.resetForTesting() }
        ClaudeCodeModelCatalog.resetForTesting()

        let defaultEngineBefore = ClaudePlanEngine(model: "")
        let opusEngineBefore = ClaudePlanEngine(model: "opus")
        var settings = AppSettings()
        settings.summarizerBackend = .claudePlan
        settings.claudePlanModel = ""
        XCTAssertEqual(settings.thinkModelDisplayName, "Claude plan")

        settings.claudePlanModel = "claude-opus-4-7"
        XCTAssertEqual(settings.thinkModelDisplayName, "Opus 4.7 · Claude plan")

        let entries = ClaudeCodeCLI.parseModelsOutput(sampleInitializeOutput())
        ClaudeCodeModelCatalog.setModelsForTesting(entries)

        settings.claudePlanModel = ""
        XCTAssertEqual(settings.thinkModelDisplayName, "Opus 5.5 (default) · Claude plan")
        settings.claudePlanModel = "sonnet"
        XCTAssertEqual(settings.thinkModelDisplayName, "Sonnet 5.5 · Claude plan")
        settings.claudePlanModel = "fable"
        XCTAssertEqual(settings.thinkModelDisplayName, "Fable 5.2 · Claude plan")
        settings.claudePlanModel = "claude-haiku-4-5-20251001"
        XCTAssertEqual(settings.thinkModelDisplayName, "Haiku 4.5 · Claude plan")

        let defaultEngineAfter = ClaudePlanEngine(model: "")
        let opusEngineAfter = ClaudePlanEngine(model: "opus")
        XCTAssertEqual(defaultEngineAfter.displayName, "Claude plan — Opus 5.5 (default)")
        XCTAssertEqual(opusEngineAfter.displayName, "Claude plan — Opus 5.5")
        XCTAssertEqual(defaultEngineAfter.checkpointIdentity, defaultEngineBefore.checkpointIdentity)
        XCTAssertEqual(opusEngineAfter.checkpointIdentity, opusEngineBefore.checkpointIdentity)

        let haikuTraits = ClaudePlanEngine(model: "claude-haiku-4-5-20251001").traits
        XCTAssertTrue(haikuTraits.support.levels.isEmpty)
        XCTAssertFalse(haikuTraits.thinksByDefault)
        let opus46Traits = ClaudePlanEngine(model: "claude-opus-4-6").traits
        XCTAssertEqual(opus46Traits.support.levels, [.low, .medium, .high, .max])
        XCTAssertFalse(opus46Traits.thinksByDefault)
    }

    @MainActor
    func testCompletedRunsRecordObservedResolvedModel() async throws {
        defer { ClaudeCodeModelCatalog.resetForTesting() }
        ClaudeCodeModelCatalog.resetForTesting()

        let streamRunner = FakeRunner { _ in
            [
                Self.jsonLine(["type": "system", "subtype": "init", "model": "claude-sonnet-5-5"]),
                Self.result(["result": "Hello"]),
            ].joined(separator: "\n")
        }
        _ = try await ClaudePlanEngine(model: "sonnet", runner: streamRunner)
            .generateStreaming(system: "s", prompt: "p", context: [], options: .init()) { _ in }
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: "sonnet"), "Sonnet 5.5")

        let jsonRunner = FakeRunner { _ in
            Self.result([
                "result": "Done",
                "modelUsage": ["claude-opus-5-5": ["inputTokens": 5]],
            ])
        }
        _ = try await ClaudePlanEngine(model: "", runner: jsonRunner)
            .generate(system: "s", prompt: "p", context: [])
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: ""), "Opus 5.5 (default)")

        ClaudeCodeModelCatalog.setModelsForTesting(ClaudeCodeCLI.parseModelsOutput(sampleInitializeOutput()))
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: ""), "Opus 5.5 (default)")
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: "sonnet"), "Sonnet 5.5")

        ClaudeCodeModelCatalog.recordResolvedModel(requested: "", resolved: "claude-sonnet-5-5")
        ClaudeCodeModelCatalog.recordResolvedModel(requested: "sonnet", resolved: "claude-sonnet-5-6")
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: ""), "Sonnet 5.5 (default)")
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: "sonnet"), "Sonnet 5.6")
        XCTAssertEqual(ClaudeCodeModelCatalog.displayName(for: "sonnet[1m]"), "Sonnet 5.6 (1M)")
    }

    func testReasoningAllowanceKeepsTruncatedReplyAndStderrDrain() async throws {
        XCTAssertEqual(ClaudePlanEngine(model: "sonnet").reasoningAllowance(for: .init(maxTokens: 4_096)), 4_096)
        XCTAssertEqual(ClaudePlanEngine(model: "claude-haiku-4-5").reasoningAllowance(for: .init(maxTokens: 4_096)), 0)

        let runner = FakeRunner { _ in
            Self.result(["result": "Partial visible", "stop_reason": "max_tokens"])
        }
        let kept = try await ClaudePlanEngine(model: "sonnet", runner: runner)
            .generate(system: "s", prompt: "p", context: [], options: .init(keepsTruncatedReply: true))
        XCTAssertEqual(kept, "Partial visible")

        let stderrOutput = try await PlanCLIProcess.run(
            executable: URL(fileURLWithPath: "/bin/sh"),
            arguments: ["-c", "printf 'boom-stderr' >&2; exit 1"],
            environment: [:],
            timeout: .seconds(5),
            programName: "Test CLI",
            notInstalledError: ClaudePlanError.notInstalled,
            failedError: ClaudePlanError.failed)
        XCTAssertEqual(stderrOutput.status, 1)
        XCTAssertEqual(stderrOutput.stderrTail, "boom-stderr")
    }

    func testPlanCLIProcessCompletesWhenGrandchildHoldsPipesAndDisarmsTimeoutOnExit() async throws {
        let started = ProcessInfo.processInfo.systemUptime
        let leaked = try await PlanCLIProcess.run(
            executable: URL(fileURLWithPath: "/bin/sh"),
            arguments: ["-c", "echo ready; echo err >&2; (sleep 3) &"],
            environment: [:],
            timeout: .seconds(5),
            programName: "Test CLI",
            notInstalledError: ClaudePlanError.notInstalled,
            failedError: ClaudePlanError.failed)
        XCTAssertEqual(leaked.status, 0)
        XCTAssertEqual(String(decoding: leaked.stdout, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines), "ready")
        XCTAssertTrue(leaked.stderrTail.contains("err"))
        XCTAssertLessThan(ProcessInfo.processInfo.systemUptime - started, 2.5)

        let drained = try await PlanCLIProcess.run(
            executable: URL(fileURLWithPath: "/bin/sh"),
            arguments: ["-c", "echo done; (sleep 3 >&2) &"],
            environment: [:],
            timeout: .seconds(1),
            postExitDrain: .milliseconds(1_500),
            programName: "Test CLI",
            notInstalledError: ClaudePlanError.notInstalled,
            failedError: ClaudePlanError.failed)
        XCTAssertEqual(drained.status, 0)
        XCTAssertEqual(String(decoding: drained.stdout, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines), "done")

        XCTAssertNil(PlanCLIProcess.matchedHTTPStatus("错误：503", codes: [503]))
        XCTAssertEqual(PlanCLIProcess.matchedHTTPStatus("错误：http 503", codes: [503]), 503)
    }

    final class LineLog: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: [String] = []
        var values: [String] { lock.withLock { stored } }
        func append(_ value: String) { lock.withLock { stored.append(value) } }
    }
}
