import Combine
import Foundation

enum ModelRole: String, CaseIterable, Hashable, Sendable {
    case transcribe
    case think
    case autocomplete
}

enum ModelRoleStatus: Equatable, Sendable {
    case unavailable
    case downloading(progress: Double?)
    case preparing(progress: Double?, label: String)
    case ready
    case needsAttention(String)

    var isReady: Bool { self == .ready }

    var isWorking: Bool {
        switch self {
        case .downloading, .preparing: true
        case .unavailable, .ready, .needsAttention: false
        }
    }

    var progress: Double? {
        switch self {
        case .downloading(let progress), .preparing(let progress, _): progress
        case .unavailable, .ready, .needsAttention: nil
        }
    }

    var errorMessage: String? {
        if case .needsAttention(let message) = self { return message }
        return nil
    }

    var label: String {
        switch self {
        case .unavailable:
            "Download required"
        case .downloading(let progress):
            progress.map { "Downloading… \(Int($0 * 100))%" } ?? "Downloading…"
        case .preparing(_, let label):
            label
        case .ready:
            "Ready"
        case .needsAttention:
            "Needs attention"
        }
    }
}

struct ModelRolesSnapshot: Equatable, Sendable {
    var readiness: ModelReadinessSnapshot
    var statuses: [ModelRole: ModelRoleStatus]

    subscript(_ role: ModelRole) -> ModelRoleStatus {
        statuses[role] ?? .unavailable
    }

    var meetingReady: Bool { self[.transcribe].isReady && self[.think].isReady }
    var coreReady: Bool { ModelRole.allCases.allSatisfy { self[$0].isReady } }
    var headline: String { readiness.headline }
    var storageSummary: String { readiness.storageSummary }
    var activeDownloads: Int { readiness.activeDownloads }
    var failedDownloads: Int { readiness.failedDownloads }

    var detail: String {
        if meetingReady { return readiness.detail }
        if let working = ModelRole.allCases.lazy.map({ self[$0] }).first(where: \.isWorking) {
            return working.label
        }
        if ModelRole.allCases.contains(where: { self[$0].errorMessage != nil }) {
            return "A selected model needs attention before the stack is ready."
        }
        return readiness.detail
    }

    var primaryActionStatus: ModelRoleStatus {
        if coreReady { return .ready }
        if let error = ModelRole.allCases.lazy.compactMap({ self[$0].errorMessage }).first {
            return .needsAttention(error)
        }
        if let working = ModelRole.allCases.lazy.map({ self[$0] }).first(where: \.isWorking) {
            return working
        }
        return .unavailable
    }
}

@MainActor
final class ModelRoles: ObservableObject {
    struct TranscriptionPreparation: Equatable, Sendable {
        var progress: Double?
        var label: String
    }

    private struct TranscriptionConfiguration: Hashable {
        let id: String
        let granite: GraniteSpeechModelConfiguration?
        let funASRNanoDirectory: String?
        let remote: RemoteTranscriptionConfiguration?
        let appleSpeechLanguage: TranscriptionLanguage?
        let tinyASRLanguage: TranscriptionLanguage?

        init(_ choice: TranscriptionModelChoice, _ settings: AppSettings) {
            id = choice.id
            granite = choice == .graniteSpeech ? settings.graniteSpeechModel : nil
            funASRNanoDirectory = choice == .funASRNano ? settings.funASRNanoModelDirectory : nil
            remote = choice == .remoteServer ? settings.remoteTranscription : nil
            appleSpeechLanguage = choice == .appleSpeech ? settings.transcriptionLanguage : nil
            tinyASRLanguage = choice == .tinyASR ? settings.transcriptionLanguage : nil
        }
    }

    typealias PrepareTranscription = @MainActor (
        AppSettings,
        TranscriptionModelChoice,
        ModelPreparationProgressHandler?
    ) async throws -> Void
    typealias DownloadedTranscriptionModels = @MainActor (AppSettings) -> Set<String>

