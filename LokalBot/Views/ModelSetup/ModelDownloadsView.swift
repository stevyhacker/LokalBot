import SwiftUI

enum ModelDownloadRemoval: Identifiable {
    case text(ModelCatalog.Entry)
    case transcription(TranscriptionModelChoice)
    case speech

    var id: String {
        switch self {
        case .text(let entry): entry.id
        case .transcription(let choice): choice.id
        case .speech: "kokoro"
        }
    }

    func title(in settings: AppSettings) -> String {
        switch self {
        case .text(let entry): entry.displayName
        case .transcription(let choice):
            choice == .graniteSpeech ? settings.graniteSpeechModel.displayName : choice.displayName
        case .speech: "Kokoro 82M"
        }
    }

    func usageMessage(in settings: AppSettings) -> String {
        switch self {
        case .text(let entry):
            let uses = ModelSettingsPresentation.uses(of: entry.id, in: settings)
            return uses.isEmpty ? "You can download it again later."
                : "\(uses.joined(separator: ", ")) will need this model downloaded again."
        case .transcription(let choice):
            if choice == .funASRNano {
                return settings.appLanguage.localized("Only the saved folder selection is removed. Your model files stay on disk.")
            }
            return choice == settings.transcriptionModel
                ? "Transcription will need this model downloaded again." : "You can download it again later."
        case .speech:
            return "Read aloud will need this model downloaded again."
        }
    }

    @MainActor
    func perform(in app: AppState) {
        switch self {
        case .text(let entry):
            app.modelRoles.deleteGGUFModel(entry)
            var affected: Set<ModelRole> = []
            if app.settings.summarizerBackend == .builtIn, app.settings.builtInModelID == entry.id {
                affected.insert(.think)
            }
            if app.settings.cotypingBuiltInModelID == entry.id {
                affected.insert(.autocomplete)
            }
            app.modelChecks.invalidate(affected)
        case .transcription(let choice):
            if choice == .funASRNano { app.settings.funASRNanoModelDirectory = "" }
            app.modelRoles.deleteTranscriptionModel(choice)
            if app.settings.transcriptionModel == choice {
                app.modelChecks.invalidate([.transcribe])
            }
        case .speech:
            app.speechModelDownload.delete()
        }
    }
}

extension View {
    func modelRemovalAlert(
        app: AppState,
        removal: Binding<ModelDownloadRemoval?>,
        onRemoved: ((ModelDownloadRemoval) -> Void)? = nil
    ) -> some View {
        alert("Remove downloaded model?", isPresented: Binding(
            get: { removal.wrappedValue != nil },
            set: { if !$0 { removal.wrappedValue = nil } })) {
            Button("Remove download", role: .destructive) {
                guard let current = removal.wrappedValue else { return }
                current.perform(in: app)
                removal.wrappedValue = nil
                onRemoved?(current)
            }
            Button("Cancel", role: .cancel) { removal.wrappedValue = nil }
        } message: {
            if let current = removal.wrappedValue {
                Text("Remove the downloaded files for \(current.title(in: app.settings))? \(current.usageMessage(in: app.settings)) Your recordings and transcripts are kept.")
            }
        }
    }
}

struct ModelDownloadsView: View {
    @ObservedObject var app: AppState
    @ObservedObject private var roles: ModelRoles
    @ObservedObject private var setup: ModelSetupController
    @ObservedObject private var speech: ModelSpeechDownloadController
    @ObservedObject private var downloads = ModelDownloadManager.shared
    @State private var query = ""
    @State private var unusedOnly = false
    @State private var removal: ModelDownloadRemoval?

    init(app: AppState) {
        self.app = app
        roles = app.modelRoles
        setup = app.modelSetup
        speech = app.speechModelDownload
    }

