import Foundation
import Darwin
import os

enum MainLLMRuntimePolicy {
    struct LargeMoEProfile: Equatable {
        let fullOffloadMiB: Int
        let baseResidentMiB: Int
    }

    static let contextTokens = 32_768
    static let highReasoningBudgetTokens = 8_192
    static let maxConcurrentRequests = 2
    static let kvCacheType = "q8_0"
    static let macOSWiredMemoryPercent: UInt64 = 70
    static let minimumMoECacheMiB = 1_024
    static let moeCacheGranularityMiB = 512

    static let serverExtraArguments = [
        "--parallel", String(maxConcurrentRequests),
        "--kv-unified",
        "--ubatch-size", "2048",
        "--cache-ram", "2048",
        "--cache-type-k", kvCacheType,
        "--cache-type-v", kvCacheType,
        "--flash-attn", "on",
        "--reasoning", "auto",
    ]

    static func largeMoEProfile(forModelID modelID: String) -> LargeMoEProfile? {
        switch modelID {
        case "qwen4-35b-a3b":
            return LargeMoEProfile(fullOffloadMiB: 22_000, baseResidentMiB: 4_096)
        case "qwen3.6-35b-a3b", "inkling-2-mini":
            return LargeMoEProfile(fullOffloadMiB: 19_500, baseResidentMiB: 3_584)
        default:
            return nil
        }
    }

    static func catalogModelID(forModelURL url: URL) -> String? {
        let name = url.lastPathComponent
        return ModelCatalog.entries.first(where: { $0.fileName == name })?.id
    }

    static func draftModelURL(forModelURL url: URL) -> URL? {
        let name = url.lastPathComponent
        guard let entry = ModelCatalog.entries.first(where: { $0.fileName == name }),
              let draftFileName = entry.draftFileName else {
            return nil
        }
        let candidate = url.deletingLastPathComponent().appendingPathComponent(draftFileName)
        guard FileManager.default.fileExists(atPath: candidate.path) else {
            return nil
        }
        if let optionalDraft = entry.optionalDraftFile,
           optionalDraft.fileName == draftFileName,
           !verifyOptionalDraft(
               at: candidate,
               expectedBytes: optionalDraft.sizeBytes,
               expectedSHA256: optionalDraft.sha256) {
            lokalbotLog(
                "llama-server: ignoring invalid optional draft \(optionalDraft.fileName) for \(entry.id)")
            return nil
        }
        return candidate
    }

    static func isOptionalDraft(forModelURL url: URL, draftURL: URL) -> Bool {
        let name = url.lastPathComponent
        guard let entry = ModelCatalog.entries.first(where: { $0.fileName == name }),
              let optionalDraft = entry.optionalDraftFile else {
            return false
        }
        return optionalDraft.fileName == draftURL.lastPathComponent
    }

    static func resolvedDraft(forModelURL url: URL) -> (url: URL, isOptional: Bool)? {
        guard let draftURL = draftModelURL(forModelURL: url) else { return nil }
        return (draftURL, isOptionalDraft(forModelURL: url, draftURL: draftURL))
    }

    static func verifyOptionalDraft(
        at url: URL,
        expectedBytes: Int64,
        expectedSHA256: String
    ) -> Bool {
        guard expectedBytes > 0,
              ModelFileValidator.looksLikeGGUF(url),
              let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              (attributes[.size] as? NSNumber)?.int64Value == expectedBytes else {
            return false
        }
        let expected = expectedSHA256.lowercased()
        let sidecarURL = url.appendingPathExtension("sha256")
        if let sidecar = try? String(contentsOf: sidecarURL, encoding: .utf8)
            .trimmingCharacters(in: .whitespacesAndNewlines) {
            guard sidecar.lowercased() == expected else { return false }
            if let draftModified = attributes[.modificationDate] as? Date,
               let sidecarAttributes = try? FileManager.default.attributesOfItem(atPath: sidecarURL.path),
               let sidecarModified = sidecarAttributes[.modificationDate] as? Date,
               draftModified < sidecarModified {
                return true
            }
        }
        guard let digest = try? SHA256Verifier.hexDigest(of: url),
              digest.lowercased() == expected else {
            try? FileManager.default.removeItem(at: sidecarURL)
            return false
        }
        try? expected.write(to: sidecarURL, atomically: true, encoding: .utf8)
        return true
    }

    static func moeCacheMiB(
        forModelID modelID: String,
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) -> Int? {
        guard let profile = largeMoEProfile(forModelID: modelID) else { return nil }
        let wiredBudgetMiB = Int((physicalMemoryBytes * macOSWiredMemoryPercent / 100) / 1_048_576)
        guard wiredBudgetMiB < profile.fullOffloadMiB,
              wiredBudgetMiB >= profile.baseResidentMiB + minimumMoECacheMiB else { return nil }
        let availableMiB = wiredBudgetMiB - profile.baseResidentMiB
        let aligned = (availableMiB / moeCacheGranularityMiB) * moeCacheGranularityMiB
        return max(minimumMoECacheMiB, aligned)
    }

    static func draftSpecKind(forModelID modelID: String) -> ModelCatalog.DraftSpecKind? {
        ModelCatalog.entry(id: modelID)?.effectiveDraftSpecKind
    }

    static func draftSpecKind(
        forModelID modelID: String?,
        draftModelURL: URL?
    ) -> ModelCatalog.DraftSpecKind? {
        guard let draftModelURL else { return nil }
        if let modelID, let kind = draftSpecKind(forModelID: modelID) {
            return kind
        }
        let draftName = draftModelURL.lastPathComponent
        if let matched = ModelCatalog.entries.first(where: { $0.draftFileName == draftName }) {
            return matched.effectiveDraftSpecKind
        }
        if draftName.lowercased().hasPrefix("mtp-") {
            return .mtp
        }
        return .dflash2
    }

    static func draftExtraArguments(
        draftModelURL: URL,
        kind: ModelCatalog.DraftSpecKind = .dflash2,
        nMax: Int? = nil
    ) -> [String] {
        [
            "--model-draft", draftModelURL.path,
            "--spec-type", kind.specType,
            "--spec-draft-n-max", String(nMax ?? kind.defaultNMax),
            "-ngld", "999",
        ]
    }

    static func dflash2ExtraArguments(draftModelURL: URL) -> [String] {
        draftExtraArguments(draftModelURL: draftModelURL, kind: .dflash2)
    }

    static func modelExtraArguments(
        forModelID modelID: String,
        draftModelURL: URL? = nil,
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) -> [String] {
        var args: [String] = []
        if let draftModelURL,
           let kind = draftSpecKind(forModelID: modelID, draftModelURL: draftModelURL) {
            args.append(contentsOf: draftExtraArguments(draftModelURL: draftModelURL, kind: kind))
        } else if largeMoEProfile(forModelID: modelID) != nil {
            args.append(contentsOf: ["--spec-type", "ngram-mod"])
        }
        if let cacheMiB = moeCacheMiB(forModelID: modelID, physicalMemoryBytes: physicalMemoryBytes) {
            args.append(contentsOf: ["--cpu-moe", "--moe-cache-mib", String(cacheMiB)])
        }
        return args
    }

    static func modelExtraArguments(
        forModelURL url: URL,
        draftModelURL: URL? = nil,
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) -> [String] {
        if let modelID = catalogModelID(forModelURL: url) {
            return modelExtraArguments(
                forModelID: modelID,
                draftModelURL: draftModelURL,
                physicalMemoryBytes: physicalMemoryBytes)
        }
        if let draftModelURL,
           let kind = draftSpecKind(forModelID: nil, draftModelURL: draftModelURL) {
            return draftExtraArguments(draftModelURL: draftModelURL, kind: kind)
        }
        return []
    }

