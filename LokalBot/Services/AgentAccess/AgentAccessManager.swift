import Combine
import Foundation

@MainActor
final class AgentAccessManager: ObservableObject {
    @Published private(set) var isEnabled = false

    private let gate: AgentAccessGate
    private let storage: StorageManager
    private let settings: () -> AppSettings
    private let onError: (String) -> Void
    private let startEngine: ((AppSettings, StorageManager) async -> String?)?
    private let broker: InferenceBroker
    private var agentLease: InferenceLease?

    static let agentLeaseTTL: TimeInterval = 600

    private final class DirectoryWatcher: @unchecked Sendable {
        let source: DispatchSourceFileSystemObject

        init?(directory: URL, onChange: @escaping @MainActor () -> Void) {
            let descriptor = open(directory.path, O_EVTONLY)
            guard descriptor >= 0 else { return nil }
            let source = DispatchSource.makeFileSystemObjectSource(
                fileDescriptor: descriptor,
                eventMask: .write,
                queue: .main)
            source.setEventHandler {
                Task { @MainActor in onChange() }
            }
            source.setCancelHandler { close(descriptor) }
            source.resume()
            self.source = source
        }

        deinit {
            source.cancel()
        }
    }

    private struct CapabilityExpiry: Decodable {
        let expiresAt: Date
    }

    private var watcher: DirectoryWatcher?
    private var handlingWake = false

    init(
        storage: StorageManager,
        settings: @escaping () -> AppSettings,
        gate: AgentAccessGate = AgentAccessGate(),
        startEngine: ((AppSettings, StorageManager) async -> String?)? = nil,
        broker: InferenceBroker = .shared,
        onError: @escaping (String) -> Void = { _ in }
    ) {
        self.storage = storage
        self.settings = settings
        self.gate = gate
        self.startEngine = startEngine
        self.broker = broker
        self.onError = onError
    }

    func start() {
        isEnabled = gate.isEnabled
        startWatcher()
    }

    func setEnabled(_ enabled: Bool) {
        if enabled {
            do {
                try gate.enable()
            } catch {
                onError("Could not enable agent access: \(error.localizedDescription)")
                return
            }
            isEnabled = true
            startWatcher()
        } else {
            gate.disable()
            isEnabled = false
            if !hasActiveCapability() {
                releaseAgentLease()
            }
        }
    }

    private var canHandleWake: Bool {
        isEnabled || hasActiveCapability()
    }

    private func hasActiveCapability(now: Date = Date()) -> Bool {
        guard let files = try? FileManager.default.contentsOfDirectory(
            at: gate.capabilityDirectory,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]) else { return false }
        let decoder = JSONDecoder()
        for file in files {
            guard let data = try? Data(contentsOf: file),
                  let record = try? decoder.decode(CapabilityExpiry.self, from: data),
                  record.expiresAt > now else { continue }
            return true
        }
        return false
    }

    private func startWatcher() {
        guard watcher == nil else {
            handleControlDirectoryChange()
            return
        }
        try? PrivateFileWriter.ensurePrivateDirectory(at: gate.controlDirectory)
        watcher = DirectoryWatcher(directory: gate.controlDirectory) { [weak self] in
            self?.handleControlDirectoryChange()
        }
        handleControlDirectoryChange()
    }

    private func handleControlDirectoryChange() {
        guard !handlingWake, canHandleWake, gate.consumeWake() else { return }
        handlingWake = true
        Task { @MainActor in
            let failure: String?
            if let startEngine {
                failure = await startEngine(settings(), storage)
            } else {
                failure = await wakeMainLLM(settings: settings(), storage: storage)
            }
            guard canHandleWake else {
                releaseAgentLease()
                handlingWake = false
                return
            }
            if let failure {
                gate.writeWakeError(failure)
            } else {
                gate.clearWakeError()
            }
            handlingWake = false
            handleControlDirectoryChange()
        }
    }

    enum ResolvedBuiltInModel: Equatable {
        case model(URL)
        case failure(String)
    }

    static func resolveBuiltInModelURL(
        settings: AppSettings,
        storage: StorageManager
    ) async -> ResolvedBuiltInModel {
        switch ThinkExecution.agentResolution(settings: settings) {
        case .builtIn(let modelID):
            guard let entry = ModelCatalog.entry(
                id: modelID,
                custom: settings.customBuiltInModels)
                ?? ModelCatalog.entry(id: modelID) else {
                return .failure("The built-in model isn't downloaded. Open LokalBot → Settings → Models and download it, then ask again.")
            }
            guard let modelURL = await ModelDownloadManager.shared.verifiedExistingURL(
                entry, storage: storage) else {
                return .failure("The built-in model isn't downloaded. Open LokalBot → Settings → Models and download it, then ask again.")
            }
            return .model(modelURL)
        case .ready:
            return .failure("The Think model is set to an external server; ask_library answers with LokalBot's built-in engine. Pick a built-in model in LokalBot → Settings → Models.")
        case .chatGPTPlan:
            return .failure("The Think model is set to your ChatGPT plan; ask_library answers with LokalBot's built-in engine. Pick a built-in model in LokalBot → Settings → Models.")
        case .unsupported(let reason):
            return .failure(reason)
        }
    }

    func wakeMainLLM(settings: AppSettings, storage: StorageManager) async -> String? {
        switch await Self.resolveBuiltInModelURL(settings: settings, storage: storage) {
        case .failure(let reason):
            return reason
        case .model(let modelURL):
            return await acquireOrRenewAgentLease(modelURL: modelURL)
        }
    }

    func acquireOrRenewAgentLease(modelURL: URL) async -> String? {
        do {
            let fresh = try await broker.lease(.mainLLM, model: modelURL,
                                               priority: .agent,
                                               purpose: "ask_library",
                                               expiresAfter: Self.agentLeaseTTL)
            if let previous = agentLease {
                await broker.release(previous)
            }
            agentLease = fresh
            return nil
        } catch {
            return "LokalBot's model server failed to start: \(error.localizedDescription)"
        }
    }

    private func releaseAgentLease() {
        guard let lease = agentLease else { return }
        agentLease = nil
        let broker = self.broker
        Task { await broker.release(lease) }
    }
}
