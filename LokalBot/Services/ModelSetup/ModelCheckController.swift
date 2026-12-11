import Foundation
import CryptoKit

struct ModelCheckIdentity: Equatable {
    let parts: [String]

    init(
        role: ModelRole,
        settings: AppSettings,
        apiKey: String = "",
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        func entryIdentity(_ id: String) -> String {
            guard let entry = ModelCatalog.entry(id: id, custom: settings.customBuiltInModels) else { return id }
            return [id, entry.fileName, entry.url, entry.expectedSHA256 ?? ""].joined(separator: "\n")
        }
        let localRuntime = UnifiedInferMode.isUnifiedEnabled(
            environment: environment,
            settingEnabled: settings.unifiedInferenceEnabled
        )
            ? "unified"
            : "legacy"
        switch role {
        case .transcribe:
            let encoder = JSONEncoder()
            encoder.outputFormatting = .sortedKeys
            let granite = settings.transcriptionModel == .graniteSpeech
                ? (try? encoder.encode(settings.graniteSpeechModel))?.base64EncodedString() ?? "" : ""
            let remote = settings.transcriptionModel == .remoteServer
                ? [settings.remoteTranscriptionBaseURL, settings.remoteTranscriptionModel,
                   settings.transcriptionPresentation.label] : []
            parts = [settings.transcriptionModel.id, granite,
                     settings.transcriptionModel == .funASRNano ? settings.funASRNanoModelDirectory : "",
                     settings.transcriptionLanguage.rawValue,
                     settings.transcriptionPrompt] + remote
        case .think:
            switch settings.summarizerBackend {
            case .builtIn: parts = [settings.summarizerBackend.rawValue, entryIdentity(settings.builtInModelID), localRuntime]
            case .appleIntelligence: parts = [settings.summarizerBackend.rawValue]
            case .ollama:
                parts = [settings.summarizerBackend.rawValue, settings.ollamaBaseURL, settings.ollamaModel,
                         InferencePresentation(settings: settings).label]
            case .openAICompatible:
                let digest = SHA256.hash(data: Data(apiKey.utf8)).map { String(format: "%02x", $0) }.joined()
                parts = [settings.summarizerBackend.rawValue, settings.openAIBaseURL, settings.openAIModel,
                         settings.openRouterDataPolicy.rawValue, InferencePresentation(settings: settings).label, digest]
            case .chatGPTPlan:
                parts = [settings.summarizerBackend.rawValue, settings.chatGPTPlanModel,
                         InferencePresentation(settings: settings).label]
            case .claudePlan:
                parts = [settings.summarizerBackend.rawValue, settings.claudePlanModel,
                         InferencePresentation(settings: settings).label]
            case .antigravityPlan:
                parts = [settings.summarizerBackend.rawValue, settings.antigravityPlanModel,
                         InferencePresentation(settings: settings).label]
            case .geminiPlan:
                parts = [settings.summarizerBackend.rawValue, settings.geminiPlanModel,
                         InferencePresentation(settings: settings).label]
            }
        case .autocomplete:
            parts = [entryIdentity(settings.cotypingBuiltInModelID), String(settings.cotypingInProcessRuntime),
                     String(settings.cotypingMaxWords), settings.cotypingRouteFingerprint, localRuntime]
        }
    }
}

struct ModelCheckResult {
    let identity: ModelCheckIdentity
    let checkedAt: Date
    let elapsed: TimeInterval
    let failure: String?

    var label: String {
        if let failure { return "Check failed: \(failure)" }
        return "Check passed · " + checkedAt.formatted(date: .omitted, time: .shortened)
    }
}

@MainActor
final class ModelCheckController: ObservableObject {
    @Published private(set) var results: [ModelRole: ModelCheckResult] = [:]
    @Published private(set) var testingRole: ModelRole?
    private var task: Task<Void, Never>?
    private var generation = UUID()
    private var queued: [ModelRole] = []
    private var autoCheck = ModelAutoCheckTracker()

    var isTesting: Bool { task != nil }

    func invalidate(_ roles: Set<ModelRole>) {
        if let testingRole, roles.contains(testingRole) { cancel() }
        for role in roles { results[role] = nil }
    }

    func invalidate(for settings: AppSettings) {
        let key = settings.summarizerBackend == .openAICompatible ? settings.openAIAPIKey : ""
        results = results.filter { role, result in
            result.identity == ModelCheckIdentity(role: role, settings: settings, apiKey: key)
        }
    }