    static func requestOverrides(for modelID: String) -> [String: Any] {
        switch modelID {
        case "qwen4-35b-a3b":
            return [
                "min_p": 0.0,
                "top_k": 20,
            ]
        case "lfm2.5-2.6b":
            return [
                "temperature": 0.1,
                "top_k": 50,
                "repeat_penalty": 1.1,
            ]
        case "ministral-3-3b-instruct-2512":
            return ["temperature": 0.05]
        default:
            return [:]
        }
    }

    static func numericRequestOverrides(for modelID: String) -> [String: Double] {
        var overrides: [String: Double] = [:]
        for (key, value) in requestOverrides(for: modelID) {
            if let number = value as? Double {
                overrides[key] = number
            } else if let number = value as? Int {
                overrides[key] = Double(number)
            }
        }
        return overrides
    }
}

actor LlamaServer {

    @TaskLocal static var requiresToolCallingContext = false
    static let lowMemoryThresholdBytes: UInt64 = 16 * 1_073_741_824

    struct MainRuntimeConfiguration: Equatable {
        let contextTokens: Int
        let extraArgs: [String]
        let runtimeAllowanceBytes: Int64
    }

    static func mainRuntimeAllowanceBytes(
        forModelBytes weightBytes: Int64,
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory
    ) -> Int64 {
        if physicalMemoryBytes < lowMemoryThresholdBytes {
            return 1_536 * 1_048_576
        }
        if weightBytes <= 4_000_000_000 {
            return 1_536 * 1_048_576
        }
        if weightBytes <= 10_000_000_000 {
            return 2_304 * 1_048_576
        }
        return 3 * 1_073_741_824
    }

    static func mainRuntimeConfiguration(
        physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
        modelBytes: Int64? = nil
    ) -> MainRuntimeConfiguration {
        if physicalMemoryBytes < lowMemoryThresholdBytes {
            return MainRuntimeConfiguration(
                contextTokens: 16_384,
                extraArgs: [
                    "--parallel", "1",
                    "--kv-unified",
                    "--ubatch-size", "1024",
                    "--cache-ram", "512",
                    "--cache-type-k", MainLLMRuntimePolicy.kvCacheType,
                    "--cache-type-v", MainLLMRuntimePolicy.kvCacheType,
                    "--flash-attn", "on",
                    "--reasoning", "auto",
                ],
                runtimeAllowanceBytes: 1_536 * 1_048_576)
        }
        let allowance = modelBytes.map {
            mainRuntimeAllowanceBytes(forModelBytes: $0, physicalMemoryBytes: physicalMemoryBytes)
        } ?? 3 * 1_073_741_824
        return MainRuntimeConfiguration(
            contextTokens: MainLLMRuntimePolicy.contextTokens,
            extraArgs: MainLLMRuntimePolicy.serverExtraArguments,
            runtimeAllowanceBytes: allowance)
    }

    static let shared: LlamaServer = {
        let config = mainRuntimeConfiguration()
        return LlamaServer(
            role: .main,
            contextTokens: config.contextTokens,
            extraArgs: config.extraArgs,
            runtimeAllowanceBytes: config.runtimeAllowanceBytes)
    }()
    static let embedder = LlamaServer(role: .embedder, contextTokens: 2_048,
                                      extraArgs: ["--embeddings", "-b", "2048", "-ub", "2048",
                                                  "--parallel", "1"],
                                      runtimeAllowanceBytes: 384 * 1_048_576)
    static let cotyping = LlamaServer(
        role: .cotyping, contextTokens: 4_096,
        extraArgs: ["--parallel", "1", "--cache-ram", "512", "--swa-full"],
        runtimeAllowanceBytes: 768 * 1_048_576)

    nonisolated let port: Int
    nonisolated let role: LlamaServerRole?
    nonisolated let contextTokens: Int
    private let extraArgs: [String]
    private let environment: [String: String]
    private let runtimeAllowanceBytes: Int64
    private let physicalMemoryBytes: UInt64
    private let unifiedSettingLoader: @Sendable () -> Bool
    private let binaryProvider: (@Sendable () throws -> URL)?
    private let processPathResolver: @Sendable (pid_t) -> String?
    private let draftResolver: @Sendable (URL) -> (url: URL, isOptional: Bool)?
    nonisolated var baseURL: URL { URL(string: "http://127.0.0.1:\(port)/v1")! }

    init(role: LlamaServerRole, contextTokens: Int, extraArgs: [String],
         environment: [String: String] = [:],
         runtimeAllowanceBytes: Int64 = 512 * 1_048_576,
         physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
         unifiedSettingLoader: @escaping @Sendable () -> Bool = { AppSettings.load().unifiedInferenceEnabled },
         binaryProvider: (@Sendable () throws -> URL)? = nil,
         processPathResolver: @escaping @Sendable (pid_t) -> String? = LlamaServer.processPath(for:),
         draftResolver: @escaping @Sendable (URL) -> (url: URL, isOptional: Bool)? = {
             MainLLMRuntimePolicy.resolvedDraft(forModelURL: $0)
         }) {
        self.init(port: role.port, contextTokens: contextTokens,
                  extraArgs: extraArgs, role: role, environment: environment,
                  runtimeAllowanceBytes: runtimeAllowanceBytes,
                  physicalMemoryBytes: physicalMemoryBytes,
                  unifiedSettingLoader: unifiedSettingLoader,
                  binaryProvider: binaryProvider,
                  processPathResolver: processPathResolver,
                  draftResolver: draftResolver)
    }

    init(port: Int, contextTokens: Int, extraArgs: [String],
         role: LlamaServerRole? = nil,
         environment: [String: String] = [:],
         runtimeAllowanceBytes: Int64 = 512 * 1_048_576,
         physicalMemoryBytes: UInt64 = ProcessInfo.processInfo.physicalMemory,
         unifiedSettingLoader: @escaping @Sendable () -> Bool = { AppSettings.load().unifiedInferenceEnabled },
         binaryProvider: (@Sendable () throws -> URL)? = nil,
         processPathResolver: @escaping @Sendable (pid_t) -> String? = LlamaServer.processPath(for:),
         draftResolver: @escaping @Sendable (URL) -> (url: URL, isOptional: Bool)? = {
             MainLLMRuntimePolicy.resolvedDraft(forModelURL: $0)
         }) {
        self.port = port
        self.role = role
        self.contextTokens = contextTokens
        self.extraArgs = extraArgs
        self.environment = environment
        self.runtimeAllowanceBytes = runtimeAllowanceBytes
        self.physicalMemoryBytes = physicalMemoryBytes
        self.unifiedSettingLoader = unifiedSettingLoader
        self.binaryProvider = binaryProvider
        self.processPathResolver = processPathResolver
        self.draftResolver = draftResolver
        self.sessionAuthenticationToken = Self.makeAuthenticationToken()
    }

    private var process: Process?
    private var processStartedAt: Date?
    private var loadedModelPath: String?
    private var loadedProjectorPath: String?
    private var loadedAuthenticationToken: String?
    private let sessionAuthenticationToken: String
    private var launchAuthenticationTokenURL: URL?
    private enum LoadedRuntime: Sendable {
        case unified, legacyText, projector
    }

    private nonisolated let loadedRuntime = OSAllocatedUnfairLock<LoadedRuntime?>(initialState: nil)
    private var failedUnified: (modelPath: String, retryAt: ContinuousClock.Instant)?
    private var disabledOptionalDraftPaths: Set<String> = []
    var usesUnifiedRuntime: Bool { loadedRuntime.withLock { $0 == .unified } }
    nonisolated var usesLegacyTextRuntime: Bool { loadedRuntime.withLock { $0 == .legacyText } }
    nonisolated var supportsToolCallingRuntime: Bool {
        loadedRuntime.withLock { $0 == .legacyText || $0 == .projector }
    }
    private var residencyGeneration: UUID?
    private var outputTail: LlamaServerOutputTail?
    private let startup = AsyncSingleFlight()
    private let ownerID = UUID()
    private var ownershipLock: LocalRuntimeOwnershipLock?
    private var lifecycleGeneration: UInt64 = 0
    private var activeStop: (id: UUID, task: Task<Void, Never>)?

    private var hasLiveRuntimeState: Bool {
        process != nil
            || ownershipLock != nil
            || residencyGeneration != nil
            || launchAuthenticationTokenURL != nil
    }

    func authenticationToken() -> String {
        sessionAuthenticationToken
    }

    nonisolated static func serverArguments(
        modelURL: URL,
        port: Int,
        contextTokens: Int,
        apiKeyFileURL: URL,
        extraArgs: [String]
    ) -> [String] {
        [
            "-m", modelURL.path,
            "--host", "127.0.0.1", "--port", String(port),
            "-c", String(contextTokens),
            "-ngl", "99",
            "--jinja",
            "--no-webui",
            "--api-key-file", apiKeyFileURL.path,
        ] + extraArgs
    }

    enum ServerError: LocalizedError {
        case binaryMissing
        case modelMissing(String)
        case failedToStart(String)
        var errorDescription: String? {
            switch self {
            case .binaryMissing: "Bundled llama-server is missing from the app."
            case .modelMissing(let name): "Model \(name) is not downloaded yet (Settings → Models)."
            case .failedToStart(let detail): "Local LLM server failed to start: \(detail)"
            }
        }
    }
    static let startupHealthInterval: Duration = .milliseconds(500)
    static let startupHealthAttempts = 600


    func ensureRunning(modelAt url: URL) async throws {
        try await ensureRunning(modelAt: url, projectorAt: nil, requiresToolCalling: false)
    }

    func ensureRunning(
        modelAt url: URL,
        projectorAt projectorURL: URL?,
        requiresToolCalling: Bool = false
    ) async throws {
        let needsToolCalling = requiresToolCalling || Self.requiresToolCallingContext
        while true {
            let fastPathGeneration = lifecycleGeneration
            if let process, process.isRunning,
               loadedModelPath == url.path,
               loadedProjectorPath == projectorURL?.path,
               !(needsToolCalling && usesUnifiedRuntime),
               await healthy(),
               await healthyServingExpectedConfiguration(modelAt: url, projectorAt: projectorURL),
               lifecycleGeneration == fastPathGeneration,
               self.process === process,
               process.isRunning {
                await registerResidency(modelAt: url, projectorAt: projectorURL)
                return
            }
            try await startup.run { [weak self] in
                guard let self else {
                    throw ServerError.failedToStart("server was released during startup")
                }
                try await self.ensureRunningOnce(
                    modelAt: url,
                    projectorAt: projectorURL,
                    requiresToolCalling: needsToolCalling)
            }
            guard loadedModelPath == url.path,
                  loadedProjectorPath == projectorURL?.path,
                  !(needsToolCalling && usesUnifiedRuntime) else { continue }
            await registerResidency(modelAt: url, projectorAt: projectorURL)
            return
        }
    }

    private func ensureRunningOnce(
        modelAt url: URL,
        projectorAt projectorURL: URL?,
        requiresToolCalling: Bool
    ) async throws {
        let fastPathGeneration = lifecycleGeneration
        if let process, process.isRunning,
           loadedModelPath == url.path,
           loadedProjectorPath == projectorURL?.path,
           !(requiresToolCalling && usesUnifiedRuntime),
           await healthy(),
           await healthyServingExpectedConfiguration(modelAt: url, projectorAt: projectorURL),
           lifecycleGeneration == fastPathGeneration,
           self.process === process,
           process.isRunning {
            return
        }
        try Task.checkCancellation()
        let switchingForToolCalling = requiresToolCalling && usesUnifiedRuntime
        if !switchingForToolCalling, usesUnifiedRuntime,
           loadedModelPath == url.path, loadedProjectorPath == projectorURL?.path {
            recordUnifiedFailure(modelPath: url.path)
        }
        if let failure = failedUnified,
           failure.modelPath != url.path || projectorURL != nil || failure.retryAt <= .now {
            failedUnified = nil
        }
        do {
            try await start(
                modelAt: url,
                projectorAt: projectorURL,
                preferUnified: !requiresToolCalling && failedUnified == nil)
        } catch {
            if !Task.isCancelled && !requiresToolCalling { failedUnified = nil }
            throw error
        }
    }

    private func recordUnifiedFailure(modelPath: String) {
        failedUnified = (modelPath, .now.advanced(by: .seconds(3_600)))
    }

    private func activeDraft(forModelURL url: URL) -> (url: URL, isOptional: Bool)? {
        guard role == .main, let draft = draftResolver(url) else { return nil }
        if draft.isOptional,
           disabledOptionalDraftPaths.contains(draft.url.standardizedFileURL.path) {
            return nil
        }
        return draft
    }

    private func effectiveExtraArgs(
        modelAt url: URL,
        projectorAt projectorURL: URL?,
        draftAt draftModelURL: URL? = nil
    ) -> [String] {
        let resolvedDraft = role == .main ? (draftModelURL ?? activeDraft(forModelURL: url)?.url) : nil
        return serverExtraArgs(modelAt: url, projectorAt: projectorURL, resolvedDraft: resolvedDraft)
    }

    private func serverExtraArgs(
        modelAt url: URL,
        projectorAt projectorURL: URL?,
        resolvedDraft: URL?
    ) -> [String] {
        var args = extraArgs
        if role == .main {
            args.append(contentsOf: MainLLMRuntimePolicy.modelExtraArguments(
                forModelURL: url,
                draftModelURL: resolvedDraft,
                physicalMemoryBytes: physicalMemoryBytes))
        }
        if let projectorURL, !args.contains("--mmproj") {
            args.append(contentsOf: ["--mmproj", projectorURL.path])
        }
        return args
    }

    private nonisolated var residencyID: String { role?.residencyID ?? "llama-server:\(port)" }

    private func registerResidency(modelAt url: URL, projectorAt projectorURL: URL?) async {
        let startGeneration = lifecycleGeneration
        let identity = activeProcessIdentity(modelAt: url, projectorAt: projectorURL)
        let generation = UUID()
        residencyGeneration = generation
        await ModelResidency.shared.register(
            id: residencyID,
            label: url.lastPathComponent,
            bytes: estimatedResidentBytes(modelAt: url, projectorAt: projectorURL),
            processIdentifier: identity?.processIdentifier,
            processStartTime: identity?.startTime,
            generation: generation,
            unload: { [weak self] in await self?.stop() })
        if lifecycleGeneration != startGeneration {
            await ModelResidency.shared.unregister(
                id: residencyID,
                ifGenerationMatches: generation)
        }
    }

    private func activeProcessIdentity(
        modelAt url: URL,
        projectorAt projectorURL: URL?
    ) -> SystemResourceSampler.ProcessIdentity? {
        if let process, process.isRunning,
           loadedModelPath == url.path,
           loadedProjectorPath == projectorURL?.path,
           let usage = SystemResourceSampler.processUsage(for: process.processIdentifier) {
            return usage.identity
        }
        guard let marker = readPidMarker(),
              marker.ownerID == ownerID,
              marker.port == port,
              marker.modelPath == url.path,
              marker.contextTokens == Optional(contextTokens),
              marker.extraArgs == Optional(effectiveExtraArgs(modelAt: url, projectorAt: projectorURL)),
              kill(marker.pid, 0) == 0,
              Self.processPath(for: marker.pid) == marker.binaryPath,
              let usage = SystemResourceSampler.processUsage(for: marker.pid)
        else { return nil }
        return usage.identity
    }

    private func prepareForStart() async {
        while activeStop != nil || hasLiveRuntimeState {
            await performStop(expectedGeneration: nil)
        }
    }

    private func releaseOwnershipLock() {
        let lock = ownershipLock
        ownershipLock = nil
        lock?.release()
    }

    private func clearActiveStop(id: UUID) {
        if activeStop?.id == id {
            activeStop = nil
        }
    }

    private func start(modelAt url: URL, projectorAt projectorURL: URL?, preferUnified: Bool) async throws {
        await prepareForStart()
        let startGeneration = lifecycleGeneration
        do {
            try Self.ensurePrivateRuntimeDirectory()
        } catch {
            throw ServerError.failedToStart(
                "could not make the local server folder private: \(error.localizedDescription)")
        }
        ownershipLock = try LocalRuntimeOwnershipLock.acquire(
            at: pidMarkerURL.appendingPathExtension("owner-lock"))
        let binary: URL
        do { binary = try installedBinary() } catch { releaseOwnershipLock(); throw error }
        if claimOrphanedMarker() {
            await Self.stopRecordedServerIfOwned(
                markerURL: pidMarkerURL,
                ownerID: ownerID,
                port: port,
                processPathResolver: processPathResolver)
            guard lifecycleGeneration == startGeneration else { throw CancellationError() }
        }
        var listeners = Self.listeningPIDs(onPort: port)
        if !listeners.isEmpty, !(await Self.stopOrphanedHelpers(listeners, port: port)).isEmpty {
            guard lifecycleGeneration == startGeneration else { throw CancellationError() }
            listeners = Self.listeningPIDs(onPort: port)
        }
        guard lifecycleGeneration == startGeneration else { throw CancellationError() }
        guard listeners.isEmpty else {
            releaseOwnershipLock()
            throw ServerError.failedToStart(
                "port \(port) is already in use. Close the other LokalBot instance or local server and try again")
        }
        let activeDraft = activeDraft(forModelURL: url)
        let launchExtraArgs = serverExtraArgs(
            modelAt: url,
            projectorAt: projectorURL,
            resolvedDraft: activeDraft?.url)
        let loadReservation = await ModelResidency.shared.willLoad(
            id: residencyID,
            bytes: estimatedResidentBytes(modelAt: url, projectorAt: projectorURL),
            currentReservedBytes: { Int64(clamping: ModelRuntimeRegistry.shared.totalEstimatedBytes) })
        var attemptedUnified = false
        do {
            try Task.checkCancellation()
            guard lifecycleGeneration == startGeneration else { throw CancellationError() }
            let authenticationToken = sessionAuthenticationToken
            let authenticationTokenURL = try writeAuthenticationTokenFile(authenticationToken)
            let launchEnvironment = ProcessInfo.processInfo.environment.merging(environment) { _, added in added }
            let unifiedPlan = preferUnified ? UnifiedInferMode.launchPlan(
                role: role,
                llamaServerBinary: binary,
                modelURL: url,
                modelID: MainLLMRuntimePolicy.catalogModelID(forModelURL: url),
                projectorURL: projectorURL,
                draftModelURL: activeDraft?.url,
                port: port,
                contextTokens: contextTokens,
                authenticationTokenFileURL: authenticationTokenURL,
                physicalMemoryBytes: physicalMemoryBytes,
                environment: launchEnvironment,
                settingEnabled: unifiedSettingLoader()) : nil
            let launchedBinary = unifiedPlan?.executableURL ?? binary
            let process = Process()
            process.executableURL = launchedBinary
            if let unifiedPlan {
                process.arguments = unifiedPlan.arguments
                process.environment = launchEnvironment.merging(unifiedPlan.environmentAdditions) { _, added in added }
                lokalbotLog("lokalbot-inferd unified mode enabled port=\(port) model=\(url.lastPathComponent)")
            } else {
                process.arguments = Self.serverArguments(
                    modelURL: url,
                    port: port,
                    contextTokens: contextTokens,
                    apiKeyFileURL: authenticationTokenURL,
                    extraArgs: launchExtraArgs)
                if !environment.isEmpty {
                    process.environment = launchEnvironment
                }
            }
            process.standardOutput = FileHandle.nullDevice
            let output = LlamaServerOutputTail()
            let errorPipe = Pipe()
            output.attach(to: errorPipe)
            process.standardError = errorPipe
            process.terminationHandler = { [weak self] process in
                let processIdentifier = process.processIdentifier
                let status = process.terminationStatus
                let reason = process.terminationReason == .exit ? "exit" : "signal"
                Task {
                    await self?.processDidTerminate(
                        processIdentifier,
                        status: status,
                        reason: reason)
                }
            }
            attemptedUnified = unifiedPlan != nil
            try process.run()
            self.process = process
            outputTail = output
            processStartedAt = Date()
            loadedModelPath = url.path
            loadedProjectorPath = projectorURL?.path
            loadedAuthenticationToken = authenticationToken
            loadedRuntime.withLock {
                $0 = unifiedPlan != nil ? .unified : (projectorURL == nil ? .legacyText : .projector)
            }
            writePidMarker(LocalLlamaServerMarker(
                pid: process.processIdentifier,
                port: port,
                binaryPath: launchedBinary.path,
                modelPath: url.path,
                contextTokens: contextTokens,
                extraArgs: launchExtraArgs,
                authenticationToken: authenticationToken,
                ownerID: ownerID,
                ownerPID: getpid(),
                ownerStartTime: SystemResourceSampler.processUsage(for: getpid())?.startTime,
                processStartTime: SystemResourceSampler.processUsage(for: process.processIdentifier)?.startTime))

            for _ in 0..<Self.startupHealthAttempts {
                try await Task.sleep(for: Self.startupHealthInterval)
                guard lifecycleGeneration == startGeneration else { throw CancellationError() }
                if !process.isRunning {
                    throw ServerError.failedToStart(
                        await startupFailure("llama-server exited during startup", output: output))
                }
                if await healthy() {
                    guard lifecycleGeneration == startGeneration else { throw CancellationError() }
                    removeAuthenticationTokenFile()
                    output.serverIsReady()
                    return
                }
            }
            throw ServerError.failedToStart(
                await startupFailure("server did not become healthy in time", output: output))
        } catch {
            await ModelResidency.shared.cancelLoad(loadReservation)
            let superseded = lifecycleGeneration != startGeneration
            if !superseded {
                await performStop(expectedGeneration: startGeneration)
            }
            guard !superseded, !Task.isCancelled, !(error is CancellationError) else { throw error }
            if attemptedUnified {
                lokalbotLog("lokalbot-inferd startup failed port=\(port), retrying with local llama-server")
                recordUnifiedFailure(modelPath: url.path)
                try await start(modelAt: url, projectorAt: projectorURL, preferUnified: false)
                return
            }
            if let activeDraft, activeDraft.isOptional {
                lokalbotLog(
                    "llama-server startup failed with optional draft \(activeDraft.url.lastPathComponent) port=\(port), retrying without draft")
                disabledOptionalDraftPaths.insert(activeDraft.url.standardizedFileURL.path)
                try await start(modelAt: url, projectorAt: projectorURL, preferUnified: preferUnified)
                return
            }
            throw error
        }
    }

    func estimatedResidentBytes(modelAt url: URL, projectorAt projectorURL: URL? = nil) -> Int64 {
        let launchExtraArgs = effectiveExtraArgs(modelAt: url, projectorAt: projectorURL)
        var projectorBytes: Int64 = 0
        if let projectorFlag = launchExtraArgs.firstIndex(of: "--mmproj"),
           launchExtraArgs.indices.contains(projectorFlag + 1) {
            projectorBytes = ModelResidency.weightBytes(
                at: URL(fileURLWithPath: launchExtraArgs[projectorFlag + 1]))
        }
        let catalogCoversDraft = ModelCatalog.entries
            .first(where: { $0.fileName == url.lastPathComponent })?
            .residentSizeGB
            .map { $0.isFinite && $0 > 0 } ?? false
        var draftBytes: Int64 = 0
        if !catalogCoversDraft,
           let draftFlag = launchExtraArgs.firstIndex(of: "--model-draft"),
           launchExtraArgs.indices.contains(draftFlag + 1) {
            draftBytes = ModelResidency.weightBytes(
                at: URL(fileURLWithPath: launchExtraArgs[draftFlag + 1]))
        }
        let sidecarBytes = Self.saturatingAdd(projectorBytes, draftBytes)
        if role == .main,
           let modelID = MainLLMRuntimePolicy.catalogModelID(forModelURL: url),
           let profile = MainLLMRuntimePolicy.largeMoEProfile(forModelID: modelID),
           let cacheMiB = MainLLMRuntimePolicy.moeCacheMiB(
               forModelID: modelID,
               physicalMemoryBytes: physicalMemoryBytes) {
            let cachedTotal = Int64(profile.baseResidentMiB + cacheMiB) * 1_048_576
            return Self.saturatingAdd(cachedTotal, sidecarBytes)
        }
        let weightBytes = ModelResidency.weightBytes(at: url)
        let total = Self.saturatingAdd(weightBytes, sidecarBytes)
        let allowance: Int64
        if role == .main {
            allowance = min(
                max(0, runtimeAllowanceBytes),
                Self.mainRuntimeAllowanceBytes(
                    forModelBytes: weightBytes,
                    physicalMemoryBytes: physicalMemoryBytes))
        } else {
            allowance = max(0, runtimeAllowanceBytes)
        }
        return Self.saturatingAdd(total, allowance)
    }

    private func startupFailure(_ summary: String, output: LlamaServerOutputTail) async -> String {
        await output.settle()
        let lines = output.lines
        if !lines.isEmpty {
            lokalbotLog("llama-server startup output port=\(port): " + lines.joined(separator: " | "))
        }
        return output.reason.map { "\(summary): \($0)" } ?? summary
    }

    private nonisolated static func saturatingAdd(_ lhs: Int64, _ rhs: Int64) -> Int64 {
        let result = lhs.addingReportingOverflow(rhs)
        return result.overflow ? .max : result.partialValue
    }

    static func restartAllLocalInferenceServers() async {
        await shared.resetRuntimePreference()
        await embedder.resetRuntimePreference()
        await cotyping.resetRuntimePreference()
    }

    func resetRuntimePreference() async {
        failedUnified = nil
        disabledOptionalDraftPaths.removeAll()
        await stop()
    }

    func isOptionalDraftDisabled(at url: URL) -> Bool {
        disabledOptionalDraftPaths.contains(url.standardizedFileURL.path)
    }

    static func stopServersUsing(paths: Set<String>) async {
        guard !paths.isEmpty else { return }
        await shared.stopIfLoaded(paths: paths)
        await embedder.stopIfLoaded(paths: paths)
        await cotyping.stopIfLoaded(paths: paths)
    }

    func stopIfLoaded(paths: Set<String>) async {
        for path in paths {
            disabledOptionalDraftPaths.remove(path)
            disabledOptionalDraftPaths.remove(URL(fileURLWithPath: path).standardizedFileURL.path)
        }
        let loaded = [loadedModelPath, loadedProjectorPath].compactMap { $0 }
        guard loaded.contains(where: { path in
            paths.contains(path) || paths.contains(URL(fileURLWithPath: path).standardizedFileURL.path)
        }) else { return }
        await stop()
    }

    func stop() async {
        lifecycleGeneration &+= 1
        await performStop(expectedGeneration: nil)
    }

    private func performStop(expectedGeneration: UInt64?) async {
        while let active = activeStop {
            await active.task.value
            if let expectedGeneration, expectedGeneration != lifecycleGeneration {
                return
            }
        }
        if let expectedGeneration, expectedGeneration != lifecycleGeneration {
            return
        }
        let old = process
        let generation = residencyGeneration
        let oldLock = ownershipLock
        let oldTokenURL = launchAuthenticationTokenURL
        guard old != nil || generation != nil || oldLock != nil || oldTokenURL != nil else {
            return
        }
        if expectedGeneration == nil {
            lifecycleGeneration &+= 1
        }
        process = nil
        processStartedAt = nil
        loadedModelPath = nil
        loadedProjectorPath = nil
        loadedAuthenticationToken = nil
        loadedRuntime.withLock { $0 = nil }
        residencyGeneration = nil
        outputTail = nil
        ownershipLock = nil
        launchAuthenticationTokenURL = nil
        if let oldTokenURL {
            try? FileManager.default.removeItem(at: oldTokenURL)
        }
        if let old {
            removePidMarker(ifMatching: old.processIdentifier)
        }
        let stopID = UUID()
        let boxedProcess = old.map(UncheckedSendable.init)
        let shouldStopRecorded = old == nil && oldLock != nil
        let markerURL = pidMarkerURL
        let currentOwnerID = ownerID
        let currentPort = port
        let currentResidencyID = residencyID
        let resolver = processPathResolver
        let task = Task<Void, Never> { [weak self] in
            defer {
                oldLock?.release()
            }
            if let boxedProcess {
                await Self.terminateProcess(boxedProcess.value)
            } else if shouldStopRecorded {
                await Self.stopRecordedServerIfOwned(
                    markerURL: markerURL,
                    ownerID: currentOwnerID,
                    port: currentPort,
                    processPathResolver: resolver)
            }
            if let generation {
                await ModelResidency.shared.unregister(
                    id: currentResidencyID,
                    ifGenerationMatches: generation)
            }
            await self?.clearActiveStop(id: stopID)
        }
        activeStop = (stopID, task)
        await task.value
    }

    private nonisolated static func terminateProcess(_ process: Process) async {
        guard process.isRunning else { return }
        process.terminate()
        for _ in 0..<40 {
            if !process.isRunning { return }
            try? await Task.sleep(for: .milliseconds(50))
        }
        if process.isRunning {
            kill(process.processIdentifier, SIGKILL)
            for _ in 0..<20 {
                if !process.isRunning { return }
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    private func processDidTerminate(
        _ processIdentifier: pid_t,
        status: Int32,
        reason: String
    ) async {
        guard process?.processIdentifier == processIdentifier else { return }
        if outputTail?.isReady == true, let loadedModelPath {
            if usesUnifiedRuntime {
                recordUnifiedFailure(modelPath: loadedModelPath)
            } else {
                failedUnified = nil
            }
        }
        let uptime = processStartedAt.map { Date().timeIntervalSince($0) }
        let model = loadedModelPath.map {
            URL(fileURLWithPath: $0).lastPathComponent
        } ?? "unknown"
        let uptimeDescription = uptime.map {
            String(format: "%.2fs", $0)
        } ?? "unknown"
        let output = outputTail
        let generation = residencyGeneration
        outputTail = nil
        process = nil
        processStartedAt = nil
        loadedModelPath = nil
        loadedProjectorPath = nil
        loadedAuthenticationToken = nil
        loadedRuntime.withLock { $0 = nil }
        residencyGeneration = nil
        releaseOwnershipLock()
        removeAuthenticationTokenFile()
        removePidMarker(ifMatching: processIdentifier)
        if let generation {
            await ModelResidency.shared.unregister(
                id: residencyID,
                ifGenerationMatches: generation)
        }
        var lastOutput: [String] = []
        if let output, output.isReady {
            await output.settle()
            lastOutput = output.lines
        }
        lokalbotLog(
            "llama-server terminated unexpectedly port=\(port) pid=\(processIdentifier) "
                + "model=\(model) reason=\(reason) status=\(status) uptime="
                + uptimeDescription
                + (lastOutput.isEmpty ? "" : " output: " + lastOutput.joined(separator: " | ")))
    }

    private nonisolated static func stopRecordedServerIfOwned(
        markerURL: URL,
        ownerID: UUID,
        port: Int,
        processPathResolver: @Sendable (pid_t) -> String?
    ) async {
        func readMarker() -> LocalLlamaServerMarker? {
            guard let data = try? Data(contentsOf: markerURL) else { return nil }
            return try? JSONDecoder().decode(LocalLlamaServerMarker.self, from: data)
        }
        func removeMarker(ifMatching pid: pid_t) {
            guard readMarker()?.pid == pid else { return }
            try? FileManager.default.removeItem(at: markerURL)
        }
        guard let marker = readMarker(),
              marker.ownerID == ownerID,
              let startTime = marker.processStartTime,
              SystemResourceSampler.processUsage(for: marker.pid)?.startTime == startTime else { return }
        let pid = marker.pid
        guard marker.port == port else {
            removeMarker(ifMatching: pid)
            return
        }
        guard kill(pid, 0) == 0 else {
            removeMarker(ifMatching: pid)
            return
        }
        guard processPathResolver(pid) == marker.binaryPath else { return }
        kill(pid, SIGTERM)
        for _ in 0..<40 {
            if SystemResourceSampler.processUsage(for: pid)?.startTime != startTime {
                removeMarker(ifMatching: pid)
                return
            }
            try? await Task.sleep(for: .milliseconds(50))
        }
        if SystemResourceSampler.processUsage(for: pid)?.startTime == startTime {
            kill(pid, SIGKILL)
            for _ in 0..<20 {
                if SystemResourceSampler.processUsage(for: pid)?.startTime != startTime { break }
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
        removeMarker(ifMatching: pid)
    }

    private func claimOrphanedMarker() -> Bool {
        guard ownershipLock != nil, var marker = readPidMarker(),
              LocalRuntimeOwnershipPolicy.canClaim(
                marker: marker,
                ownerIsAlive: marker.ownerPID.map { kill($0, 0) == 0 || errno == EPERM } ?? true,
                liveOwnerStartTime: marker.ownerPID.flatMap { SystemResourceSampler.processUsage(for: $0)?.startTime },
                liveHelperStartTime: SystemResourceSampler.processUsage(for: marker.pid)?.startTime),
              marker.port == port,
              Self.processPath(for: marker.pid) == marker.binaryPath else { return false }
        marker.ownerID = ownerID
        marker.ownerPID = getpid()
        marker.ownerStartTime = SystemResourceSampler.processUsage(for: getpid())?.startTime
        writePidMarker(marker)
        return readPidMarker()?.ownerID == ownerID
    }

    private func readPidMarker() -> LocalLlamaServerMarker? {
        guard let data = try? Data(contentsOf: pidMarkerURL) else { return nil }
        return try? JSONDecoder().decode(LocalLlamaServerMarker.self, from: data)
    }

    private func writePidMarker(_ marker: LocalLlamaServerMarker) {
        do {
            let data = try JSONEncoder().encode(marker)
            try Self.ensurePrivateRuntimeDirectory()
            try PrivateFileWriter.writeAtomically(data, to: pidMarkerURL)
        } catch {
            lokalbotLog(
                "llama-server: failed to write pid marker port=\(port): \(error.localizedDescription)")
        }
    }

    private func removePidMarker(ifMatching processIdentifier: pid_t) {
        guard readPidMarker()?.pid == processIdentifier else { return }
        try? FileManager.default.removeItem(at: pidMarkerURL)
    }

    private var pidMarkerURL: URL {
        LocalLlamaServerAuthentication.markerURL(port: port)
    }

    private nonisolated static func ensurePrivateRuntimeDirectory() throws {
        try PrivateFileWriter.ensurePrivateRootDirectory(at: AppDirectories.localServerSupport)
    }

    nonisolated static func authenticationTokenFileName(port: Int, ownerPID: pid_t, launchID: UUID) -> String {
        "llama-server-\(port)-\(ownerPID)-\(launchID.uuidString).auth-token"
    }

    nonisolated static func authenticationTokenFileOwner(fileName: String, port: Int) -> pid_t? {
        let prefix = "llama-server-\(port)-"
        let suffix = ".auth-token"
        guard fileName.hasPrefix(prefix), fileName.hasSuffix(suffix) else { return nil }
        let middle = fileName.dropFirst(prefix.count).dropLast(suffix.count)
        guard let owner = middle.split(separator: "-", maxSplits: 1).first else { return nil }
        return pid_t(owner)
    }

    private func removeStaleAuthenticationTokenFiles(in directory: URL) {
        let legacyName = "llama-server-\(port).auth-token"
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: directory.path) else { return }
        for name in names {
            let stale: Bool
            if name == legacyName {
                stale = true
            } else if let owner = Self.authenticationTokenFileOwner(fileName: name, port: port), owner != getpid() {
                stale = kill(owner, 0) != 0 && errno == ESRCH
            } else {
                stale = false
            }
            if stale {
                try? FileManager.default.removeItem(at: directory.appendingPathComponent(name))
            }
        }
    }

    private func writeAuthenticationTokenFile(_ token: String) throws -> URL {
        let directory = AppDirectories.localServerSupport
        let url = directory.appendingPathComponent(
            Self.authenticationTokenFileName(port: port, ownerPID: getpid(), launchID: UUID()))
        do {
            try Self.ensurePrivateRuntimeDirectory()
            removeStaleAuthenticationTokenFiles(in: directory)
            launchAuthenticationTokenURL = url
            try PrivateFileWriter.writeAtomically(Data((token + "\n").utf8), to: url)
            return url
        } catch {
            lokalbotLog(
                "llama-server: failed to write localhost authentication token file port=\(port): \(error.localizedDescription)")
            throw ServerError.failedToStart("could not write localhost authentication token file")
        }
    }

    private func removeAuthenticationTokenFile() {
        guard let url = launchAuthenticationTokenURL else { return }
        launchAuthenticationTokenURL = nil
        try? FileManager.default.removeItem(at: url)
    }

    @discardableResult
    func warmAutocomplete() async -> Bool {
        guard role == .cotyping, usesUnifiedRuntime, let token = loadedAuthenticationToken else { return false }
        var request = URLRequest(url: baseURL.appendingPathComponent("autocomplete/warm"))
        LocalLlamaServerAuthentication.apply(to: &request, token: token)
        request.httpMethod = "POST"
        request.timeoutInterval = 2
        guard let (data, response) = try? await InferenceURLSession.loopbackHealth.data(for: request),
              (response as? HTTPURLResponse)?.statusCode == 200 else { return false }
        return (try? JSONDecoder().decode([String: Bool].self, from: data))?["warmed"] == true
    }

    private func healthy() async -> Bool {
        guard let token = loadedAuthenticationToken else { return false }
        var request = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/health")!)
        LocalLlamaServerAuthentication.apply(to: &request, token: token)
        request.timeoutInterval = 2
        guard let (_, response) = try? await InferenceURLSession.loopbackHealth.data(for: request) else { return false }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }

    private func healthyServing(modelAt url: URL) async -> Bool {
        guard let token = loadedAuthenticationToken else { return false }
        var request = URLRequest(url: baseURL.appendingPathComponent("models"))
        LocalLlamaServerAuthentication.apply(to: &request, token: token)
        request.timeoutInterval = 2
        guard let (data, response) = try? await InferenceURLSession.loopbackHealth.data(for: request),
              (response as? HTTPURLResponse)?.statusCode == 200 else { return false }
        return Self.servesModel(at: url, names: Self.servedModelNames(from: data))
    }

    private func healthyServingExpectedConfiguration(modelAt url: URL, projectorAt projectorURL: URL?) async -> Bool {
        guard loadedRuntime.withLock({ $0 != nil }),
              await healthyServing(modelAt: url),
              let marker = readPidMarker(),
              marker.ownerID == ownerID,
              marker.port == port,
              marker.modelPath == url.path,
              marker.contextTokens == Optional(contextTokens),
              marker.extraArgs == Optional(effectiveExtraArgs(modelAt: url, projectorAt: projectorURL)),
              kill(marker.pid, 0) == 0,
              processPathResolver(marker.pid) == marker.binaryPath
        else { return false }
        return true
    }

    nonisolated static func modelMatchKey(for url: URL) -> String {
        url.lastPathComponent
    }

    nonisolated static func servesModel(at url: URL, names: Set<String>) -> Bool {
        if names.contains(url.path) || names.contains(modelMatchKey(for: url)) {
            return true
        }
        if let catalogID = MainLLMRuntimePolicy.catalogModelID(forModelURL: url),
           names.contains(catalogID) {
            return true
        }
        return false
    }

    nonisolated static func servedModelNames(from data: Data) -> Set<String> {
        guard let payload = try? JSONDecoder().decode(ModelListPayload.self, from: data) else { return [] }
        var names = Set<String>()
        for model in payload.models ?? [] {
            if let name = model.name, !name.isEmpty { names.insert(name) }
            if let model = model.model, !model.isEmpty { names.insert(model) }
        }
        for model in payload.data ?? [] {
            if let id = model.id, !id.isEmpty { names.insert(id) }
        }
        return names
    }

    nonisolated static func processPath(for pid: pid_t) -> String? {
        let bufferSize = 4096
        var buffer = [CChar](repeating: 0, count: bufferSize)
        let result = buffer.withUnsafeMutableBufferPointer { pointer in
            proc_pidpath(pid, pointer.baseAddress, UInt32(bufferSize))
        }
        guard result > 0 else { return nil }
        return String(cString: buffer)
    }

    nonisolated static func listeningPIDs(onPort port: Int) -> [pid_t] {
        let task = Process()
        task.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
        task.arguments = ["-nP", "-iTCP:\(port)", "-sTCP:LISTEN", "-t"]
        let pipe = Pipe()
        task.standardOutput = pipe
        task.standardError = FileHandle.nullDevice
        guard (try? task.run()) != nil else { return [] }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        task.waitUntilExit()
        return String(decoding: data, as: UTF8.self)
            .split(whereSeparator: { $0.isWhitespace })
            .compactMap { pid_t($0) }
    }

    nonisolated static func stopOrphanedHelpers(
        _ listeners: [pid_t], port: Int,
        applicationSupport: URL = AppDirectories.userApplicationSupport
    ) async -> [pid_t] {
        var stopped: [pid_t] = []
        for pid in Set(listeners).sorted() {
            guard let orphan = orphanedHelper(pid: pid, applicationSupport: applicationSupport) else {
                continue
            }
            let isGone = await terminate(pid, startTime: orphan.startTime)
            lokalbotLog("llama-server: " + (isGone ? "stopped" : "could not stop")
                        + " an orphaned helper holding port \(port) pid=\(pid) "
                        + "runtime=\(orphan.folder.lastPathComponent)")
            if isGone { stopped.append(pid) }
        }
        return stopped
    }

    nonisolated static func orphanedHelper(
        pid: pid_t, applicationSupport: URL
    ) -> (folder: URL, startTime: UInt64)? {
        let root = URL(fileURLWithPath: realPath(applicationSupport.path) ?? applicationSupport.path,
                       isDirectory: true)
        guard pid > 1, pid != getpid(),
              parentProcessIdentifier(of: pid) == 1,
              let executable = processPath(for: pid),
              let folder = OrphanedLlamaServerPolicy.runtimeFolder(forExecutable: executable, under: root),
              let startTime = SystemResourceSampler.processUsage(for: pid)?.startTime
        else { return nil }
        let foldersToCheck: [URL]
        if OrphanedLlamaServerPolicy.isBundledInferd(executable: executable) {
            guard let candidates = lokalBotRuntimeFolders(under: root) else { return nil }
            foldersToCheck = candidates
        } else {
            guard FileManager.default.fileExists(atPath: folder.path) else { return nil }
            foldersToCheck = [folder]
        }
        var markers: [LocalLlamaServerMarker] = []
        for candidate in foldersToCheck {
            guard let found = recordedMarkers(in: candidate) else { return nil }
            markers.append(contentsOf: found)
        }
        let matchingMarkers = markers.filter { $0.pid == pid }
        if !matchingMarkers.isEmpty {
            let hasLiveOwner = matchingMarkers.contains { marker in
                let ownerPID = marker.ownerPID ?? 0
                return OrphanedLlamaServerPolicy.markerShowsLiveOwner(
                    marker,
                    helperStartTime: startTime,
                    ownerExists: ownerPID > 0 && (kill(ownerPID, 0) == 0 || errno == EPERM),
                    liveOwnerStartTime: ownerPID > 0
                        ? SystemResourceSampler.processUsage(for: ownerPID)?.startTime : nil)
            }
            return hasLiveOwner ? nil : (folder, startTime)
        }
        let hasLiveDaemonOwner = foldersToCheck.contains { candidate in
            recordedUnifiedDaemonMarkers(in: candidate).contains { marker in
                guard pid_t(marker.pid) == pid else { return false }
                let ownerPID = pid_t(marker.ownerPid)
                guard ownerPID > 0 else { return false }
                return kill(ownerPID, 0) == 0 || errno == EPERM
            }
        }
        return hasLiveDaemonOwner ? nil : (folder, startTime)
    }

    private nonisolated static func lokalBotRuntimeFolders(under root: URL) -> [URL]? {
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: root, includingPropertiesForKeys: [.isDirectoryKey]) else { return nil }
        return items.filter { item in
            let isDir = (try? item.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) ?? false
            return isDir && OrphanedLlamaServerPolicy.isLokalBotRuntimeFolderName(item.lastPathComponent)
        }
    }

    private nonisolated static func recordedUnifiedDaemonMarkers(in folder: URL) -> [UnifiedDaemonMarker] {
        guard let files = try? FileManager.default.contentsOfDirectory(
            at: folder, includingPropertiesForKeys: nil) else { return [] }
        return files
            .filter { $0.lastPathComponent.hasPrefix("lokalbot-inferd-") && $0.lastPathComponent.hasSuffix(".pid.json") }
            .compactMap { try? UnifiedDaemonMarker.load(from: $0) }
    }

    nonisolated static func parentProcessIdentifier(of pid: pid_t) -> pid_t? {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return nil }
        return pid_t(info.pbi_ppid)
    }

    private nonisolated static func recordedMarkers(in folder: URL) -> [LocalLlamaServerMarker]? {
        guard let files = try? FileManager.default.contentsOfDirectory(
            at: folder, includingPropertiesForKeys: nil) else { return nil }
        return files
            .filter { $0.lastPathComponent.hasPrefix("llama-server-") && $0.lastPathComponent.hasSuffix(".pid.json") }
            .compactMap { try? Data(contentsOf: $0) }
            .compactMap { try? JSONDecoder().decode(LocalLlamaServerMarker.self, from: $0) }
    }

    private nonisolated static func terminate(_ pid: pid_t, startTime: UInt64) async -> Bool {
        func isRunning() -> Bool {
            SystemResourceSampler.processUsage(for: pid)?.startTime == startTime
        }
        guard isRunning() else { return true }
        kill(pid, SIGTERM)
        for _ in 0..<40 {
            if !isRunning() { return true }
            try? await Task.sleep(for: .milliseconds(50))
        }
        if isRunning() { kill(pid, SIGKILL) }
        for _ in 0..<20 {
            if !isRunning() { return true }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return !isRunning()
    }

    private nonisolated static func realPath(_ path: String) -> String? {
        guard let resolved = realpath(path, nil) else { return nil }
        defer { free(resolved) }
        return String(cString: resolved)
    }

    private nonisolated static func makeAuthenticationToken() -> String {
        (UUID().uuidString + UUID().uuidString)
            .replacingOccurrences(of: "-", with: "")
            .lowercased()
    }

    private struct ModelListPayload: Decodable {
        var models: [ListedModel]?
        var data: [ListedModel]?
    }

    private struct ListedModel: Decodable {
        var id: String?
        var name: String?
        var model: String?
    }

    private func installedBinary() throws -> URL {
        if let binaryProvider {
            return try binaryProvider()
        }
        guard let bundled = Bundle.main.resourceURL?
            .appendingPathComponent("llama-cpp", isDirectory: true),
              FileManager.default.fileExists(atPath: bundled.appendingPathComponent("llama-server").path)
        else { throw ServerError.binaryMissing }

        let installed = AppDirectories.localServerSupport
            .appendingPathComponent("llama-cpp", isDirectory: true)
        return try NativeRuntimeInstaller.install(
            bundled: bundled, root: installed, executables: ["llama-server"])
            .appendingPathComponent("llama-server")
    }
}

enum LocalRuntimeOwnershipPolicy {
    static func canClaim(marker: LocalLlamaServerMarker, ownerIsAlive: Bool,
                         liveOwnerStartTime: UInt64?, liveHelperStartTime: UInt64?) -> Bool {
        guard marker.ownerID != nil, let ownerPID = marker.ownerPID, ownerPID > 0,
              let ownerStart = marker.ownerStartTime,
              let helperStart = marker.processStartTime,
              liveHelperStartTime == helperStart else { return false }
        if ownerIsAlive {
            guard let liveOwnerStartTime else { return false }
            return liveOwnerStartTime != ownerStart
        }
        return true
    }
}

enum OrphanedLlamaServerPolicy {
    static func runtimeFolder(forExecutable path: String, under applicationSupport: URL) -> URL? {
        let root = applicationSupport.standardizedFileURL.path
        let executableURL = URL(fileURLWithPath: path).standardizedFileURL
        let executable = executableURL.path
        if executable.hasPrefix(root + "/") {
            let components = executable.dropFirst(root.count + 1).split(separator: "/").map(String.init)
            if components.count >= 3,
               isLokalBotRuntimeFolderName(components[0]),
               isSupportedRuntimeSubpath(components) {
                return applicationSupport.appendingPathComponent(components[0], isDirectory: true)
            }
        }
        if let bundleFolder = bundledInferdRuntimeFolderName(forExecutable: executableURL) {
            return applicationSupport.appendingPathComponent(bundleFolder, isDirectory: true)
        }
        return nil
    }

    static func isBundledInferd(executable path: String) -> Bool {
        bundledInferdRuntimeFolderName(
            forExecutable: URL(fileURLWithPath: path).standardizedFileURL) != nil
    }

    static func isLokalBotRuntimeFolderName(_ name: String) -> Bool {
        name == AppIdentifiers.appBundleID
            || name.hasPrefix(AppIdentifiers.appBundleID + ".")
    }

    private static func isSupportedRuntimeSubpath(_ components: [String]) -> Bool {
        guard let binary = components.last else { return false }
        if components[1] == "llama-cpp" && binary == "llama-server" {
            return true
        }
        if (components[1] == "lokalbot-inferd" || components[1] == "llama-cpp")
            && binary == "lokalbot-inferd" {
            return true
        }
        return false
    }

    private static func bundledInferdRuntimeFolderName(forExecutable executableURL: URL) -> String? {
        guard executableURL.lastPathComponent == "lokalbot-inferd" else { return nil }
        let helpersDir = executableURL.deletingLastPathComponent()
        guard helpersDir.lastPathComponent == "Helpers" else { return nil }
        let contentsDir = helpersDir.deletingLastPathComponent()
        guard contentsDir.lastPathComponent == "Contents" else { return nil }
        let appBundleURL = contentsDir.deletingLastPathComponent()
        guard appBundleURL.pathExtension == "app" else { return nil }
        let infoPlist = contentsDir.appendingPathComponent("Info.plist")
        if FileManager.default.fileExists(atPath: infoPlist.path) {
            guard let bundleID = Bundle(url: appBundleURL)?.bundleIdentifier,
                  isLokalBotRuntimeFolderName(bundleID) else { return nil }
            return bundleID
        }
        switch appBundleURL.lastPathComponent {
        case "LokalBot.app":
            return AppIdentifiers.appBundleID
        case "LokalBot Dev.app":
            return AppIdentifiers.appBundleID + ".dev"
        case "LokalBot UI Test Host.app":
            return AppIdentifiers.appBundleID + ".uitesthost"
        default:
            return nil
        }
    }

    static func markerShowsLiveOwner(_ marker: LocalLlamaServerMarker, helperStartTime: UInt64,
                                     ownerExists: Bool, liveOwnerStartTime: UInt64?) -> Bool {
        if let recorded = marker.processStartTime, recorded != helperStartTime { return false }
        guard let ownerPID = marker.ownerPID, ownerPID > 0, ownerExists else { return false }
        guard let recordedOwnerStart = marker.ownerStartTime,
              let liveOwnerStartTime else { return true }
        return recordedOwnerStart == liveOwnerStartTime
    }
}

private struct UncheckedSendable<Value>: @unchecked Sendable {
    let value: Value
}

final class LocalRuntimeOwnershipLock: @unchecked Sendable {
    private let lock = NSLock()
    private var descriptor: Int32
    private init(_ descriptor: Int32) { self.descriptor = descriptor }

    static func acquire(at path: URL) throws -> LocalRuntimeOwnershipLock {
        try FileManager.default.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
        let descriptor = open(path.path, O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard descriptor >= 0 else {
            throw LlamaServer.ServerError.failedToStart("could not establish exclusive local server ownership")
        }
        guard flock(descriptor, LOCK_EX | LOCK_NB) == 0 else {
            close(descriptor)
            throw LlamaServer.ServerError.failedToStart("another LokalBot instance owns this local server")
        }
        return LocalRuntimeOwnershipLock(descriptor)
    }

    func release() {
        let fd: Int32 = lock.withLock {
            let current = descriptor
            descriptor = -1
            return current
        }
        if fd >= 0 {
            flock(fd, LOCK_UN)
            close(fd)
        }
    }

    deinit { release() }
}

final class LlamaServerOutputTail: @unchecked Sendable {
    static let maximumLines = 12
    static let maximumLineCharacters = 300
    static let crashMarkers = ["ggml_assert", "ggml_metal", "out of memory", "insufficient memory",
                               "failed to allocate", "terminating", "abort", "segmentation fault"]

    private let lock = NSLock()
    private var pending = Data()
    private var kept: [String] = []
    private var keepsEveryLine = true
    private var finished = false

    func attach(to pipe: Pipe) {
        pipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard let self, !data.isEmpty else {
                handle.readabilityHandler = nil
                self?.finish()
                return
            }
            self.append(data)
        }
    }

    func serverIsReady() {
        lock.withLock { keepsEveryLine = false }
    }

    func append(_ data: Data) {
        lock.withLock {
            pending.append(data)
            while let newline = pending.firstIndex(of: UInt8(ascii: "\n")) {
                keep(String(decoding: pending[pending.startIndex..<newline], as: UTF8.self))
                pending.removeSubrange(pending.startIndex...newline)
            }
            if pending.count > 4 * Self.maximumLineCharacters {
                keep(String(decoding: pending, as: UTF8.self))
                pending.removeAll()
            }
        }
    }

    func finish() {
        lock.withLock {
            if !pending.isEmpty {
                keep(String(decoding: pending, as: UTF8.self))
                pending.removeAll()
            }
            finished = true
        }
    }

    var isReady: Bool { lock.withLock { !keepsEveryLine } }
    var isFinished: Bool { lock.withLock { finished } }
    var lines: [String] { lock.withLock { kept } }

    var reason: String? {
        let lines = self.lines
        return lines.first { line in
            ["error", "failed", "ggml_assert"].contains { line.localizedCaseInsensitiveContains($0) }
        } ?? lines.last
    }

    func settle() async {
        for _ in 0..<10 where !isFinished {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    private func keep(_ raw: String) {
        var line = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let prefix = line.range(of: #"^[0-9.]+ [A-Z] "#, options: .regularExpression) {
            line.removeSubrange(prefix)
        }
        guard !line.isEmpty else { return }
        if !keepsEveryLine {
            let lowered = line.lowercased()
            guard Self.crashMarkers.contains(where: lowered.contains),
                  !lowered.contains("last read") else { return }
        }
        kept.append(String(line.prefix(Self.maximumLineCharacters)))
        if kept.count > Self.maximumLines { kept.removeFirst(kept.count - Self.maximumLines) }
    }
}
