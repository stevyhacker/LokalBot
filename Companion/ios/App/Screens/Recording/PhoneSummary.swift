#if !DEBUG || canImport(LokalBotPhoneSummary)
import CryptoKit
import LokalBotCompanionKit
import LokalBotPhoneSummary
import SwiftUI

private struct DraftPassage: Sendable {
    let text: String
    let source: String
}

private enum SummaryModel {
    enum Failure: Error {
        case damaged, generation
    }

    static func file() throws -> URL {
        try CompanionStorage.directory().appendingPathComponent("Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf")
    }

    static func installed() -> Bool {
        guard let path = try? file().path else { return false }
        return FileManager.default.fileExists(atPath: path)
    }

    static func download() async throws {
        guard let url = URL(string: String(cString: lb_summary_url())) else { throw URLError(.badURL) }
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForResource = 3600
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }
        let (temp, response) = try await session.download(from: url)
        defer { try? FileManager.default.removeItem(at: temp) }
        guard (response as? HTTPURLResponse)?.statusCode == 200, response.url?.scheme == "https" else {
            throw URLError(.badServerResponse)
        }
        try verify(temp)
        try Task.checkCancellation()
        try FileManager.default.moveItem(at: temp, to: file())
    }

    static func verify(_ url: URL) throws {
        guard try url.resourceValues(forKeys: [.fileSizeKey]).fileSize == Int(lb_summary_size()) else {
            throw Failure.damaged
        }
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hash = SHA256()
        while let data = try handle.read(upToCount: 1 << 20), !data.isEmpty {
            try Task.checkCancellation()
            hash.update(data: data)
        }
        let digest = hash.finalize().map { String(format: "%02x", $0) }.joined()
        guard digest == String(cString: lb_summary_digest()) else { throw Failure.damaged }
    }

    static func generate(_ transcript: String, cleanup: Bool) throws -> [DraftPassage] {
        let url = try file()
        try verify(url)
        let draft = cleanup
            ? lb_cleanup_run(url.path, transcript, { Task.isCancelled ? 1 : 0 })
            : lb_summary_run(url.path, transcript, { Task.isCancelled ? 1 : 0 })
        guard let draft else {
            throw Failure.generation
        }
        defer { lb_draft_free(draft) }
        return (0..<lb_draft_count(draft)).map { index in
            DraftPassage(
                text: String(cString: lb_draft_text(draft, index)).trimmingCharacters(in: .whitespacesAndNewlines),
                source: String(cString: lb_draft_source(draft, index))
            )
        }
    }
}

struct PhoneSummary: View {
    let transcript: String
    var applyCleanup: ((String) -> Void)?
    @Environment(\.dismiss) private var dismiss
    @State private var installed = SummaryModel.installed()
    @State private var job: Job?
    @State private var draft: [DraftPassage] = []
    @State private var error: String?
    @State private var removing = false
    @State private var started = Date()
    @State private var elapsed = 0.0

    private enum Job: Sendable {
        case download, summarize, remove

        var title: LocalizedStringKey {
            switch self {
            case .download: "Downloading…"
            case .summarize: "Writing draft"
            case .remove: "Removing model"
            }
        }
    }

    var body: some View {
        List {
            Section {
                Text(verbatim: "Qwen3.5 2B · LokalBot v4").font(.headline)
                if let job {
                    HStack {
                        ProgressView()
                        Text(job.title)
                        Spacer()
                        Text(started, style: .timer).monospacedDigit()
                    }
                    Button("Cancel", role: .cancel) { self.job = nil }
                } else if !installed {
                    Text("Hugging Face and its download hosts see your IP address. Your text stays on this device.")
                    Button("Download model (1.29 GB)") { start(.download) }
                } else if transcript.isEmpty {
                    Label("Downloaded", systemImage: "checkmark.circle")
                } else if draft.isEmpty {
                    Button("Generate draft") { start(.summarize) }
                }
                if let error { Text(verbatim: error).foregroundStyle(.red) }
            } footer: {
                if applyCleanup != nil {
                    Text("Up to 768 tokens. Compare the edit with the original.")
                } else {
                    Text("Each section gets an English draft. Check names and dates. Closing this screen clears the draft.")
                }
            }
            if !draft.isEmpty {
                if let applyCleanup, let edit = draft.first?.text, !edit.isEmpty {
                    Button("Use edit") { applyCleanup(edit); dismiss() }
                }
                ForEach(draft.indices, id: \.self) { index in
                    Section {
                        Text(verbatim: draft[index].text).textSelection(.enabled)
                        DisclosureGroup {
                            Text(verbatim: draft[index].source).textSelection(.enabled)
                        } label: {
                            Text("View source passage")
                        }
                    } header: {
                        Text("Draft")
                        if draft.count > 1 {
                            Text(verbatim: "\(index + 1)/\(draft.count)")
                        }
                    }
                }
                let seconds = elapsed.formatted(.number.precision(.fractionLength(1)))
                Text("Generated on device in \(seconds) s")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            if job == nil, installed {
                Section {
                    Button(role: .destructive) { removing = true } label: {
                        Text(verbatim: String(localized: "Remove model") + " (1.29 GB)")
                    }
                    .confirmationDialog("Remove the model for summaries and cleanup?", isPresented: $removing, titleVisibility: .visible) {
                        Button("Remove model", role: .destructive) { start(.remove) }
                    }
                }
            }
        }
        .navigationTitle(applyCleanup == nil ? Text("Local summary") : Text("Clean up on device"))
        .task(id: job) { await perform() }
    }

    private func start(_ job: Job) {
        error = nil
        started = Date()
        self.job = job
    }

    private func perform() async {
        guard let job else { return }
        let text = transcript
        let cleanup = applyCleanup != nil
        let worker = Task.detached(priority: .userInitiated) { () throws -> [DraftPassage] in
            try Task.checkCancellation()
            switch job {
            case .download: try await SummaryModel.download()
            case .summarize: return try SummaryModel.generate(text, cleanup: cleanup)
            case .remove: try FileManager.default.removeItem(at: SummaryModel.file())
            }
            return []
        }
        do {
            let result = try await withTaskCancellationHandler { try await worker.value } onCancel: { worker.cancel() }
            guard !Task.isCancelled else { return }
            if job == .summarize {
                draft = result
                elapsed = Date().timeIntervalSince(started)
            }
        } catch SummaryModel.Failure.damaged {
            if !Task.isCancelled { error = String(localized: "Model verification failed. Remove any installed copy and download it again.") }
        } catch {
            if !Task.isCancelled { self.error = String(localized: "Check free space and memory, then try again.") }
        }
        installed = SummaryModel.installed()
        if !Task.isCancelled { self.job = nil }
    }
}
#endif