    @Published private(set) var downloadProgress: [String: Double]
    @Published private(set) var downloadErrors: [String: String]
    @Published private(set) var transcriptionPreparations: [String: TranscriptionPreparation] = [:]
    @Published private var preparationErrors: [TranscriptionConfiguration: String] = [:]
    @Published private(set) var revision = 0

    var transcriptionErrors: [String: String] {
        let current = settings()
        return Dictionary(uniqueKeysWithValues: TranscriptionModelChoice.allCases.compactMap { choice in
            preparationErrors[TranscriptionConfiguration(choice, current)].map { (choice.id, $0) }
        })
    }

    private let settings: () -> AppSettings
    private let storage: StorageManager
    private let downloads: ModelDownloadManager
    private let prepareTranscription: PrepareTranscription
    private let downloadedTranscriptionModels: DownloadedTranscriptionModels
    private let onReadinessChanged: () -> Void
    private var downloadObserver: AnyCancellable?
    private var preparationTask: (
        id: String,
        token: UUID,
        configuration: TranscriptionConfiguration,
        task: Task<String?, Never>
    )?
    private var storageInfo: (date: Date, storedBytes: Int64, availableBytes: Int64?)?
    @Published private var diskState = ModelReadinessSnapshot.DiskState()
    private var diskTask: Task<Void, Never>?
    private var diskGeneration = 0
    private let usesInjectedDiscovery: Bool

    init(
        settings: @escaping () -> AppSettings,
        storage: StorageManager,
        downloads: ModelDownloadManager? = nil,
        prepareTranscription: PrepareTranscription? = nil,
        downloadedTranscriptionModels: DownloadedTranscriptionModels? = nil,
        onReadinessChanged: @escaping () -> Void
    ) {
        let downloads = downloads ?? ModelDownloadManager.shared
        self.settings = settings
        self.storage = storage
        self.downloads = downloads
        self.downloadProgress = downloads.progress
        self.downloadErrors = downloads.errors
        usesInjectedDiscovery = downloadedTranscriptionModels != nil
        self.prepareTranscription = prepareTranscription ?? { settings, choice, progress in
            try await settings.transcriptionEngine(for: choice).prepare(progress: progress)
        }
        self.downloadedTranscriptionModels = downloadedTranscriptionModels ?? { settings in
            TranscriptionModelStore.downloadedChoices(
                graniteConfiguration: settings.graniteSpeechModel,
                funASRNanoDirectory: settings.funASRNanoModelDirectory,
                remoteTranscriptionReady: settings.remoteTranscription.isReady,
                tinyASRLanguage: settings.transcriptionLanguage.code)
        }
        self.onReadinessChanged = onReadinessChanged
        downloadObserver = downloads.$progress
            .combineLatest(downloads.$errors)
            .dropFirst()
            .sink { [weak self] progress, errors in
                guard let self else { return }
                let completedDownloads = !self.downloadProgress.isEmpty && progress.isEmpty
                let changed = Set(progress.keys) != Set(self.downloadProgress.keys)
                    || errors != self.downloadErrors
                self.downloadProgress = progress
                self.downloadErrors = errors
                if changed { self.revision &+= 1 }
                if completedDownloads {
                    self.refreshDiskState()
                    self.onReadinessChanged()
                }
            }
        refreshDiskState()
    }

    var readinessChanges: AnyPublisher<Void, Never> {
        Publishers.CombineLatest3(
            $transcriptionPreparations.map { Set($0.keys) },
            $preparationErrors,
            $revision)
            .map { ReadinessSignature(preparing: $0, preparationErrors: $1, revision: $2) }
            .removeDuplicates()
            .dropFirst()
            .map { _ in () }
            .eraseToAnyPublisher()
    }

    private struct ReadinessSignature: Equatable {
        var preparing: Set<String>
        var preparationErrors: [TranscriptionConfiguration: String]
        var revision: Int
    }

