import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class DictationMediaResumeTests: XCTestCase {
    private var root: URL!
    private var originalInputFactory: ((String) throws -> MicrophoneInput)!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("dictation-media-resume-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        originalInputFactory = MicRecorder.dictationInputFactory
        MicRecorder.dictationInputFactory = { _ in SilentInput() }
    }

    override func tearDown() async throws {
        MicRecorder.dictationInputFactory = originalInputFactory
        try? FileManager.default.removeItem(at: root)
    }

    func testTranscriptionStartsWhileMediaIsStillResuming() async throws {
        let world = ScriptedWorld()
        let dictation = makeDictation(world)
        try await record(dictation, world)

        dictation.finishRecordingAndTranscribe()

        try await waitUntil("transcription starts") { world.enginePreparations == 2 }
        try await waitUntil("media starts resuming") { world.resumesStarted == 1 }
        XCTAssertEqual(world.resumesFinished, 0)
        world.releaseResumes()
        try await waitUntil("media resumes") { world.resumesFinished == 1 }
    }

    func testANewDictationWaitsForTheResumeBeforePausingAgain() async throws {
        let world = ScriptedWorld()
        let dictation = makeDictation(world)
        try await record(dictation, world)
        dictation.finishRecordingAndTranscribe()
        try await waitUntil("the first dictation ends") {
            world.enginePreparations == 2 && dictation.state == .idle && world.resumesStarted == 1
        }

        dictation.start()
        try await settle()
        XCTAssertTrue(dictation.isStarting)
        XCTAssertEqual(world.pauses, 1)

        world.releaseResumes()
        try await waitUntil("the second dictation records") { dictation.state.isRecording }
        XCTAssertEqual(world.events, ["pause", "resume started", "resume finished", "pause"])
        dictation.cancel()
        try await waitUntil("the second pause is undone") { world.resumesFinished == 2 }
    }

    func testCancellingTranscriptionDeletesTheAudioAndStillResumesMedia() async throws {
        let world = ScriptedWorld()
        let dictation = makeDictation(world)
        try await record(dictation, world)
        world.holdsEngine = true
        dictation.finishRecordingAndTranscribe()
        try await waitUntil("transcription and resume are both running") {
            world.enginePreparations == 2 && world.resumesStarted == 1
        }
        XCTAssertEqual(try audioFiles().count, 1)

        dictation.cancel()

        XCTAssertEqual(dictation.state, .idle)
        try await waitUntil("the audio is deleted") { try self.audioFiles().isEmpty }
        world.releaseResumes()
        try await waitUntil("media resumes") { world.resumesFinished == 1 }
        XCTAssertFalse(world.resumeWasCancelled)
        XCTAssertEqual(world.enginePreparations, 2)
    }

    func testStoppingForQuitDoesNotWaitForOrCancelTheResume() async throws {
        let world = ScriptedWorld()
        let dictation = makeDictation(world)
        try await record(dictation, world)
        world.holdsEngine = true
        dictation.finishRecordingAndTranscribe()
        try await waitUntil("transcription and resume are both running") {
            world.enginePreparations == 2 && world.resumesStarted == 1
        }

        dictation.stop()

        XCTAssertEqual(dictation.state, .idle)
        XCTAssertEqual(world.resumesFinished, 0)
        try await waitUntil("the audio is deleted") { try self.audioFiles().isEmpty }
        world.releaseResumes()
        try await waitUntil("media resumes") { world.resumesFinished == 1 }
        XCTAssertFalse(world.resumeWasCancelled)
    }

    func testReplacingAWaitingDictationPausesOnlyForTheOneThatRecords() async throws {
        let world = ScriptedWorld()
        let dictation = makeDictation(world)
        try await record(dictation, world)
        dictation.finishRecordingAndTranscribe()
        try await waitUntil("the first dictation ends") {
            world.enginePreparations == 2 && dictation.state == .idle && world.resumesStarted == 1
        }

        dictation.start()
        try await settle()
        dictation.cancel()
        dictation.start()
        try await settle()
        XCTAssertEqual(world.pauses, 1)

        world.releaseResumes()
        try await waitUntil("the replacement records") { dictation.state.isRecording }
        XCTAssertEqual(world.events, ["pause", "resume started", "resume finished", "pause"])
        dictation.cancel()
        try await waitUntil("the second pause is undone") { world.resumesFinished == 2 }
    }

    private func makeDictation(_ world: ScriptedWorld) -> DictationCoordinator {
        var initial = AppSettings()
        initial.dictationShowOverlay = false
        initial.dictationOutputMode = .showInLokalBot
        let settings = SettingsStore(initialSettings: initial)
        return DictationCoordinator(
            storageRoot: root,
            settingsStore: settings,
            settingsProvider: { settings.current },
            makeTextEngine: { _ in throw CancellationError() },
            canStart: { true },
            onBusy: {},
            onError: { _ in },
            focusSnapshotExecutor: DictationFocusSnapshotExecutor(resolver: { nil }),
            services: world.services)
    }

    private func record(_ dictation: DictationCoordinator, _ world: ScriptedWorld) async throws {
        dictation.start()
        try await waitUntil("recording starts") {
            dictation.state.isRecording && !dictation.isStarting && world.enginePreparations == 1
        }
    }

    private func audioFiles() throws -> [URL] {
        try FileManager.default.contentsOfDirectory(
            at: root.appendingPathComponent("dictations"), includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "caf" }
    }

    private func settle() async throws {
        try await Task.sleep(for: .milliseconds(300))
    }

    private func waitUntil(_ what: String, _ condition: () throws -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(5)
        while try !condition() {
            guard ContinuousClock.now < deadline else { throw NeverHappened(what: what) }
            try await Task.sleep(for: .milliseconds(2))
        }
    }
}

