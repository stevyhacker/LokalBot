import AVFoundation
import Darwin
import FluidAudio
import Foundation

actor OnnxTranscriptionEngine: TranscriptionEngine {

    struct PinnedFile: Sendable, Equatable {
        let name: String
        let bytes: Int64
        let sha256: String
    }

    enum Model: Sendable {
        case peelListen1
        case senseVoice
        case gigaamRussian

        var choice: TranscriptionModelChoice {
            switch self {
            case .peelListen1: .peelListen1
            case .senseVoice: .senseVoice
            case .gigaamRussian: .gigaamRussian
            }
        }

        var displayName: String {
            switch self {
            case .peelListen1: choice.displayName
            case .senseVoice: "SenseVoice (ONNX)"
            case .gigaamRussian: "GigaAM Russian (ONNX)"
            }
        }
        var folderName: String {
            switch self {
            case .peelListen1: "peel-listen-1"
            case .senseVoice: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09"
            case .gigaamRussian: "sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16"
            }
        }
        var repository: String {
            switch self {
            case .peelListen1: "BananaPeelLabs/\(folderName)"
            case .senseVoice: "csukuangfj/\(folderName)"
            case .gigaamRussian: "csukuangfj/\(folderName)"
            }
        }
        var revision: String {
            switch self {
            case .peelListen1: "53107e98fa259856a11193e615781767f2d0a968"
            case .senseVoice: "355f4d4884d8afd08aef04b9007a8556d7b463b2"
            case .gigaamRussian: "32a4c7cc81809bd132e2d935ab99e9e6ab47fbec"
            }
        }
        var pinnedFiles: [PinnedFile] {
            switch self {
            case .peelListen1:
                [
                    PinnedFile(name: "71mb/encoder.int8.onnx", bytes: 69_150_050,
                               sha256: "1d4aebf88769c32a29b0c57a27b66cb6e857b2816a42543f44715a92bb903299"),
                    PinnedFile(name: "71mb/decoder.int8.onnx", bytes: 1_317_934,
                               sha256: "f563130651337cc46c051b1610feca10c546efe0831d4a9e4add25b896543baa"),
                    PinnedFile(name: "71mb/joiner.int8.onnx", bytes: 261_395,
                               sha256: "7aa80a0f34fc9892ced0786ca352e479462386dba265788535a198fa718b2cb7"),
                    PinnedFile(name: "71mb/tokens.txt", bytes: 5_180,
                               sha256: "a238b7a0fa67aa6be998ca13dd129d69c50639970583e32232dd149e5448210a"),
                ]
            case .senseVoice:
                [
                    PinnedFile(name: "model.int8.onnx", bytes: 237_115_547,
                               sha256: "12ca1a2ae7ecf3e0019ef2822307ee0b5cadc9196569e379b4c4026f8205276d"),
                    PinnedFile(name: "tokens.txt", bytes: 315_894,
                               sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc"),
                ]
            case .gigaamRussian:
                [
                    PinnedFile(name: "model.int8.onnx", bytes: 224_721_476,
                               sha256: "f86ebfa0429ced91be6054fc344827e9c6c2572f3c318416cd974b06f66437ec"),
                    PinnedFile(name: "tokens.txt", bytes: 196,
                               sha256: "17cc514451bcceac9c280068c71502f8448f99e9fb1456b8d0761651fd0392f2"),
                ]
            }
        }
        var legacyArchiveSHA256: String? {
            switch self {
            case .peelListen1: nil
            case .senseVoice: "7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63"
            case .gigaamRussian: "e1291d704460cab4a01716081170c86c12f6b15338a1534f71cc5956922adb52"
            }
        }
        var receiptKey: String {
            pinnedFiles.map(\.sha256).joined(separator: ":")
        }
        func downloadURL(for file: PinnedFile) -> URL {
            URL(string: "https://huggingface.co/\(repository)/resolve/\(revision)/\(file.name)")!
        }
        var modelType: String {
            switch self {
            case .peelListen1: "transducer"
            case .senseVoice: "sense_voice"
            case .gigaamRussian: "nemo_ctc"
            }
        }
    }

    static let peelListen1 = OnnxTranscriptionEngine(model: .peelListen1)
    static let senseVoice = OnnxTranscriptionEngine(model: .senseVoice)
    static let gigaamRussian = OnnxTranscriptionEngine(model: .gigaamRussian)

    let model: Model
    private let preparation = AsyncSingleFlight()
    private init(model: Model) { self.model = model }

    nonisolated var displayName: String { model.displayName }
    nonisolated let supportsStreaming = false

    static let sampleRate = 16_000

    func transcribe(audio url: URL, language: String?) async throws -> Transcript {
        try model.choice.validateLanguage(language)
        let runtime = try SherpaOnnxRuntime.installedRuntime(executableName: "sherpa-onnx-offline")
        let modelDir = try await preparedModelDir()

        let work = try Self.makeWorkDir()
        defer { try? FileManager.default.removeItem(at: work) }

        let spans = try await SpeechActivity.shared.spans(in: url, maxSegmentSeconds: model == .peelListen1 ? 15 : nil)
        let reader = try SpanAudioReader(url: url)
        var regions: [(span: SpeechSpan, wav: URL)] = []
        for (index, span) in spans.enumerated() {
            try Task.checkCancellation()
            var samples = try reader.samples(from: span.start, to: span.end)
            guard !samples.isEmpty else { continue }
            if model == .peelListen1, samples.count < Self.sampleRate {
                samples.append(contentsOf: repeatElement(0, count: Self.sampleRate - samples.count))
            }
            let wav = work.appendingPathComponent("\(index).wav")
            try Self.writeWav(samples, to: wav)
            regions.append((span, wav))
        }

        let started = Date()
        let texts = try await Self.transcribeBatch(
            runtime: runtime, modelDir: modelDir,
            model: model, language: language, wavs: regions.map(\.wav))
        let elapsed = Date().timeIntervalSince(started)
        let total = regions.last?.span.end ?? 0
        lokalbotLog(
            "onnx profile model=\(model.folderName) regions=\(regions.count) results=\(texts.count) elapsed=\(String(format: "%.2fs", elapsed)) rtfx=\(String(format: "%.1fx", elapsed > 0 ? total / elapsed : 0))")

        let segments = SpanTranscription.segments(pairing: regions.map(\.span), with: texts)
        return Transcript(segments: segments, engine: "\(model.folderName) (sherpa-onnx)")
    }

    func prepare(progress: ModelPreparationProgressHandler? = nil) async throws {
        _ = try SherpaOnnxRuntime.installedRuntime(executableName: "sherpa-onnx-offline")
        report(.init(fractionCompleted: nil, status: "Downloading model..."), to: progress)
        _ = try await preparedModelDir()
        report(.init(fractionCompleted: 1, status: "Ready"), to: progress)
    }

    private nonisolated func report(_ update: ModelPreparationUpdate,
                                    to handler: ModelPreparationProgressHandler?) {
        guard let handler else { return }
        Task { @MainActor in handler(update) }
    }

    func preparedModelDir() async throws -> URL {
        let dir = Self.modelsRoot.appendingPathComponent(model.folderName, isDirectory: true)
        if Self.isModelInstalled(in: dir, model: model) { return dir }

        try await preparation.run { [weak self] in
            guard let self else { return }
            try await self.installModel(in: dir)
        }
        guard Self.isModelInstalled(in: dir, model: model) else { throw EngineError.modelUnavailable }
        return dir
    }

    nonisolated static let downloadSession: URLSession = DownloadURLSession.shared

    private func installModel(in dir: URL) async throws {
        if Self.isModelInstalled(in: dir, model: model) { return }

        try FileManager.default.createDirectory(at: Self.modelsRoot, withIntermediateDirectories: true)
        let stage = Self.modelsRoot.appendingPathComponent(".install-\(UUID())", isDirectory: true)
        try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: stage) }
        let extracted = stage.appendingPathComponent(model.folderName, isDirectory: true)
        try FileManager.default.createDirectory(at: extracted, withIntermediateDirectories: true)
        for file in model.pinnedFiles {
            try Task.checkCancellation()
            let stashed = try await ModelDownloadRouting.download(
                from: model.downloadURL(for: file),
                session: Self.downloadSession,
                expectedSHA256: file.sha256,
                expectedBytes: file.bytes
            ) { _ in }
            defer { DownloadFileRescuer.cleanup(stashed) }
            try await DownloadIntegrity.verifyDownloaded(
                at: stashed, expectedBytes: file.bytes, expectedSHA256: file.sha256)
            let destination = extracted.appendingPathComponent(file.name)
            try DownloadFileRescuer.install(stashed: stashed, to: destination)
            DownloadIntegrity.removeFileAndMarker(at: stashed)
        }
        try Self.markInstalled(in: extracted, model: model)
        try Task.checkCancellation()
        let publicationLock = open(dir.appendingPathExtension("install-lock").path,
                                   O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard publicationLock >= 0 else { throw EngineError.modelUnavailable }
        defer { close(publicationLock) }
        guard flock(publicationLock, LOCK_EX) == 0 else { throw EngineError.modelUnavailable }
        defer { flock(publicationLock, LOCK_UN) }
        if Self.isModelInstalled(in: dir, model: model) { return }
        let backup = stage.appendingPathComponent("previous", isDirectory: true)
        if FileManager.default.fileExists(atPath: dir.path) {
            try FileManager.default.moveItem(at: dir, to: backup)
        }
        do { try FileManager.default.moveItem(at: extracted, to: dir) } catch {
            if FileManager.default.fileExists(atPath: backup.path) {
                try? FileManager.default.moveItem(at: backup, to: dir)
            }
            throw error
        }
    }

    private static var appSupport: URL { AppDirectories.applicationSupport }
    private static var modelsRoot: URL {
        appSupport.appendingPathComponent("sherpa-models", isDirectory: true)
    }

    private nonisolated static func installedNames(in directory: URL, model: Model) throws -> [String] {
        var names = model.pinnedFiles.map(\.name)
        if model != .peelListen1, !validFile(directory.appendingPathComponent("model.int8.onnx")) {
            names = ["model.onnx", "tokens.txt"]
        }
        guard names.allSatisfy({ validFile(directory.appendingPathComponent($0)) }) else {
            throw EngineError.modelUnavailable
        }
        return names
    }

    private nonisolated static func validFile(_ file: URL) -> Bool {
        guard let values = try? file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]) else { return false }
        return values.isRegularFile == true && values.isSymbolicLink != true && (values.fileSize ?? 0) > 0
    }

    private struct Receipt: Codable {
        struct File: Codable {
            let sha256: String
            let bytes: Int
        }
        let archiveSHA256: String
        let files: [String: File]
    }

    nonisolated static func markInstalled(in directory: URL, model: Model) throws {
        var files: [String: Receipt.File] = [:]
        for name in try installedNames(in: directory, model: model) {
            let file = directory.appendingPathComponent(name)
            files[name] = try .init(
                sha256: NativeRuntimeInstaller.sha256(file),
                bytes: file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0)
        }
        let receipt = Receipt(archiveSHA256: model.receiptKey, files: files)
        try JSONEncoder().encode(receipt).write(
            to: directory.appendingPathComponent(".lokalbot-model.json"), options: .atomic)
    }

    nonisolated static func isModelInstalled(in directory: URL, model: Model, verifyContents: Bool = true) -> Bool {
        guard let names = try? installedNames(in: directory, model: model),
              let data = try? Data(contentsOf: directory.appendingPathComponent(".lokalbot-model.json")),
              let receipt = try? JSONDecoder().decode(Receipt.self, from: data),
              receipt.archiveSHA256 == model.receiptKey || receipt.archiveSHA256 == model.legacyArchiveSHA256,
              Set(receipt.files.keys) == Set(names) else { return false }
        return receipt.files.allSatisfy { name, expected in
            let file = directory.appendingPathComponent(name)
            guard (try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize) == expected.bytes else { return false }
            return !verifyContents || (try? NativeRuntimeInstaller.sha256(file)) == expected.sha256
        }
    }

    static func makeWorkDir() throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("onnx-asr-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private struct ResultLine: Decodable { let text: String }

    private static func transcribeBatch(runtime: (binary: URL, libDir: URL),
                                        modelDir: URL, model: Model,
                                        language: String?, wavs: [URL]) async throws -> [String] {
        guard !wavs.isEmpty else { return [] }
        let names = try installedNames(in: modelDir, model: model)
        let files = names.map { modelDir.appendingPathComponent($0) }
        if model == .peelListen1 {
            var texts: [String] = []
            let batchSize = 4
            for start in stride(from: 0, to: wavs.count, by: batchSize) {
                try Task.checkCancellation()
                let batch = Array(wavs[start..<min(start + batchSize, wavs.count)])
                let results = try await runBatch(
                    runtime: runtime, arguments: peelArguments(in: modelDir), weights: files,
                    modelID: model.choice.id, label: model.displayName, wavs: batch, requireAllResults: true)
                texts.append(contentsOf: results.map(peelText))
            }
            return texts
        }
        let modelFile = files[0]
        let tokens = modelDir.appendingPathComponent("tokens.txt")
        var args = [
            "--tokens=\(tokens.path)",
            "--num-threads=4",
            "--model-type=\(model.modelType)",
        ]
        if model == .senseVoice {
            args.append("--sense-voice-model=\(modelFile.path)")
            args.append("--sense-voice-use-itn=true")
            args.append("--sense-voice-language=\(Self.senseVoiceLanguage(language))")
        } else {
            args.append("--nemo-ctc-model=\(modelFile.path)")
        }
        return try await runBatch(runtime: runtime, arguments: args, weights: [modelFile],
                                  modelID: model.modelType, label: model.displayName, wavs: wavs)
    }

    static func peelArguments(in directory: URL) -> [String] {
        let folder = directory.appendingPathComponent("71mb", isDirectory: true)
        return [
            "--model-type=transducer", "--num-threads=3",
            "--decoding-method=modified_beam_search", "--max-active-paths=4",
            "--encoder=\(folder.appendingPathComponent("encoder.int8.onnx").path)",
            "--decoder=\(folder.appendingPathComponent("decoder.int8.onnx").path)",
            "--joiner=\(folder.appendingPathComponent("joiner.int8.onnx").path)",
            "--tokens=\(folder.appendingPathComponent("tokens.txt").path)",
        ]
    }

    static func peelText(_ raw: String) -> String {
        let spaced = raw.replacingOccurrences(of: "<", with: " <").replacingOccurrences(of: ">", with: "> ")
        var words: [String] = []
        for part in spaced.split(whereSeparator: \.isWhitespace) {
            guard part.hasPrefix("<") else {
                words.append(String(part))
                continue
            }
            guard let last = words.indices.last else { continue }
            switch part {
            case "<cap>":
                if let index = words[last].firstIndex(where: { $0.isLowercase }) {
                    let capital = words[last][index].uppercased()
                    words[last].replaceSubrange(index...index, with: capital)
                }
            case "<upp>": words[last] = words[last].uppercased()
            case "<.>": words[last] += "."
            case "<,>": words[last] += ","
            case "<?>": words[last] += "?"
            default: break
            }
        }
        return words.joined(separator: " ")
    }

    static func runBatch(runtime: (binary: URL, libDir: URL), arguments: [String], weights: [URL],
                         modelID: String, label: String, wavs: [URL], requireAllResults: Bool = false) async throws -> [String] {
        guard !wavs.isEmpty else { return [] }
        let args = arguments + wavs.map(\.path)
        let binary = runtime.binary
        let libDir = runtime.libDir
        let processController = ONNXProcessController()
        let execution = Task.detached(priority: .userInitiated) { () throws -> String in
            let runtimeID = "transcription:onnx:\(modelID):\(UUID().uuidString)"
            let estimatedBytes = weights.reduce(UInt64(0)) { partial, url in
                let sum = partial.addingReportingOverflow(ModelRuntimeRegistry.fileBytes(at: url) ?? 0)
                return sum.overflow ? UInt64.max : sum.partialValue
            }
            await ModelRuntimeRegistry.shared.reserve(
                id: runtimeID, role: "Transcribe", label: label,
                estimatedBytes: estimatedBytes)
            do {
                try Task.checkCancellation()
                let process = Process()
                process.executableURL = binary
                process.arguments = args
                var env = ProcessInfo.processInfo.environment
                env["DYLD_LIBRARY_PATH"] = libDir.path
                process.environment = env
                let out = Pipe()
                process.standardOutput = out
                process.standardError = FileHandle.nullDevice
                let exitSignal = ProcessExitSignal(process)
                guard processController.attach(process) else { throw CancellationError() }
                defer { processController.detach(process) }
                try process.run()
                processController.processDidStart(process)
                let processUsage = SystemResourceSampler.processUsage(for: process.processIdentifier)
                await ModelRuntimeRegistry.shared.register(
                    id: runtimeID,
                    role: "Transcribe",
                    label: label,
                    estimatedBytes: estimatedBytes,
                    processIdentifier: processUsage?.processIdentifier,
                    processStartTime: processUsage?.startTime
                )
                let data = out.fileHandleForReading.readDataToEndOfFile()
                await exitSignal.wait()
                try Task.checkCancellation()
                if processController.wasCancelled { throw CancellationError() }
                guard process.terminationStatus == 0 else {
                    throw EngineError.transcriptionFailed(Int(process.terminationStatus))
                }
                await ModelRuntimeRegistry.shared.unregister(id: runtimeID)
                return String(decoding: data, as: UTF8.self)
            } catch {
                await ModelRuntimeRegistry.shared.unregister(id: runtimeID)
                throw error
            }
        }
        let stdout = try await withTaskCancellationHandler {
            try await execution.value
        } onCancel: {
            execution.cancel()
            processController.cancel()
        }
        let texts = Self.parseTexts(stdout)
        if requireAllResults, texts.count != wavs.count { throw EngineError.incompleteResults }
        return texts
    }

    private static func parseTexts(_ stdout: String) -> [String] {
        stdout.split(separator: "\n").compactMap { line -> String? in
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard trimmed.hasPrefix("{"), trimmed.contains("\"text\""),
                  let data = trimmed.data(using: .utf8),
                  let result = try? JSONDecoder().decode(ResultLine.self, from: data)
            else { return nil }
            return result.text
        }
    }

    private static func senseVoiceLanguage(_ language: String?) -> String {
        switch language {
        case "zh", "en", "ja", "ko", "yue": return language!
        default: return "auto"
        }
    }

    static func writeWav(_ samples: [Float], to url: URL) throws {
        try wavData(samples).write(to: url, options: .atomic)
    }

    static func wavData(_ samples: [Float]) -> Data {
        let rate = UInt32(sampleRate)
        let dataBytes = samples.count * 2
        func le32(_ v: UInt32) -> Data { withUnsafeBytes(of: v.littleEndian) { Data($0) } }
        func le16(_ v: UInt16) -> Data { withUnsafeBytes(of: v.littleEndian) { Data($0) } }
        var data = Data(capacity: 44 + dataBytes)
        data.append(Data("RIFF".utf8))
        data.append(le32(UInt32(36 + dataBytes)))
        data.append(Data("WAVE".utf8))
        data.append(Data("fmt ".utf8))
        data.append(le32(16))
        data.append(le16(1))
        data.append(le16(1))
        data.append(le32(rate))
        data.append(le32(rate * 2))
        data.append(le16(2))
        data.append(le16(16))
        data.append(Data("data".utf8))
        data.append(le32(UInt32(dataBytes)))
        for sample in samples {
            let clamped = max(-1, min(1, sample))
            data.append(le16(UInt16(bitPattern: Int16(clamped * 32767))))
        }
        return data
    }

    enum EngineError: LocalizedError {
        case runtimeMissing
        case modelUnavailable
        case transcriptionFailed(Int)
        case incompleteResults
        var errorDescription: String? {
            switch self {
            case .incompleteResults: "The transcription runtime returned incomplete results. No partial transcript was saved."
            case .runtimeMissing: "The bundled sherpa-onnx runtime is missing from the app."
            case .modelUnavailable: "The transcription model could not be downloaded."
            case .transcriptionFailed(let code): "sherpa-onnx-offline exited with code \(code)."
            }
        }
    }
}

