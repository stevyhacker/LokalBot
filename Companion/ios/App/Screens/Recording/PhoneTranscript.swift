import LokalBotCompanionKit
import LokalBotSync
import SwiftUI

struct PhoneTranscriptButton: View {
    var recording: RecordingItem?
    @State private var showing = false

    var body: some View {
        Button {
            showing = true
        } label: {
            Label("On-device transcription", systemImage: "waveform.badge.magnifyingglass")
                .font(LBTokens.Typography.secondary)
        }
        .buttonStyle(.borderless)
        .sheet(isPresented: $showing) {
            PhoneTranscript(recording: recording)
        }
    }
}

private enum SpeechTask: Equatable, Sendable {
    case load, download, remove, transcribe
}

private struct PhoneTranscript: View {
    let recording: RecordingItem?
    @Environment(\.dismiss) private var dismiss
    @State private var work: SpeechTask? = .load
    @State private var pack: PhonePackStatus?
    @State private var removing = false
    @State private var transcript = ""
    @State private var query = ""
    @State private var failure: String?
    @AppStorage("phoneSpeechLanguage") private var language = defaultPhoneLanguage(
        locale: Locale.preferredLanguages.first ?? "en"
    )

    var body: some View {
        NavigationStack {
            List {
                Section {
                    if let recording {
                        Text(recording.title.isEmpty ? String(localized: "recording.noun", defaultValue: "Recording") : recording.title)
                            .font(.headline)
                    }
                    if let pack {
                        NavigationLink {
                            SpeechLanguages(languages: pack.languages, selection: language) { code in
                                language = code
                                work = .load
                            }
                        } label: {
                            LabeledContent("Spoken language") {
                                Text(verbatim: pack.languages.first { $0.code == language }?.name ?? language)
                            }
                        }
                        .disabled(work != nil)
                        if pack.contents.count > 1 {
                            Text(verbatim: pack.contents.joined(separator: " · "))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }
                    controls
                    if let failure {
                        Text(failure).workspaceTextRole(.warning)
                    }
                } footer: {
                    Text("TinyASR downloads a language pack from Hugging Face. The transcript stays here until the recording is transferred or deleted.")
                }
                if !transcript.isEmpty {
                    Section("Transcript") {
                        TextField("Search transcript", text: $query)
                            .autocorrectionDisabled()
                        if query.isEmpty {
                            Text(verbatim: transcript).textSelection(.enabled)
                        } else {
                            let matches = transcript.components(separatedBy: .newlines)
                                .filter { $0.localizedStandardContains(query) }
                            if matches.isEmpty {
                                Text("No matches").foregroundStyle(.secondary)
                            } else {
                                Text(verbatim: matches.joined(separator: "\n")).textSelection(.enabled)
                            }
                        }
                    }
                }
                if let pack, pack.removable, work == nil {
                    Section {
                        Button("Remove language pack", role: .destructive) { removing = true }
                            .confirmationDialog("Remove language pack", isPresented: $removing) {
                                Button("Remove language pack", role: .destructive) { work = .remove }
                            } message: {
                                Text(verbatim: pack.contents.joined(separator: " · "))
                            }
                    }
                }
            }
            .navigationTitle("On-device transcription")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    if work != nil {
                        Button("Cancel") { dismiss() }
                    } else {
                        Button("Done") { dismiss() }
                    }
                }
            }
            .task(id: work) { await run() }
        }
    }

    @ViewBuilder private var controls: some View {
        switch work {
        case .download:
            ProgressView("Downloading…")
        case .transcribe:
            ProgressView("Transcribing…")
        case .load, .remove:
            ProgressView()
        case nil:
            if let pack {
                if !pack.sources.isEmpty {
                    let mib = Int(pack.downloadMib)
                    Button("Download TinyASR (\(mib) MiB)") { work = .download }
                } else if recording != nil {
                    Button("Transcribe") { work = .transcribe }
                } else {
                    Label("Downloaded", systemImage: "checkmark.circle")
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private func run() async {
        guard let work else { return }
        failure = nil
        let token = CancelToken()
        let file = recording?.filePath
        let code = language
        do {
            let directory = try CompanionStorage.directory().appendingPathComponent("recordings/TinyASR")
            let result = try await withTaskCancellationHandler {
                if work == .download, let pack {
                    try await SpeechDownload.install(pack.sources, in: directory, language: code, token: token)
                }
                try Task.checkCancellation()
                return try await Task.detached(priority: .userInitiated) {
                    let text: String?
                    if work == .transcribe, let file {
                        text = try transcribeOnDevice(directory: directory.path, recording: file, language: code, cancel: token)
                    } else {
                        if work == .remove { try removePhonePack(directory: directory.path, language: code) }
                        text = file.flatMap { phoneTranscript(recording: $0) }
                    }
                    return (try phonePackStatus(directory: directory.path, language: code), text)
                }.value
            } onCancel: {
                token.cancel()
            }
            guard !Task.isCancelled else { return }
            pack = result.0
            if work == .transcribe && result.1?.isEmpty == true {
                failure = String(localized: "No speech detected.")
            } else {
                transcript = result.1 ?? ""
                query = ""
            }
        } catch {
            guard !Task.isCancelled else { return }
            if let path = try? CompanionStorage.directory().appendingPathComponent("recordings/TinyASR").path {
                pack = await Task.detached { try? phonePackStatus(directory: path, language: code) }.value
            }
            failure = String(localized: "Couldn’t finish. Try again.")
        }
        self.work = nil
    }
}

private struct SpeechLanguages: View {
    let languages: [PhoneSpeechLanguage]
    let selection: String
    let choose: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""

    private var matches: [PhoneSpeechLanguage] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return languages.filter {
            query.isEmpty || $0.name.localizedStandardContains(query) ||
                $0.english.localizedStandardContains(query) || $0.code.localizedStandardContains(query)
        }
    }

    var body: some View {
        List(matches, id: \.code) { language in
            Button {
                choose(language.code)
                dismiss()
            } label: {
                HStack {
                    VStack(alignment: .leading) {
                        Text(verbatim: language.name)
                        if language.english != language.name {
                            Text(verbatim: language.english).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    if language.downloaded {
                        Text("Downloaded").font(.caption).foregroundStyle(.tint)
                    }
                    if selection == language.code {
                        Image(systemName: "checkmark").foregroundStyle(.tint).accessibilityHidden(true)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(selection == language.code ? .isSelected : [])
        }
        .overlay { if matches.isEmpty { Text("No matches").foregroundStyle(.secondary) } }
        .navigationTitle("Spoken language")
        .searchable(text: $search, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search languages")
    }
}

private enum SpeechDownload {
    static func install(_ sources: [PhonePackSource], in directory: URL, language: String, token: CancelToken) async throws {
        let session = URLSession(configuration: .ephemeral)
        var downloads: [URL] = []
        defer {
            session.invalidateAndCancel()
            for file in downloads { try? FileManager.default.removeItem(at: file) }
        }
        for source in sources {
            guard let url = URL(string: source.url) else { throw URLError(.badURL) }
            let (file, response) = try await session.download(from: url)
            downloads.append(file)
            guard (response as? HTTPURLResponse)?.statusCode == 200,
                  response.url?.scheme == "https",
                  try file.resourceValues(forKeys: [.fileSizeKey]).fileSize == Int(source.bytes)
            else { throw URLError(.badServerResponse) }
        }
        let paths = downloads.map(\.path)
        try Task.checkCancellation()
        try await Task.detached(priority: .userInitiated) {
            try installPhonePack(directory: directory.path, language: language, downloads: paths, cancel: token)
        }.value
    }
}
