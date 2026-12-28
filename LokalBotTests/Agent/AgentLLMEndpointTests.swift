import XCTest
@testable import LokalBot

final class AgentLLMEndpointTests: XCTestCase {

    private func settings(_ backend: AppSettings.SummarizerBackend) -> AppSettings {
        var s = AppSettings()
        s.summarizerBackend = backend
        return s
    }

    func testMainLLMRunsWithAutomaticReasoningAndA32KContext() {
        XCTAssertEqual(MainLLMRuntimePolicy.contextTokens, 32_768)
        XCTAssertEqual(MainLLMRuntimePolicy.highReasoningBudgetTokens, 8_192)
        XCTAssertEqual(MainLLMRuntimePolicy.maxConcurrentRequests, 2)
        XCTAssertEqual(AgentLLMEndpoint.defaultContextTokens, 32_768)
        XCTAssertEqual(
            MainLLMRuntimePolicy.serverExtraArguments,
            [
                "--parallel", "2",
                "--kv-unified",
                "--ubatch-size", "2048",
                "--cache-ram", "2048",
                "--cache-type-k", "q8_0",
                "--cache-type-v", "q8_0",
                "--flash-attn", "on",
                "--reasoning", "auto",
            ])
        XCTAssertEqual(
            Array(MainLLMRuntimePolicy.serverExtraArguments.suffix(2)),
            ["--reasoning", "auto"])
    }

    func testBuiltInResolvesToModelID() {
        let resolution = ThinkExecution.agentResolution(settings: settings(.builtIn))
        guard case .builtIn(let modelID) = resolution else {
            return XCTFail("expected .builtIn, got \(resolution)")
        }
        XCTAssertFalse(modelID.isEmpty)
    }

    func testAppleIntelligenceIsUnsupportedWithGuidance() {
        let resolution = ThinkExecution.agentResolution(settings: settings(.appleIntelligence))
        guard case .unsupported(let reason) = resolution else {
            return XCTFail("expected unsupported resolution, got \(resolution)")
        }
        XCTAssertTrue(reason.contains("Apple Intelligence"))
        XCTAssertTrue(reason.contains("Built-in"))
    }

    func testOllamaRequiresExplicitModel() {
        var s = settings(.ollama)
        s.ollamaModel = ""
        guard case .unsupported(let reason) = ThinkExecution.agentResolution(settings: s) else {
            return XCTFail("expected unsupported resolution for missing Ollama model")
        }
        XCTAssertTrue(reason.contains("Ollama"))
    }

    func testOllamaAppendsV1() {
        var s = settings(.ollama)
        s.ollamaModel = "qwen3:8b"
        guard case .ready(let endpoint) = ThinkExecution.agentResolution(settings: s) else {
            return XCTFail("expected ready Ollama endpoint")
        }
        XCTAssertEqual(endpoint.baseURL.absoluteString, "http://localhost:11434/v1")
        XCTAssertEqual(endpoint.model, "qwen3:8b")
        XCTAssertNil(endpoint.apiKey)
        XCTAssertEqual(endpoint.contextTokens, AgentLLMEndpoint.defaultContextTokens)
    }

    func testOpenAICompatibleUsesBaseURLVerbatim() {
        var s = settings(.openAICompatible)
        s.openAIBaseURL = "http://localhost:1234/v1"
        s.openAIModel = "my-model"
        guard case .ready(let endpoint) = ThinkExecution.agentResolution(settings: s, includingCredentials: false) else {
            return XCTFail("expected ready OpenAI-compatible endpoint")
        }
        XCTAssertEqual(endpoint.baseURL.absoluteString, "http://localhost:1234/v1")
        XCTAssertEqual(endpoint.model, "my-model")
    }

    func testOpenAICompatibleRequiresModel() {
        var s = settings(.openAICompatible)
        s.openAIModel = ""
        guard case .unsupported = ThinkExecution.agentResolution(settings: s) else {
            return XCTFail("expected unsupported resolution for missing OpenAI-compatible model")
        }
    }

    func testEndpointsNameTheirReasoningFields() {
        var ollama = settings(.ollama)
        ollama.ollamaModel = "qwen3:8b"
        var openRouter = settings(.openAICompatible)
        openRouter.openAIBaseURL = "https://openrouter.ai/api/v1"
        openRouter.openAIModel = "z-ai/glm-5.3-flash"
        openRouter.approvedRemoteInferenceOrigins = ["https://openrouter.ai"]
        var cerebras = openRouter
        cerebras.openAIBaseURL = "https://api.cerebras.ai/v1"
        cerebras.openAIModel = "qwen-3.8-27b"
        cerebras.approvedRemoteInferenceOrigins = ["https://api.cerebras.ai"]

        func dialect(_ s: AppSettings) -> AgentReasoningDialect? {
            guard case .ready(let endpoint) = ThinkExecution.agentResolution(settings: s, includingCredentials: false)
            else { return nil }
            return endpoint.reasoningDialect
        }
        XCTAssertEqual(dialect(ollama), .ollama)
        XCTAssertEqual(dialect(openRouter), .openRouter)
        XCTAssertEqual(dialect(cerebras), .generic)
    }

    func testRemoteOllamaRequiresExplicitApproval() {
        var s = settings(.ollama)
        s.ollamaBaseURL = "https://ollama.example.com"
        s.ollamaModel = "qwen3:8b"

        guard case .unsupported(let reason) = ThinkExecution.agentResolution(settings: s) else {
            return XCTFail("expected remote Ollama to require approval")
        }
        XCTAssertTrue(reason.contains("Approve"))
    }