private struct NeverHappened: Error {
    let what: String
}

@MainActor
private final class ScriptedWorld {
    private(set) var events: [String] = []
    private(set) var enginePreparations = 0
    private(set) var resumeWasCancelled = false
    var holdsEngine = false
    private var holdsResumes = true
    private var heldResumes: [CheckedContinuation<Void, Never>] = []

    var pauses: Int { events.count { $0 == "pause" } }
    var resumesStarted: Int { events.count { $0 == "resume started" } }
    var resumesFinished: Int { events.count { $0 == "resume finished" } }

    var services: DictationCaptureServices {
        DictationCaptureServices(
            requestMicrophone: { true },
            pauseMedia: { _ in await self.pause() },
            resumeMedia: { _, _ in await self.resume() },
            transcriptionEngine: { _ in ScriptedEngine(world: self) })
    }

    func releaseResumes() {
        holdsResumes = false
        heldResumes.forEach { $0.resume() }
        heldResumes.removeAll()
    }

    private func pause() -> MediaPlaybackController.PauseSession {
        events.append("pause")
        return .init(targets: [
            .init(controlBundleID: "com.example.player", processNames: ["Player"], resumeToken: "token"),
        ])
    }

    private func resume() async {
        events.append("resume started")
        if holdsResumes {
            await withCheckedContinuation { heldResumes.append($0) }
        }
        resumeWasCancelled = resumeWasCancelled || Task.isCancelled
        events.append("resume finished")
    }

    fileprivate func prepareEngine() async throws {
        enginePreparations += 1
        if holdsEngine { try await Task.sleep(for: .seconds(60)) }
        throw CancellationError()
    }
}

private struct ScriptedEngine: TranscriptionEngine {
    let world: ScriptedWorld
    var displayName: String { "Scripted" }
    var supportsStreaming: Bool { false }

    func prepare(progress: ModelPreparationProgressHandler?) async throws {
        try await world.prepareEngine()
    }

    func transcribe(audio: URL, language: String?) async throws -> Transcript {
        throw CancellationError()
    }
}

private final class SilentInput: MicrophoneInput {
    let inputFormat = AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1)!
    private(set) var isRunning = false
    func installTap(bufferSize: AVAudioFrameCount, block: @escaping AVAudioNodeTapBlock) {}
    func removeTap() {}
    func start() throws { isRunning = true }
    func stop() { isRunning = false }
}