private final class ONNXProcessController: @unchecked Sendable {
    private let lock = NSLock()
    private var process: Process?
    private var cancelled = false

    var wasCancelled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelled
    }

    func attach(_ process: Process) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !cancelled else { return false }
        self.process = process
        return true
    }

    func processDidStart(_ process: Process) {
        lock.lock()
        let shouldTerminate = cancelled && self.process === process
        lock.unlock()
        if shouldTerminate, process.isRunning { terminate(process) }
    }

    func detach(_ process: Process) {
        lock.lock()
        if self.process === process { self.process = nil }
        lock.unlock()
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let process = self.process
        lock.unlock()
        guard let process, process.isRunning else { return }
        terminate(process)
    }

    private func terminate(_ process: Process) {
        let pid = process.processIdentifier
        let processStartTime = SystemResourceSampler.processUsage(for: pid)?.startTime
        process.terminate()
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 2) { [weak self, weak process] in
            guard let self, let process else { return }
            self.killIfStillAttached(
                process, pid: pid, expectedStartTime: processStartTime)
        }
    }

    private func killIfStillAttached(
        _ process: Process,
        pid: pid_t,
        expectedStartTime: UInt64?
    ) {
        lock.lock()
        let isSameCancelledProcess = cancelled && self.process === process
        lock.unlock()
        guard isSameCancelledProcess,
              process.isRunning,
              process.processIdentifier == pid,
              let expectedStartTime,
              SystemResourceSampler.processUsage(for: pid)?.startTime == expectedStartTime
        else { return }
        kill(pid, SIGKILL)
    }
}
