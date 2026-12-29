import SwiftUI
import AppKit

struct ModelPickerSheet: View {
    @ObservedObject var app: AppState
    @ObservedObject private var roles: ModelRoles
    @ObservedObject private var downloads = ModelDownloadManager.shared
    @ObservedObject private var setup: ModelSetupController
    @ObservedObject private var claudeModels = ClaudeCodeModelCatalog.shared
    @Environment(\.dismiss) private var dismiss
    let role: ModelPickerRole
    let openConnections: () -> Void
    let chatGPTAccount: ChatGPTPlanAccount

    @State private var selectedID: String
    @State private var backend: AppSettings.SummarizerBackend
    @State private var remoteModel: String
    @State private var ollamaModel: String
    @State private var chatGPTPlanModel: String
    @State private var claudePlanModel: String
    @State private var antigravityPlanModel: String
    @State private var geminiPlanModel: String
    @State private var chatGPTConsent: Bool
    @State private var claudeConsent: Bool
    @State private var antigravityConsent: Bool
    @State private var geminiConsent: Bool
    @State private var chatGPTReady = false
    @State private var claudeReady = false
    @State private var antigravityReady = false
    @State private var geminiReady = false
    @State private var funASRNanoDirectory: String
    @State private var folderError: String?
    @State private var granite: GraniteSpeechModelConfiguration
    @State private var remoteTranscriptionURL: String
    @State private var remoteTranscriptionModel: String
    @State private var remoteTranscriptionKey = ""
    @State private var remoteTranscriptionKeySaved: Bool
    @State private var remoteTranscriptionConsent: Bool
    @State private var lastLocalTranscriptionID: String
    @State private var cotypingDraft: CotypingServerDraft
    @State private var query = ""
    @State private var installedOnly = false
    @State private var showingAdvanced = false
    @State private var showingImport = false
    @State private var showingGranite = false
    @State private var showingTranscriptionOptions = false
    @State private var removal: ModelDownloadRemoval?

    init(app: AppState, role: ModelPickerRole, openConnections: @escaping () -> Void,
         chatGPTAccount: ChatGPTPlanAccount = .shared) {
        self.chatGPTAccount = chatGPTAccount
        self.app = app
        self.role = role
        self.openConnections = openConnections
        roles = app.modelRoles
        setup = app.modelSetup
        let settings = app.settings
        _selectedID = State(initialValue: Self.assignedID(for: role, in: settings))
        _backend = State(initialValue: settings.summarizerBackend)
        _remoteModel = State(initialValue: settings.openAIModel)
        _ollamaModel = State(initialValue: settings.ollamaModel)
        _chatGPTPlanModel = State(initialValue: settings.chatGPTPlanModel)
        _claudePlanModel = State(initialValue: settings.claudePlanModel)
        _antigravityPlanModel = State(initialValue: settings.antigravityPlanModel)
        _geminiPlanModel = State(initialValue: settings.geminiPlanModel)
        _chatGPTConsent = State(initialValue: SubscriptionPlan.chatGPT.isApproved(in: settings))
        _claudeConsent = State(initialValue: SubscriptionPlan.claude.isApproved(in: settings))
        _antigravityConsent = State(initialValue: SubscriptionPlan.antigravity.isApproved(in: settings))
        _geminiConsent = State(initialValue: SubscriptionPlan.gemini.isApproved(in: settings))
        _funASRNanoDirectory = State(initialValue: settings.funASRNanoModelDirectory)
        _granite = State(initialValue: settings.graniteSpeechModel)
        _remoteTranscriptionURL = State(initialValue: settings.remoteTranscriptionBaseURL)
        _remoteTranscriptionModel = State(initialValue: settings.remoteTranscriptionModel)
        _remoteTranscriptionKeySaved = State(initialValue: !settings.remoteTranscriptionAPIKey.isEmpty)
        _remoteTranscriptionConsent = State(initialValue: settings.remoteTranscription.origin
            .map { settings.approvedRemoteTranscriptionOrigins.contains($0) } ?? false)
        _lastLocalTranscriptionID = State(initialValue: settings.transcriptionModel.isRemote
            ? TranscriptionModelChoice.recommended.id : settings.transcriptionModel.id)
        _cotypingDraft = State(initialValue: CotypingServerDraft(settings: settings))
    }

    private static func assignedID(for role: ModelPickerRole, in settings: AppSettings) -> String {
        switch role {
        case .transcription: settings.transcriptionModel.id
        case .assistant: settings.builtInModelID
        case .autocomplete: settings.cotypingBuiltInModelID
        case .dictation: settings.dictationCompositionBuiltInModelID
        }
    }

    private var selection: Binding<String?> {
        Binding(get: { selectedID }, set: { if let value = $0 { selectedID = value } })
    }
    private var transcription: TranscriptionModelChoice {
        TranscriptionModelChoice(rawValue: selectedID) ?? app.settings.transcriptionModel
    }
    private var showsCatalog: Bool { role != .assistant || backend == .builtIn }
    private var catalogIsEmpty: Bool { role == .transcription ? transcriptionChoices.isEmpty : entries.isEmpty }
    private var selectedEntry: ModelCatalog.Entry? {
        ModelCatalog.entry(id: selectedID, custom: app.settings.customBuiltInModels)
    }

    private var clearsFunASRSelection: Bool {
        role == .transcription && transcription == .funASRNano
            && funASRNanoDirectory.isEmpty && !app.settings.funASRNanoModelDirectory.isEmpty
    }

    private var remoteTranscriptionDraft: RemoteTranscriptionConfiguration {
        var draft = RemoteTranscriptionConfiguration(
            baseURL: remoteTranscriptionURL.trimmingCharacters(in: .whitespacesAndNewlines),
            model: remoteTranscriptionModel.trimmingCharacters(in: .whitespacesAndNewlines),
            approvedOrigins: app.settings.approvedRemoteTranscriptionOrigins)
        if let origin = draft.origin {
            draft.approvedOrigins.removeAll { $0 == origin }
            if remoteTranscriptionConsent { draft.approvedOrigins.append(origin) }
        }
        return draft
    }

