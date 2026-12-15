import AVFoundation
import XCTest
@testable import LokalBot

final class ShadowVoiceBenchmarks: XCTestCase {
    private let cases: [(String, ShadowCommand?)] = [
        ("bold", .change(.bold, nil)),
        ("italic", .change(.italic, nil)),
        ("underline", .change(.underline, nil)),
        ("in", .change(.zoomIn, nil)),
        ("out", .change(.zoomOut, nil)),
        ("stop", .stop),
        ("question", nil),
        ("unsafe", nil),
    ]

    func testLocalSpeechToCommand() async throws {
        guard let path = ProcessInfo.processInfo.environment["LOKALBOT_SHADOW_AUDIO"] else {
            throw XCTSkip("Set LOKALBOT_SHADOW_AUDIO to the directory created by Benchmarks/ShadowControl/voices.sh.")
        }
        guard LocalRuntimeOwner.current == .unitTests else { return XCTFail("Needs the unit test ports") }
        let folder = URL(fileURLWithPath: path, isDirectory: true)
        let engine = try QwenASREngine.installedForCommands(preferred: .qwenASR17BLokalBotV3)
        let start = DispatchTime.now().uptimeNanoseconds
        do {
            try await engine.prepareLocalCommand()
            print("Shadow model \(engine.displayName) prepare_ms \(elapsed(since: start))")
            for round in 0..<5 {
                for (key, expected) in cases {
                    for voice in ["Samantha", "Karen"] {
                        let name = "\(voice)-\(key)"
                        let audio = try loadAudio(name, from: folder)
                        let begin = DispatchTime.now().uptimeNanoseconds
                        let text = try await engine.transcribeLocalCommand(samples: audio.finish())
                        let command = ShadowCommand.parse(text)
                        let ms = elapsed(since: begin)
                        print("Shadow sample \(round) \(name) \(ms) \(expected == command)")
                        XCTAssertEqual(command, expected, name)
                    }
                }
            }
        } catch {
            await engine.shutdown()
            throw error
        }
        await engine.shutdown()
    }

    private func loadAudio(_ name: String, from folder: URL) throws -> ShadowAudioBuffer {
        let url = folder.appendingPathComponent(name + ".wav")
        let file = try AVAudioFile(forReading: url)
        let format = file.processingFormat
        XCTAssertEqual(format.sampleRate, 16_000)
        let block = try XCTUnwrap(AVAudioPCMBuffer(
            pcmFormat: format, frameCapacity: AVAudioFrameCount(file.length)))
        try file.read(into: block)
        let audio = try ShadowAudioBuffer(format: format)
        audio.append(block)
        return audio
    }

    @MainActor
    func testLocalVoiceDraftAndRevision() async throws {
        guard let path = ProcessInfo.processInfo.environment["LOKALBOT_SHADOW_AUDIO"] else {
            throw XCTSkip("Generate offline Shadow benchmark clips to opt in.")
        }
        guard LocalRuntimeOwner.current == .unitTests else { return XCTFail("Needs the unit test ports") }
        let folder = URL(fileURLWithPath: path, isDirectory: true)
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let modelID = ModelCatalog.defaultSummarizationID
        let entry = try XCTUnwrap(ModelCatalog.entry(id: modelID))
        let models = root.appendingPathComponent("models")
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        for file in entry.files {
            let source = AppDirectories.applicationSupport.appendingPathComponent("models")
                .appendingPathComponent(file.fileName)
            guard FileManager.default.fileExists(atPath: source.path) else { throw XCTSkip("Install \(modelID) first") }
            let destination = models.appendingPathComponent(file.fileName)
            try FileManager.default.copyItem(at: source, to: destination)
            let marker = source.appendingPathExtension("sha256")
            if FileManager.default.fileExists(atPath: marker.path) {
                try FileManager.default.copyItem(at: marker, to: destination.appendingPathExtension("sha256"))
            }
        }
        let engine = try QwenASREngine.installedForCommands(preferred: .qwenASR17BLokalBotV3)
        do {
            try await engine.prepareLocalCommand()
            try await runDrafts(folder: folder, storage: storage, engine: engine, modelID: modelID)
        } catch {
            await engine.shutdown()
            await LlamaServer.shared.stop()
            throw error
        }
        await engine.shutdown()
        await LlamaServer.shared.stop()
    }

    @MainActor
    private func runDrafts(folder: URL, storage: StorageManager, engine: QwenASREngine, modelID: String) async throws {
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.builtInModelID = modelID
        settings.shadowEnabled = true
        settings.shadowLocalEnabled = true
        settings.shadowControlEnabled = true
        settings.shadowMeetingsEnabled = true
        var meeting = try storage.createMeetingFolder(title: "Northwind check-in", appName: "Demo")
        meeting.startedAt = try XCTUnwrap(Calendar.current.date(byAdding: .day, value: -1, to: Date()))
        meeting.endedAt = meeting.startedAt.addingTimeInterval(1800)
        try storage.saveMeta(meeting)
        try MeetingNotes.writeChecked(
            "The team chose cobalt for the onboarding icons. Mira will share a prototype on Thursday.",
            to: meeting.folderURL(in: storage))
        for round in 0..<16 {
            for voice in ["Samantha", "Karen"] {
                let audio = try loadAudio("\(voice)-yesterday", from: folder)
                let begin = DispatchTime.now().uptimeNanoseconds
                let text = try await engine.transcribeLocalCommand(samples: audio.finish())
                guard case .meeting(let title, true) = ShadowCommand.parse(text) else {
                    XCTFail("Meeting request was not recognized (\(voice))")
                    continue
                }
                let speech = elapsed(since: begin)
                let draft = try await ShadowLocalDraft.make(
                    query: title, yesterday: true, settings: settings, meetings: [meeting], storage: storage)
                let total = elapsed(since: begin)
                let facts = ["mira", "cobalt", "prototype", "thursday"].allSatisfy { draft.text.lowercased().contains($0) }
                let edit = round.isMultiple(of: 2) ? "revise" : "first"
                let revision = try loadAudio("\(voice)-\(edit)", from: folder)
                let start = DispatchTime.now().uptimeNanoseconds
                let direction = try await engine.transcribeLocalCommand(
                    samples: revision.finish(), vocabulary: draft.revisionVocabulary)
                let revised = try await draft.revise(direction, settings: settings, storage: storage)
                let ms = elapsed(since: start)
                let result = revised.text.lowercased()
                let valid = result.contains("cobalt") && !result.contains("mira") && !result.contains("thursday")
                print("Shadow draft \(round) \(voice) \(speech) \(total) \(facts) \(edit) \(ms) \(valid)")
                XCTAssertTrue(facts)
                XCTAssertTrue(valid)
                XCTAssertEqual(draft.source?.id, meeting.id)
                XCTAssertEqual(revised.source, draft.source)
            }
        }
    }

    private func elapsed(since start: UInt64) -> Double {
        Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
    }
}
