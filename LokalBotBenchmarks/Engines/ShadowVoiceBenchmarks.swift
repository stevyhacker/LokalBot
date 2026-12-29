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

extension ShadowVoiceBenchmarks {
    private static let liveClips: [(String, Bool, ShadowLiveIntent)] = [
        ("bold", false, .command(.change(.bold, nil))),
        ("italic", false, .command(.change(.italic, nil))),
        ("underline", false, .command(.change(.underline, nil))),
        ("in", false, .command(.change(.zoomIn, nil))),
        ("out", false, .command(.change(.zoomOut, nil))),
        ("live-select", false, .select(.phrase("northwind"))),
        ("live-make", false, .command(.change(.bold, true))),
        ("live-off", false, .command(.change(.bold, false))),
        ("live-clear", false, .select(.clear)),
        ("live-point", false, .point("northwind")),
        ("live-colors", false, .ask),
        ("live-change", false, .ask),
        ("live-question", false, .ask),
        ("live-read", false, .ask),
        ("live-compose", false, .ask),
        ("live-answer", false, .insertAnswer),
        ("live-cancel", true, .discard),
        ("yesterday", false, .command(.meeting("northwind", yesterday: true))),
        ("first", true, .edit),
        ("live-next", true, .next),
        ("live-previous", true, .previous),
        ("live-ignored", true, .unknown),
        ("live-refuse", true, .unknown),
        ("live-refuseedit", true, .unknown),
        ("live-approve", true, .confirm),
        ("unsafe", false, .unknown),
        ("live-interrupt", false, .end),
        ("stop", false, .end),
    ]

    func testPacedLiveSpeech() async throws {
        guard let path = ProcessInfo.processInfo.environment["LOKALBOT_SHADOW_LIVE_AUDIO"] else {
            throw XCTSkip("Generate the offline Shadow clips and set LOKALBOT_SHADOW_LIVE_AUDIO to opt in.")
        }
        guard LocalRuntimeOwner.current == .unitTests else { return XCTFail("Needs the unit test ports") }
        let folder = URL(fileURLWithPath: path, isDirectory: true)
        let engine = try QwenASREngine.installedForCommands(preferred: .qwenASR17BLokalBotV3)
        do {
            let start = DispatchTime.now().uptimeNanoseconds
            try await engine.prepareLocalCommand()
            print("Shadow live prepare \(elapsed(since: start)) \(engine.displayName)")
            for (clip, reviewing, expected) in Self.liveClips {
                for voice in ["Samantha", "Karen"] {
                    let name = "\(voice)-\(clip)"
                    let audio = try loadAudio(name, from: folder).finish()
                    let turn = try await paced(audio, engine: engine, reviewing: reviewing)
                    let matches = try resolves(turn.intents, to: expected)
                    print("Shadow live clip \(name) \(turn.fromStart) \(turn.fromEnd) \(turn.lag) \(matches)")
                    XCTAssertTrue(matches, "\(name) did not resolve to \(expected)")
                }
            }
        } catch {
            await engine.shutdown()
            throw error
        }
        await engine.shutdown()
    }

    private func resolves(_ intents: [ShadowLiveIntent], to expected: ShadowLiveIntent) throws -> Bool {
        guard intents.count == 1, let actual = intents.first else { return false }
        switch (actual, expected) {
        case (.select(.phrase(let value)), .select(.phrase(let label))), (.point(let value), .point(let label)):
            let range = try ShadowSelection.phrase(value).range(in: label, old: NSRange(location: 0, length: 0))
            return range == NSRange(location: 0, length: label.utf16.count)
        case (.command(.meeting(let query, true)), .command(.meeting(let title, true))):
            let now = Date()
            let day = try XCTUnwrap(Calendar.current.date(byAdding: .day, value: -1, to: now))
            let item = Meeting(id: UUID(), title: title, appName: "Demo", startedAt: day, endedAt: day,
                               relativePath: "meetings/example")
            return try ShadowLocalDraft.meeting(named: query, in: [item], yesterday: true, now: now).id == item.id
        default:
            return actual == expected
        }
    }

    private struct TimedTurn {
        var intents: [ShadowLiveIntent] = []
        var fromStart: Double = 0
        var fromEnd: Double = 0
        var lag: Double = 0
    }

    private func paced(_ audio: [Float], engine: QwenASREngine, reviewing: Bool) async throws -> TimedTurn {
        var endpoint = ShadowSpeechEndpoint()
        var speech: Task<String, Error>?
        defer { speech?.cancel() }
        var result = TimedTurn()
        let first = try XCTUnwrap(audio.firstIndex { abs($0) >= 0.01 })
        let last = try XCTUnwrap(audio.lastIndex { abs($0) >= 0.01 })
        let samples = audio + [Float](repeating: 0, count: 8_000)
        let start = DispatchTime.now().uptimeNanoseconds
        let onset = start + UInt64(first) * 62_500
        let end = start + UInt64(last + 1) * 62_500
        for position in stride(from: 320, through: samples.count, by: 320) {
            let due = start + UInt64(position) * 62_500
            let now = DispatchTime.now().uptimeNanoseconds
            if now < due { try await Task.sleep(nanoseconds: due - now) }
            if result.intents.isEmpty {
                let delivery = DispatchTime.now().uptimeNanoseconds
                result.lag = max(result.lag, (Double(delivery) - Double(due)) / 1_000_000)
            }
            for event in endpoint.feed(Array(samples[(position - 320) ..< position])) {
                switch event {
                case .began: break
                case .resumed:
                    speech?.cancel()
                    speech = nil
                case .candidate(let buffer):
                    speech?.cancel()
                    speech = Task { try await engine.transcribeLocalCommand(samples: buffer) }
                case .utterance:
                    let candidate = try XCTUnwrap(speech)
                    let text = try await candidate.value
                    result.intents.append(ShadowLiveIntent.parse(text, reviewing: reviewing, last: .bold))
                    let ready = DispatchTime.now().uptimeNanoseconds
                    result.fromStart = (Double(ready) - Double(onset)) / 1_000_000
                    result.fromEnd = (Double(ready) - Double(end)) / 1_000_000
                    speech = nil
                case .rejected:
                    XCTFail("Unexpected rejection of a synthetic utterance")
                }
            }
        }
        return result
    }
}