    private var editsRemoteTranscription: Bool { role == .transcription && transcription == .remoteServer }

    private var changesRemoteTranscriptionAccess: Bool {
        editsRemoteTranscription
            && (!remoteTranscriptionKey.isEmpty
                || remoteTranscriptionDraft.approvedOrigins != app.settings.approvedRemoteTranscriptionOrigins)
    }

    private var patch: ModelSelectionPatch {
        switch role {
        case .transcription:
            ModelSelectionPatch(
                transcription: clearsFunASRSelection ? nil : transcription,
                granite: transcription == .graniteSpeech ? granite : nil,
                funASRNanoDirectory: transcription == .funASRNano
                    || (funASRNanoDirectory.isEmpty && !app.settings.funASRNanoModelDirectory.isEmpty)
                    ? funASRNanoDirectory : nil,
                remoteTranscriptionBaseURL: transcription == .remoteServer ? remoteTranscriptionDraft.baseURL : nil,
                remoteTranscriptionModel: transcription == .remoteServer ? remoteTranscriptionDraft.model : nil)
        case .assistant:
            ModelSelectionPatch(
                backend: backend,
                assistantModelID: backend == .builtIn ? selectedID : nil,
                ollamaModel: backend == .ollama ? ollamaModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil,
                remoteModel: backend == .openAICompatible ? remoteModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil,
                chatGPTPlanModel: backend == .chatGPTPlan
                    ? chatGPTPlanModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil,
                claudePlanModel: backend == .claudePlan
                    ? claudePlanModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil,
                antigravityPlanModel: backend == .antigravityPlan
                    ? antigravityPlanModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil,
                geminiPlanModel: backend == .geminiPlan
                    ? geminiPlanModel.trimmingCharacters(in: .whitespacesAndNewlines) : nil)
        case .autocomplete: cotypingDraft.patch(onDeviceModelID: selectedID)
        case .dictation: ModelSelectionPatch(dictationModelID: selectedID)
        }
    }

    private var editsAutocompleteServer: Bool { role == .autocomplete && cotypingDraft.backend != .onDevice }

    private var changesAutocompleteAccess: Bool {
        editsAutocompleteServer
            && ((cotypingDraft.backend == .server && !cotypingDraft.apiKey.isEmpty)
                || cotypingDraft.approvedOrigins(in: app.settings) != app.settings.approvedRemoteAutocompleteOrigins)
    }

    private func applyAutocompleteAccess() {
        guard editsAutocompleteServer else { return }
        if cotypingDraft.backend == .server, !cotypingDraft.apiKey.isEmpty {
            app.settings.cotypingServerAPIKey = cotypingDraft.apiKey
        }
        let origins = cotypingDraft.approvedOrigins(in: app.settings)
        if origins != app.settings.approvedRemoteAutocompleteOrigins {
            app.settings.approvedRemoteAutocompleteOrigins = origins
        }
    }

    private var needsDownload: Bool {
        if role == .transcription {
            if transcription == .funASRNano || transcription == .remoteServer || transcription.isBuiltInSystem {
                return false
            }
            return !TranscriptionModelStore.isDownloaded(
                transcription,
                graniteConfiguration: granite,
                funASRNanoDirectory: funASRNanoDirectory,
                tinyASRLanguage: app.settings.transcriptionLanguage.code)
        }
        return patch.localModelIDs(in: app.settings).contains { id in
            guard let entry = ModelCatalog.entry(id: id, custom: app.settings.customBuiltInModels) else { return true }
            return ModelCatalog.localURL(for: entry, storage: app.storage) == nil
        }
    }

    private func isDownloaded(_ entry: ModelCatalog.Entry) -> Bool {
        ModelCatalog.localURL(for: entry, storage: app.storage) != nil
    }

    private func hasRemovableLocalFiles(_ entry: ModelCatalog.Entry) -> Bool {
        ModelCatalog.hasAnyLocalFiles(for: entry, storage: app.storage)
            && downloads.progress[entry.id] == nil
    }

    private func canRemoveTranscription(_ choice: TranscriptionModelChoice) -> Bool {
        guard !choice.isRemote, !choice.isBuiltInSystem, choice != .funASRNano else { return false }
        let downloaded = TranscriptionModelStore.isDownloaded(
            choice,
            graniteConfiguration: app.settings.graniteSpeechModel,
            funASRNanoDirectory: funASRNanoDirectory)
        return downloaded && !roles.transcriptionStatus(for: choice).isWorking
    }

    private var selectedRemovable: ModelDownloadRemoval? {
        if role == .transcription {
            guard transcriptionChoices.contains(transcription),
                  canRemoveTranscription(transcription) else { return nil }
            return .transcription(transcription)
        }
        guard let entry = selectedEntry,
              entries.contains(where: { $0.id == entry.id }),
              hasRemovableLocalFiles(entry) else { return nil }
        return .text(entry)
    }

    private func handleModelRemoved(_ removed: ModelDownloadRemoval) {
        guard selectedID == removed.id else { return }
        if role == .transcription {
            if !transcriptionChoices.contains(where: { $0.id == selectedID }) {
                selectedID = transcriptionChoices.first?.id ?? app.settings.transcriptionModel.id
            }
        } else if !entries.contains(where: { $0.id == selectedID }) {
            if role == .dictation, query.isEmpty {
                selectedID = ""
            } else {
                selectedID = entries.first?.id ?? Self.assignedID(for: role, in: app.settings)
            }
        }
    }

    private func downloadBlocker(_ entry: ModelCatalog.Entry) -> String? {
        ModelSettingsPresentation.downloadBlocker(for: entry, downloaded: isDownloaded(entry))
    }

