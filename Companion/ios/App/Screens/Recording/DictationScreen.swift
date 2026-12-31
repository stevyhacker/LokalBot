import AVFoundation
import LokalBotCompanionKit
import LokalBotSync
import SwiftUI
import UniformTypeIdentifiers

struct DictationButton: View {
    @Environment(RecordingModel.self) private var recording
    @State private var showing = false
    var initial = ""
    var insert: ((String) -> Void)?

    var body: some View {
        Button {
            showing = true
        } label: {
            Label("Dictate", systemImage: "waveform")
        }
        .disabled(recording.isActive)
        .sheet(isPresented: $showing) {
            DictationScreen(initial: initial, insert: insert)
        }
    }
}

private struct DictationScreen: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @Environment(RecordingModel.self) private var recording
    @Environment(\.openURL) private var openURL
    @State private var capture: DictationCapture
    @State private var setup: PhoneSpeechSetup?
    @State private var loading = true
    @State private var downloading = false
    @State private var vocabulary = ""
    @AppStorage("phoneSpeechLanguage") private var language = defaultPhoneLanguage(
        locale: Locale.preferredLanguages.first ?? "en"
    )
    @FocusState private var editing: Bool
    let insert: ((String) -> Void)?

    init(initial: String, insert: ((String) -> Void)?) {
        let capture = DictationCapture()
        capture.text = initial
        _capture = State(initialValue: capture)
        self.insert = insert
    }

    private var busy: Bool { capture.state != .idle || loading || downloading }
    private var hasText: Bool { !capture.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if let setup {
                        NavigationLink {
                            SpeechLanguages(languages: setup.languages, selection: setup.pack?.code) { code in
                                language = code
                            }
                        } label: {
                            LabeledContent("Spoken language") {
                                if let name = setup.languages.first(where: { $0.code == setup.pack?.code })?.name {
                                    Text(verbatim: name)
                                } else {
                                    Text("Choose language")
                                }
                            }
                        }
                        .disabled(busy)
                    }
                    TextField("Names and terms, separated by commas", text: $vocabulary)
                        .autocorrectionDisabled()
                        .disabled(busy)
                    controls
                    if capture.denied {
                        Text("The microphone is off for LokalBot").workspaceTextRole(.warning)
                        Button("Open settings") {
                            if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                        }
                    }
                    if let error = capture.error { Text(error).workspaceTextRole(.warning) }
                } footer: {
                    Text("TinyASR downloads from Hugging Face. Dictation runs on this device without saving audio.")
                }
                Section {
                    if capture.state == .idle {
                        TextEditor(text: $capture.text)
                            .focused($editing)
                            .frame(minHeight: 148)
                            .accessibilityLabel("Dictate")
                    } else {
                        Text(verbatim: [capture.text, capture.preview].filter { !$0.isEmpty }.joined(separator: " "))
                            .frame(maxWidth: .infinity, minHeight: 148, alignment: .topLeading)
                    }
                    if hasText && !busy {
                        if let insert {
                            Button("Use text") { insert(capture.text); dismiss() }
                        }
                        Button("Copy") {
                            UIPasteboard.general.setItems(
                                [[UTType.utf8PlainText.identifier: capture.text]], options: [.localOnly: true]
                            )
                        }
                        ShareLink(item: capture.text) { Text("Share") }
#if DEBUG && canImport(LokalBotPhoneSummary)
                        NavigationLink {
                            PhoneSummary(transcript: capture.text) { capture.text = $0 }
                        } label: {
                            Text(verbatim: "Clean up on device")
                        }
#endif
                    }
                }
            }
            .scrollDismissesKeyboard(.interactively)
            .navigationTitle("Dictate")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { capture.cancel(); dismiss() }
                }
                if editing {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { editing = false }
                    }
                }
            }
        }
        .task(id: language) { await prepare(download: false) }
        .task(id: downloading) { if downloading { await prepare(download: true) } }
        .onDisappear { capture.cancel() }
        .onChange(of: recording.isActive) { if recording.isActive { capture.interrupt() } }
        .onChange(of: scenePhase) {
            if scenePhase == .background || (scenePhase == .inactive && capture.state == .listening) {
                capture.interrupt()
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.interruptionNotification)) { _ in
            capture.interrupt()
        }
        .onReceive(NotificationCenter.default.publisher(for: .AVAudioEngineConfigurationChange)) { _ in
            if capture.state == .listening { capture.interrupt() }
        }
    }

    @ViewBuilder private var controls: some View {
        if loading {
            ProgressView()
        } else if downloading {
            ProgressView("Downloading…")
        } else if let pack = setup?.pack, !pack.sources.isEmpty {
            let mib = Int(pack.downloadMib)
            Button("Download TinyASR (\(mib) MiB)") { downloading = true }
        } else if let pack = setup?.pack {
            switch capture.state {
            case .idle:
                Button {
                    editing = false
                    do {
                        let directory = try CompanionStorage.directory().appendingPathComponent("recordings/TinyASR")
                        capture.start(directory: directory, language: pack.code, vocabulary: vocabulary)
                    } catch {
                        capture.error = String(localized: "Couldn’t finish. Try again.")
                    }
                } label: {
                    Label("Start dictation", systemImage: "mic.fill")
                }
                .disabled(recording.isActive || scenePhase != .active)
            case .starting: ProgressView("Starting…")
            case .listening:
                HStack {
                    Label("Listening…", systemImage: "waveform")
                    Spacer()
                    Button { capture.stop() } label: { Label("Stop", systemImage: "stop.circle.fill") }
                        .tint(LBTokens.Palette.recording)
                }
            case .finishing: ProgressView("Transcribing…")
            }
        } else if setup == nil {
            Button("Try again") { loading = true; Task { await prepare(download: false) } }
        }
    }

    private func prepare(download: Bool) async {
        let token = CancelToken()
        let code = language
        let pack = setup?.pack
        capture.error = nil
        loading = !download
        do {
            let directory = try CompanionStorage.directory().appendingPathComponent("recordings/TinyASR")
            setup = try await withTaskCancellationHandler {
                if download, let pack {
                    try await SpeechDownload.install(pack.sources, in: directory, language: pack.code, token: token)
                }
                let result = try await Task.detached(priority: .userInitiated) {
                    try phoneSpeechSetup(directory: directory.path, language: code, detectRecording: nil, cancel: token)
                }.value
                try Task.checkCancellation()
                return result
            } onCancel: { token.cancel() }
        } catch {
            guard !Task.isCancelled else { return }
            setup = nil
            capture.error = String(localized: "Couldn’t finish. Try again.")
        }
        loading = false
        downloading = false
    }
}
