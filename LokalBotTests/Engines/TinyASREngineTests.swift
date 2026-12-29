import XCTest
@testable import LokalBot

final class TinyASREngineTests: XCTestCase {
    func testRuntimeVersionIsV10() {
        XCTAssertEqual(TinyASREngine.runtimeVersion(), 10)
    }

    func testCatalogPinsAndLanguageRouting() throws {
        let allFiles = [TinyASRCatalog.sileroVad, TinyASRCatalog.tinylid] + TinyASRCatalog.packs.map(\.file)
        XCTAssertEqual(TinyASRCatalog.packs.count, 37)
        XCTAssertEqual(allFiles.count, 39)
        XCTAssertEqual(Set(allFiles.map(\.name)).count, 39)
        for file in allFiles {
            XCTAssertGreaterThan(file.bytes, 0, file.name)
            XCTAssertEqual(file.sha256.count, 64, file.name)
            XCTAssertTrue(file.sha256.allSatisfy { $0.isHexDigit && !$0.isUppercase }, file.name)
        }
        XCTAssertEqual(
            TinyASRCatalog.baseDownloadBytes,
            TinyASRCatalog.sileroVad.bytes + TinyASRCatalog.tinylid.bytes + TinyASRCatalog.defaultPack.file.bytes)
        XCTAssertEqual(
            String(format: "%.0f MB", Double(TinyASRCatalog.baseDownloadBytes) / 1e6),
            TranscriptionModelChoice.tinyASR.sizeLabel)

        for code in LanguageCode.transcriptionSupported {
            XCTAssertNotNil(TinyASRCatalog.route(languageCode: code.rawValue), code.rawValue)
        }

        let expectedRoutes: [(String, String, String)] = [
            ("en", "en-ru-uk", "en"),
            ("en-US", "en-ru-uk", "en"),
            ("ru", "en-ru-uk", "ru"),
            ("uk", "en-ru-uk", "uk"),
            ("sr", "bg-sr-hr-bs-sl-mk", "sr_latn"),
            ("sr-Cyrl", "bg-sr-hr-bs-sl-mk", "sr"),
            ("cnr", "bg-sr-hr-bs-sl-mk", "bs"),
            ("bcms", "bg-sr-hr-bs-sl-mk", "bs"),
            ("bs", "bg-sr-hr-bs-sl-mk", "bs"),
            ("hr", "bg-sr-hr-bs-sl-mk", "hr"),
            ("no", "nl-sv-no-da-is-af", "no-Bokmål"),
            ("nb", "nl-sv-no-da-is-af", "no-Bokmål"),
            ("nn", "nl-sv-no-da-is-af", "no-Nynorsk"),
            ("zh", "zh", "zh-Hans"),
            ("zh-Hant", "zh", "zh-Hant"),
            ("ku", "ku", "ku-Kurmanji"),
            ("kmr", "ku", "ku-Kurmanji"),
            ("ckb", "ku", "ku-Sorani"),
            ("uz", "uz", "uz-Latn"),
            ("km", "en-km", "km"),
        ]
        for (input, expectedPack, expectedTag) in expectedRoutes {
            let route = try XCTUnwrap(TinyASRCatalog.route(languageCode: input), input)
            XCTAssertEqual(route.pack.id, expectedPack, input)
            XCTAssertEqual(route.languageTag, expectedTag, input)
        }
        XCTAssertNil(TinyASRCatalog.route(languageCode: "xx"))
    }

    func testConvertWordsMergesPunctuationAndClampsBounds() throws {
        let raw: [TinyASREngine.TranscribeWordJSON] = [
            .init(text: "Hello", start: 0.1, end: 0.4, join: false),
            .init(text: "...", start: 0.4, end: 0.45, join: true),
            .init(text: "world", start: 0.5, end: 1.5, join: false),
        ]
        let words = TinyASREngine.convertWords(raw, offset: 10.0, ceiling: 11.0)
        XCTAssertEqual(words.count, 2)
        XCTAssertEqual(words[0].text, "Hello...")
        XCTAssertEqual(words[0].start, 10.1, accuracy: 0.001)
        XCTAssertEqual(words[0].end, 10.45, accuracy: 0.001)
        XCTAssertEqual(words[1].text, "world")
        XCTAssertEqual(words[1].start, 10.5, accuracy: 0.001)
        XCTAssertEqual(words[1].end, 11.0, accuracy: 0.001)
        let starts = try XCTUnwrap(AttributedTrackTranscriber.wordStarts(
            words.map(\.text),
            in: "Hello... world"))
        XCTAssertEqual(starts.count, 2)
    }

    func testMergedSpansRespectsMaxGapAndMaxLength() {
        let spans = [
            SpeechSpan(start: 0, end: 4),
            SpeechSpan(start: 7, end: 12),
            SpeechSpan(start: 18, end: 25),
            SpeechSpan(start: 27, end: 52),
        ]
        let merged = TinyASREngine.mergedSpans(spans, maxGap: 5.0, maxLength: 30.0)
        XCTAssertEqual(merged.count, 3)
        XCTAssertEqual(merged[0].start, 0, accuracy: 0.001)
        XCTAssertEqual(merged[0].end, 12, accuracy: 0.001)
        XCTAssertEqual(merged[1].start, 18, accuracy: 0.001)
        XCTAssertEqual(merged[1].end, 25, accuracy: 0.001)
        XCTAssertEqual(merged[2].start, 27, accuracy: 0.001)
        XCTAssertEqual(merged[2].end, 52, accuracy: 0.001)
    }