    var snapshot: ModelRolesSnapshot {
        let settings = settings()
        let downloadedTranscriptionModelIDs = downloadedTranscriptionModelIDs
        let cachedStorage = storageInfo.flatMap { Date().timeIntervalSince($0.date) < 30 ? ($0.storedBytes, $0.availableBytes) : nil }
        var readiness = ModelReadinessSnapshot.make(
            settings: settings,
            storage: storage,
            activeDownloads: downloadProgress.count,
            failedDownloads: downloadErrors.values.filter { !$0.isEmpty }.count,
            storageInfo: cachedStorage,
            diskState: usesInjectedDiscovery ? nil : diskState)
        if cachedStorage == nil { storageInfo = (Date(), readiness.storedBytes, readiness.availableBytes) }
        readiness.transcriptionReady = downloadedTranscriptionModelIDs.contains(
            settings.transcriptionModel.id)
        return ModelRolesSnapshot(
            readiness: readiness,
            statuses: [
                .transcribe: transcriptionStatus(
                    for: settings.transcriptionModel,
                    downloadedIDs: downloadedTranscriptionModelIDs),
                .think: ggufStatus(
                    ready: readiness.thinkReady,
                    id: settings.summarizerBackend == .builtIn
                        ? settings.builtInModelID : nil),
                .autocomplete: autocompleteStatus(settings: settings, ready: readiness.autocompleteReady),
            ])
    }

    var downloadedTranscriptionModelIDs: Set<String> {
        usesInjectedDiscovery ? downloadedTranscriptionModels(settings()) : diskState.downloadedTranscriptionIDs
    }

    var defaultUpgradeDiskAvailability: DefaultModelUpgradeOffer.DiskAvailability {
        DefaultModelUpgradeOffer.DiskAvailability(
            hasLegacyAutocompleteModel: diskState.hasLegacyAutocompleteModel,
            hasDefaultThinkModel: diskState.hasDefaultThinkModel,
            hasCompactThinkModel: diskState.hasCompactThinkModel,
            hasDefaultAutocompleteModel: diskState.hasDefaultAutocompleteModel,
            qwenASRUpgradeMissingBytes: diskState.qwenASRUpgradeMissingBytes)
    }

    private func refreshDiskState() {
        guard !usesInjectedDiscovery else { return }
        diskTask?.cancel()
        diskGeneration &+= 1
        let generation = diskGeneration, configuration = settings(), root = storage.rootURL
        diskState = .init()
        diskTask = Task { @MainActor [weak self] in
            let loaded = await ModelReadinessSnapshot.DiskState.load(settings: configuration, root: root)
            guard let self, !Task.isCancelled, generation == self.diskGeneration else { return }
            self.diskState = loaded
            self.revision &+= 1
            self.onReadinessChanged()
        }
    }

    var isPreparingTranscription: Bool { preparationTask != nil }

    func transcriptionStatus(for choice: TranscriptionModelChoice) -> ModelRoleStatus {
        transcriptionStatus(for: choice, downloadedIDs: downloadedTranscriptionModelIDs)
    }

    private func transcriptionStatus(
        for choice: TranscriptionModelChoice,
        downloadedIDs: Set<String>
    ) -> ModelRoleStatus {
        if preparationTask?.configuration == TranscriptionConfiguration(choice, settings()),
           let preparation = transcriptionPreparations[choice.id] {
            return .preparing(progress: preparation.progress, label: preparation.label)
        }
        if let error = transcriptionErrors[choice.id], !error.isEmpty {
            return .needsAttention(error)
        }
        return downloadedIDs.contains(choice.id) ? .ready : .unavailable
    }

