import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class ShadowLiveTests: XCTestCase {
    private func temporaryRoot() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: directory) }
        return directory
    }

    func testVoiceSelectionRequiresOneExactPhraseAndAnUnoccupiedReview() throws {
        let old = NSRange(location: 0, length: 0)
        let select = ShadowSelection.phrase("northwind")
        XCTAssertEqual(ShadowLiveIntent.parse("Select Northwind.", reviewing: false), .select(select))
        XCTAssertEqual(ShadowLiveIntent.parse("Select all.", reviewing: true), .unknown)
        XCTAssertEqual(ShadowLiveIntent.parse("Select Northwind?", reviewing: false), .unknown)
        let range = try select.range(in: "🌍 Northwind prototype", old: old)
        XCTAssertEqual(range, NSRange(location: 3, length: 9))
        XCTAssertEqual(try ShadowSelection.clear.range(in: "🌍 Northwind", old: range), NSRange(location: 12, length: 0))
        let split = ShadowSelection.phrase("north wind")
        XCTAssertEqual(try split.range(in: "🌍 Northwind prototype", old: old), range)
        XCTAssertThrowsError(try split.range(in: "North Wind. Northwind", old: old))
        XCTAssertThrowsError(try select.range(in: "Northwind2", old: old))
        XCTAssertThrowsError(try select.range(in: "Northwind Northwind", old: old))
        XCTAssertThrowsError(try ShadowSelection.phrase("a a").range(in: "a a a", old: old))
    }

    private func samples(_ parts: [(Float, Int)]) -> [Float] {
        parts.flatMap { Array(repeating: $0.0, count: $0.1 * 320) }
    }

    func testMultipleUtterancesSurviveIrregularMicrophoneChunks() {
        var endpoint = ShadowSpeechEndpoint()
        let raw = samples([(0, 24), (0.04, 10), (0, 8), (0.04, 15), (0, 21), (0.15, 12), (0, 18)])
        var events: [ShadowSpeechEndpoint.Event] = []
        for position in stride(from: 0, to: raw.count, by: 517) {
            events += endpoint.feed(Array(raw[position..<min(raw.count, position + 517)]))
        }
        guard events.count == 8, case .began = events[0], case .candidate(let partial) = events[1],
              case .resumed = events[2], case .candidate(let first) = events[3], case .utterance = events[4],
              case .began = events[5], case .candidate(let second) = events[6], case .utterance = events[7] else {
            return XCTFail("Expected two complete phrases")
        }
        XCTAssertEqual(partial.filter { $0 == 0.04 }.count, 10 * 320)
        XCTAssertEqual(first.filter { $0 == 0.04 }.count, 25 * 320)
        XCTAssertEqual(second.filter { $0 == 0.15 }.count, 12 * 320)
    }

    func testOverflowAndSingleNoisesCannotExecutePartOfAnInstruction() {
        var endpoint = ShadowSpeechEndpoint()
        XCTAssertTrue(endpoint.feed(samples([(0.002, 50), (0.2, 1), (0, 40)])).isEmpty)
        for duration in [4, 900] {
            let events = endpoint.feed(samples([(0.2, duration), (0, 25)]))
            guard events.count == 2, case .began = events[0], case .rejected = events[1] else {
                return XCTFail("Reject the entire utterance")
            }
        }
        guard case .utterance = endpoint.feed(samples([(0.04, 20), (0, 18)])).last else {
            return XCTFail("Must recover after a quiet interval")
        }
    }

    func testSteadyFanAfterSpeechEscapesAndSoftTrailingWordResumes() {
        var endpoint = ShadowSpeechEndpoint()
        let fan = endpoint.feed(samples([(0.2, 20), (0.025, 45)]))
        guard fan.count == 3, case .began = fan[0], case .candidate = fan[1], case .utterance = fan[2] else {
            return XCTFail("Steady fan after speech must escape cleanly")
        }
        XCTAssertTrue(endpoint.feed(samples([(0.025, 60)])).isEmpty)
        let follow = endpoint.feed(samples([(0.2, 15), (0.025, 20)]))
        guard follow.count == 3, case .began = follow[0], case .candidate = follow[1], case .utterance = follow[2] else {
            return XCTFail("Next utterance must end on raised noise floor")
        }

        var trailing = ShadowSpeechEndpoint()
        let events = trailing.feed(samples([(0.08, 15), (0, 8), (0.005, 4), (0, 18)]))
        guard events.count == 5, case .began = events[0], case .candidate = events[1],
              case .resumed = events[2], case .candidate = events[3], case .utterance = events[4] else {
            return XCTFail("Soft trailing word must cancel premature candidate")
        }
    }

    func testDrainingTheMicrophoneIsDestructiveAndBounded() throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1))
        let raw = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 8000))
        raw.frameLength = raw.frameCapacity
        let audio = try XCTUnwrap(raw.floatChannelData?[0])
        audio.update(repeating: 0.4, count: 8000)
        let input = try ShadowAudioBuffer(format: format)
        input.append(raw)
        XCTAssertEqual(try input.takePending().count, 8000, accuracy: 32)
        XCTAssertEqual(try input.takePending(), [])
        for _ in 0..<5 { input.append(raw) }
        XCTAssertThrowsError(try input.takePending())
    }

    func testOnlyAnExplicitConfirmationInReviewApproves() {
        for text in ["Confirm insert.", "Confirm. Insert.", "Confirm insertion!", "Insert the draft"] {
            XCTAssertEqual(ShadowLiveIntent.parse(text, reviewing: false), .unknown)
            XCTAssertEqual(ShadowLiveIntent.parse(text, reviewing: true), .confirm)
        }
        for text in ["Yes.", "Insert it", "Confirm insert?", "Don't confirm insert", "Do not confirm. Insert.",
                     "Do not insert the draft.", "Confirm and search.", "Insert the draft?", "Confirm insert then stop", "Click Bold", "Insert hello"] {
            XCTAssertEqual(ShadowLiveIntent.parse(text, reviewing: true, last: .bold), .unknown)
        }
        XCTAssertEqual(ShadowLiveIntent.parse("Cancel draft", reviewing: true), .discard)
        XCTAssertEqual(ShadowLiveIntent.parse("Keep only the first sentence", reviewing: true), .edit)
        XCTAssertEqual(ShadowLiveIntent.parse("Stop listening!", reviewing: true), .end)
    }

    func testQuestionsAreReadOnlyAndVoiceFollowupsNeedAKnownControl() {
        XCTAssertEqual(ShadowLiveIntent.parse("What changed?", reviewing: false), .ask)
        XCTAssertEqual(ShadowLiveIntent.parse("Write a reply to this.", reviewing: false), .ask)
        XCTAssertEqual(ShadowLiveIntent.parse("Draft a summary.", reviewing: false), .ask)
        XCTAssertTrue(ShadowLiveIntent.replying("write a reply to this message"))
        XCTAssertFalse(ShadowLiveIntent.replying("draft a summary of the reply"))
        XCTAssertFalse(ShadowLiveIntent.replying("rewrite this response"))
        XCTAssertEqual(ShadowLiveIntent.parse("What is selected?", reviewing: false), .ask)
        XCTAssertEqual(ShadowLiveIntent.parse("Turn it on.", reviewing: false), .unknown)
        XCTAssertEqual(ShadowLiveIntent.parse("Turn it on.", reviewing: false, last: .bold), .command(.change(.bold, true)))
        XCTAssertEqual(ShadowLiveIntent.parse("Turn it on.", reviewing: false, last: .zoomIn), .unknown)
    }

    func testEveryPageMustBeVisibleBeforeFreshSpeechAndRevisionResetsReview() {
        let text = String(repeating: "Example 字幕\t\n", count: 37)
        var pages = ShadowLivePages(text)
        XCTAssertEqual(pages.pages.joined(), text)
        let now = ContinuousClock.now
        for index in pages.pages.indices {
            let token = UUID()
            pages.present(token)
            pages.rendered(UUID(), at: now)
            pages.navigate(forward: true)
            XCTAssertEqual(pages.index, index)
            XCTAssertFalse(pages.confirmable(at: now + .seconds(1)))
            pages.rendered(token, at: now)
            XCTAssertFalse(pages.confirmable(at: now))
            XCTAssertEqual(pages.confirmable(at: now + .milliseconds(250)), !pages.hasNext)
            pages.navigate(forward: true)
        }
        pages = ShadowLivePages("Rewritten.")
        XCTAssertFalse(pages.confirmable(at: now + .seconds(1)))
    }

    func testSensitivePixelsAreRejectedBeforeTrimming() throws {
        let beginning = ShadowLiveScene.Line(label: "Project Northwind", box: .zero)
        let secret = ShadowLiveScene.Line(label: "password=hunter2222", box: .zero)
        XCTAssertEqual(try ShadowLiveScene.checked([beginning]).count, 1)
        XCTAssertThrowsError(try ShadowLiveScene.checked(Array(repeating: beginning, count: 210) + [secret]))
    }

    func testPrivateAndUnknownWindowsAreRejected() {
        var info = ScreenContextPrivacy.Observation(
            appName: "TextEdit", bundleIdentifier: "com.apple.TextEdit", windowTitle: "Notes",
            sourceURL: nil, focusedSecureField: false)
        func allowed() -> Bool {
            ShadowLiveWindow.permits(info, excluded: ["Passwords"], domains: ["internal.test"])
        }
        XCTAssertTrue(allowed())
        info.focusedSecureField = nil
        XCTAssertFalse(allowed())
        info.focusedSecureField = false
        info.containsSecureField = true
        XCTAssertFalse(allowed())
        info.containsSecureField = false
        info.framedURLs = ["https://internal.test/secret"]
        XCTAssertFalse(allowed())
        info.framedURLs = []
        info.bundleIdentifier = "com.apple.Safari"
        XCTAssertFalse(allowed())
        info.bundleIdentifier = "com.apple.TextEdit"
        info.appName = "Passwords"
        XCTAssertFalse(allowed())
    }

    func testLabelLookupsSkipPixelsOnlyForRecognizedTextWithoutVisualQualifiers() throws {
        let frame = ShadowLiveScene.Frame(signature: [], jpeg: Data([7]), words: "Release version 4.0. Project Northwind")
        let view = ShadowLiveScene(current: frame, previous: nil)
        for question in ["What is the project name?", "What's the version?"] {
            let request = try view.evidence(question, vision: true)
            XCTAssertTrue(request.images.isEmpty)
            XCTAssertTrue(request.prompt.contains(frame.words))
        }
        for question in ["What is the title?", "What color is the project name?",
                         "Read the version on the left", "What changed in the version?"] {
            XCTAssertEqual(try view.evidence(question, vision: true).images.map(\.data), [frame.jpeg])
        }
    }

    func testOnlyAChangeQuestionIncludesEarlierPixelsAndText() throws {
        let old = ShadowLiveScene.Frame(signature: [], jpeg: Data([1]), words: "Earlier")
        let new = ShadowLiveScene.Frame(signature: [], jpeg: Data([2]), words: "Now")
        let scene = ShadowLiveScene(current: new, previous: old)
        let baseline = ShadowLiveScene.Frame(signature: [], jpeg: Data([3]), words: "Last question")
        let followUp = try scene.since(baseline).evidence("What changed?", vision: true)
        XCTAssertEqual(followUp.images.map(\.data), [baseline.jpeg, new.jpeg])
        XCTAssertFalse(followUp.prompt.contains("Earlier\nCurrent"))
        let question = try scene.evidence("What do I see?", vision: true)
        XCTAssertEqual(question.images.map(\.data), [new.jpeg])
        XCTAssertFalse(question.prompt.contains("Earlier\nCurrent"))
        let compare = try scene.evidence("What changed?", vision: true)
        XCTAssertEqual(compare.images.map(\.data), [old.jpeg, new.jpeg])
        XCTAssertTrue(compare.prompt.contains("Earlier\nCurrent"))
        XCTAssertTrue(try scene.evidence("What changed?", vision: false).images.isEmpty)
    }

    func testAVisibleLabelCanOnlyGuideAndAnAnswerRequiresAReview() throws {
        let line = ShadowLiveScene.Line(label: "Project Northwind", box: CGRect(x: 0.1, y: 0.2, width: 0.5, height: 0.25))
        var frame = ShadowLiveScene.Frame(signature: [], jpeg: Data([1]), words: "Northwind", lines: [line])
        let rect = CGRect(x: 50, y: 30, width: 400, height: 200)
        let scene = ShadowLiveScene(current: frame, previous: nil)
        let location = try scene.locate("Northwind!", in: rect)
        XCTAssertEqual(location.minY, 140, accuracy: 0.001)
        XCTAssertEqual(location.minX, 90, accuracy: 0.001)
        XCTAssertThrowsError(try scene.locate("North", in: rect))
        frame.lines.append(line)
        XCTAssertThrowsError(try ShadowLiveScene(current: frame, previous: nil).locate("Northwind", in: rect))
        XCTAssertEqual(ShadowLiveIntent.parse("Show me Northwind.", reviewing: false), .point("northwind"))
        XCTAssertEqual(ShadowLiveIntent.parse("Click Northwind.", reviewing: false), .unknown)
        XCTAssertEqual(ShadowLiveIntent.parse("Insert that.", reviewing: false), .insertAnswer)
        XCTAssertEqual(ShadowLiveIntent.parse("Insert that.", reviewing: true), .unknown)
        XCTAssertEqual(ShadowLiveIntent.parse("Type Northwind.", reviewing: false), .command(.insert("Northwind.")))
        XCTAssertTrue(try scene.evidence("What about now?", vision: true, prior: "previous exchange").prompt.contains("previous exchange"))
        XCTAssertFalse(try scene.evidence("What changed?", vision: true, prior: "previous exchange").prompt.contains("previous exchange"))
    }

    func testGeneratedTextRemovesModelDelimitersBeforeReview() throws {
        for output in ["  Ready. ", "</think>Ready.", "<think>other</think>\nReady."] {
            XCTAssertEqual(try ShadowLocalDraft.generatedText(output), "Ready.")
        }
        for output in ["</think>", "<think>unfinished", "before</think>after", "</think></think>after"] {
            XCTAssertThrowsError(try ShadowLocalDraft.generatedText(output))
        }
    }

    func testNameHintsCanOnlyRepairOneWordOfARevision() {
        let edit = "Remove the sentence about mirror. Keep the first sentence."
        let fixed = "Remove the sentence about Mira. Keep the first sentence."
        let names = "Mira, Friday, Cobalt, Insert"
        XCTAssertTrue(ShadowLiveIntent.nameCorrection(edit, fixed, names))
        XCTAssertFalse(ShadowLiveIntent.nameCorrection(edit, fixed, "Friday"))
        for other in [
            "Insert the draft.", "Stop.", "Open meeting.",
            "Remove the sentence about Mira. Keep the last sentence.",
            "Add the sentence about Mira. Keep the first sentence."
        ] {
            XCTAssertFalse(ShadowLiveIntent.nameCorrection(edit, other, names))
            XCTAssertFalse(ShadowLiveIntent.nameCorrection(other, fixed, names))
        }
        XCTAssertFalse(ShadowLiveIntent.nameCorrection("Drop Friday", "Drop Mira", names))
        XCTAssertFalse(ShadowLiveIntent.nameCorrection("Drop Mira", "Add Mira", "Add"))
    }

    func testShadowModelPreferenceDoesNotGrantAccess() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertEqual(legacy.shadowLiveModel, .automatic)
        for model in ShadowLiveModel.allCases {
            var value = legacy
            value.shadowLiveModel = model
            let data = try JSONEncoder().encode(value)
            let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
            XCTAssertEqual(json["shadowLiveModel"] as? String, model.rawValue)
            let copy = try JSONDecoder().decode(AppSettings.self, from: data)
            XCTAssertEqual(copy.shadowLiveModel, model)
            XCTAssertFalse(copy.shadowLocalEnabled || copy.shadowLiveEnabled)
            XCTAssertFalse(copy.shadowControlEnabled || copy.shadowMeetingsEnabled)
        }
    }

    func testShadowSearchDisplaysTheModelPickerLabelAndValue() throws {
        let descriptor = try XCTUnwrap(SettingDescriptor.all.first { $0.id == "settings.shadowLiveModel" })
        XCTAssertEqual(descriptor.displayTitle, "Model")
        var settings = AppSettings()
        for model in ShadowLiveModel.allCases {
            settings.shadowLiveModel = model
            XCTAssertEqual(descriptor.currentValue(in: settings, language: .english), model.label)
        }
    }

    func testAutomaticUsesCompletePairsOnCapableHardwareAndRespectsPins() {
        let router = ShadowLiveRouter()
        let memory = UInt64(48) << 30
        XCTAssertEqual(router.choose(.automatic, memory: memory, accelerated: true) { _ in true }, .qwen4)
        XCTAssertEqual(router.choose(.automatic, memory: memory, accelerated: false) { _ in true }, .compact)
        XCTAssertEqual(router.choose(.automatic, memory: memory / 2, accelerated: true) { _ in true }, .compact)
        XCTAssertEqual(router.choose(.automatic, memory: memory, accelerated: true) { $0 == .compact }, .compact)
        XCTAssertNil(router.choose(.automatic, memory: memory, accelerated: false) { $0 == .qwen4 })
        XCTAssertNil(router.choose(.automatic, memory: memory, accelerated: true) { _ in false })
        XCTAssertEqual(router.choose(.compact, memory: memory, accelerated: true) { _ in true }, .compact)
        XCTAssertEqual(router.choose(.qwen4, memory: 0, accelerated: false) { _ in false }, .qwen4)
    }

    func testAutomaticDoesNotMixProjectorsOrUsePartialDownloads() throws {
        let root = try temporaryRoot()
        let storage = StorageManager(rootURL: root)
        let folder = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let large = try XCTUnwrap(ModelCatalog.entry(id: ShadowLiveModel.qwen4.rawValue))
        let small = try XCTUnwrap(ModelCatalog.entry(id: ShadowLiveModel.compact.rawValue))
        let lens = try XCTUnwrap(small.visionProjector)
        let missing = try XCTUnwrap(large.files.last)
        let magic = Data("GGUF".utf8)
        for file in large.files.dropLast() {
            try magic.write(to: folder.appendingPathComponent(file.fileName))
        }
        try magic.write(to: folder.appendingPathComponent(lens.fileName))
        XCTAssertNil(ModelCatalog.localURL(for: large, storage: storage))
        try magic.write(to: folder.appendingPathComponent(missing.fileName))
        XCTAssertNotNil(ModelCatalog.localURL(for: large, storage: storage))
        XCTAssertNil(ModelCatalog.localVisionProjectorURL(for: large, storage: storage))
        let router = ShadowLiveRouter()
        XCTAssertNil(router.resolve(.automatic, storage: storage))
        try magic.write(to: folder.appendingPathComponent(small.fileName))
        XCTAssertEqual(router.resolve(.automatic, storage: storage), .compact)
    }

    func testRepeatedSlowRepliesChangeTheNextChoiceOnly() {
        let router = ShadowLiveRouter()
        func automatic() -> ShadowLiveModel? {
            router.choose(.automatic, memory: UInt64(48) << 30, accelerated: true) { _ in true }
        }
        let session = automatic()
        router.observe(model: session, frames: 1, elapsed: .seconds(1))
        router.observe(model: session, frames: 2, elapsed: .milliseconds(1999))
        router.observe(model: session, frames: 2, elapsed: .seconds(2))
        XCTAssertEqual(automatic(), .qwen4)
        router.observe(model: session, frames: 0, elapsed: .seconds(1))
        XCTAssertEqual(session, .qwen4)
        XCTAssertEqual(automatic(), .compact)
        router.observe(model: .compact, frames: 1, elapsed: .milliseconds(800))
        XCTAssertEqual(automatic(), .compact)
        router.observe(model: .qwen4, frames: 1, elapsed: .milliseconds(800))
        XCTAssertEqual(automatic(), .qwen4)
        router.observe(model: .qwen4, frames: 1, elapsed: nil)
        XCTAssertEqual(automatic(), .compact)
    }

    func testLiteralRevisionsWorkOnlyInLiveControlModeWithoutMeetingConsent() async throws {
        var settings = AppSettings()
        settings.shadowEnabled = true
        settings.shadowLocalEnabled = true
        settings.shadowLiveEnabled = true
        let storage = StorageManager(rootURL: try temporaryRoot())
        let draft = ShadowLocalDraft(text: "First. Second.", source: nil)
        do {
            _ = try await draft.revise("Keep only the first sentence.", settings: settings, storage: storage)
            XCTFail("Missing document grant")
        } catch ShadowControlError.restricted {}
        settings.shadowControlEnabled = true
        let revised = try await draft.revise("Keep only the first sentence.", settings: settings, storage: storage)
        XCTAssertEqual(revised.text, "First.")
        XCTAssertNil(revised.source)
    }
}
