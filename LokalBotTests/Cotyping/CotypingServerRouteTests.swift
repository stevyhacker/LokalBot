import XCTest
@testable import LokalBot

final class CotypingServerRouteTests: XCTestCase {
    private let tailnetURL = "http://100.101.102.103:1234/v1"
    private let tailnetOrigin = "http://100.101.102.103:1234"

    func testAutocompleteStaysOnThisMacByDefault() {
        let settings = AppSettings()
        XCTAssertEqual(settings.cotypingBackend, .onDevice)
        XCTAssertEqual(settings.cotypingRoute(includingCredentials: false), .onDevice)
        XCTAssertFalse(settings.cotypingLeavesThisMac)
        XCTAssertEqual(settings.cotypingRouteFingerprint, "on-device")
    }

    func testAnotherServerNeedsAURLAnApprovalAndAModel() throws {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        XCTAssertTrue(unavailableReason(settings).contains("Add a server URL"))

        settings.cotypingServerBaseURL = tailnetURL
        XCTAssertTrue(unavailableReason(settings).contains("Approve \(tailnetOrigin) for autocomplete"))

        settings.approvedRemoteAutocompleteOrigins = [tailnetOrigin]
        XCTAssertTrue(unavailableReason(settings).contains("Name the model"))

        settings.cotypingServerModel = " qwen2.5-coder-1.5b "
        let endpoint = try XCTUnwrap(serverEndpoint(settings))
        XCTAssertEqual(endpoint.baseURL.absoluteString, tailnetURL)
        XCTAssertEqual(endpoint.model, "qwen2.5-coder-1.5b")
        XCTAssertEqual(endpoint.origin, tailnetOrigin)
        XCTAssertEqual(endpoint.dialect, .generic)
        XCTAssertNil(endpoint.apiKey)
        XCTAssertTrue(endpoint.isSelfHosted)
        XCTAssertFalse(endpoint.isOnThisMac)
        XCTAssertFalse(endpoint.startsWithChat, "a server people run themselves gets raw text completion first")
        XCTAssertEqual(settings.cotypingModelDisplayName, "qwen2.5-coder-1.5b · 100.101.102.103")
        XCTAssertEqual(settings.cotypingStatisticsModelID, "qwen2.5-coder-1.5b")
    }

    func testTailnetNamesWorkOverPlainHTTPOnceApproved() throws {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = "http://windows-box.tail1234.ts.net:1234/v1"
        settings.cotypingServerModel = "llama-3.2-3b"
        XCTAssertTrue(unavailableReason(settings).contains("Approve"))
        settings.approvedRemoteAutocompleteOrigins = ["http://windows-box.tail1234.ts.net:1234"]
        XCTAssertNotNil(serverEndpoint(settings))
    }

    func testInternetServerMustUseHTTPSEvenWhenApproved() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = "http://inference.example.com/v1"
        settings.cotypingServerModel = "model"
        settings.approvedRemoteAutocompleteOrigins = ["http://inference.example.com"]
        XCTAssertTrue(unavailableReason(settings).contains("unencrypted"))

