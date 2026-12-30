import XCTest
@testable import LokalBot

@MainActor
final class ThinkExecutionTests: XCTestCase {
    func testUnknownBuiltInSelectionDoesNotDownloadAnotherModel() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("think-selection-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        var prepared = false
        let execution = ThinkExecution(storage: StorageManager(rootURL: root), builtInModelPreparer: { _, _ in
            prepared = true
            return root
        })
        var settings = AppSettings()
        settings.summarizerBackend = .builtIn
        settings.builtInModelID = "removed-model"
        do {
            _ = try await execution.prepareBuiltInModel(settings)
            XCTFail("Invalid saved selection must require a visible choice")
        } catch ThinkExecutionError.unknownBuiltInModel {}
        XCTAssertFalse(prepared)
        guard case .unsupported(let reason) = ThinkExecution.agentResolution(settings: settings) else {
            return XCTFail("Agent must reject the same invalid selection")
        }
        XCTAssertTrue(reason.contains("Settings"))
    }

    func testBuiltInManagedRecoveryDoesNotStackProviderRetry() {
        let execution = ThinkExecution(storage: StorageManager())
        var settings = AppSettings()
        settings.summarizerBackend = .builtIn
        let error = TextEngineError.serverUnreachable(
            "http://127.0.0.1:17872",
            transportCode: -1_004)

        XCTAssertNil(execution.retryDelay(
            for: error,
            settings: settings,
            attempt: 0,
            jitter: 0))
    }

    func testRemoteThinkKeepsOneBoundedTransientRetry() {
        let execution = ThinkExecution(storage: StorageManager())
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        let error = TextEngineError.httpStatus(
            code: 503,
            detail: "warming",
            retryAfter: nil)

        XCTAssertEqual(
            execution.retryDelay(
                for: error,
                settings: settings,
                attempt: 0,
                jitter: 0),
            1)
        XCTAssertNil(execution.retryDelay(
            for: error,
            settings: settings,
            attempt: 1,
            jitter: 0))
    }

    func testOpenRouterAccountPolicyFlowsIntoTextEngine() async throws {
        let execution = ThinkExecution(storage: StorageManager())
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://openrouter.ai/api/v1"
        settings.openAIModel = "deepseek/example-model"
        settings.approvedRemoteInferenceOrigins = ["https://openrouter.ai"]
        settings.openRouterDataPolicy = .accountPolicy

        let engine = try await execution.makeTextEngine(
            settings, includingCredentials: false, priority: .pipeline, purpose: "meeting notes")
        let gated = try XCTUnwrap(engine as? GatedTextEngine)
        XCTAssertEqual(gated.origin, "https://openrouter.ai")
        XCTAssertEqual(gated.priority, .pipeline)
        XCTAssertTrue(engine.handlesTransientRetries)
        let openRouterEngine = try XCTUnwrap(gated.base as? OpenAICompatibleEngine)

        XCTAssertEqual(openRouterEngine.chatDialect, .openRouter)
        XCTAssertEqual(openRouterEngine.openRouterDataPolicy, .accountPolicy)
    }

    func testInjectedAgentConnectionOmitsCredentialsWithoutChangingEndpointPolicy() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("think-agent-fixture-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let execution = ThinkExecution(storage: StorageManager(rootURL: root))
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://fixture.example/v1"
        settings.openAIModel = "fixture-model"
        settings.approvedRemoteInferenceOrigins = ["https://fixture.example"]

        let connection = try await execution.prepareAgentConnection(settings: settings, includingCredentials: false)
        XCTAssertEqual(connection.endpoint.baseURL.absoluteString, settings.openAIBaseURL)
        XCTAssertEqual(connection.endpoint.model, settings.openAIModel)
        XCTAssertNil(connection.endpoint.apiKey)
        XCTAssertNil(connection.lease)

        settings.approvedRemoteInferenceOrigins = []
        do {
            _ = try await execution.prepareAgentConnection(settings: settings, includingCredentials: false)
            XCTFail("Omitting credentials must not bypass the remote-origin policy")
        } catch is ThinkExecutionError {
        }
    }

    func testRemoteThinkRejectsPrivateNetworkAndInternetHTTPEvenWhenListedInApprovals() async throws {
        let execution = ThinkExecution(storage: StorageManager())
        let endpoints: [(AppSettings.SummarizerBackend, String, String)] = [
            (.ollama, "http://192.168.1.20:11434", "http://192.168.1.20:11434"),
            (.ollama, "http://100.64.0.7:11434", "http://100.64.0.7:11434"),
            (.ollama, "http://ollama.example.com:11434", "http://ollama.example.com:11434"),
            (.openAICompatible, "http://192.168.1.20:1234/v1", "http://192.168.1.20:1234"),
            (.openAICompatible, "http://studio.local:8080/v1", "http://studio.local:8080"),
            (.openAICompatible, "http://inference.example.com/v1", "http://inference.example.com"),
        ]
        for (backend, rawURL, origin) in endpoints {
            var settings = AppSettings()
            settings.summarizerBackend = backend
            settings.ollamaBaseURL = rawURL
            settings.ollamaModel = "llama3"
            settings.openAIBaseURL = rawURL
            settings.openAIModel = "test-model"
            settings.approvedRemoteInferenceOrigins = [origin]

            do {
                _ = try await execution.makeTextEngine(settings, includingCredentials: false)
                XCTFail("Expected non-loopback HTTP Think endpoint \(rawURL) to be rejected")
            } catch let error as InferenceEndpointPolicy.PolicyError {
                XCTAssertEqual(error, .insecureRemoteEndpoint(origin))
            }
            if case .ready = ThinkExecution.agentResolution(settings: settings, includingCredentials: false) {
                XCTFail("Expected Agent Mode to reject non-loopback HTTP endpoint \(rawURL)")
            }
        }
    }
}
