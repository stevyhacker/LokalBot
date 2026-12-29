import Foundation

enum ModelsSettingsPage: String, CaseIterable, Identifiable {
    case active, downloaded, connections, other

    var id: String { rawValue }
    var title: String {
        switch self {
        case .active: "Models"
        case .downloaded: "Downloaded models"
        case .connections: "Online services"
        case .other: "Other models"
        }
    }
}

enum ModelPickerRole: String, Identifiable {
    case transcription, assistant, autocomplete, dictation

    var id: String { rawValue }
    var title: String {
        switch self {
        case .transcription: "Transcribe"
        case .assistant: "Think"
        case .autocomplete: "Autocomplete"
        case .dictation: "Dictation composition"
        }
    }
    var detail: String {
        switch self {
        case .transcription: "Turn meeting audio into text on this Mac or a server you choose."
        case .assistant: "Power summaries, Ask, and Agent."
        case .autocomplete: "Complete text as you type, on this Mac or a server you choose."
        case .dictation: "Compose and rewrite spoken requests before insertion."
        }
    }
}

enum ModelsSettingsSheet: String, Identifiable {
    case transcription, assistant, autocomplete, dictation, speech, search, presets, checks, transcriptionOptions
    var id: String { rawValue }
    var pickerRole: ModelPickerRole? { ModelPickerRole(rawValue: rawValue) }
}

struct ModelSelectionPatch: Equatable {
    var transcription: TranscriptionModelChoice?
    var granite: GraniteSpeechModelConfiguration?
    var funASRNanoDirectory: String?
    var remoteTranscriptionBaseURL: String?
    var remoteTranscriptionModel: String?
    var language: TranscriptionLanguage?
    var backend: AppSettings.SummarizerBackend?
    var assistantModelID: String?
    var ollamaModel: String?
    var remoteModel: String?
    var chatGPTPlanModel: String?
    var claudePlanModel: String?
    var antigravityPlanModel: String?
    var geminiPlanModel: String?
    var autocompleteModelID: String?
    var cotypingBackend: CotypingBackend?
    var cotypingServerBaseURL: String?
    var cotypingServerModel: String?
    var cotypingThinkServerModel: String?
    var cotypingServerRequestStyle: CotypingServerRequestStyle?
    var dictationModelID: String?

    var transcriptionToPrepare: TranscriptionModelChoice? {
        if let transcription { return transcription }
        if let funASRNanoDirectory, !funASRNanoDirectory.isEmpty { return .funASRNano }
        return nil
    }

    func applying(to settings: AppSettings) -> AppSettings {
        var next = settings
        if let transcription { next.transcriptionModel = transcription }
        if let granite { next.graniteSpeechModel = granite }
        if let funASRNanoDirectory { next.funASRNanoModelDirectory = funASRNanoDirectory }
        if let remoteTranscriptionBaseURL { next.remoteTranscriptionBaseURL = remoteTranscriptionBaseURL }
        if let remoteTranscriptionModel { next.remoteTranscriptionModel = remoteTranscriptionModel }
        if let language { next.transcriptionLanguage = language }
        if let backend { next.summarizerBackend = backend }
        if let assistantModelID { next.builtInModelID = assistantModelID }
        if let ollamaModel { next.ollamaModel = ollamaModel }
        if let remoteModel { next.openAIModel = remoteModel }
        if let chatGPTPlanModel { next.chatGPTPlanModel = chatGPTPlanModel }
        if let claudePlanModel { next.claudePlanModel = claudePlanModel }
        if let antigravityPlanModel { next.antigravityPlanModel = antigravityPlanModel }
        if let geminiPlanModel { next.geminiPlanModel = geminiPlanModel }
        if let autocompleteModelID { next.cotypingBuiltInModelID = autocompleteModelID }
        if let cotypingBackend { next.cotypingBackend = cotypingBackend }
        if let cotypingServerBaseURL { next.cotypingServerBaseURL = cotypingServerBaseURL }
        if let cotypingServerModel { next.cotypingServerModel = cotypingServerModel }
        if let cotypingThinkServerModel { next.cotypingThinkServerModel = cotypingThinkServerModel }
        if let cotypingServerRequestStyle { next.cotypingServerRequestStyle = cotypingServerRequestStyle }
        if let dictationModelID { next.dictationCompositionBuiltInModelID = dictationModelID }
        return next
    }