    func testStoreDownloadDetectionAndDeletionAcrossLanguages() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("tinyasr-store-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let environment = TranscriptionModelStore.Environment(
            appSupport: root.appendingPathComponent("app-support", isDirectory: true),
            fluidAudioRoot: root.appendingPathComponent("fluidaudio", isDirectory: true),
            fluidAudioModelsRoot: root.appendingPathComponent("fluidaudio-models", isDirectory: true),
            whisperKitDownloadRoot: root.appendingPathComponent("whisperkit", isDirectory: true),
            whisperKitRepoRoot: root.appendingPathComponent("whisperkit-repo", isDirectory: true),
            legacyWhisperKitRepoRoot: nil)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        XCTAssertFalse(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment))

        try TinyASREngine.markInstalledForTesting(
            files: TinyASRCatalog.requiredFiles(for: nil),
            in: environment.appSupport)

        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment))
        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "en"))
        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "ru"))
        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "uk"))
        XCTAssertFalse(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "sr"))
        XCTAssertTrue(TranscriptionModelStore.downloadedChoices(environment: environment).contains("tinyasr"))

        let southSlavic = try XCTUnwrap(TinyASRCatalog.pack(id: "bg-sr-hr-bs-sl-mk"))
        try TinyASREngine.markInstalledForTesting(files: [southSlavic.file], in: environment.appSupport)
        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "sr"))
        XCTAssertTrue(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "cnr"))

        try TranscriptionModelStore.delete(.tinyASR, environment: environment)
        XCTAssertFalse(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment))
        XCTAssertFalse(TranscriptionModelStore.isDownloaded(.tinyASR, environment: environment, tinyASRLanguage: "sr"))
    }

    func testEngineMetadataAndUnitTestDownloadRefusal() async throws {
        XCTAssertEqual(TinyASREngine.shared.speakerAttribution, .alignedWords)
        XCTAssertTrue(TinyASREngine.shared.providesWordTimings)
        XCTAssertTrue(TranscriptionModelChoice.tinyASR.acceptsVocabularyPrompt)
        XCTAssertFalse(TranscriptionModelChoice.tinyASR.isLegacy)
        XCTAssertEqual(TranscriptionModelChoice.tinyASR.ukrainianSupport, .languageToken)

        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("tinyasr-refuse-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let engine = TinyASREngine(appSupport: root)

        do {
            try await engine.prepare(language: "zz")
            XCTFail("expected unsupported language error")
        } catch {
            XCTAssertEqual(
                error as? UnsupportedTranscriptionLanguage,
                UnsupportedTranscriptionLanguage(
                    language: "zz",
                    model: TranscriptionModelChoice.tinyASR.displayName))
        }

        do {
            try await engine.prepare(language: "de")
            XCTFail("expected unit-test download refusal")
        } catch {
            XCTAssertTrue(error is UITestRuntime.RefusedUnitTestDownload)
            XCTAssertEqual(UITestRuntime.takeRefusedUnitTestDownloads(), [engine.displayName])
            XCTAssertFalse(TinyASREngine.isDownloaded(language: "de", appSupport: root))
        }
    }

    @MainActor
    func testEstimatedDownloadBytesIncludesSelectedRegionalPack() throws {
        let base = TinyASRCatalog.baseDownloadBytes
        let southSlavic = try XCTUnwrap(TinyASRCatalog.pack(id: "bg-sr-hr-bs-sl-mk"))
        XCTAssertEqual(
            ModelSettingsPresentation.estimatedTranscriptionBytes(
                .tinyASR, granite: .defaultModel, language: nil),
            base)
        XCTAssertEqual(
            ModelSettingsPresentation.estimatedTranscriptionBytes(
                .tinyASR, granite: .defaultModel, language: "en"),
            base)
        XCTAssertEqual(
            ModelSettingsPresentation.estimatedTranscriptionBytes(
                .tinyASR, granite: .defaultModel, language: "sr"),
            base + southSlavic.file.bytes)

        var serbianSettings = AppSettings()
        serbianSettings.transcriptionModel = .tinyASR
        serbianSettings.transcriptionLanguage = .language(.sr)
        let plan = OnboardingDownloadPlan(
            settings: serbianSettings,
            statuses: [:],
            includeAutocomplete: false,
            started: false,
            readyBefore: [],
            availableBytes: nil)
        XCTAssertEqual(
            plan.models.first(where: { $0.role == .transcribe })?.bytes,
            base + southSlavic.file.bytes)
        let page = ModelsPagePresentation(settings: serbianSettings, statuses: [:])
        XCTAssertEqual(page.row(.transcribe)?.bytes, base + southSlavic.file.bytes)
    }
}