    private var needsAppleSpeechPreparation: Bool {
        role == .transcription && transcription == .appleSpeech
            && !roles.downloadedTranscriptionModelIDs.contains(transcription.id)
    }

    private var selectedBlocker: String? {
        if clearsFunASRSelection || editsAutocompleteServer { return nil }
        if role == .transcription, transcription == .appleSpeech {
            return AppleSpeechAvailability.current().reason ?? (
                transcription.isLanguageSelectable(app.settings.transcriptionLanguage)
                    ? nil : transcription.languageSelectionMessage(for: app.settings.transcriptionLanguage))
        }
        if role == .transcription, transcription == .funASRNano {
            do { _ = try FunASRNanoModel.load(directory: funASRNanoDirectory) } catch { return error.localizedDescription }
            return nil
        }
        if editsRemoteTranscription {
            do { _ = try remoteTranscriptionDraft.validatedEndpoint() } catch { return error.localizedDescription }
            return nil
        }
        guard role != .transcription, let selectedEntry else { return nil }
        return downloadBlocker(selectedEntry)
    }

    private var canApply: Bool {
        guard setup.pending == nil, selectedBlocker == nil else { return false }
        if role == .assistant, let plan = SubscriptionPlan(backend: backend) {
            guard consent(for: plan).wrappedValue else { return false }
            switch plan {
            case .chatGPT:
                return chatGPTReady && !chatGPTPlanModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            case .claude: return claudeReady
            case .antigravity: return antigravityReady
            case .gemini: return geminiReady
            }
        }
        if role == .assistant, backend != .builtIn {
            let target = patch.applying(to: app.settings)
            if InferencePresentation(settings: target).isBlocked { return false }
            switch backend {
            case .openAICompatible: return !remoteModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            case .ollama: return !ollamaModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            case .appleIntelligence: return FoundationModelAvailability.current().isAvailable
            case .builtIn, .chatGPTPlan, .claudePlan, .antigravityPlan, .geminiPlan: return false
            }
        }
        if editsAutocompleteServer {
            if case .server = cotypingDraft.route(in: app.settings) { return true }
            return false
        }
        return role == .transcription || (role == .dictation && selectedID.isEmpty) || selectedEntry != nil
    }

    private var autocompleteServerName: String {
        guard case .server(let endpoint) = cotypingDraft.route(in: app.settings) else {
            return cotypingDraft.backend.title
        }
        return "\(endpoint.model) · \(endpoint.baseURL.host ?? endpoint.origin)"
    }

    private var selectedName: String {
        switch role {
        case .transcription:
            switch transcription {
            case .graniteSpeech: granite.displayName
            case .remoteServer: remoteTranscriptionDraft.displayName
            default: transcription.displayName
            }
        case .assistant: ModelSettingsPresentation.assistantName(patch.applying(to: app.settings))
        case .autocomplete: editsAutocompleteServer ? autocompleteServerName : selectedEntry?.displayName ?? selectedID
        case .dictation: selectedID.isEmpty ? "Think for dictation" : selectedEntry?.displayName ?? selectedID
        }
    }