    func inverse(in settings: AppSettings) -> Self {
        Self(
            transcription: transcription.map { _ in settings.transcriptionModel },
            granite: granite.map { _ in settings.graniteSpeechModel },
            funASRNanoDirectory: funASRNanoDirectory.map { _ in settings.funASRNanoModelDirectory },
            remoteTranscriptionBaseURL: remoteTranscriptionBaseURL.map { _ in settings.remoteTranscriptionBaseURL },
            remoteTranscriptionModel: remoteTranscriptionModel.map { _ in settings.remoteTranscriptionModel },
            language: language.map { _ in settings.transcriptionLanguage },
            backend: backend.map { _ in settings.summarizerBackend },
            assistantModelID: assistantModelID.map { _ in settings.builtInModelID },
            ollamaModel: ollamaModel.map { _ in settings.ollamaModel },
            remoteModel: remoteModel.map { _ in settings.openAIModel },
            chatGPTPlanModel: chatGPTPlanModel.map { _ in settings.chatGPTPlanModel },
            claudePlanModel: claudePlanModel.map { _ in settings.claudePlanModel },
            antigravityPlanModel: antigravityPlanModel.map { _ in settings.antigravityPlanModel },
            geminiPlanModel: geminiPlanModel.map { _ in settings.geminiPlanModel },
            autocompleteModelID: autocompleteModelID.map { _ in settings.cotypingBuiltInModelID },
            cotypingBackend: cotypingBackend.map { _ in settings.cotypingBackend },
            cotypingServerBaseURL: cotypingServerBaseURL.map { _ in settings.cotypingServerBaseURL },
            cotypingServerModel: cotypingServerModel.map { _ in settings.cotypingServerModel },
            cotypingThinkServerModel: cotypingThinkServerModel.map { _ in settings.cotypingThinkServerModel },
            cotypingServerRequestStyle: cotypingServerRequestStyle.map { _ in settings.cotypingServerRequestStyle },
            dictationModelID: dictationModelID.map { _ in settings.dictationCompositionBuiltInModelID })
    }

    func matches(_ settings: AppSettings) -> Bool { inverse(in: settings) == self }

    func preparationContextMatches(_ latest: AppSettings, original: AppSettings) -> Bool {
        for id in localModelIDs(in: original) {
            guard ModelCatalog.entry(id: id, custom: original.customBuiltInModels)
                == ModelCatalog.entry(id: id, custom: latest.customBuiltInModels) else { return false }
        }
        let target = applying(to: original)
        if transcription == .appleSpeech || transcription == .tinyASR,
           original.transcriptionLanguage != latest.transcriptionLanguage { return false }
        if transcription == .graniteSpeech,
           original.graniteSpeechModel != latest.graniteSpeechModel { return false }
        if transcriptionToPrepare == .funASRNano,
           original.funASRNanoModelDirectory != latest.funASRNanoModelDirectory { return false }
        if backend != nil || remoteModel != nil || ollamaModel != nil {
            switch target.summarizerBackend {
            case .openAICompatible: return original.openAIBaseURL == latest.openAIBaseURL
            case .ollama: return original.ollamaBaseURL == latest.ollamaBaseURL
            case .builtIn, .appleIntelligence, .chatGPTPlan, .claudePlan, .antigravityPlan, .geminiPlan: break
            }
        }
        return true
    }

    func localModelIDs(in settings: AppSettings) -> [String] {
        let target = applying(to: settings)
        var ids: [String] = []
        if backend != nil || assistantModelID != nil, target.summarizerBackend == .builtIn {
            ids.append(target.builtInModelID)
        }
        if let autocompleteModelID { ids.append(autocompleteModelID) }
        if let dictationModelID, !dictationModelID.isEmpty { ids.append(dictationModelID) }
        return Array(Set(ids)).sorted()
    }
}

