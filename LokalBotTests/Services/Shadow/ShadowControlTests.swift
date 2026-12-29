import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class ShadowControlTests: XCTestCase {
    private struct Example: Decodable {
        let text: String
        let op: String
        let value: String?
    }

    func testSharedDesktopCommandCorpus() throws {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "commands", withExtension: "json"))
        let cases = try JSONDecoder().decode([Example].self, from: Data(contentsOf: url))
        XCTAssertGreaterThan(cases.count, 40)
        for sample in cases {
            let expected: ShadowCommand?
            let value = sample.value ?? ""
            switch sample.op {
            case "stop": expected = .stop
            case "insert": expected = .insert(value)
            case "meeting": expected = .meeting(value)
            case "yesterday": expected = .meeting(value, yesterday: true)
            case "show": expected = .show(try XCTUnwrap(ShadowControl(rawValue: value)))
            case "toggle", "zoom", "on", "off":
                expected = .change(
                    try XCTUnwrap(ShadowControl(rawValue: value)),
                    sample.op == "on" ? true : sample.op == "off" ? false : nil)
            case "reject": expected = nil
            default: return XCTFail("Unknown fixture")
            }
            XCTAssertEqual(ShadowCommand.parse(sample.text), expected, sample.text)
        }
        XCTAssertNil(ShadowCommand.parse("Insert " + String(repeating: "x", count: 4096)))
    }

    func testExamplesUseSupportedControlsAndRespectConsent() {
        let guide = ShadowCommand.examples(control: false, canInsert: true, meetings: true) { $0.isZoom ? true : nil }
        XCTAssertEqual(guide, ["Show Zoom in", "Show Zoom out"])
        let editor = ShadowCommand.examples(control: true, canInsert: true, meetings: false) { name in
            switch name {
            case .bold: true
            case .italic: false
            default: nil
            }
        }
        XCTAssertEqual(editor, ["Insert hello", "Click Bold", "Show Italic"])
        let plain = ShadowCommand.examples(control: true, canInsert: true, meetings: true) { _ in nil }
        XCTAssertEqual(plain, ["Insert hello", "Draft from meeting Northwind"])
        for example in guide + editor + plain { XCTAssertNotNil(ShadowCommand.parse(example)) }
    }

    func testCommitIsSingleUseAndRequiresLiveControlPermission() throws {
        let stopped = ShadowPermit(control: true)
        stopped.cancel()
        XCTAssertThrowsError(try stopped.admit())
        XCTAssertThrowsError(try ShadowPermit(control: false).admit())
        XCTAssertThrowsError(try ShadowPermit(control: true, duration: .zero).admit())
        let allowed = ShadowPermit(control: true)
        try allowed.check()
        try allowed.admit()
        XCTAssertThrowsError(try allowed.admit())
    }

    func testGrantsAreOffForExistingSettingsAndRoundTripIndependently() throws {
        let data = Data(#"{"shadowEnabled":true,"shadowAllowMemoryTools":true}"#.utf8)
        var settings = try JSONDecoder().decode(AppSettings.self, from: data)
        XCTAssertFalse(settings.shadowLocalEnabled)
        XCTAssertFalse(settings.shadowLiveEnabled)
        XCTAssertFalse(settings.shadowControlEnabled)
        XCTAssertFalse(settings.shadowMeetingsEnabled)
        settings.shadowLocalEnabled = true
        settings.shadowControlEnabled = true
        let copy = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertTrue(copy.shadowLocalEnabled)
        XCTAssertFalse(copy.shadowLiveEnabled)
        XCTAssertTrue(copy.shadowControlEnabled)
        XCTAssertFalse(copy.shadowMeetingsEnabled)
    }

    func testEachNewGrantRequiresApprovalFromAnExternalSettingsRequest() throws {
        for key in ["shadowLocalEnabled", "shadowLiveEnabled", "shadowControlEnabled", "shadowMeetingsEnabled"] {
            let spec = try XCTUnwrap(SettingRegistry.spec(for: key))
            XCTAssertEqual(spec.classify(from: false, to: true), .widening)
        }
    }

    func testMeetingMustBeUniqueFinishedAndOwned() throws {
        var item = Meeting(id: UUID(), title: "Northwind", appName: "Test",
                           startedAt: Date(), endedAt: nil, relativePath: "meetings/a")
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "wind", in: [item]))
        item.endedAt = Date()
        XCTAssertEqual(try ShadowLocalDraft.meeting(named: "NORTHWIND.", in: [item]).id, item.id)
        XCTAssertEqual(try ShadowLocalDraft.meeting(named: "North Wind", in: [item]).id, item.id)
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "wind", in: [item]))
        var second = Meeting(id: UUID(), title: "North Wind design", appName: "Test",
                             startedAt: Date(), endedAt: Date(), relativePath: "meetings/b")
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "Northwind", in: [item, second]))
        second.mergedIntoMeetingID = item.id
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "design", in: [item, second]))
        second.mergedIntoMeetingID = nil
        second.relativePath = "../outside"
        XCTAssertThrowsError(try ShadowLocalDraft.notes(for: second, in: temporaryRoot())) {
            XCTAssertEqual($0 as? ShadowControlError, .restricted)
        }
    }

    func testYesterdayUsesOneLocalCalendarDayAndRequiresAUniqueTitle() throws {
        let now = Date()
        let previous = try XCTUnwrap(Calendar.current.date(byAdding: .day, value: -1, to: now))
        let item = Meeting(id: UUID(), title: "Northwind", appName: "Test",
                           startedAt: previous, endedAt: previous, relativePath: "meetings/a")
        let other = Meeting(id: UUID(), title: "Northwind", appName: "Test",
                            startedAt: now, endedAt: now, relativePath: "meetings/b")
        let found = try ShadowLocalDraft.meeting(named: "northwind", in: [item, other], yesterday: true, now: now)
        XCTAssertEqual(found.id, item.id)
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "northwind", in: [other], yesterday: true, now: now))
        XCTAssertThrowsError(try ShadowLocalDraft.meeting(named: "northwind", in: [item, item], yesterday: true, now: now))
    }

    func testLocalSentenceEditsAndBoundedVocabulary() {
        let notes = ShadowLocalDraft.Source(id: UUID(), label: "Notes")
        let draft = ShadowLocalDraft(text: "The ship is ready. Jane will follow up.", source: notes)
        XCTAssertEqual(draft.sentenceEdit("Keep only the first sentence."), "The ship is ready.")
        XCTAssertEqual(draft.sentenceEdit("Drop the first sentence!"), "Jane will follow up.")
        XCTAssertNil(draft.sentenceEdit("Drop the first sentence?"))
        XCTAssertNil(ShadowLocalDraft(text: "Ask Dr. James. Wait for a reply.", source: notes)
            .sentenceEdit("Remove the last sentence."))
        let names = ShadowLocalDraft(text: "Jan met Li, Jan, <|assistant|> and Oskar. 701", source: notes)
        XCTAssertEqual(names.revisionVocabulary, "Jan, Oskar")
    }

    func testReadingNotesRejectsAliasesAndOversizedFiles() throws {
        let root = try temporaryRoot()
        let storage = StorageManager(rootURL: root)
        let meeting = Meeting(id: UUID(), title: "Northwind", appName: "Test",
                              startedAt: Date(), endedAt: Date(), relativePath: "meetings/2026/12/fixture")
        let folder = meeting.folderURL(in: storage)
        let source = folder.appendingPathComponent(MeetingNotes.fileName)
        let other = root.appendingPathComponent("other.md")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try storage.saveMeta(meeting)
        try "Other notes".write(to: other, atomically: true, encoding: .utf8)
        try FileManager.default.createSymbolicLink(at: source, withDestinationURL: other)
        XCTAssertThrowsError(try ShadowLocalDraft.notes(for: meeting, in: root))
        try FileManager.default.removeItem(at: source)
        try Data(repeating: 65, count: 1_048_577).write(to: source)
        XCTAssertThrowsError(try ShadowLocalDraft.notes(for: meeting, in: root))
        try " Approved notes ".write(to: source, atomically: true, encoding: .utf8)
        XCTAssertEqual(try ShadowLocalDraft.notes(for: meeting, in: root), "Approved notes")
        var changed = meeting
        changed.title = "New title"
        try storage.saveMeta(changed)
        XCTAssertThrowsError(try ShadowLocalDraft.notes(for: meeting, in: root)) {
            XCTAssertEqual($0 as? ShadowControlError, .changed)
        }
        changed = meeting
        changed.sampleID = "sample"
        try storage.saveMeta(changed)
        XCTAssertThrowsError(try ShadowLocalDraft.notes(for: meeting, in: root)) {
            XCTAssertEqual($0 as? ShadowControlError, .changed)
        }
    }

    func testSimpleRevisionSkipsWritingProgressAndKeepsTheCitedNotes() async throws {
        let storage = StorageManager(rootURL: try temporaryRoot())
        var settings = AppSettings()
        settings.shadowEnabled = true
        settings.shadowLocalEnabled = true
        settings.shadowControlEnabled = true
        settings.shadowMeetingsEnabled = true
        let draft = ShadowLocalDraft(text: "We agreed. Mira will follow up.", source: .init(id: UUID(), label: "Notes"))
        let result = try await draft.revise("Keep only the first sentence", settings: settings, storage: storage) {
            XCTFail("A local sentence edit must not open a writing progress window")
        }
        XCTAssertEqual(result.text, "We agreed.")
        XCTAssertEqual(result.source, draft.source)
        var generating = false
        do {
            _ = try await draft.revise("Make it friendlier", settings: settings, storage: storage) { generating = true }
            XCTFail("The temporary library has no writing model")
        } catch ShadowControlError.missingWriter {}
        XCTAssertTrue(generating)
    }

    func testSpokenRevisionRequiresAnAuthorizedMeetingAndHandlesStopBeforeLoadingAModel() async throws {
        let storage = StorageManager(rootURL: try temporaryRoot())
        let draft = ShadowLocalDraft(text: "Keep this text", source: .init(id: UUID(), label: "Northwind"))
        var settings = AppSettings()
        settings.shadowEnabled = true
        settings.shadowLocalEnabled = true
        settings.shadowControlEnabled = true
        do {
            _ = try await draft.revise("Shorten", settings: settings, storage: storage)
            XCTFail("No grant")
        } catch ShadowControlError.restricted {}
        settings.shadowMeetingsEnabled = true
        do {
            _ = try await draft.revise("Cancel.", settings: settings, storage: storage)
            XCTFail("Stop should cancel")
        } catch ShadowControlError.cancelled {}
        do {
            _ = try await ShadowLocalDraft(text: "Literal", source: nil)
                .revise("Shorten", settings: settings, storage: storage)
            XCTFail("Literal insertion has no meeting source")
        } catch ShadowControlError.unsupported {}
    }

    func testLocalCommandsUseTheDefaultV5SpeechModelWhenItIsTheOnlyOneInstalled() throws {
        let root = try temporaryRoot()
        let weights = QwenLlamaASR.accuracyLokalBotV5
        try FileManager.default.createDirectory(at: weights.modelRoot(appSupport: root), withIntermediateDirectories: true)
        try Data("GGUF".utf8).write(to: weights.url(for: weights.model, appSupport: root))
        XCTAssertThrowsError(try QwenASREngine.installedForCommands(preferred: .recommended, root: root))

        try Data("GGUF".utf8).write(to: weights.url(for: weights.projector, appSupport: root))
        let engine = try QwenASREngine.installedForCommands(preferred: .recommended, root: root)
        XCTAssertTrue(engine === QwenASREngine.accuracyLokalBotV5)
    }

    func testSpeechRequiresExistingWeightsAndNoRemoteTransport() async throws {
        let root = try temporaryRoot()
        XCTAssertThrowsError(try QwenASREngine.installedForCommands(preferred: .recommended, root: root))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path), [])
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        let execution = ThinkExecution(storage: StorageManager(rootURL: root)) { _, _ in
            XCTFail("A remote backend must be rejected before preparation")
            throw ShadowControlError.unavailable
        }
        do {
            _ = try await execution.makeTextEngine(settings, onDeviceOnly: true)
            XCTFail("Expected refusal")
        } catch ThinkExecutionError.invalidConfiguration {}
        let local = try XCTUnwrap(URL(string: "http://127.0.0.1:1234"))
        let remote = try XCTUnwrap(URL(string: "https://example.invalid:1234"))
        do {
            _ = try await sendInferenceRequest(URLRequest(url: remote), base: local, onDevice: true)
            XCTFail("Expected refusal")
        } catch TextEngineError.unavailable {}
    }

    func testLocalTransportPinsPortAndDisablesCookiesAndCaching() throws {
        let base = try XCTUnwrap(URL(string: "http://127.0.0.1:1234/v1"))
        let request = URLRequest(url: base.appendingPathComponent("chat/completions"))
        let local = try InferenceURLSession.local(for: request, base: base)
        XCTAssertFalse(local.configuration.httpShouldSetCookies)
        XCTAssertNil(local.configuration.urlCache)
        XCTAssertEqual(local.configuration.connectionProxyDictionary?.count, 0)
        for value in ["http://127.0.0.1:1235", "https://127.0.0.1:1234", "http://localhost:1234",
                      "http://user@127.0.0.1:1234", "http://127.0.0.1.example.invalid:1234"] {
            let url = try XCTUnwrap(URL(string: value))
            XCTAssertThrowsError(try InferenceURLSession.local(for: URLRequest(url: url), base: base))
        }
    }

    func testVoiceBufferResamplesAndRejectsSilenceOverflowAndReuse() throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 1))
        let input = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 24000))
        input.frameLength = input.frameCapacity
        let audio = try XCTUnwrap(input.floatChannelData?[0])
        audio.update(repeating: 0, count: 24000)
        let silent = try ShadowAudioBuffer(format: format)
        silent.append(input)
        XCTAssertThrowsError(try silent.finish())
        audio.update(repeating: 0.5, count: 24000)
        let accepted = try ShadowAudioBuffer(format: format)
        accepted.append(input)
        XCTAssertEqual(try accepted.finish().count, 8000, accuracy: 128)
        XCTAssertThrowsError(try accepted.finish())
        let overflow = try ShadowAudioBuffer(format: format)
        for _ in 0..<32 { overflow.append(input) }
        XCTAssertThrowsError(try overflow.finish())
    }

    func testGuideAndReviewCannotAccidentallyDispatchText() throws {
        func plan(_ command: ShadowCommand, _ control: Bool = true, _ insert: Bool = true,
                  _ meetings: Bool = false) throws -> ShadowPlan {
            try ShadowPlan(command: command, control: control, canInsert: insert, meetings: meetings)
        }
        XCTAssertEqual(try plan(.change(.bold, true), false), .ready(.locate(.bold)))
        XCTAssertEqual(try plan(.show(.bold)), .ready(.locate(.bold)))
        XCTAssertEqual(try plan(.change(.bold, nil)), .ready(.change(.bold, nil)))
        XCTAssertThrowsError(try plan(.insert("word"), false))
        XCTAssertThrowsError(try plan(.insert("word"), true, false))
        XCTAssertThrowsError(try plan(.meeting("Demo")))
        XCTAssertThrowsError(try plan(.meeting("Demo"), false, true, true))
        XCTAssertThrowsError(try plan(.stop))
        XCTAssertEqual(try plan(.meeting("Demo"), true, true, true), .draft("Demo"))
        XCTAssertEqual(try plan(.insert("click Send")), .review("click Send"))
    }

    func testDocumentBindingLimitsAndUnicodeCaret() throws {
        typealias Field = ShadowDocument.Field
        let text = "👋 café"
        let original = Field(text: text, range: NSRange(location: 2, length: 0), editable: true)
        XCTAssertEqual(try original.inserting("!"), "👋! café")
        let selected = Field(text: text, range: NSRange(location: 0, length: 2), editable: true)
        XCTAssertNotEqual(original, selected)
        XCTAssertThrowsError(try selected.inserting("test"))
        XCTAssertThrowsError(try Field(text: text, range: original.range, editable: false).inserting("test"))
        XCTAssertThrowsError(try Field(text: text, range: NSRange(location: 1, length: 0), editable: true).inserting("test"))
        XCTAssertThrowsError(try original.inserting("\u{202E}hello"))
        XCTAssertThrowsError(try ShadowDocument.Application.trusted(
            bundle: "com.apple.TextEdit", path: "/tmp/TextEdit.app"))
        XCTAssertThrowsError(try ShadowDocument.Application.trusted(
            bundle: "com.apple.Safari", path: "/System/Applications/Safari.app"))
        XCTAssertEqual(try ShadowDocument.Application.trusted(
            bundle: "com.apple.TextEdit", path: "/System/Applications/TextEdit.app"), .textEdit)
    }

    private func temporaryRoot() throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: directory) }
        return directory
    }
}