    func testApprovedRemoteOpenAICompatibleEndpointResolves() {
        var s = settings(.openAICompatible)
        s.openAIBaseURL = "https://inference.example.com/v1"
        s.openAIModel = "private-model"
        s.approvedRemoteInferenceOrigins = ["https://inference.example.com"]

        guard case .ready(let endpoint) = ThinkExecution.agentResolution(settings: s, includingCredentials: false) else {
            return XCTFail("expected approved remote endpoint")
        }
        XCTAssertEqual(endpoint.baseURL.absoluteString, "https://inference.example.com/v1")
        XCTAssertEqual(endpoint.contextTokens, AgentLLMEndpoint.defaultContextTokens)
        XCTAssertNil(endpoint.openRouterDataCollection)
    }

    func testRemoteEndpointsUseDocumentedContextWindowsAndOpenRouterDataPolicy() {
        var openAI = settings(.openAICompatible)
        openAI.openAIBaseURL = "https://api.openai.com/v1"
        openAI.openAIModel = "gpt-6.1-sol"
        openAI.approvedRemoteInferenceOrigins = ["https://api.openai.com"]
        guard case .ready(let openAIEndpoint) = ThinkExecution.agentResolution(settings: openAI, includingCredentials: false) else {
            return XCTFail("expected ready OpenAI endpoint")
        }
        XCTAssertEqual(openAIEndpoint.contextTokens, 922_000)
        XCTAssertNil(openAIEndpoint.openRouterDataCollection)

        var anthropic = settings(.openAICompatible)
        anthropic.openAIBaseURL = "https://api.anthropic.com"
        anthropic.openAIModel = "claude-opus-4-6"
        anthropic.approvedRemoteInferenceOrigins = ["https://api.anthropic.com"]
        guard case .ready(let anthropicEndpoint) = ThinkExecution.agentResolution(settings: anthropic, includingCredentials: false) else {
            return XCTFail("expected ready Anthropic endpoint")
        }
        XCTAssertEqual(anthropicEndpoint.contextTokens, 1_000_000)
        XCTAssertNil(anthropicEndpoint.openRouterDataCollection)

        var openRouterDefault = settings(.openAICompatible)
        openRouterDefault.openAIBaseURL = "https://openrouter.ai/api/v1"
        openRouterDefault.openAIModel = "z-ai/glm-5.3"
        openRouterDefault.approvedRemoteInferenceOrigins = ["https://openrouter.ai"]
        guard case .ready(let openRouterEndpoint) = ThinkExecution.agentResolution(settings: openRouterDefault, includingCredentials: false) else {
            return XCTFail("expected ready OpenRouter endpoint")
        }
        XCTAssertEqual(openRouterEndpoint.contextTokens, 262_144)
        XCTAssertEqual(openRouterEndpoint.openRouterDataCollection, "deny")

        var openRouterAllowed = openRouterDefault
        openRouterAllowed.openAIModel = "openai/gpt-5.4-mini"
        openRouterAllowed.openRouterDataPolicy = .accountPolicy
        guard case .ready(let openRouterAllowEndpoint) = ThinkExecution.agentResolution(settings: openRouterAllowed, includingCredentials: false) else {
            return XCTFail("expected ready OpenRouter endpoint with account policy")
        }
        XCTAssertEqual(openRouterAllowEndpoint.contextTokens, 128_000)
        XCTAssertEqual(openRouterAllowEndpoint.openRouterDataCollection, "allow")
    }

    @MainActor
    func testBuiltInAgentConnectionUsesServerContextWindowAndCatalogRequestOverrides() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-ctx-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let customEntry = ModelCatalog.Entry(
            id: "agent-ctx-fixture",
            displayName: "Agent Ctx Fixture",
            fileName: "agent-ctx-fixture.gguf",
            url: "",
            sizeGB: 1.0,
            blurb: "",
            disablesThinking: true)
        try Data("GGUFxxxx".utf8).write(to: models.appendingPathComponent(customEntry.fileName))

        var s = settings(.builtIn)
        s.builtInModelID = customEntry.id
        s.customBuiltInModels = [customEntry]

        final class FlagBox: @unchecked Sendable {
            var sawToolCallingContext = false
        }
        let flag = FlagBox()
        let broker = InferenceBroker(
            hooks: [.mainLLM: .init(
                ensure: { _ in flag.sawToolCallingContext = LlamaServer.requiresToolCallingContext },
                stop: {})],
            leaseStateSink: { _, _ in })
        let lowRAMServer = LlamaServer(port: 59_111, contextTokens: 16_384, extraArgs: [], role: .main)
        let execution = ThinkExecution(storage: StorageManager(rootURL: root))

        let connection = try await execution.prepareAgentConnection(
            settings: s,
            includingCredentials: false,
            broker: broker,
            server: lowRAMServer)
        XCTAssertTrue(flag.sawToolCallingContext)
        XCTAssertEqual(connection.endpoint.contextTokens, 16_384)
        XCTAssertTrue(connection.endpoint.requestOverrides.isEmpty)
        XCTAssertEqual(
            MainLLMRuntimePolicy.numericRequestOverrides(for: "qwen4-35b-a3b"),
            ["min_p": 0.0, "top_k": 20.0])
        XCTAssertEqual(
            MainLLMRuntimePolicy.numericRequestOverrides(for: "lfm2.5-2.6b"),
            ["temperature": 0.1, "top_k": 50.0, "repeat_penalty": 1.1])
        XCTAssertTrue(MainLLMRuntimePolicy.numericRequestOverrides(for: "qwen3.5-4b-lokalbot-v4").isEmpty)
        if let lease = connection.lease {
            await broker.release(lease)
        }
    }
}