    func readinessChanged(app: AppState) {
        let finished = autoCheck.observe(app.modelRoles.snapshot.statuses, settings: app.settings)
        guard !finished.isEmpty, !AppState.isUnitTesting, !UITestRuntime.isEnabled,
              !app.pipeline.captureActive,
              !PowerSourceMonitor.currentlyOnBattery(),
              !ProcessInfo.processInfo.isLowPowerModeEnabled else { return }
        if isTesting {
            queued += finished.filter { !queued.contains($0) }
        } else {
            run(finished, app: app)
        }
    }

    func run(_ roles: [ModelRole], app: AppState) {
        guard !isTesting else { return }
        let token = UUID()
        generation = token
        task = Task { [weak self, weak app] in
            guard let self, let app else { return }
            for role in roles {
                guard !Task.isCancelled, generation == token else { break }
                guard app.modelRoles.snapshot[role].isReady else { continue }
                let config = app.settings
                let key = config.summarizerBackend == .openAICompatible ? config.openAIAPIKey : ""
                let identity = ModelCheckIdentity(role: role, settings: config, apiKey: key)
                testingRole = role
                results[role] = nil
                let started = Date()
                let failure: String?
                do {
                    try await Self.check(role, app: app, configuration: config)
                    failure = nil
                } catch {
                    failure = error.localizedDescription
                }
                guard !Task.isCancelled, generation == token else { break }
                let currentKey = app.settings.summarizerBackend == .openAICompatible ? app.settings.openAIAPIKey : ""
                guard app.modelRoles.snapshot[role].isReady,
                      identity == ModelCheckIdentity(role: role, settings: app.settings, apiKey: currentKey) else { continue }
                results[role] = ModelCheckResult(
                    identity: identity, checkedAt: Date(), elapsed: Date().timeIntervalSince(started), failure: failure)
            }
            guard generation == token else { return }
            testingRole = nil
            task = nil
            if !queued.isEmpty {
                let next = queued
                queued = []
                run(next, app: app)
            }
        }
    }

    func cancel() {
        queued = []
        generation = UUID()
        task?.cancel()
        task = nil
        testingRole = nil
    }

    private static func check(_ role: ModelRole, app: AppState, configuration: AppSettings) async throws {
        switch role {
        case .transcribe:
            guard let fixture = Bundle.main.url(forResource: "speech", withExtension: "wav", subdirectory: "ModelChecks") else {
                throw ModelDownloadManager.PreparationError.failed("The spoken model-check fixture is missing from the app.")
            }
            try await checkTranscription(engine: configuration.transcriptionEngine(),
                                         fixture: fixture, configuration: configuration)
        case .think:
            let engine = try await app.thinkExecution.makeTextEngine(
                configuration, priority: .interactive, purpose: "model setup check")
            try Task.checkCancellation()
            let response = try await engine.generate(
                system: PromptTemplates.connectivityTestSystem,
                prompt: PromptTemplates.connectivityTestPrompt, context: [])
            guard !response.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                throw ModelDownloadManager.PreparationError.failed("The model returned an empty response. Try another check.")
            }
        case .autocomplete:
            _ = try await app.cotyping.previewSuggestion(precedingText: "The local model setup is", sampleOnly: true)
        }
    }

    static func checkTranscription(engine: any TranscriptionEngine, fixture: URL,
                                   configuration: AppSettings) async throws {
        try await engine.prepare()
        try Task.checkCancellation()
        let transcript = try await engine.transcribe(
            audio: fixture, language: configuration.transcriptionLanguage.code,
            prompt: configuration.transcriptionPrompt)
        try Task.checkCancellation()
        guard transcript.segments.contains(where: { segment in
            segment.text.unicodeScalars.contains(where: CharacterSet.letters.contains)
        }) else {
            throw ModelDownloadManager.PreparationError.failed(
                "The model returned no words for the spoken sample. Check the selected language and try again.")
        }
    }
}

extension ModelRole {
    var settingsTitle: String {
        switch self {
        case .transcribe: "Transcribe"
        case .think: "Think"
        case .autocomplete: "Autocomplete"
        }
    }
    var settingsIcon: String {
        switch self {
        case .transcribe: "waveform"
        case .think: "brain"
        case .autocomplete: "text.cursor"
        }
    }
}