    private var preferredHeight: CGFloat {
        let available = NSApp.keyWindow?.screen?.visibleFrame.height
            ?? NSScreen.main?.visibleFrame.height ?? 750
        return min(650, max(420, available - 100))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if role == .assistant {
                ModelSheetHeading(title: app.settings.appLanguage.localized("Choose the Think model"),
                                  subtitle: thinkSubtitle)
            } else {
                ModelSheetHeading(title: "\(role.title) model", subtitle: role.detail)
            }
            if role == .assistant {
                HStack(alignment: .top, spacing: 0) {
                    providerList.frame(width: 272)
                    Divider()
                    VStack(alignment: .leading, spacing: 0) {
                        if showsCatalog {
                            catalog
                            selectionDetails
                        } else {
                            ScrollView {
                                providerSelection
                                    .padding(.horizontal, 24).padding(.bottom, 16)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            } else if role == .transcription {
                HStack(alignment: .top, spacing: 0) {
                    transcriptionLocationList.frame(width: 228)
                    Divider()
                    VStack(alignment: .leading, spacing: 0) {
                        if transcription.isRemote {
                            ScrollView {
                                remoteTranscriptionSetup
                                    .padding(.horizontal, 24).padding(.bottom, 16)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        } else {
                            catalog
                            selectionDetails
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            } else if role == .autocomplete {
                HStack(alignment: .top, spacing: 0) {
                    autocompleteLocationList.frame(width: 228)
                    Divider()
                    VStack(alignment: .leading, spacing: 0) {
                        if editsAutocompleteServer {
                            ScrollView {
                                AutocompleteServerSetup(app: app, draft: $cotypingDraft)
                                    .padding(.horizontal, 24).padding(.bottom, 16)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        } else {
                            catalog
                            selectionDetails
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
            } else if showsCatalog {
                catalog
                selectionDetails
            }
            Divider()
            HStack(spacing: 14) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(clearsFunASRSelection
                         ? "Only the saved folder selection is removed. Your model files stay on disk."
                         : needsDownload ? "Your current model stays active while this downloads." : "The change takes effect when you choose Use model.")
                        .font(.scaled(.callout)).foregroundStyle(.secondary)
                    if role == .assistant, app.settings.dictationCompositionBuiltInModelID.isEmpty {
                        Text("Dictation composition will also use this model.")
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 0)
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("models.picker.cancel")
                Button(clearsFunASRSelection ? "Clear selection" : needsDownload ? "Download and use" : "Use model") {
                    approveSelectedPlan()
                    applyRemoteTranscriptionAccess()
                    applyAutocompleteAccess()
                    setup.apply(patch, title: selectedName)
                    dismiss()
                }
                .primaryActionButton()
                .keyboardShortcut(.defaultAction)
                .disabled(!canApply || (patch.matches(app.settings) && !needsDownload && !needsAppleSpeechPreparation && !approvesSelectedPlan
                                        && !changesRemoteTranscriptionAccess && !changesAutocompleteAccess))
                .accessibilityIdentifier("models.picker.apply")
            }
            .padding(20)
        }
        .frame(width: 720, height: preferredHeight)
        .controlSize(.regular)
        .sheet(isPresented: $showingImport) {
            ModelImportSheet { entry in
                app.settings.customBuiltInModels.removeAll { $0.id == entry.id }
                app.settings.customBuiltInModels.append(entry)
                selectedID = entry.id
                query = ""
                installedOnly = false
            }
        }
        .sheet(isPresented: $showingGranite) {
            GraniteSpeechModelPicker(selection: Binding(get: { granite }, set: {
                granite = $0
                selectedID = TranscriptionModelChoice.graniteSpeech.id
            }))
        }
        .sheet(isPresented: $showingTranscriptionOptions) { ModelTranscriptionOptionsSheet(app: app) }
        .modelRemovalAlert(app: app, removal: $removal) { removed in
            handleModelRemoved(removed)
        }
    }

    private var catalog: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                TextField("Search compatible models", text: $query)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("models.picker.search")
                Toggle("Downloaded only", isOn: $installedOnly).toggleStyle(.checkbox)
                    .font(.scaled(.callout))
            }
            .padding(.horizontal, 24).padding(.bottom, 12)
            List(selection: selection) {
                if role == .dictation, query.isEmpty {
                    ModelChoiceRow(title: "Use Think", detail: ModelSettingsPresentation.destination(app.settings),
                                   inUse: app.settings.dictationCompositionBuiltInModelID.isEmpty,
                                   available: true, progress: nil,
                                   language: app.settings.appLanguage)
                        .tag("")
                }
                if role == .transcription {
                    let appleAvailable = AppleSpeechAvailability.current().isAvailable
                    ForEach(transcriptionChoices) { choice in
                        let status = roles.transcriptionStatus(for: choice)
                        ModelChoiceRow(
                            title: choice == .graniteSpeech ? granite.displayName : choice.displayName,
                            detail: transcriptionSize(choice),
                            inUse: choice == app.settings.transcriptionModel,
                            available: choice == .appleSpeech ? appleAvailable : TranscriptionModelStore.isDownloaded(
                                choice,
                                graniteConfiguration: granite,
                                funASRNanoDirectory: funASRNanoDirectory,
                                tinyASRLanguage: app.settings.transcriptionLanguage.code),
                            progress: status.progress,
                            blocked: choice == .appleSpeech && !appleAvailable,
                            builtInSystem: choice.isBuiltInSystem,
                            unavailableText: "Unavailable",
                            language: app.settings.appLanguage)
                        .tag(choice.id)
                        .contextMenu {
                            if canRemoveTranscription(choice) {
                                Button("Remove download", role: .destructive) { removal = .transcription(choice) }
                                    .disabled(setup.pending != nil)
                            }
                        }
                    }
                } else {
                    ForEach(entries) { entry in
                        ModelChoiceRow(
                            title: entry.displayName,
                            detail: catalogDetail(entry),
                            inUse: ModelSettingsPresentation.uses(of: entry.id, in: app.settings).contains(role.title)
                                && (role != .autocomplete || app.settings.cotypingBackend == .onDevice),
                            available: isDownloaded(entry),
                            progress: downloads.progress[entry.id],
                            blocked: downloadBlocker(entry) != nil,
                            language: app.settings.appLanguage)
                        .tag(entry.id)
                        .contextMenu {
                            if hasRemovableLocalFiles(entry) {
                                Button("Remove download", role: .destructive) { removal = .text(entry) }
                                    .disabled(setup.pending != nil)
                            }
                        }
                    }
                }
            }
            .listStyle(.inset)
            .overlay {
                if catalogIsEmpty,
                   !(role == .dictation && query.isEmpty) {
                    ContentUnavailableView.search(text: query)
                }
            }
            .accessibilityIdentifier("models.picker.catalog")
        }
    }

    private var thinkSubtitle: String {
        let language = app.settings.appLanguage
        let job = language.localized("Think writes summaries and answers in Ask and Agent.")
        guard app.settings.dictationCompositionBuiltInModelID.isEmpty else { return job }
        return job + " " + language.localized("Dictation’s Compose uses it too.")
    }

    private func catalogDetail(_ entry: ModelCatalog.Entry) -> String {
        let size = ModelSettingsPresentation.sizeLabel(entry)
        guard role == .assistant, let memory = ModelSettingsPresentation.memoryNeed(entry) else {
            return size + " on disk"
        }
        return String(format: app.settings.appLanguage.localized("%@ on disk · needs about %@ of memory"),
                      size, memory)
    }

    private var entries: [ModelCatalog.Entry] {
        let downloadedIDs = Set(
            ModelCatalog.entries
                .filter { ModelCatalog.localURL(for: $0, storage: app.storage) != nil }
                .map(\.id))
        let kept = Set([Self.assignedID(for: role, in: app.settings), selectedID].filter { !$0.isEmpty })
        let all = role == .autocomplete
            ? ModelCatalog.keystrokeScaleEntries(
                custom: app.settings.customBuiltInModels,
                keepingIDs: kept,
                downloadedIDs: downloadedIDs)
            : ModelCatalog.mainLLMEntries(
                custom: app.settings.customBuiltInModels,
                keeping: kept,
                downloadedIDs: downloadedIDs)
        let filtered = all.filter { entry in
            (!installedOnly || ModelCatalog.localURL(for: entry, storage: app.storage) != nil)
                && (query.isEmpty || "\(entry.displayName) \(entry.id)".localizedCaseInsensitiveContains(query))
        }
        let downloaded = filtered.filter { ModelCatalog.localURL(for: $0, storage: app.storage) != nil }
        let notDownloaded = filtered.filter { ModelCatalog.localURL(for: $0, storage: app.storage) == nil }
        return downloaded + notDownloaded
    }

    private var transcriptionChoices: [TranscriptionModelChoice] {
        TranscriptionModelChoice.allCases.filter { choice in
            guard !choice.isRemote else { return false }
            let downloaded = TranscriptionModelStore.isDownloaded(
                choice,
                graniteConfiguration: granite,
                funASRNanoDirectory: funASRNanoDirectory,
                tinyASRLanguage: app.settings.transcriptionLanguage.code)
            return (!choice.isLegacy || downloaded || choice == app.settings.transcriptionModel || choice.id == selectedID)
                && (!installedOnly || downloaded)
                && (query.isEmpty || "\(choice.displayName) \(choice.blurb)".localizedCaseInsensitiveContains(query))
        }
    }

    private func transcriptionSize(_ choice: TranscriptionModelChoice) -> String {
        if choice == .appleSpeech { return app.settings.appLanguage.localized("Built into macOS") }
        if choice == .funASRNano { return app.settings.appLanguage.localized("Local model folder") }
        guard let bytes = ModelSettingsPresentation.estimatedTranscriptionBytes(
            choice,
            granite: granite,
            language: app.settings.transcriptionLanguage.code) else {
            return "Download size varies"
        }
        return "About " + ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file) + " download"
    }

    private var selectionDetails: some View {
        VStack(alignment: .leading, spacing: 9) {
            Text(role == .transcription ? app.settings.appLanguage.localized(transcription.blurb)
                 : selectedEntry?.blurb ?? "Uses the same model and processing destination as Think.")
                .font(.scaled(.body)).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if role == .transcription, transcription == .funASRNano { funASRFolderPicker }
            if role == .transcription, transcription == .appleSpeech, let blocker = selectedBlocker {
                Label(blocker, systemImage: "exclamationmark.triangle")
                    .font(.scaled(.callout)).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if needsAppleSpeechPreparation, selectedBlocker == nil {
                Text("macOS may download a language asset when you use Apple Speech.")
                    .font(.scaled(.callout)).foregroundStyle(.secondary)
            }
            if let entry = selectedEntry, role != .transcription {
                let fit = ModelFit.evaluate(modelSizeGB: entry.memorySizeGB, capability: HardwareCapabilityProbe.current())
                if let advisory = fit.advisory {
                    Label(advisory, systemImage: "memorychip").font(.scaled(.callout)).foregroundStyle(.orange)
                }
                if let blocker = selectedBlocker {
                    Label(role == .autocomplete
                          ? blocker + " Browse Hugging Face is under Advanced in the Think model picker."
                          : blocker,
                          systemImage: "exclamationmark.triangle")
                        .font(.scaled(.callout)).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let removal = ModelSettingsPresentation.customModelRemoval(
                    entry, in: app.settings, downloaded: isDownloaded(entry)) {
                    HStack(spacing: 10) {
                        Button("Remove from list") { removeCustomModel(entry) }
                            .disabled(removal != .allowed || setup.pending != nil
                                      || downloads.progress[entry.id] != nil)
                            .accessibilityIdentifier("models.picker.removeCustom")
                        if let reason = removal.reason {
                            Text(reason).font(.scaled(.callout)).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            HStack(spacing: 12) {
                Button { showingAdvanced.toggle() } label: {
                    HStack(spacing: 5) {
                        Image(systemName: showingAdvanced ? "chevron.down" : "chevron.right")
                            .font(.system(size: 9, weight: .semibold)).frame(width: 10)
                            .accessibilityHidden(true)
                        Text("Advanced")
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .font(.scaled(.callout))
                .accessibilityLabel("Advanced")
                .accessibilityValue(showingAdvanced ? "Expanded" : "Collapsed")
                .accessibilityIdentifier("models.picker.advanced")
                Spacer(minLength: 8)
                if let removable = selectedRemovable {
                    Button("Remove download", role: .destructive) { removal = removable }
                        .disabled(setup.pending != nil)
                        .accessibilityIdentifier("models.picker.removeDownload")
                }
            }
            if showingAdvanced { advancedOptions }
        }
        .padding(.horizontal, 24).padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var funASRFolderPicker: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Button("Choose model folder…") { chooseFunASRFolder() }
                    .accessibilityIdentifier("models.funasr.chooseFolder")
                if !funASRNanoDirectory.isEmpty {
                    Button("Clear selection") { funASRNanoDirectory = ""; folderError = nil }
                        .accessibilityIdentifier("models.funasr.clearFolder")
                }
                Link("Model format & downloads", destination: URL(string: "https://k2-fsa.github.io/sherpa/onnx/funasr-nano/pretrained.html")!)
            }
            if !funASRNanoDirectory.isEmpty {
                Text(verbatim: funASRNanoDirectory).textSelection(.enabled).lineLimit(2)
                    .accessibilityIdentifier("models.funasr.folder")
            }
            Text("Select the extracted sherpa-onnx model folder (int8, fp16, or fp32). The selected model stays in this folder and is never downloaded automatically.")
                .fixedSize(horizontal: false, vertical: true)
            if let error = folderError ?? selectedBlocker {
                Text(verbatim: error).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
        }
        .font(.scaled(.callout))
    }

    private func chooseFunASRFolder() {
        let panel = NSOpenPanel()
        panel.title = app.settings.appLanguage.localized("Choose Fun-ASR-Nano model folder")
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let directory = panel.url else { return }
        do {
            let model = try FunASRNanoModel.load(directory: directory.path)
            funASRNanoDirectory = model.directory.path
            folderError = nil
        } catch {
            folderError = error.localizedDescription
        }
    }

    private var remoteTranscriptionSetup: some View {
        let draft = remoteTranscriptionDraft
        return VStack(alignment: .leading, spacing: 20) {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 14) {
                GridRow(alignment: .firstTextBaseline) {
                    Text("Server URL").gridColumnAlignment(.trailing)
                    VStack(alignment: .leading, spacing: 4) {
                        TextField("https://api.openai.com/v1", text: $remoteTranscriptionURL)
                            .textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("models.remoteTranscription.url")
                        Text("Use the provider's /v1 URL, or end with /inference for whisper.cpp.")
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                }
                GridRow(alignment: .firstTextBaseline) {
                    Text("Model")
                    VStack(alignment: .leading, spacing: 4) {
                        TextField("whisper-1", text: $remoteTranscriptionModel)
                            .textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("models.remoteTranscription.model")
                        Text("Leave empty if the server runs one model.")
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                }
                GridRow(alignment: .firstTextBaseline) {
                    Text("API key")
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 8) {
                            SecureField(remoteTranscriptionKeySaved ? "Saved in Keychain" : "Optional",
                                        text: $remoteTranscriptionKey)
                                .textFieldStyle(.roundedBorder)
                                .accessibilityIdentifier("models.remoteTranscription.apiKey")
                            if remoteTranscriptionKeySaved {
                                Button("Forget") {
                                    app.settings.remoteTranscriptionAPIKey = ""
                                    remoteTranscriptionKeySaved = !app.settings.remoteTranscriptionAPIKey.isEmpty
                                    remoteTranscriptionKey = ""
                                    app.modelChecks.invalidate([.transcribe])
                                }
                                .accessibilityIdentifier("models.remoteTranscription.forgetKey")
                            }
                        }
                        if usesThinkKey {
                            Text("Uses your Think key for this server.")
                                .font(.scaled(.callout)).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .font(.scaled(.body))
            remoteTranscriptionAccess(draft)
            Button("Language & vocabulary…") { showingTranscriptionOptions = true }
                .font(.scaled(.callout))
                .accessibilityIdentifier("models.remoteTranscription.options")
        }
        .padding(.top, 16)
        .onChange(of: draft.origin) {
            remoteTranscriptionConsent = remoteTranscriptionDraft.origin
                .map { app.settings.approvedRemoteTranscriptionOrigins.contains($0) } ?? false
        }
    }

    private var usesThinkKey: Bool {
        guard !remoteTranscriptionKeySaved, remoteTranscriptionKey.isEmpty,
              let origin = remoteTranscriptionDraft.origin else { return false }
        let think = URL(string: app.settings.openAIBaseURL.trimmingCharacters(in: .whitespacesAndNewlines))
            .flatMap(InferenceEndpointPolicy.origin(for:))
        return origin == think
    }

    @ViewBuilder
    private func remoteTranscriptionAccess(_ draft: RemoteTranscriptionConfiguration) -> some View {
        if let endpoint = draft.endpoint, let origin = draft.origin {
            if InferenceEndpointPolicy.isLoopback(endpoint) {
                Label("Runs on this Mac. Audio stays here.", systemImage: "checkmark.shield.fill")
                    .font(.scaled(.callout)).foregroundStyle(.secondary)
            } else if endpoint.scheme?.lowercased() != "https"
                        && !InferenceEndpointPolicy.permitsUnencrypted(endpoint, allowsPrivateNetworkHTTP: true) {
                Label("Use HTTPS for a server outside your network or tailnet.", systemImage: "lock.slash.fill")
                    .font(.scaled(.callout)).foregroundStyle(.orange)
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    Toggle("Send audio to \(origin)", isOn: $remoteTranscriptionConsent)
                        .toggleStyle(.checkbox)
                        .font(.scaled(.body).weight(.medium))
                        .accessibilityIdentifier("models.remoteTranscription.consent")
                    Text("Meetings, dictation, and your vocabulary go to this server, including automatically after each meeting.")
                        .font(.scaled(.callout)).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if endpoint.scheme?.lowercased() != "https" {
                        Label("Unencrypted HTTP: use it only on your own network or tailnet.", systemImage: "lock.open")
                            .font(.scaled(.callout)).foregroundStyle(.orange)
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: Brand.Radius.row))
            }
        } else if draft.isConfigured {
            Label(RemoteTranscriptionError.invalidURL.localizedDescription, systemImage: "exclamationmark.triangle")
                .font(.scaled(.callout)).foregroundStyle(.orange)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func applyRemoteTranscriptionAccess() {
        guard editsRemoteTranscription else { return }
        let changedAccess = changesRemoteTranscriptionAccess
        app.settings.approvedRemoteTranscriptionOrigins = remoteTranscriptionDraft.approvedOrigins
        if !remoteTranscriptionKey.isEmpty {
            app.settings.remoteTranscriptionAPIKey = remoteTranscriptionKey
        }
        if changedAccess { app.modelChecks.invalidate([.transcribe]) }
    }

    private func removeCustomModel(_ entry: ModelCatalog.Entry) {
        app.settings.customBuiltInModels.removeAll { $0.id == entry.id }
        selectedID = Self.assignedID(for: role, in: app.settings)
    }

    private var advancedOptions: some View {
        VStack(alignment: .leading, spacing: 8) {
            if role == .transcription {
                HStack {
                    Button("Language & vocabulary…") { showingTranscriptionOptions = true }
                    Button("Custom Granite Speech…") { showingGranite = true }
                        .accessibilityIdentifier("models.granite.customize")
                }
            } else {
                if let entry = selectedEntry {
                    Text("Model ID: \(entry.id)").textSelection(.enabled)
                    Text(entry.fileName).textSelection(.enabled)
                    if entry.memorySizeGB.isFinite, entry.memorySizeGB > 0 {
                        Text(String(format: "Estimated memory: %.1f GB. Actual use varies with context and runtime.",
                                    entry.memorySizeGB * 1.3))
                    } else {
                        Text("Memory use varies with model size, context, and runtime.")
                    }
                }
                if role != .autocomplete {
                    Button("Browse Hugging Face…") { showingImport = true }
                }
            }
        }
        .font(.scaled(.callout)).foregroundStyle(.secondary).padding(.top, 8)
    }

    private enum ThinkProvider: String, CaseIterable, Identifiable {
        case onDevice, appleIntelligence, chatGPTPlan, claudePlan, antigravityPlan, geminiPlan, ollama, server

        var id: String { rawValue }

        init(_ backend: AppSettings.SummarizerBackend) {
            switch backend {
            case .builtIn: self = .onDevice
            case .appleIntelligence: self = .appleIntelligence
            case .chatGPTPlan: self = .chatGPTPlan
            case .claudePlan: self = .claudePlan
            case .antigravityPlan: self = .antigravityPlan
            case .geminiPlan: self = .geminiPlan
            case .ollama: self = .ollama
            case .openAICompatible: self = .server
            }
        }

        var backend: AppSettings.SummarizerBackend {
            switch self {
            case .onDevice: .builtIn
            case .appleIntelligence: .appleIntelligence
            case .chatGPTPlan: .chatGPTPlan
            case .claudePlan: .claudePlan
            case .antigravityPlan: .antigravityPlan
            case .geminiPlan: .geminiPlan
            case .ollama: .ollama
            case .server: .openAICompatible
            }
        }

        var title: String {
            switch self {
            case .onDevice: "A model on this Mac"
            case .appleIntelligence: "Built into macOS"
            case .chatGPTPlan: "ChatGPT plan"
            case .claudePlan: "Claude plan"
            case .antigravityPlan: "Antigravity plan"
            case .geminiPlan: "Gemini plan"
            case .ollama: "Ollama"
            case .server: "Another service or server"
            }
        }

        var detail: String {
            switch self {
            case .onDevice: "Downloads once, then runs here."
            case .appleIntelligence: "Apple Intelligence. Nothing to download."
            case .chatGPTPlan, .claudePlan, .antigravityPlan, .geminiPlan: "Sign in with a plan you already pay for."
            case .ollama: "A server you run, on this Mac or your network."
            case .server: "An address and key you enter."
            }
        }

        var icon: String {
            switch self {
            case .onDevice: "desktopcomputer"
            case .appleIntelligence: "apple.intelligence"
            case .chatGPTPlan: "bubble.left.and.bubble.right"
            case .claudePlan: "terminal"
            case .antigravityPlan: "sparkles"
            case .geminiPlan: "terminal"
            case .ollama: "server.rack"
            case .server: "network"
            }
        }
    }

    private func staysOnThisMac(_ provider: ThinkProvider) -> Bool {
        switch provider {
        case .onDevice, .appleIntelligence: return true
        case .chatGPTPlan, .claudePlan, .antigravityPlan, .geminiPlan: return false
        case .ollama, .server:
            if provider == .server, app.settings.summarizerBackend != .openAICompatible { return false }
            let address = provider == .ollama ? app.settings.ollamaBaseURL : app.settings.openAIBaseURL
            return URL(string: address.trimmingCharacters(in: .whitespacesAndNewlines))
                .map(InferenceEndpointPolicy.isLoopback) ?? false
        }
    }

    private var providerGroups: [(title: String, icon: String, providers: [ThinkProvider])] {
        [("On this Mac · private, works offline", "laptopcomputer", ThinkProvider.allCases.filter(staysOnThisMac)),
         ("Online · what Think reads is sent to the service", "globe",
          ThinkProvider.allCases.filter { !staysOnThisMac($0) })]
    }

    private var providerList: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                ForEach(providerGroups, id: \.title) { group in
                    VStack(alignment: .leading, spacing: 2) {
                        Label { Text(LocalizedStringKey(group.title)) } icon: { Image(systemName: group.icon) }
                            .font(.scaled(.caption).weight(.semibold))
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 10).padding(.bottom, 2)
                            .accessibilityAddTraits(.isHeader)
                        ForEach(group.providers) { provider in
                            providerRow(provider)
                        }
                    }
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 4)
        }
        .accessibilityIdentifier("models.picker.provider")
    }

    private func providerRow(_ provider: ThinkProvider) -> some View {
        locationRow(LocalizedStringKey(provider.title), detail: provider.detail, icon: provider.icon,
                    selected: ThinkProvider(backend) == provider,
                    inUse: provider.backend == app.settings.summarizerBackend,
                    identifier: "models.picker.provider.\(provider.rawValue)") {
            backend = provider.backend
        }
    }

    private var transcriptionLocationList: some View {
        VStack(alignment: .leading, spacing: 2) {
            locationRow("On this Mac", icon: "desktopcomputer",
                        selected: !transcription.isRemote,
                        inUse: !app.settings.transcriptionModel.isRemote,
                        identifier: "models.picker.transcription.local") {
                guard transcription.isRemote else { return }
                selectedID = lastLocalTranscriptionID
            }
            locationRow("Transcription server", icon: "network",
                        selected: transcription.isRemote,
                        inUse: app.settings.transcriptionModel.isRemote,
                        identifier: "models.picker.transcription.server") {
                guard !transcription.isRemote else { return }
                lastLocalTranscriptionID = selectedID
                selectedID = TranscriptionModelChoice.remoteServer.id
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 4)
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private var autocompleteLocationList: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(CotypingBackend.allCases) { location in
                locationRow(LocalizedStringKey(location.title), icon: location.icon,
                            selected: cotypingDraft.backend == location,
                            inUse: app.settings.cotypingBackend == location,
                            identifier: "models.picker.autocomplete.\(location.rawValue)") {
                    cotypingDraft.backend = location
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 4)
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private func locationRow(_ title: LocalizedStringKey, detail: String? = nil, icon: String, selected: Bool,
                             inUse: Bool, identifier: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: icon)
                    .frame(width: 20)
                    .foregroundStyle(selected ? AnyShapeStyle(Brand.teal) : AnyShapeStyle(.secondary))
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.scaled(.body).weight(selected ? .semibold : .regular))
                        .lineLimit(1)
                    if let detail {
                        Text(LocalizedStringKey(detail))
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 4)
                if inUse {
                    Image(systemName: "checkmark")
                        .font(.scaled(.caption).weight(.semibold))
                        .foregroundStyle(.secondary)
                        .accessibilityLabel("In use")
                        .help("In use")
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? Brand.tealFill.opacity(0.16) : Color.clear,
                        in: RoundedRectangle(cornerRadius: 7))
            .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }

    private func consent(for plan: SubscriptionPlan) -> Binding<Bool> {
        switch plan {
        case .chatGPT: $chatGPTConsent
        case .claude: $claudeConsent
        case .antigravity: $antigravityConsent
        case .gemini: $geminiConsent
        }
    }

    private func modelBinding(for plan: SubscriptionPlan) -> Binding<String> {
        switch plan {
        case .chatGPT: $chatGPTPlanModel
        case .claude: $claudePlanModel
        case .antigravity: $antigravityPlanModel
        case .gemini: $geminiPlanModel
        }
    }

    private func readyBinding(for plan: SubscriptionPlan) -> Binding<Bool> {
        switch plan {
        case .chatGPT: $chatGPTReady
        case .claude: $claudeReady
        case .antigravity: $antigravityReady
        case .gemini: $geminiReady
        }
    }

    private var approvesSelectedPlan: Bool {
        guard role == .assistant, let plan = SubscriptionPlan(backend: backend) else { return false }
        return consent(for: plan).wrappedValue && !plan.isApproved(in: app.settings)
    }

    private func approveSelectedPlan() {
        guard approvesSelectedPlan, let plan = SubscriptionPlan(backend: backend) else { return }
        app.settings.approvedRemoteInferenceOrigins.append(plan.consentKey)
    }

    private var planSelection: some View {
        let plan = SubscriptionPlan(backend: backend) ?? .chatGPT
        return VStack(alignment: .leading, spacing: 16) {
            SubscriptionPlanSetupView(
                app: app, plan: plan,
                model: modelBinding(for: plan),
                consent: consent(for: plan),
                ready: readyBinding(for: plan),
                chatGPTAccount: chatGPTAccount)
                .id(plan)
            Group {
                if plan == .chatGPT {
                    Text("Requests count toward your \(plan.title)'s usage, including Agent Mode tasks.")
                } else {
                    Text("Requests count toward your \(plan.title)'s usage. Agent Mode can't use this plan yet.")
                }
            }
            .font(.scaled(.callout)).foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.top, 4)
    }

    @ViewBuilder
    private var providerSelection: some View {
        if SubscriptionPlan(backend: backend) != nil {
            planSelection
        } else {
            serverSelection
        }
    }

    private var serverSelection: some View {
        VStack(alignment: .leading, spacing: 20) {
            if backend == .appleIntelligence {
                let availability = FoundationModelAvailability.current()
                Label("Apple Intelligence", systemImage: "apple.intelligence").font(.scaled(.headline))
                Text(availability.isAvailable ? "Available on this Mac. No model download is needed."
                     : availability.reason ?? "Apple Intelligence is unavailable.")
                    .font(.system(size: 14)).foregroundStyle(.secondary)
                if availability.isAvailable,
                   let languageWarning = FoundationModelAvailability.languageWarning(for: app.settings) {
                    Label(languageWarning, systemImage: "exclamationmark.triangle")
                        .font(.scaled(.body)).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                let target = patch.applying(to: app.settings)
                Label(ModelSettingsPresentation.destination(target), systemImage: InferencePresentation(settings: target).icon)
                    .font(.scaled(.body).weight(.semibold))
                    .settingsModelLocation(InferencePresentation(settings: target))
                VStack(alignment: .leading, spacing: 6) {
                    Text("Model ID").font(.scaled(.body).weight(.medium))
                    TextField("Provider model identifier", text: backend == .ollama ? $ollamaModel : $remoteModel)
                        .textFieldStyle(.roundedBorder).accessibilityIdentifier("models.picker.modelID")
                }
                Text(backend == .ollama ? app.settings.ollamaBaseURL : app.settings.openAIBaseURL)
                    .font(.scaled(.callout)).foregroundStyle(.secondary).textSelection(.enabled)
                if case .blocked(let reason) = InferencePresentation(settings: target) {
                    Label(reason, systemImage: "exclamationmark.triangle")
                        .font(.scaled(.body)).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(InferencePresentation(settings: target).detail(
                        local: "This provider runs on this Mac.",
                        remote: "Summaries, Ask, Agent, and inherited dictation composition can send approved context to this provider."))
                        .font(.scaled(.body)).foregroundStyle(.secondary)
                }
                Button("Manage connection…") { openConnections() }
                    .accessibilityIdentifier("models.picker.connections")
            }
        }
        .padding(.top, 12)
    }
}

private struct ModelChoiceRow: View {
    let title: String
    let detail: String
    let inUse: Bool
    let available: Bool
    let progress: Double?
    var blocked = false
    var builtInSystem = false
    var unavailableText = "Needs re-adding"
    let language: AppLanguage

    private var downloadStatus: String? {
        if !available && !blocked { return "Not downloaded" }
        guard !inUse else { return nil }
        if available { return builtInSystem ? "Available" : "Downloaded" }
        return unavailableText
    }

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 5) {
                Text(title).font(.scaled(.body).weight(.medium))
                Text(detail).font(.scaled(.callout)).foregroundStyle(.secondary)
            }
            Spacer()
            if let progress { ProgressView(value: progress).frame(width: 70) }
            VStack(alignment: .trailing, spacing: 2) {
                if inUse {
                    Text(language.localized("In use"))
                }
                if let downloadStatus {
                    Text(language.localized(downloadStatus))
                }
            }
            .font(.scaled(.callout))
            .foregroundStyle(blocked && !inUse ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

struct ModelSheetHeading: View {
    let title: String
    let subtitle: String
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.scaled(.largeTitle).bold())
            Text(subtitle).font(.scaled(.body)).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(24)
    }
}
