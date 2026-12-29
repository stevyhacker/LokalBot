import AppKit
import SwiftUI
import AVFoundation

struct ModelSpeechSettingsSheet: View {
    @ObservedObject var app: AppState
    @ObservedObject private var download: ModelSpeechDownloadController
    @Environment(\.dismiss) private var dismiss
    @State private var sampleTask: Task<Void, Never>?
    @State private var player: AVAudioPlayer?
    @State private var playing = false
    @State private var sampleError: String?
    @State private var generation = UUID()
    @State private var removal: ModelDownloadRemoval?

    init(app: AppState) {
        self.app = app
        download = app.speechModelDownload
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ModelSheetHeading(title: "Read aloud", subtitle: "Read summaries and answers using a voice on this Mac.")
            VStack(alignment: .leading, spacing: 20) {
                LabeledContent("Model") { Text("Kokoro 82M").foregroundStyle(.secondary) }
                Picker("Voice", selection: $app.settings.speechVoice) {
                    ForEach(KokoroVoice.allCases) { Text($0.displayName).tag($0) }
                }
                .accessibilityIdentifier("models.speech.voice")
                HStack(spacing: 12) {
                    Text("Speed").frame(width: 60, alignment: .leading)
                    Slider(value: $app.settings.speechSpeed,
                           in: AppSettings.minimumSpeechSpeed...AppSettings.maximumSpeechSpeed, step: 0.05)
                        .accessibilityLabel("Speech speed")
                    Text(String(format: "%.2g×", app.settings.speechSpeed)).monospacedDigit().frame(width: 42)
                }
                HStack {
                    if download.isDownloaded {
                        Button(playing ? "Stop sample" : "Play sample") {
                            if playing { stopSample() } else { playSample() }
                        }
                        .accessibilityIdentifier("models.speech.sample")
                        Spacer()
                        Button("Remove download", role: .destructive) {
                            stopSample()
                            removal = .speech
                        }
                        .accessibilityIdentifier("models.speech.removeDownload")
                    } else if download.isPreparing {
                        ProgressView().controlSize(.small)
                        Text(download.status ?? "Preparing voice…").foregroundStyle(.secondary)
                        Button("Cancel") { download.cancel() }
                    } else {
                        Button("Download voice model") { download.download() }
                            .primaryActionButton()
                    }
                }
                Text(download.isDownloaded ? "Downloaded. Voice synthesis runs locally."
                     : "Download once to use this voice offline.")
                    .font(.scaled(.callout)).foregroundStyle(.secondary)
                if let error = sampleError ?? download.error {
                    Label(error, systemImage: "exclamationmark.triangle")
                        .font(.scaled(.body)).foregroundStyle(.orange)
                }
            }
            .font(.scaled(.body)).padding(.horizontal, 24).padding(.bottom, 24)
            Divider()
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) }.padding(20)
        }
        .frame(width: 580)
        .onAppear { download.refresh() }
        .onDisappear { stopSample() }
        .modelRemovalAlert(app: app, removal: $removal)
    }

    private func playSample() {
        let token = UUID()
        generation = token
        playing = true
        sampleError = nil
        let voice = app.settings.speechVoice
        let speed = app.settings.speechSpeed
        sampleTask = Task {
            defer {
                if generation == token {
                    playing = false
                    player?.stop()
                    player = nil
                    sampleTask = nil
                }
            }
            do {
                let url = try await KokoroSpeechEngine.shared.synthesize(.init(
                    text: "Here is a sample of LokalBot's voice. Your summaries can be read aloud on this Mac.",
                    voice: voice, speed: speed, outputURL: nil))
                defer { try? FileManager.default.removeItem(at: url) }
                try Task.checkCancellation()
                guard generation == token else { return }
                let sample = try AVAudioPlayer(contentsOf: url)
                player = sample
                guard sample.play() else {
                    throw ModelDownloadManager.PreparationError.failed("Could not start audio playback.")
                }
                try await Task.sleep(for: .seconds(max(0.1, sample.duration)))
            } catch is CancellationError {
            } catch {
                if generation == token { sampleError = error.localizedDescription }
            }
        }
    }

    private func stopSample() {
        generation = UUID()
        sampleTask?.cancel()
        sampleTask = nil
        player?.stop()
        player = nil
        playing = false
    }
}

struct ModelTranscriptionOptionsSheet: View {
    @ObservedObject var app: AppState
    @ObservedObject var setup: ModelSetupController
    @Environment(\.dismiss) private var dismiss
    @State private var wisprPlan: WisprVocabularyImport.Plan?
    @State private var wisprStatus: LocalizedStringKey?

    init(app: AppState) {
        self.app = app
        setup = app.modelSetup
    }