    func settingsDidChange(from old: AppSettings, to new: AppSettings) {
        guard ModelReadinessSnapshot.processingReadinessChanged(from: old, to: new)
                || old.cotypingBuiltInModelID != new.cotypingBuiltInModelID
                || old.cotypingRouteFingerprint != new.cotypingRouteFingerprint else { return }
        let selectionChanged = old.transcriptionModel != new.transcriptionModel
        let funASRDirectoryChanged = old.funASRNanoModelDirectory != new.funASRNanoModelDirectory
        let graniteConfigurationChanged = old.graniteSpeechModel != new.graniteSpeechModel
        let changedAwayFromActiveSelection = selectionChanged
            && preparationTask?.id == old.transcriptionModel.id
            && preparationTask?.id != new.transcriptionModel.id
        let invalidatedActiveGranitePreparation = graniteConfigurationChanged
            && preparationTask?.id == TranscriptionModelChoice.graniteSpeech.id
        let invalidatedFunASR = funASRDirectoryChanged
            && preparationTask?.id == TranscriptionModelChoice.funASRNano.id
        let invalidatedAppleSpeech = old.transcriptionLanguage != new.transcriptionLanguage
            && preparationTask?.id == TranscriptionModelChoice.appleSpeech.id
        let invalidatedTinyASR = old.transcriptionLanguage != new.transcriptionLanguage
            && preparationTask?.id == TranscriptionModelChoice.tinyASR.id
        if changedAwayFromActiveSelection || invalidatedActiveGranitePreparation || invalidatedFunASR
            || invalidatedAppleSpeech || invalidatedTinyASR {
            cancelPreparation()
        }
        refreshDiskState()
        revision &+= 1
        onReadinessChanged()
    }

    func readinessDidChange() {
        refreshDiskState()
        storageInfo = nil
        revision &+= 1
        onReadinessChanged()
    }

    func startCoreModelDownloads(includeAutocomplete: Bool = false) {
        let settings = settings()
        var ids = includeAutocomplete && settings.cotypingBackend == .onDevice
            ? [settings.cotypingBuiltInModelID] : []
        if settings.summarizerBackend == .builtIn { ids.append(settings.builtInModelID) }
        for id in ids {
            guard let entry = ModelCatalog.entry(
                id: id,
                custom: settings.customBuiltInModels),
                ModelCatalog.localURL(for: entry, storage: storage) == nil else { continue }
            downloads.download(entry, storage: storage)
        }
        let selectedTranscriptionID = settings.transcriptionModel.id
        let transcriptionIsDownloaded = downloadedTranscriptionModels(settings)
            .contains(selectedTranscriptionID)
        let transcriptionHasError = transcriptionErrors[selectedTranscriptionID]
            .map { !$0.isEmpty } ?? false
        if transcriptionIsDownloaded && !transcriptionHasError {
            readinessDidChange()
        } else {
            prepareTranscriptionModel(settings.transcriptionModel)
        }
    }

    func cancelCoreModelDownloads() {
        let settings = settings()
        var ids = settings.cotypingBackend == .onDevice ? [settings.cotypingBuiltInModelID] : []
        if settings.summarizerBackend == .builtIn { ids.append(settings.builtInModelID) }
        for id in ids where downloadProgress[id] != nil { downloads.cancel(id: id) }
        cancelTranscriptionPreparation(settings.transcriptionModel)
    }

    func deleteGGUFModel(_ entry: ModelCatalog.Entry) {
        downloads.delete(entry, storage: storage)
        readinessDidChange()
    }

    func prepareTranscriptionModel(
        _ choice: TranscriptionModelChoice,
        configuration: AppSettings? = nil
    ) {
        guard preparationTask == nil else { return }
        let configuration = configuration ?? settings()
        let key = TranscriptionConfiguration(choice, configuration)
        let token = UUID()
        preparationErrors[key] = nil
        transcriptionPreparations[choice.id] = .init(
            progress: nil,
            label: "Preparing…")
        let task = Task<String?, Never> { [weak self] in
            guard let self else { return nil }
            let failure: String?
            do {
                let progressHandler: ModelPreparationProgressHandler = { [weak self] update in
                    guard let self,
                          self.preparationTask?.token == token else { return }
                    self.transcriptionPreparations[choice.id] = .init(
                        progress: update.fractionCompleted,
                        label: update.status)
                }
                try await self.prepareTranscription(configuration, choice, progressHandler)
                failure = nil
            } catch is CancellationError {
                failure = "Preparation was cancelled. Retry when you are ready."
            } catch {
                let displayName = choice == .graniteSpeech
                    ? configuration.graniteSpeechModel.displayName
                    : choice.displayName
                failure = "Could not prepare \(displayName): \(error.localizedDescription)"
            }
            guard self.preparationTask?.token == token else { return failure }
            self.preparationTask = nil
            self.transcriptionPreparations[choice.id] = nil
            self.preparationErrors[key] = failure
            self.readinessDidChange()
            return failure
        }
        preparationTask = (choice.id, token, key, task)
    }