enum ModelStackPreset: String, CaseIterable, Identifiable {
    case recommended, lightweight
    var id: String { rawValue }
    var title: String { self == .recommended ? "Balanced local" : "Lightweight local" }
    var subtitle: String {
        self == .recommended
            ? "Balanced local models for everyday work."
            : "Smaller downloads and a lighter memory footprint."
    }
    var transcription: TranscriptionModelChoice {
        self == .recommended ? .recommended : .qwenASR06BLokalBotV1
    }
    var mainModelID: String {
        self == .recommended ? ModelCatalog.defaultSummarizationID : ModelCatalog.compactFallbackID
    }
    var autocompleteModelID: String {
        self == .recommended ? ModelCatalog.recommendedCotypingID : ModelCatalog.lightweightCotypingID
    }
    var modelSummary: String {
        func name(_ id: String) -> String { ModelCatalog.entry(id: id)?.displayName ?? id }
        return "Transcribe: \(transcription.displayName), Think: \(name(mainModelID)), "
            + "Autocomplete: \(name(autocompleteModelID))"
    }
    var patch: ModelSelectionPatch {
        ModelSelectionPatch(
            transcription: transcription,
            backend: .builtIn,
            assistantModelID: mainModelID,
            autocompleteModelID: autocompleteModelID,
            cotypingBackend: .onDevice)
    }
    static func matching(_ settings: AppSettings) -> Self? {
        allCases.first { $0.patch.matches(settings) }
    }

    static let minimumRecommendedMemoryBytes: UInt64 = 16 * 1_073_741_824

    static func defaultPreset(
        for capability: HardwareCapability = HardwareCapabilityProbe.current()
    ) -> Self {
        guard capability.physicalMemoryBytes >= minimumRecommendedMemoryBytes else {
            return .lightweight
        }
        let preset = ModelStackPreset.recommended
        let componentBytes = [preset.mainModelID, preset.autocompleteModelID]
            .compactMap { ModelCatalog.entry(id: $0)?.sizeBytes }
            + [preset.transcription.estimatedMemoryBytes]
        let peakConcurrentBytes = componentBytes.sorted().suffix(2).reduce(Int64(0), +)
        if ModelFit.evaluate(
            modelSizeGB: Double(peakConcurrentBytes) / 1_073_741_824,
            capability: capability
        ) == .comfortable {
            return .recommended
        }
        return .lightweight
    }
}

enum ModelSettingsPresentation {
    static func assistantName(_ settings: AppSettings) -> String {
        if settings.summarizerBackend == .openAICompatible {
            switch settings.openAIModel.lowercased() {
            case "z-ai/glm-5.3-flash": return "GLM 5.3 Flash"
            default: break
            }
        }
        return settings.thinkModelDisplayName
    }

    static func destination(_ settings: AppSettings) -> String {
        switch InferencePresentation(settings: settings) {
        case .onDevice: "On this Mac"
        case .remote(let host): remote(host)
        case .blocked: "Connection needs attention"
        }
    }

    static func transcriptionServerDestination(_ settings: AppSettings) -> String {
        switch settings.remoteTranscription.presentation {
        case .onDevice: "On this Mac · Local server"
        case .remote(let host): remote(host)
        case .blocked: "Connection needs attention"
        }
    }

    private static func remote(_ host: String) -> String {
        host == "openrouter.ai" ? "OpenRouter · Remote" : "\(host) · Remote"
    }

    static func setupLocation(_ settings: AppSettings) -> String {
        switch InferencePresentation(settings: settings) {
        case .onDevice: settings.transcriptionPresentation.isRemote ? "On-device + remote" : "On this Mac"
        case .remote: "On-device + remote"
        case .blocked: "Connection needs attention"
        }
    }

    static func dictationLabel(_ settings: AppSettings) -> String {
        let effective = settings.dictationCompositionTextEngineSettings
        if effective.dictationCompositionBuiltInModelID.isEmpty
            || ModelCatalog.entry(id: effective.dictationCompositionBuiltInModelID,
                                  custom: settings.customBuiltInModels) == nil {
            switch InferencePresentation(settings: effective) {
            case .onDevice: return "Uses Think · On this Mac"
            case .remote(let host): return "Uses Think · \(host == "openrouter.ai" ? "OpenRouter" : host)"
            case .blocked: return "Uses Think · Connection blocked"
            }
        }
        return assistantName(effective) + " · On this Mac"
    }

    static func uses(of entryID: String, in settings: AppSettings) -> [String] {
        var uses: [String] = []
        if settings.summarizerBackend == .builtIn, settings.builtInModelID == entryID { uses.append("Think") }
        if settings.cotypingBuiltInModelID == entryID { uses.append("Autocomplete") }
        let composition = settings.dictationCompositionTextEngineSettings
        if composition.summarizerBackend == .builtIn, composition.builtInModelID == entryID {
            uses.append("Dictation composition")
        }
        return uses
    }