        settings.cotypingServerBaseURL = "https://inference.example.com/v1"
        settings.approvedRemoteAutocompleteOrigins = ["https://inference.example.com"]
        XCTAssertNotNil(serverEndpoint(settings))
    }

    func testThinkApprovalDoesNotCoverAutocomplete() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = "https://inference.example.com/v1"
        settings.cotypingServerModel = "model"
        settings.approvedRemoteInferenceOrigins = ["https://inference.example.com"]
        XCTAssertTrue(unavailableReason(settings).contains("Approve https://inference.example.com for autocomplete"))
    }

    func testThinkServerUsesThinksModelUnlessAnotherIsNamed() throws {
        var settings = AppSettings()
        settings.cotypingBackend = .thinkServer
        settings.summarizerBackend = .ollama
        settings.ollamaBaseURL = "http://localhost:11434"
        settings.ollamaModel = "gemma3:12b"
        var endpoint = try XCTUnwrap(serverEndpoint(settings))
        XCTAssertEqual(endpoint.baseURL.absoluteString, "http://localhost:11434/v1")
        XCTAssertEqual(endpoint.model, "gemma3:12b")
        XCTAssertTrue(endpoint.isOnThisMac)

        settings.cotypingThinkServerModel = "gemma3:1b"
        endpoint = try XCTUnwrap(serverEndpoint(settings))
        XCTAssertEqual(endpoint.model, "gemma3:1b")

        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://openrouter.ai/api/v1"
        settings.openAIModel = "openai/gpt-5-mini"
        settings.cotypingThinkServerModel = ""
        settings.approvedRemoteInferenceOrigins = ["https://openrouter.ai"]
        XCTAssertTrue(unavailableReason(settings).contains("for autocomplete"),
                      "Think's approval of the same server does not cover typing")
        settings.approvedRemoteAutocompleteOrigins = ["https://openrouter.ai"]
        endpoint = try XCTUnwrap(serverEndpoint(settings))
        XCTAssertEqual(endpoint.model, "openai/gpt-5-mini")
        XCTAssertEqual(endpoint.dialect, .openRouter)
        XCTAssertTrue(endpoint.startsWithChat)
        XCTAssertFalse(endpoint.isSelfHosted)

        for backend in [AppSettings.SummarizerBackend.builtIn, .appleIntelligence] {
            settings.summarizerBackend = backend
            XCTAssertTrue(unavailableReason(settings).contains("Think doesn't use a server"), backend.rawValue)
        }
    }

    func testRequestStyleDecidesTheFirstRequest() throws {
        func endpoint(_ url: String, _ style: CotypingServerRequestStyle) throws -> CotypingServerEndpoint {
            let baseURL = try XCTUnwrap(URL(string: url))
            return CotypingServerEndpoint(
                baseURL: baseURL, model: "m", apiKey: nil, dialect: .inferred(from: baseURL),
                requestStyle: style, openRouterDataPolicy: .privateOnly,
                origin: try XCTUnwrap(InferenceEndpointPolicy.origin(for: baseURL)))
        }
        XCTAssertFalse(try endpoint("http://192.168.1.20:8080/v1", .automatic).startsWithChat)
        XCTAssertTrue(try endpoint("https://api.openai.com/v1", .automatic).startsWithChat)
        XCTAssertTrue(try endpoint("https://api.anthropic.com", .automatic).startsWithChat)
        XCTAssertTrue(try endpoint("https://openrouter.ai/api/v1", .automatic).startsWithChat)
        XCTAssertTrue(try endpoint("http://192.168.1.20:8080/v1", .chat).startsWithChat)
        XCTAssertFalse(try endpoint("https://openrouter.ai/api/v1", .textCompletion).startsWithChat)
    }

    func testAChosenServerGetsTheContextTheUserTurnedOn() {
        var settings = AppSettings()
        settings.cotypingEnabled = true
        settings.cotypingUseAppContext = true
        settings.cotypingUseClipboard = true
        settings.cotypingUseVisibleContext = true
        settings.cotypingUseWindowText = true
        settings.cotypingUseMeetingMemory = true
        settings.cotypingUseScreenMemory = true
        settings.cotypingUseLocalLearning = true
        let inventory = CotypingContextAvailability.Inventory(recentMeetings: 3, meetingFacts: 2, screenFacts: 2)
        let onThisMac = CotypingContextAvailability(
            settings: settings, accessibilityGranted: true, screenRecordingGranted: true, inventory: inventory)

        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = tailnetURL
        settings.cotypingServerModel = "m"
        settings.approvedRemoteAutocompleteOrigins = [tailnetOrigin]
        XCTAssertTrue(settings.cotypingLeavesThisMac)
        let onServer = CotypingContextAvailability(
            settings: settings, accessibilityGranted: true, screenRecordingGranted: true, inventory: inventory)
        XCTAssertEqual(onServer, onThisMac)
        guard case .available = onServer.visibleText, case .available = onServer.windowText,
              case .available = onServer.meetingMemory, case .available = onServer.screenMemory else {
            return XCTFail("Context the user turned on is used with the server they chose: \(onServer)")
        }
    }

    func testServerOnThisMacDoesNotLeaveIt() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = "http://127.0.0.1:8080/v1"
        XCTAssertFalse(settings.cotypingLeavesThisMac)
    }

    func testUnfinishedServerSetupCountsAsLeavingTheMac() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        XCTAssertTrue(settings.cotypingLeavesThisMac)
        settings.cotypingBackend = .thinkServer
        settings.summarizerBackend = .builtIn
        XCTAssertTrue(settings.cotypingLeavesThisMac)
    }

    func testFingerprintFollowsTheServerAndModelButNotTheKey() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = tailnetURL
        settings.cotypingServerModel = "a"
        settings.approvedRemoteAutocompleteOrigins = [tailnetOrigin]
        let first = settings.cotypingRouteFingerprint
        settings.cotypingServerModel = "b"
        XCTAssertNotEqual(settings.cotypingRouteFingerprint, first)
        let second = settings.cotypingRouteFingerprint
        settings.cotypingServerRequestStyle = .chat
        XCTAssertNotEqual(settings.cotypingRouteFingerprint, second)
    }

    func testServerSettingsRoundTripAndOlderSettingsDecodeToTheDefaults() throws {
        var settings = AppSettings()
        settings.cotypingBackend = .thinkServer
        settings.cotypingServerBaseURL = tailnetURL
        settings.cotypingServerModel = "m"
        settings.cotypingThinkServerModel = "small"
        settings.cotypingServerRequestStyle = .chat
        settings.approvedRemoteAutocompleteOrigins = [tailnetOrigin]
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded.cotypingBackend, .thinkServer)
        XCTAssertEqual(decoded.cotypingServerBaseURL, tailnetURL)
        XCTAssertEqual(decoded.cotypingServerModel, "m")
        XCTAssertEqual(decoded.cotypingThinkServerModel, "small")
        XCTAssertEqual(decoded.cotypingServerRequestStyle, .chat)
        XCTAssertEqual(decoded.approvedRemoteAutocompleteOrigins, [tailnetOrigin])

        let older = try JSONDecoder().decode(AppSettings.self, from: Data(#"{"cotypingEnabled":true}"#.utf8))
        XCTAssertTrue(older.cotypingEnabled)
        XCTAssertEqual(older.cotypingBackend, .onDevice)
        XCTAssertEqual(older.cotypingServerRequestStyle, .automatic)
        XCTAssertTrue(older.approvedRemoteAutocompleteOrigins.isEmpty)

        let unknown = try JSONDecoder().decode(
            AppSettings.self, from: Data(#"{"cotypingBackend":"future","cotypingServerRequestStyle":"future"}"#.utf8))
        XCTAssertEqual(unknown.cotypingBackend, .onDevice)
        XCTAssertEqual(unknown.cotypingServerRequestStyle, .automatic)
    }

    @MainActor
    func testSettingsSearchOpensTheAutocompletePicker() {
        let server = SettingDescriptor.all.first { $0.id == "settings.cotypingBackend" }
        XCTAssertEqual(server?.category, .models)
        XCTAssertTrue(SettingDescriptor.search("tailscale").contains { $0.id == "settings.cotypingBackend" })
        XCTAssertFalse(SettingDescriptor.all.contains { $0.id == "settings.cotypingServerBaseURL" },
                       "The server fields live in the picker, found through one entry")
    }

    func testPickerSwitchesToAServerWithoutDownloadingAModel() {
        var settings = AppSettings()
        var draft = CotypingServerDraft(settings: settings)
        XCTAssertEqual(draft.backend, .onDevice)
        XCTAssertEqual(draft.patch(onDeviceModelID: "m").autocompleteModelID, "m")

        draft.backend = .server
        draft.baseURL = " \(tailnetURL) "
        draft.model = "qwen"
        let patch = draft.patch(onDeviceModelID: settings.cotypingBuiltInModelID)
        XCTAssertNil(patch.autocompleteModelID)
        XCTAssertTrue(patch.localModelIDs(in: settings).isEmpty)
        XCTAssertEqual(draft.origin(in: settings), tailnetOrigin)
        XCTAssertFalse(draft.approved, "Entering a server does not approve it")
        guard case .unavailable = draft.route(in: settings) else { return XCTFail("An unapproved server must not be usable") }

        draft.approved = true
        XCTAssertEqual(draft.approvedOrigins(in: settings), [tailnetOrigin])
        guard case .server(let endpoint) = draft.route(in: settings) else { return XCTFail("An approved server is usable") }
        XCTAssertEqual(endpoint.model, "qwen")

        let previous = patch.inverse(in: settings)
        settings = patch.applying(to: settings)
        settings.approvedRemoteAutocompleteOrigins = draft.approvedOrigins(in: settings)
        XCTAssertEqual(settings.cotypingBackend, .server)
        XCTAssertEqual(settings.cotypingServerBaseURL, tailnetURL)
        XCTAssertEqual(settings.cotypingRoute(includingCredentials: false), .server(endpoint))
        XCTAssertEqual(previous.applying(to: settings).cotypingBackend, .onDevice, "Undo returns to this Mac")
    }

    func testPickerApprovalBelongsToOneOrigin() {
        var settings = AppSettings()
        settings.cotypingBackend = .server
        settings.cotypingServerBaseURL = tailnetURL
        settings.approvedRemoteAutocompleteOrigins = [tailnetOrigin]
        var draft = CotypingServerDraft(settings: settings)
        XCTAssertTrue(draft.approved)

        draft.baseURL = "https://openrouter.ai/api/v1"
        XCTAssertFalse(draft.savedApproval(in: settings))
        draft.approved = false
        XCTAssertEqual(draft.approvedOrigins(in: settings), [tailnetOrigin])

        draft.baseURL = "http://127.0.0.1:8080/v1"
        draft.model = "m"
        XCTAssertNil(draft.origin(in: settings), "Nothing to approve on this Mac")
        guard case .server = draft.route(in: settings) else { return XCTFail("A server on this Mac needs no approval") }
    }

    func testPickerUsesThinksServerWithAnotherModel() {
        var settings = AppSettings()
        settings.summarizerBackend = .ollama
        settings.ollamaBaseURL = "http://gpu-box.tail1234.ts.net:11434"
        settings.ollamaModel = "qwen3:8b"
        var draft = CotypingServerDraft(settings: settings)
        draft.backend = .thinkServer
        draft.thinkServerModel = " qwen3:1.7b "
        let patch = draft.patch(onDeviceModelID: settings.cotypingBuiltInModelID)
        XCTAssertEqual(patch.cotypingThinkServerModel, "qwen3:1.7b")
        XCTAssertNil(patch.cotypingServerBaseURL)
        XCTAssertEqual(draft.origin(in: settings), "http://gpu-box.tail1234.ts.net:11434")
        draft.approved = true
        guard case .server(let endpoint) = draft.route(in: settings) else { return XCTFail("Think's approved server is usable") }
        XCTAssertEqual(endpoint.model, "qwen3:1.7b")
    }

    func testLocalPresetsBringAutocompleteBackToThisMac() {
        var settings = ModelStackPreset.recommended.patch.applying(to: AppSettings())
        XCTAssertEqual(ModelStackPreset.matching(settings), .recommended)
        settings.cotypingBackend = .server
        XCTAssertNil(ModelStackPreset.matching(settings))
        XCTAssertEqual(ModelStackPreset.lightweight.patch.applying(to: settings).cotypingBackend, .onDevice)
    }

    private func unavailableReason(_ settings: AppSettings, file: StaticString = #filePath, line: UInt = #line) -> String {
        guard case .unavailable(let reason) = settings.cotypingRoute(includingCredentials: false) else {
            XCTFail("expected an unavailable route", file: file, line: line)
            return ""
        }
        return reason
    }

    private func serverEndpoint(_ settings: AppSettings) -> CotypingServerEndpoint? {
        guard case .server(let endpoint) = settings.cotypingRoute(includingCredentials: false) else { return nil }
        return endpoint
    }
}

@MainActor
final class RemoteCotypingEngineTests: XCTestCase {
    func testAServerWithoutTextCompletionIsAskedThroughChatFromThenOn() async throws {
        var requests: [Bool] = []
        let engine = RemoteCotypingEngine(route: { .server(Self.endpoint(.automatic)) }) { _, chat in
            requests.append(chat)
            return chat ? ScriptedServer(.success("chat reply"))
                : ScriptedServer(.failure(TextEngineError.httpStatus(code: 404, detail: "Not Found", retryAfter: nil)))
        }
        let first = try await engine.generate(Self.request())
        XCTAssertEqual(first.text, "chat reply")
        XCTAssertEqual(requests, [false, true])
        _ = try await engine.generate(Self.request())
        XCTAssertEqual(requests, [false, true, true], "the raw route is not asked again")
    }

    func testAChosenRequestTypeIsNeverSwitched() async {
        var requests: [Bool] = []
        let engine = RemoteCotypingEngine(route: { .server(Self.endpoint(.textCompletion)) }) { _, chat in
            requests.append(chat)
            return ScriptedServer(.failure(TextEngineError.httpStatus(code: 404, detail: "Not Found", retryAfter: nil)))
        }
        do {
            _ = try await engine.generate(Self.request())
            XCTFail("expected the server's error")
        } catch {
            XCTAssertTrue(RemoteCotypingEngine.rejectsTextCompletion(error))
        }
        XCTAssertEqual(requests, [false])
    }

    func testOtherServerErrorsAreNotMistakenForAMissingRoute() {
        func status(_ code: Int, _ detail: String) -> Error {
            TextEngineError.httpStatus(code: code, detail: detail, retryAfter: nil)
        }
        XCTAssertTrue(RemoteCotypingEngine.rejectsTextCompletion(status(405, "")))
        XCTAssertTrue(RemoteCotypingEngine.rejectsTextCompletion(status(501, "")))
        XCTAssertTrue(RemoteCotypingEngine.rejectsTextCompletion(status(400, "This model only supports chat completions")))
        XCTAssertFalse(RemoteCotypingEngine.rejectsTextCompletion(status(400, "Model not found")))
        XCTAssertFalse(RemoteCotypingEngine.rejectsTextCompletion(status(401, "Invalid API key")))
        XCTAssertFalse(RemoteCotypingEngine.rejectsTextCompletion(status(500, "chat failed")))
        XCTAssertFalse(RemoteCotypingEngine.rejectsTextCompletion(
            TextEngineError.serverUnreachable("http://100.64.0.7:1234/v1", transportCode: NSURLErrorTimedOut)))
    }

    func testAnUnusableRouteSaysWhatToChange() async {
        let engine = RemoteCotypingEngine(route: { .unavailable("Approve it first.") }) { _, _ in
            XCTFail("nothing may be sent")
            return ScriptedServer(.success(""))
        }
        do {
            _ = try await engine.generate(Self.request())
            XCTFail("expected the route's reason")
        } catch {
            XCTAssertEqual((error as? LocalizedError)?.errorDescription, "Approve it first.")
        }
    }

    func testWritingShowsTheLastProblemUntilASuggestionArrives() async throws {
        var next: Result<String, Error> = .failure(
            TextEngineError.httpStatus(code: 401, detail: "Invalid API key", retryAfter: nil))
        let engine = RemoteCotypingEngine(route: { .server(Self.endpoint(.chat)) }) { _, _ in ScriptedServer(next) }
        let identity = Self.endpoint(.chat).identity

        _ = try? await engine.generate(Self.request())
        XCTAssertEqual(engine.problem, CotypingServerProblem(
            identity: identity, message: "LLM server returned HTTP 401: Invalid API key"))

        next = .success("")
        _ = try await engine.generate(Self.request())
        XCTAssertEqual(engine.problem, CotypingServerProblem(identity: identity, message: "m answered with no text."))

        next = .failure(CancellationError())
        _ = try? await engine.generate(Self.request())
        XCTAssertEqual(engine.problem?.message, "m answered with no text.", "a newer keystroke is not a problem")

        next = .success("up on the timeline")
        _ = try await engine.generate(Self.request())
        XCTAssertNil(engine.problem)
    }

    func testASlowServerIsAbandonedAtTheDeadline() async {
        let engine = RemoteCotypingEngine(route: { .server(Self.endpoint(.chat)) },
                                          deadline: .milliseconds(50)) { _, _ in
            ScriptedServer(.success("late"), delay: .seconds(30))
        }
        let started = Date()
        do {
            _ = try await engine.generate(Self.request())
            XCTFail("expected a timeout")
        } catch TextEngineError.serverUnreachable(_, let code) {
            XCTAssertEqual(code, NSURLErrorTimedOut)
        } catch {
            XCTFail("unexpected \(error)")
        }
        XCTAssertLessThan(Date().timeIntervalSince(started), 10)
        XCTAssertNotNil(engine.problem, "Writing says the server did not answer in time")
    }

    func testRemoteEngineRedactsCredentialsBeforeDispatch() async throws {
        var received: [CotypingRequest] = []
        let engine = RemoteCotypingEngine(route: { .server(Self.endpoint(.chat)) }) { _, _ in
            ScriptedServer(.success("ok"), onGenerate: { received.append($0) })
        }
        let raw = CotypingRequest(
            prompt: "Window: API_KEY=supersecretvalue123\n\nSend sk-proj-abcdefghijklmnopqrstuvwxyz123456",
            prefixText: "Send sk-proj-abcdefghijklmnopqrstuvwxyz123456",
            trailingText: "card 4111 1111 1111 1111",
            isMultiLine: false,
            maxTokens: 16,
            temperature: 0.1,
            topP: 0.7,
            topK: 20,
            minP: 0.08,
            repeatPenalty: 1.05,
            seed: 1,
            generation: 1,
            wordPrefixAtCaret: "ghp_abcdefghijklmnopqrstuvwxyz123456",
            conditioningPreface: "Window: API_KEY=supersecretvalue123")
        _ = try await engine.generate(raw)
        let sent = try XCTUnwrap(received.first)
        for secret in ["supersecretvalue123", "sk-proj-abcdefghijklmnopqrstuvwxyz123456",
                       "4111 1111 1111 1111", "ghp_abcdefghijklmnopqrstuvwxyz123456"] {
            XCTAssertFalse(sent.prompt.contains(secret), secret)
            XCTAssertFalse(sent.prefixText.contains(secret), secret)
            XCTAssertFalse(sent.trailingText.contains(secret), secret)
            XCTAssertFalse(sent.wordPrefixAtCaret.contains(secret), secret)
            XCTAssertFalse(sent.conditioningPreface?.contains(secret) == true, secret)
        }
    }

    func testAutomaticFallbackToChatReChecksRouteAfterCompletionsRejects() async {
        var allowed = true
        var requests: [Bool] = []
        let engine = RemoteCotypingEngine(route: {
            allowed ? .server(Self.endpoint(.automatic)) : .unavailable("Approve it first.")
        }) { _, chat in
            requests.append(chat)
            if !chat {
                allowed = false
                return ScriptedServer(.failure(
                    TextEngineError.httpStatus(code: 404, detail: "Not Found", retryAfter: nil)))
            }
            return ScriptedServer(.success("must not be sent"))
        }

        do {
            _ = try await engine.generate(Self.request())
            XCTFail("expected revocation error before chat fallback")
        } catch {
            XCTAssertEqual((error as? LocalizedError)?.errorDescription, "Approve it first.")
        }
        XCTAssertEqual(requests, [false])
    }

    func testDefaultEngineReChecksLiveConsentBeforeDispatchAndBeforeReasoningRetry() async {
        var calls = 0
        let remote = RemoteCotypingEngine(route: {
            calls += 1
            return calls == 1
                ? .server(Self.endpoint(.chat))
                : .unavailable("Revoked before dispatch.")
        })
        do {
            _ = try await remote.generate(Self.request())
            XCTFail("expected defaultEngine GatedTextEngine stillAllowed check to reject")
        } catch {
            XCTAssertEqual((error as? LocalizedError)?.errorDescription, "Revoked before dispatch.")
        }
        XCTAssertGreaterThanOrEqual(calls, 2)

        final class TruncatingBaseEngine: TextEngine, @unchecked Sendable {
            private let lock = NSLock()
            private var count = 0
            var calls: Int { lock.withLock { count } }
            var displayName: String { "Truncating" }
            func generate(system: String, prompt: String, context: [String]) async throws -> String {
                lock.withLock { count += 1 }
                throw TextEngineError.outputTruncated
            }
            func generate(system: String, prompt: String, context: [String],
                          options: TextGenerationOptions) async throws -> String {
                lock.withLock { count += 1 }
                throw TextEngineError.outputTruncated
            }
        }

        let base = TruncatingBaseEngine()
        let continuation = ChatContinuationEngine(
            base: base,
            endpointKey: "revoke-before-retry-\(UUID().uuidString)",
            modelName: "m",
            stillAllowed: { throw TextEngineError.unavailable("Revoked before reasoning retry.") })
        let completionRequest = CompletionRequest(
            prompt: "Hello ", maxTokens: 26, temperature: 0.2, topP: 0.9,
            topK: 40, minP: 0.05, repeatPenalty: 1, seed: 7, stop: ["\n"])
        do {
            _ = try await continuation.complete(completionRequest)
            XCTFail("expected consent check before reasoning retry")
        } catch {
            XCTAssertEqual((error as? LocalizedError)?.errorDescription, "Revoked before reasoning retry.")
        }
        XCTAssertEqual(base.calls, 1)
    }

    private static func endpoint(_ style: CotypingServerRequestStyle) -> CotypingServerEndpoint {
        let url = URL(string: "http://100.64.0.7:1234/v1")!
        return CotypingServerEndpoint(
            baseURL: url, model: "m", apiKey: nil, dialect: .generic, requestStyle: style,
            openRouterDataPolicy: .privateOnly, origin: "http://100.64.0.7:1234")
    }

    private static func request() -> CotypingRequest {
        let field = CotypingField(
            appName: "Mail", bundleID: "com.apple.mail", processID: 0, role: "AXTextArea",
            precedingText: "Thanks for sending this over. I wanted to follow",
            trailingText: "", selectionLength: 0, caretRect: .zero, isSecure: false,
            caretIsExact: true, windowTitle: "Re: Q3", fieldPlaceholder: nil)
        return CotypingRequestBuilder.build(
            field: field, config: .standard, personalization: .none, generation: 1, learnedExamples: [])!
    }
}

@MainActor
private final class ScriptedServer: CotypingCompleting {
    private let result: Result<String, Error>
    private let delay: Duration?
    private let onGenerate: ((CotypingRequest) -> Void)?

    init(_ result: Result<String, Error>, delay: Duration? = nil,
         onGenerate: ((CotypingRequest) -> Void)? = nil) {
        self.result = result
        self.delay = delay
        self.onGenerate = onGenerate
    }

    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        onGenerate?(request)
        if let delay { try await Task.sleep(for: delay) }
        let text = try result.get()
        return CotypingNormalizationResult(text: text, suppression: text.isEmpty ? .emptyGeneration : nil)
    }
}