    func ensureTranscriptionAvailable(
        _ choice: TranscriptionModelChoice,
        configuration: AppSettings
    ) async throws {
        let key = TranscriptionConfiguration(choice, configuration)
        if choice != .funASRNano && choice != .appleSpeech,
           downloadedTranscriptionModels(configuration).contains(choice.id),
           preparationErrors[key] == nil {
            return
        }
        if let preparationTask, preparationTask.configuration != key {
            throw ModelDownloadManager.PreparationError.failed(
                "Another transcription model is preparing. Wait for it to finish or cancel it in Downloaded.")
        }
        prepareTranscriptionModel(choice, configuration: configuration)
        if let preparationTask {
            let failure = await preparationTask.task.value
            guard !preparationTask.task.isCancelled else { throw CancellationError() }
            try Task.checkCancellation()
            if let failure { throw ModelDownloadManager.PreparationError.failed(failure) }
        }
        try Task.checkCancellation()
        if let error = preparationErrors[key] {
            throw ModelDownloadManager.PreparationError.failed(error)
        }
        guard choice == .appleSpeech || downloadedTranscriptionModels(configuration).contains(choice.id) else {
            throw ModelDownloadManager.PreparationError.failed(
                "The transcription model is not available yet. Retry its download.")
        }
    }

    func cancelTranscriptionPreparation(_ choice: TranscriptionModelChoice) {
        guard preparationTask?.id == choice.id else { return }
        cancelPreparation()
        readinessDidChange()
    }

    func deleteTranscriptionModel(_ choice: TranscriptionModelChoice) {
        if preparationTask?.id == choice.id { cancelPreparation() }
        switch choice {
        case .qwenASR17BLokalBotV5: Task { await QwenASREngine.accuracyLokalBotV5.shutdown() }
        case .qwenASR17BLokalBotV3: Task { await QwenASREngine.accuracyLokalBotV3.shutdown() }
        case .qwenASR17B: Task { await QwenASREngine.accuracy.shutdown() }
        case .qwenASR06BLokalBotV1: Task { await QwenASREngine.compactLokalBotV1.shutdown() }
        case .qwenASR06B: Task { await QwenASREngine.compact.shutdown() }
        case .graniteSpeech, .graniteSpeech5: Task { await GraniteSpeechEngine.shared.shutdown() }
        case .tinyASR: Task { await TinyASREngine.shared.shutdown() }
        default: break
        }
        do {
            try TranscriptionModelStore.delete(
                choice,
                graniteConfiguration: settings().graniteSpeechModel)
            preparationErrors[TranscriptionConfiguration(choice, settings())] = nil
            readinessDidChange()
        } catch {
            preparationErrors[TranscriptionConfiguration(choice, settings())] = error.localizedDescription
        }
    }

    private func autocompleteStatus(settings: AppSettings, ready: Bool) -> ModelRoleStatus {
        if case .unavailable(let reason) = settings.cotypingRoute(includingCredentials: false) {
            return .needsAttention(reason)
        }
        return ggufStatus(
            ready: ready,
            id: settings.cotypingBackend == .onDevice ? settings.cotypingBuiltInModelID : nil)
    }

    private func ggufStatus(ready: Bool, id: String?) -> ModelRoleStatus {
        if ready { return .ready }
        guard let id else { return .unavailable }
        if let progress = downloadProgress[id] { return .downloading(progress: progress) }
        if let error = downloadErrors[id], !error.isEmpty { return .needsAttention(error) }
        return .unavailable
    }

    private func cancelPreparation() {
        guard let preparationTask else { return }
        preparationTask.task.cancel()
        transcriptionPreparations[preparationTask.id] = nil
        self.preparationTask = nil
    }
}