    static func downloadBlocker(for entry: ModelCatalog.Entry, downloaded: Bool) -> String? {
        downloaded ? nil : ModelDownloadManager.sourceRefusal(for: entry)
    }

    enum CustomModelRemoval: Equatable {
        case allowed
        case assigned([String])
        case downloaded

        var reason: String? {
            switch self {
            case .allowed: nil
            case .assigned(let roles): "Assigned to \(roles.joined(separator: ", ")). Choose another model there first."
            case .downloaded: "Remove its download in Downloaded first."
            }
        }
    }

    static func customModelRemoval(_ entry: ModelCatalog.Entry, in settings: AppSettings,
                                   downloaded: Bool) -> CustomModelRemoval? {
        guard ModelCatalog.entry(id: entry.id) == nil,
              settings.customBuiltInModels.contains(where: { $0.id == entry.id }) else { return nil }
        var roles: [String] = []
        if settings.builtInModelID == entry.id { roles.append("Think") }
        if settings.cotypingBuiltInModelID == entry.id { roles.append("Autocomplete") }
        if settings.dictationCompositionBuiltInModelID == entry.id { roles.append("Dictation composition") }
        if !roles.isEmpty { return .assigned(roles) }
        return downloaded ? .downloaded : .allowed
    }

    static func estimatedTranscriptionBytes(
        _ choice: TranscriptionModelChoice,
        granite: GraniteSpeechModelConfiguration,
        language: String? = nil
    ) -> Int64? {
        switch choice {
        case .qwenASR17BLokalBotV5, .qwenASR17BLokalBotV3, .qwenASR17B: 2_520_000_000
        case .qwenASR06BLokalBotV1, .qwenASR06B: 1_020_000_000
        case .parakeetUltra: 630_000_000
        case .cohere2Nano: 509_944_000
        case .peelListen1: OnnxTranscriptionEngine.Model.peelListen1.pinnedFiles.reduce(Int64(0)) { $0 + $1.bytes }
        case .parakeetV2, .parakeetV3: 600_000_000
        case .whisperLarge: 1_600_000_000
        case .tinyASR:
            TinyASRCatalog.requiredFiles(for: language).reduce(Int64(0)) { $0 + $1.bytes }
        case .graniteSpeech:
            safeCombinedBytes(granite.model.sizeBytes, granite.projector.sizeBytes)
        case .graniteSpeech5:
            safeCombinedBytes(GraniteSpeechModelConfiguration.speech5.model.sizeBytes,
                              GraniteSpeechModelConfiguration.speech5.projector.sizeBytes)
        case .cohere, .senseVoice, .gigaamRussian, .funASRNano, .appleSpeech, .remoteServer: nil
        }
    }

    static func sizeLabel(_ entry: ModelCatalog.Entry) -> String {
        let estimate = entry.sizeGB * 1_000_000_000
        let estimatedBytes = estimate.isFinite && estimate > 0 && estimate < Double(Int64.max) ? Int64(estimate) : 0
        let bytes = entry.sizeBytes ?? estimatedBytes
        return bytes > 0 ? ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file) : "Size varies"
    }

    static func memoryNeed(_ entry: ModelCatalog.Entry) -> String? {
        guard entry.memorySizeGB.isFinite, entry.memorySizeGB > 0 else { return nil }
        let bytes = entry.memorySizeGB * 1.3 * 1_000_000_000
        guard bytes < Double(Int64.max) else { return nil }
        return ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }

    private static func safeCombinedBytes(_ first: Int64, _ second: Int64) -> Int64? {
        let total = first.addingReportingOverflow(second)
        return total.overflow || total.partialValue <= 0 ? nil : total.partialValue
    }
}

struct DefaultModelUpgradeOffer: Equatable {
    struct DiskAvailability: Equatable, Sendable {
        var hasLegacyAutocompleteModel = false
        var hasDefaultThinkModel = false
        var hasCompactThinkModel = false
        var hasDefaultAutocompleteModel = false
        var qwenASRUpgradeMissingBytes: [TranscriptionModelChoice: Int64] = [:]
    }

    struct Item: Equatable, Identifiable, Sendable {
        let role: ModelRole
        let token: String
        let targetName: String
        let downloadBytes: Int64

        var id: String { token }
    }

    let items: [Item]
    let patch: ModelSelectionPatch
    let losesShadowImageSupport: Bool