    private var languageSelection: Binding<TranscriptionLanguage> {
        Binding(get: { app.settings.transcriptionLanguage }, set: { language in
            guard language != app.settings.transcriptionLanguage else { return }
            if app.settings.transcriptionModel == .appleSpeech {
                setup.apply(.init(transcription: .appleSpeech, language: language), title: "Apple Speech")
            } else if app.settings.transcriptionModel == .tinyASR,
                      !TinyASREngine.isDownloaded(language: language.code) {
                setup.apply(
                    .init(transcription: .tinyASR, language: language),
                    title: TranscriptionModelChoice.tinyASR.displayName)
            } else {
                app.settings.transcriptionLanguage = language
            }
        })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ModelSheetHeading(title: "Language & vocabulary", subtitle: "Options for the transcription model currently in use.")
            VStack(alignment: .leading, spacing: 18) {
                Text(app.settings.transcriptionModelDisplayName).font(.scaled(.body).weight(.semibold))
                Picker("Language", selection: languageSelection) {
                    ForEach(TranscriptionLanguage.allCases) { language in
                        Text(LocalizedStringKey(app.settings.transcriptionModel.languageDisplayName(for: language))).tag(language)
                            .selectionDisabled(!app.settings.transcriptionModel.isLanguageSelectable(language))
                    }
                }
                .disabled((app.settings.transcriptionModel == .appleSpeech
                           || app.settings.transcriptionModel == .tinyASR) && setup.pending != nil)
                .accessibilityIdentifier("settings.transcriptionLanguage")
                .settingTarget("settings.transcriptionLanguage", selected: app.focusedSettingID)
                if let message = app.settings.transcriptionModel.languageSelectionMessage(for: app.settings.transcriptionLanguage) {
                    Text(LocalizedStringKey(message))
                        .font(.scaled(.callout)).foregroundStyle(.secondary)
                        .accessibilityIdentifier("models.transcription.languageSupport")
                }
                if app.settings.transcriptionModel == .appleSpeech
                    || app.settings.transcriptionModel == .tinyASR {
                    ModelSetupFeedback(controller: setup, roles: app.modelRoles)
                }
                VStack(alignment: .leading, spacing: 7) {
                    Text("Names and vocabulary").font(.scaled(.body).weight(.medium))
                    TextField("Names, acronyms, and domain vocabulary", text: $app.settings.transcriptionPrompt, axis: .vertical)
                        .lineLimit(3...6).textFieldStyle(.roundedBorder)
                        .settingTarget("settings.transcriptionPrompt", selected: app.focusedSettingID)
                    Button("Import from Wispr Flow…") { chooseWisprDictionary() }
                        .confirmationDialog(
                            Text("Add \(wisprPlan?.terms.count ?? 0) words from Wispr Flow?"),
                            isPresented: Binding(get: { wisprPlan != nil }, set: { if !$0 { wisprPlan = nil } })
                        ) {
                            Button("Add words") {
                                if let plan = wisprPlan {
                                    app.settings.transcriptionPrompt = WisprVocabularyImport.vocabulary(
                                        app.settings.transcriptionPrompt, adding: plan.terms)
                                }
                                wisprPlan = nil
                            }
                        } message: {
                            Text("Snippets, deleted entries, everyday words, and words already listed are left out, and at most 40 words are added, most used first.")
                        }
                    if let wisprStatus {
                        Text(wisprStatus).font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                    Toggle("Add names LokalBot already knows", isOn: $app.settings.autoTranscriptionVocabulary)
                        .settingTarget("settings.autoTranscriptionVocabulary", selected: app.focusedSettingID)
                    Text("Calendar attendee names, names you applied in related meetings, and active project names are added on this Mac. Email addresses are never used.")
                        .font(.scaled(.callout)).foregroundStyle(.secondary)
                    if app.settings.transcriptionModel.isRemote {
                        Text("Your transcription server receives this vocabulary, including any added names, with the audio.")
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                    if !app.settings.transcriptionModel.acceptsVocabularyPrompt {
                        Text("\(app.settings.transcriptionModelDisplayName) ignores vocabulary. Whisper and Qwen3-ASR use it.")
                            .font(.scaled(.callout)).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.horizontal, 24).padding(.bottom, 24)
            Divider()
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) }.padding(20)
        }
        .frame(width: 600)
    }

    private func chooseWisprDictionary() {
        let panel = NSOpenPanel()
        panel.message = app.settings.appLanguage.localized("Choose Wispr Flow's flow.sqlite. LokalBot reads only its dictionary.")
        panel.prompt = app.settings.appLanguage.localized("Import")
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.directoryURL = WisprFlowLibrary.defaultFolder
        guard panel.runModal() == .OK, let picked = panel.url else { return }
        wisprStatus = nil
        Task {
            let entries = await Task.detached(priority: .userInitiated) {
                Result { try WisprFlowLibrary.dictionary(at: picked) }
            }.value
            switch entries {
            case .success(let entries):
                let plan = WisprVocabularyImport.plan(
                    entries, existing: app.settings.transcriptionPrompt,
                    isEverydayWord: WisprVocabularyImport.isEverydayEnglishWord)
                lokalbotLog("wispr vocabulary import planned words=\(plan.terms.count) snippets=\(plan.snippets) "
                    + "deleted=\(plan.deleted) listed=\(plan.alreadyListed) everyday=\(plan.everydayWords) "
                    + "unusable=\(plan.unusable) overLimit=\(plan.overLimit)")
                if plan.terms.isEmpty {
                    wisprStatus = "Wispr Flow's dictionary has no new words to add."
                } else {
                    wisprPlan = plan
                }
            case .failure:
                lokalbotLog("wispr vocabulary import couldn't read the database")
                wisprStatus = "Couldn't read Wispr Flow's dictionary."
            }
        }
    }
}

struct ModelSearchSettingsSheet: View {
    @ObservedObject var app: AppState
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ModelSheetHeading(title: "Search by meaning", subtitle: "Find related work even when the words are different.")
            VStack(alignment: .leading, spacing: 20) {
                Toggle("Enable search by meaning", isOn: $app.settings.semanticSearchEnabled)
                LabeledContent("Model") { Text("EmbeddingGemma 2 · On this Mac").foregroundStyle(.secondary) }
                Text("The model downloads when semantic search is first used. Meeting text and text captured from your screen are indexed locally.")
                Text("LokalBot manages this model and rebuilds the local index when it changes.")
                    .foregroundStyle(.secondary)
            }
            .font(.scaled(.body)).padding(.horizontal, 24).padding(.bottom, 24)
            Divider()
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) }.padding(20)
        }
        .frame(width: 580)
    }
}