    private var entries: [ModelCatalog.Entry] {
        let ids = Set((ModelCatalog.entries + app.settings.customBuiltInModels).map(\.id))
        return ids.compactMap { ModelCatalog.entry(id: $0, custom: app.settings.customBuiltInModels) }
            .filter { entry in
                let visible = ModelCatalog.hasAnyLocalFiles(for: entry, storage: app.storage)
                    || downloads.progress[entry.id] != nil || downloads.errors[entry.id] != nil
                return visible && matches(entry.displayName)
                    && (!unusedOnly || ModelSettingsPresentation.uses(of: entry.id, in: app.settings).isEmpty)
            }
            .sorted { $0.displayName.localizedStandardCompare($1.displayName) == .orderedAscending }
    }

    private var transcriptionChoices: [TranscriptionModelChoice] {
        TranscriptionModelChoice.allCases.filter { choice in
            !choice.isRemote
                && (!choice.isBuiltInSystem
                    || roles.transcriptionPreparations[choice.id] != nil
                    || roles.transcriptionErrors[choice.id] != nil)
                && (roles.downloadedTranscriptionModelIDs.contains(choice.id)
                    || roles.transcriptionPreparations[choice.id] != nil
                    || roles.transcriptionErrors[choice.id] != nil)
                && matches(choice.displayName)
                && (!unusedOnly || choice != app.settings.transcriptionModel)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Models on this Mac").font(.scaled(.headline))
                Text("Manage downloads and free up disk space. Each model shows the features that use it.")
                    .font(.scaled(.body)).settingsSecondary()
            }
            HStack(spacing: 14) {
                TextField("Find a downloaded model", text: $query).textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("models.downloads.search")
                Toggle("Only unused", isOn: $unusedOnly).toggleStyle(.checkbox).font(.scaled(.callout))
            }
            if !entries.isEmpty {
                sectionTitle("Text models")
                VStack(spacing: 0) {
                    ForEach(entries) { entry in
                        textRow(entry)
                        Divider()
                    }
                }
            }
            if !transcriptionChoices.isEmpty {
                sectionTitle("Transcribe")
                VStack(spacing: 0) {
                    ForEach(transcriptionChoices) { choice in
                        transcriptionRow(choice)
                        Divider()
                    }
                }
            }
            if !unusedOnly, matches("Kokoro Read aloud Speech"),
               speech.isDownloaded || speech.isPreparing || speech.error != nil {
                sectionTitle("Read aloud")
                speechRow
            }
            if !unusedOnly, matches("EmbeddingGemma Search by meaning") {
                HStack(spacing: 12) {
                    Image(systemName: "magnifyingglass").settingsModelIcon().frame(width: 24)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("EmbeddingGemma 2").font(.scaled(.body).weight(.medium))
                        Text("Search by meaning · Managed automatically")
                            .font(.scaled(.callout)).settingsSecondary()
                    }
                    Spacer()
                    Text(app.settings.semanticSearchEnabled ? "Search enabled" : "Search off")
                        .font(.scaled(.callout)).settingsSecondary()
                }
                .padding(.vertical, 12)
            }
            if entries.isEmpty && transcriptionChoices.isEmpty && unusedOnly {
                ContentUnavailableView("No unused models", systemImage: "checkmark.circle",
                                       description: Text("Models assigned to a feature are kept out of this list."))
            } else if !query.isEmpty, entries.isEmpty, transcriptionChoices.isEmpty,
                      !matches("Kokoro Read aloud Speech"), !matches("EmbeddingGemma Search by meaning") {
                ContentUnavailableView.search(text: query)
            }
        }
        .padding(18)
        .settingsPanel()
        .onAppear { speech.refresh() }
        .modelRemovalAlert(app: app, removal: $removal)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("models.downloads")
    }

    private func matches(_ text: String) -> Bool { query.isEmpty || text.localizedCaseInsensitiveContains(query) }

    private func sectionTitle(_ title: String) -> some View {
        Text(title).font(.scaled(.headline)).settingsSecondary()
    }

    private func textRow(_ entry: ModelCatalog.Entry) -> some View {
        let uses = ModelSettingsPresentation.uses(of: entry.id, in: app.settings)
        let available = ModelCatalog.hasAnyLocalFiles(for: entry, storage: app.storage)
        return HStack(alignment: .center, spacing: 12) {
            Image(systemName: "shippingbox").settingsModelIcon().frame(width: 24)
            VStack(alignment: .leading, spacing: 5) {
                Text(entry.displayName).font(.scaled(.body).weight(.medium))
                Text(ModelSettingsPresentation.sizeLabel(entry) + " · "
                     + (uses.isEmpty ? "Not assigned" : uses.joined(separator: ", ")))
                    .font(.scaled(.callout)).settingsSecondary()
                if let error = downloads.errors[entry.id] {
                    Text(error).font(.scaled(.callout)).foregroundStyle(.orange).textSelection(.enabled)
                }
            }
            Spacer(minLength: 8)
            if let progress = downloads.progress[entry.id] {
                VStack(alignment: .trailing, spacing: 4) {
                    ProgressView(value: progress).frame(width: 100)
                    Text(progress >= 1 ? "Verifying…" : "\(Int(progress * 100))%")
                        .font(.scaled(.subheadline)).settingsSecondary()
                }
                Button("Cancel") { downloads.cancel(entry) }
            } else if available {
                Button("Remove…") { removal = .text(entry) }
                    .disabled(setup.pending != nil)
                    .accessibilityIdentifier("models.downloads.remove.\(entry.id)")
            } else if ModelDownloadManager.sourceRefusal(for: entry) == nil {
                Button("Retry") { downloads.download(entry, storage: app.storage) }
            }
        }
        .padding(.vertical, 14)
    }

    private func transcriptionRow(_ choice: TranscriptionModelChoice) -> some View {
        let status = roles.transcriptionPreparations[choice.id].map {
            ModelRoleStatus.preparing(progress: $0.progress, label: $0.label)
        } ?? roles.transcriptionStatus(for: choice)
        return HStack(spacing: 12) {
            Image(systemName: "waveform").settingsModelIcon().frame(width: 24)
            VStack(alignment: .leading, spacing: 5) {
                Text(choice == .graniteSpeech ? app.settings.graniteSpeechModel.displayName : choice.displayName)
                    .font(.scaled(.body).weight(.medium))
                Text(([choice.sizeLabel] + [choice == app.settings.transcriptionModel ? "Used by Transcribe" : "Not assigned"])
                     .compactMap { $0 }.joined(separator: " · "))
                    .font(.scaled(.callout)).settingsSecondary()
                if let error = status.errorMessage {
                    Text(error).font(.scaled(.callout)).foregroundStyle(.orange)
                }
            }
            Spacer(minLength: 8)
            if status.isWorking {
                VStack(alignment: .trailing, spacing: 4) {
                    if let progress = status.progress { ProgressView(value: progress).frame(width: 100) }
                    Text(status.label).font(.scaled(.subheadline)).settingsSecondary()
                }
                Button("Cancel") { roles.cancelTranscriptionPreparation(choice) }
            } else if status.errorMessage != nil {
                Button("Retry") { roles.prepareTranscriptionModel(choice) }
            } else if !choice.isBuiltInSystem {
                Button("Remove…") { removal = .transcription(choice) }.disabled(setup.pending != nil)
            }
        }
        .padding(.vertical, 14)
    }

    private var speechRow: some View {
        HStack(spacing: 12) {
            Image(systemName: "speaker.wave.2").settingsModelIcon().frame(width: 24)
            VStack(alignment: .leading, spacing: 5) {
                Text("Kokoro 82M").font(.scaled(.body).weight(.medium))
                Text(speech.status ?? "Used by Read aloud").font(.scaled(.callout)).settingsSecondary()
                if let error = speech.error { Text(error).font(.scaled(.callout)).foregroundStyle(.orange) }
            }
            Spacer()
            if speech.isPreparing {
                if let progress = speech.progress { ProgressView(value: progress).frame(width: 100) }
                Button("Cancel") { speech.cancel() }
            } else if speech.isDownloaded {
                Button("Remove…") { removal = .speech }
            } else {
                Button("Retry") { speech.download() }
            }
        }
        .padding(.vertical, 12)
    }
}