    var totalDownloadBytes: Int64 {
        items.reduce(Int64(0)) { $0 + max(0, $1.downloadBytes) }
    }

    var key: String {
        items.map(\.token).sorted().joined(separator: ",")
    }

    func roleSummary(_ localized: (String) -> String) -> String {
        items.map { localized($0.role.settingsTitle) }.joined(separator: ", ")
    }

    func targetSummary(_ localized: (String) -> String) -> String {
        items.map { "\(localized($0.role.settingsTitle)): \($0.targetName)" }.joined(separator: " · ")
    }

    static func dismissedTokens(from stored: String) -> Set<String> {
        Set(stored.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty })
    }

    static func mergedDismissalKey(existing: String, dismissing offer: Self) -> String {
        var tokens = dismissedTokens(from: existing)
        tokens.formUnion(offer.items.map(\.token))
        return tokens.sorted().joined(separator: ",")
    }

    static func current(settings: AppSettings, availability: DiskAvailability) -> Self? {
        let dismissed = dismissedTokens(from: settings.dismissedDefaultModelUpgradeKey)
        var items: [Item] = []
        var patch = ModelSelectionPatch()
        var losesShadowImageSupport = false

        if settings.transcriptionModel == .qwenASR17BLokalBotV3
            || settings.transcriptionModel == .qwenASR17B
            || settings.transcriptionModel == .qwenASR06B {
            let isAccuracy = settings.transcriptionModel == .qwenASR17BLokalBotV3
                || settings.transcriptionModel == .qwenASR17B
            let target: TranscriptionModelChoice = isAccuracy ? .qwenASR17BLokalBotV5 : .qwenASR06BLokalBotV1
            let token = "transcribe:\(target.id)"
            if !dismissed.contains(token) {
                let fallbackBytes = isAccuracy
                    ? QwenLlamaASR.accuracyLokalBotV5.totalBytes
                    : QwenLlamaASR.compactLokalBotV1.totalBytes
                let bytes = availability.qwenASRUpgradeMissingBytes[target] ?? fallbackBytes
                items.append(Item(role: .transcribe, token: token, targetName: target.displayName, downloadBytes: bytes))
                patch.transcription = target
            }
        }

        if settings.summarizerBackend == .builtIn {
            let thinkTarget: (id: String, installed: Bool)? = switch settings.builtInModelID {
            case ModelCatalog.previousDefaultSummarizationID:
                (ModelCatalog.defaultSummarizationID, availability.hasDefaultThinkModel)
            case ModelCatalog.previousCompactFallbackID:
                (ModelCatalog.compactFallbackID, availability.hasCompactThinkModel)
            default:
                nil
            }
            if let thinkTarget,
               let nextThink = ModelCatalog.entry(id: thinkTarget.id) {
                let token = "think:\(nextThink.id)"
                if !dismissed.contains(token) {
                    let bytes = thinkTarget.installed ? 0 : (nextThink.sizeBytes ?? 0)
                    items.append(Item(role: .think, token: token, targetName: nextThink.displayName, downloadBytes: bytes))
                    patch.backend = .builtIn
                    patch.assistantModelID = nextThink.id
                    losesShadowImageSupport = nextThink.visionProjector == nil
                        && ModelCatalog.entry(id: settings.builtInModelID)?.visionProjector != nil
                }
            }
        }

        if settings.cotypingBackend == .onDevice,
           settings.cotypingBuiltInModelID == ModelCatalog.previousQualityCotypingID
            || settings.cotypingBuiltInModelID == ModelCatalog.previousV4QualityCotypingID,
           settings.cotypingEnabled || availability.hasLegacyAutocompleteModel,
           let nextAutocomplete = ModelCatalog.entry(id: ModelCatalog.qualityCotypingID) {
            let token = "autocomplete:\(nextAutocomplete.id)"
            if !dismissed.contains(token) {
                let bytes = availability.hasDefaultAutocompleteModel ? 0 : (nextAutocomplete.sizeBytes ?? 0)
                items.append(Item(role: .autocomplete, token: token,
                                  targetName: nextAutocomplete.displayName, downloadBytes: bytes))
                patch.cotypingBackend = .onDevice
                patch.autocompleteModelID = nextAutocomplete.id
            }
        }

        guard !items.isEmpty else { return nil }
        return Self(items: items, patch: patch, losesShadowImageSupport: losesShadowImageSupport)
    }
}
