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
    @State private var ready = false
    @State private var hasFiles = false
    @State private var transcript = ""
    @State private var query = ""
    @State private var failure: String?
    @State private var language = "sr_latn"
    private let languages = [
        ("sr_latn", "Srpski (latinica)"), ("hr", "Hrvatski"), ("bs", "Bosanski"),
        ("cnr", "Crnogorski (Bosanski)"), ("sl", "Slovenščina"), ("mk", "Македонски"), ("bg", "Български")
    ]

    var body: some View {
        NavigationStack {
            List {
                Section {
                    if let recording {
                        Text(recording.title.isEmpty ? String(localized: "recording.noun", defaultValue: "Recording") : recording.title)
                            .font(.headline)
                        Picker("Spoken language", selection: $language) {
                            ForEach(languages, id: \.0) { code, name in
                                Text(verbatim: name).tag(code)
                            }
                        }
                        .disabled(work != nil)
                    } else {
                        Text(verbatim: languages.map(\.1).joined(separator: " · "))
                    }
                    controls
                    if let failure {
                        Text(failure).workspaceTextRole(.warning)
                    }
                } footer: {
                    Text("TinyASR downloads the South Slavic pack from Hugging Face. The transcript stays here until the recording is transferred or deleted.")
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
                if hasFiles && work == nil {
                    Section {
                        Button("Remove TinyASR", role: .destructive) { work = .remove }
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
            if !ready {
                Button("Download TinyASR (37 MiB)") { work = .download }
            } else if recording != nil {
                Button("Transcribe") { work = .transcribe }
            } else {
                Label { Text(verbatim: "TinyASR") } icon: { Image(systemName: "checkmark.circle") }
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func run() async {
        guard let work else { return }
        failure = nil
        let token = CancelToken()
        let file = recording?.filePath
        let code = language == "cnr" ? "bs" : language
        do {
            let directory = try CompanionStorage.directory().appendingPathComponent("recordings/TinyASR")
            let result = try await withTaskCancellationHandler {
                if work == .download {
                    try await SpeechDownload.install(in: directory, token: token)
                }
                try Task.checkCancellation()
                return try await Task.detached(priority: .userInitiated) {
                    let text: String?
                    if work == .transcribe, let file {
                        text = try transcribeOnDevice(directory: directory.path, recording: file, language: code, cancel: token)
                    } else {
                        if work == .remove { try removePhonePack(directory: directory.path) }
                        text = file.flatMap { phoneTranscript(recording: $0) }
                    }
                    let files = try? FileManager.default.contentsOfDirectory(atPath: directory.path)
                    return (phonePackReady(directory: directory.path), files?.isEmpty == false, text)
                }.value
            } onCancel: {
                token.cancel()
            }
            guard !Task.isCancelled else { return }
            ready = result.0
            hasFiles = result.1
            if work == .transcribe && result.2?.isEmpty == true {
                failure = String(localized: "No speech detected.")
            } else {
                transcript = result.2 ?? ""
                query = ""
            }
        } catch {
            guard !Task.isCancelled else { return }
            failure = String(localized: "Couldn’t finish. Try again.")
        }
        self.work = nil
    }
}

private enum SpeechDownload {
    static func install(in directory: URL, token: CancelToken) async throws {
        let session = URLSession(configuration: .ephemeral)
        var downloads: [URL] = []
        defer {
            session.invalidateAndCancel()
            for file in downloads { try? FileManager.default.removeItem(at: file) }
        }
        for source in phonePackSources() {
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
            try installPhonePack(directory: directory.path, downloads: paths, cancel: token)
        }.value
    }
}
