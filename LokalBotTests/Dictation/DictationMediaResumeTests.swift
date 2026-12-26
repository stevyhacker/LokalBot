import AVFoundation
import CryptoKit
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

    func testAReadableFieldGetsTheTextWhileMediaIsStillResuming() async throws {
        let world = ScriptedWorld()
        let dictation = try await dictate(into: world, focusDuringResume: .field)
        try await waitUntil("the text is pasted") { world.pasted == [ScriptedWorld.spoken] }
        XCTAssertEqual(world.resumesFinished, 0)
        XCTAssertEqual(world.copied, [])
        try await waitUntil("the dictation ends") { dictation.state == .idle }
        world.releaseResumes()
    }

    func testANewShortcutWithoutAFieldInTheResumingBrowserCannotPasteIntoAnotherField() async throws {
        let world = ScriptedWorld()
        try await dictateAgainWithoutAFieldDuringResume(world)
        XCTAssertEqual(world.pasted, [ScriptedWorld.spoken])
        XCTAssertEqual(world.copied, [ScriptedWorld.spoken])
    }

    func testANewShortcutCanStillBindToAnAppWhileAnotherPlayerResumes() async throws {
        let world = ScriptedWorld()
        world.playingBundleID = "com.example.player"
        try await dictateAgainWithoutAFieldDuringResume(world)
        XCTAssertEqual(world.pasted, [ScriptedWorld.spoken, ScriptedWorld.spoken])
        XCTAssertEqual(world.copied, [])
    }

    func testALateAppOnlyAnswerFromTheResumingBrowserStillChecksForPasswordFields() throws {
        let focus = ScriptedFocus()
        focus.answer = .appWithoutField
        let snapshot = try XCTUnwrap(focus.resolve())
        let binding = DictationCoordinator.lateDeliveryBinding(
            capture: .init(snapshot: snapshot, timedOut: false),
            pressedProcessID: snapshot.processID,
            resumingAtPress: [ScriptedFocus.bundleID])
        let target = try XCTUnwrap(binding.target)
        focus.answer = .otherField
        XCTAssertEqual(target.check(try XCTUnwrap(focus.resolve())), .fieldUnreadable)
        focus.answer = .secureField
        XCTAssertEqual(target.check(try XCTUnwrap(focus.resolve())), .secureField)
    }

    private func dictateAgainWithoutAFieldDuringResume(_ world: ScriptedWorld) async throws {
        defer { world.releaseResumes() }
        let dictation = try await dictate(into: world, focusDuringResume: .field)
        try await waitUntil("the first dictation finishes during the resume") {
            dictation.state == .idle && world.resumesStarted == 1 && world.pasted.count == 1
        }
        world.focus.answer = .appWithoutField
        dictation.start(source: "shortcut")
        try await waitUntil("the shortcut reads the busy browser") { world.focus.deliveryChecks == 2 }
        XCTAssertTrue(dictation.isStarting)
        world.focus.answer = .otherField
        world.releaseResumes()
        try await waitUntil("the second dictation records") { dictation.state.isRecording && !dictation.isStarting }
        XCTAssertEqual(world.focus.deliveryChecks, 2)
        dictation.finishRecordingAndTranscribe()
        try await waitUntil("the second dictation finishes") { dictation.state == .idle }
    }

    func testAFieldCheckThatTimesOutDuringAResumeIsRepeatedAfterIt() async throws {
        try await assertDeliveredAfterTheResume(focusDuringResume: .stalled)
    }

    func testABusyBrowserThatNamesNoFieldIsCheckedAgainAfterItsResume() async throws {
        try await assertDeliveredAfterTheResume(focusDuringResume: .appWithoutField)
    }

    func testCancellingWhileDeliveryWaitsForTheResumeDeliversNothing() async throws {
        let world = ScriptedWorld()
        let dictation = try await dictate(into: world, focusDuringResume: .stalled)
        try await assertDeliveryIsWaiting(world, dictation)

        dictation.cancel()
        world.focus.answer = .field
        world.releaseResumes()
        try await waitUntil("media resumes") { world.resumesFinished == 1 }
        try await settle()

        XCTAssertEqual(world.pasted, [])
        XCTAssertEqual(world.copied, [])
        XCTAssertTrue(dictation.history.entries.isEmpty)
    }

    func testANewerDictationReplacesOneWaitingForTheResume() async throws {
        let world = ScriptedWorld()
        let dictation = try await dictate(into: world, focusDuringResume: .stalled)
        try await assertDeliveryIsWaiting(world, dictation)

        dictation.cancel()
        world.focus.answer = .field
        dictation.start()
        world.releaseResumes()
        try await waitUntil("the newer dictation records") { dictation.state.isRecording }
        try await settle()

        XCTAssertTrue(dictation.state.isRecording)
        XCTAssertEqual(world.pasted, [])
        XCTAssertEqual(world.copied, [])
        dictation.cancel()
        try await waitUntil("the second pause is undone") { world.resumesFinished == 2 }
    }

    func testLeavingTheFieldWhileDeliveryWaitsCopiesInsteadOfPasting() async throws {
        for answer in [ScriptedFocus.Answer.otherField, .otherApp, .secureField] {
            let world = ScriptedWorld()
            let dictation = try await dictate(into: world, focusDuringResume: .stalled)
            try await assertDeliveryIsWaiting(world, dictation)

            world.focus.answer = answer
            world.releaseResumes()
            try await waitUntil("the text is copied after \(answer)") { world.copied == [ScriptedWorld.spoken] }

            XCTAssertEqual(world.pasted, [])
            XCTAssertEqual(dictation.history.entries.isEmpty, answer == .secureField)
            try await waitUntil("the dictation ends") { dictation.state == .idle }
        }
    }

    func testAnUnreadableFieldIsCopiedAtOnceWhenNoResumeIsPending() async throws {
        for answer in [ScriptedFocus.Answer.stalled, .appWithoutField] {
            let world = ScriptedWorld()
            world.somethingIsPlaying = false
            let dictation = try await dictate(into: world, focusDuringResume: answer)
            try await waitUntil("the text is copied after \(answer)") { world.copied == [ScriptedWorld.spoken] }
            XCTAssertEqual(world.focus.deliveryChecks, 1)
            XCTAssertEqual(world.pasted, [])
            try await waitUntil("the dictation ends") { dictation.state == .idle }
            world.focus.answer = .field
        }
    }

    func testAnotherAppsResumeDoesNotDelayAFieldlessAnswer() async throws {
        let world = ScriptedWorld()
        world.playingBundleID = "com.example.player"
        let dictation = try await dictate(into: world, focusDuringResume: .appWithoutField)
        try await waitUntil("the text is copied") { world.copied == [ScriptedWorld.spoken] }
        XCTAssertEqual(world.resumesFinished, 0)
        XCTAssertEqual(world.pasted, [])
        try await waitUntil("the dictation ends") { dictation.state == .idle }
        world.releaseResumes()
    }

    private func assertDeliveredAfterTheResume(focusDuringResume answer: ScriptedFocus.Answer) async throws {
        let world = ScriptedWorld()
        let dictation = try await dictate(into: world, focusDuringResume: answer)
        try await assertDeliveryIsWaiting(world, dictation)

        world.focus.answer = .field
        world.releaseResumes()

        try await waitUntil("the text is pasted") { world.pasted == [ScriptedWorld.spoken] }
        XCTAssertEqual(world.copied, [])
        try await waitUntil("the dictation ends") { dictation.state == .idle }
    }

    private func assertDeliveryIsWaiting(_ world: ScriptedWorld, _ dictation: DictationCoordinator) async throws {
        try await waitUntil("delivery checks the field") { world.focus.deliveryChecks == 1 }
        try await Task.sleep(for: .milliseconds(DictationCoordinator.deliveryCheckDeadlineMilliseconds + 200))
        XCTAssertTrue(dictation.state.isWorking)
        XCTAssertEqual(world.pasted, [])
        XCTAssertEqual(world.copied, [])
    }

    private func dictate(
        into world: ScriptedWorld, focusDuringResume answer: ScriptedFocus.Answer
    ) async throws -> DictationCoordinator {
        world.transcribes = true
        let dictation = makeDictation(world, outputMode: .pasteIntoFocusedApp)
        try await record(dictation, world)
        world.focus.beginDelivery(answering: answer)
        dictation.finishRecordingAndTranscribe()
        return dictation
    }

    private func makeDictation(
        _ world: ScriptedWorld, outputMode: DictationOutputMode = .showInLokalBot
    ) -> DictationCoordinator {
        var initial = AppSettings()
        initial.dictationShowOverlay = false
        initial.dictationIntent = .transcribe
        initial.dictationOutputMode = outputMode
        let settings = SettingsStore(initialSettings: initial)
        let key = SymmetricKey(size: .bits256)
        return DictationCoordinator(
            storageRoot: root,
            settingsStore: settings,
            settingsProvider: { settings.current },
            makeTextEngine: { _ in throw CancellationError() },
            canStart: { true },
            onBusy: {},
            onError: { _ in },
            focusSnapshotExecutor: DictationFocusSnapshotExecutor(resolver: { [focus = world.focus] in focus.resolve() }),
            historyStore: DictationHistoryStore(root: root, encryptionKey: { key }),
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
    static let spoken = "Send the budget summary"
    let focus = ScriptedFocus()
    var holdsEngine = false
    var transcribes = false
    var somethingIsPlaying = true
    var playingBundleID = ScriptedFocus.bundleID
    fileprivate(set) var pasted: [String] = []
    private(set) var copied: [String] = []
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
            transcriptionEngine: { _ in ScriptedEngine(world: self) },
            transcribe: { _, _, _ in
                .init(
                    transcript: Transcript(
                        segments: [.init(start: 0, end: 1, speaker: "", text: Self.spoken)], engine: "Scripted"),
                    usedVocabularyPrompt: false)
            },
            makeInserter: { ScriptedInserter(world: self) },
            copyText: {
                self.copied.append($0)
                return true
            })
    }

    func releaseResumes() {
        holdsResumes = false
        heldResumes.forEach { $0.resume() }
        heldResumes.removeAll()
    }

    private func pause() -> MediaPlaybackController.PauseSession {
        events.append("pause")
        guard somethingIsPlaying else { return .empty }
        return .init(targets: [
            .init(controlBundleID: playingBundleID, processNames: ["Player"], resumeToken: "token"),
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
        if transcribes { return }
        throw CancellationError()
    }
}

@MainActor
private final class ScriptedInserter: DictationTextInserting {
    private let world: ScriptedWorld

    init(world: ScriptedWorld) {
        self.world = world
    }

    func insertViaPaste(
        _ text: String,
        fitToField: (@MainActor (String) async -> String)?,
        validateSource: @escaping @MainActor () async -> Bool,
        canPublish: @escaping @MainActor () -> Bool,
        revalidateAfterWaiting: @escaping @MainActor () async -> Bool
    ) async -> CotypingInserter.PasteOutcome {
        guard await validateSource(), !Task.isCancelled, canPublish() else { return .skipped }
        world.pasted.append(text)
        return .pasted
    }

    func typeInChunks(_ text: String) -> Bool { false }
}

private final class ScriptedFocus: @unchecked Sendable {
    enum Answer {
        case field, otherField, otherApp, secureField, appWithoutField, stalled
    }

    static let bundleID = "com.example.browser"
    private let condition = NSCondition()
    private var current = Answer.field
    private var delivering = false
    private var checks = 0

    var answer: Answer {
        get { condition.withLock { current } }
        set {
            condition.withLock {
                current = newValue
                condition.broadcast()
            }
        }
    }

    var deliveryChecks: Int { condition.withLock { checks } }

    func beginDelivery(answering answer: Answer) {
        condition.withLock {
            delivering = true
            current = answer
        }
    }

    func resolve() -> DictationFocusSnapshot? {
        condition.withLock {
            if delivering { checks += 1 }
            while current == .stalled { condition.wait() }
            let isOtherApp = current == .otherApp
            let key: String? = switch current {
            case .field: "field"
            case .otherField, .otherApp: "other"
            case .secureField, .appWithoutField, .stalled: nil
            }
            return DictationFocusSnapshot(
                processID: isOtherApp ? 999_998 : 999_999,
                bundleID: isOtherApp ? "com.example.other" : Self.bundleID,
                focusIdentityKey: key,
                isSecureOrBlocked: current == .secureField)
        }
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
