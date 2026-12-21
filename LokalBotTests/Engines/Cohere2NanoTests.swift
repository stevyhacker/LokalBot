import FluidAudio
import XCTest
@testable import LokalBot

final class Cohere2NanoTests: XCTestCase {
    func testSettingsAndCLIRegistryPersistCohere2Nano() throws {
        var settings = AppSettings()
        settings.transcriptionModel = .cohere2Nano
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded.transcriptionModel, .cohere2Nano)
        XCTAssertFalse(TranscriptionModelChoice.cohere2Nano.isLegacy)
        XCTAssertFalse(TranscriptionModelChoice.cohere2Nano.acceptsVocabularyPrompt)
        XCTAssertEqual(TranscriptionModelChoice.cohere2Nano.sizeLabel, "0.51 GB")
        XCTAssertEqual(
            ModelSettingsPresentation.estimatedTranscriptionBytes(.cohere2Nano, granite: .defaultModel),
            509_944_000)

        let spec = try XCTUnwrap(SettingRegistry.spec(for: "transcriptionModel"))
        guard case .choice(let options) = spec.kind else {
            return XCTFail("Expected choice kind for transcriptionModel")
        }
        XCTAssertEqual(
            options.first(where: { $0.token == "cohere2Nano" })?.stored,
            .string("cohere-transcribe-2.0-nano"))
    }

    func testCohere2NanoAllowsOnlySupportedLanguagesAndAuto() throws {
        let supported: [TranscriptionLanguage] = [
            .auto, .en, .de, .es, .fr, .it, .nl, .pt, .pl, .zh, .ja, .ko, .ar, .vi,
        ]
        for language in supported {
            XCTAssertTrue(
                TranscriptionModelChoice.cohere2Nano.isLanguageSelectable(language),
                language.rawValue)
            XCTAssertNoThrow(
                try TranscriptionModelChoice.cohere2Nano.validateLanguage(language.code),
                language.rawValue)
        }
        XCTAssertNoThrow(try TranscriptionModelChoice.cohere2Nano.validateLanguage("el"))
        XCTAssertNoThrow(try TranscriptionModelChoice.cohere2Nano.validateLanguage("auto"))

        let unsupported: [TranscriptionLanguage] = [
            .language(.sr), .ru, .uk, .sv, .da, .no, .tr, .yue, .hi, .th,
        ]
        for language in unsupported {
            XCTAssertFalse(
                TranscriptionModelChoice.cohere2Nano.isLanguageSelectable(language),
                language.rawValue)
            XCTAssertThrowsError(
                try TranscriptionModelChoice.cohere2Nano.validateLanguage(language.code),
                language.rawValue)
            XCTAssertNotNil(
                TranscriptionModelChoice.cohere2Nano.languageSelectionMessage(for: language),
                language.rawValue)
        }
        XCTAssertNotNil(TranscriptionModelChoice.cohere2Nano.languageSelectionMessage(for: .auto))
    }

    func testVariantLanguageResolutionPreservesLegacyFallbackAndEnablesNanoAuto() {
        XCTAssertEqual(CohereEngine.Variant.legacy.resolvedLanguage(nil), .english)
        XCTAssertEqual(CohereEngine.Variant.legacy.resolvedLanguage("de"), .german)
        XCTAssertNil(CohereEngine.Variant.transcribe2Nano.resolvedLanguage(nil))
        XCTAssertNil(CohereEngine.Variant.transcribe2Nano.resolvedLanguage("auto"))
        XCTAssertEqual(CohereEngine.Variant.transcribe2Nano.resolvedLanguage("de"), .german)
        XCTAssertEqual(CohereEngine.Variant.transcribe2Nano.resolvedLanguage("EL"), .greek)
    }

    func testCohere2NanoIsExcludedFromDictationServerFallback() {
        XCTAssertFalse(DictationTranscriptionFallback.multilingual.contains(.cohere2Nano))
        var settings = AppSettings()
        settings.transcriptionModel = .remoteServer
        settings.transcriptionLanguage = .auto
        let choice = DictationTranscriptionFallback.localChoice(for: settings) { $0 == .cohere2Nano }
        XCTAssertNil(choice)
    }

    func testCohere2NanoRejectsUnsupportedLanguageBeforeLoadingModel() async {
        let missingAudio = URL(fileURLWithPath: "/nonexistent/cohere2-nano-serbian.wav")
        do {
            _ = try await CohereEngine.transcribe2Nano.transcribe(audio: missingAudio, language: "sr")
            XCTFail("Expected unsupported language error")
        } catch {
            XCTAssertEqual(
                error as? UnsupportedTranscriptionLanguage,
                .init(language: "Serbian", model: TranscriptionModelChoice.cohere2Nano.displayName))
        }
        do {
            _ = try await CohereEngine.transcribe2Nano.transcribeForWordAttribution(
                audio: missingAudio, language: "sr", prompt: nil)
            XCTFail("Expected unsupported language error")
        } catch {
            XCTAssertEqual(
                error as? UnsupportedTranscriptionLanguage,
                .init(language: "Serbian", model: TranscriptionModelChoice.cohere2Nano.displayName))
        }
    }

    func testCohere2NanoUsesV5Int8AndNativeWordTimestampsWhileLegacyUsesRegions() {
        XCTAssertEqual(CohereEngine.Variant.transcribe2Nano.decoderVariant, .v5Int8)
        XCTAssertTrue(CohereEngine.Variant.transcribe2Nano.supportsWordTimestamps)
        XCTAssertEqual(CohereEngine.transcribe2Nano.speakerAttribution, .alignedWords)
        XCTAssertTrue(CohereEngine.transcribe2Nano.providesWordTimings)
        XCTAssertNotEqual(CohereEngine.transcribe2Nano.checkpointIdentity, CohereEngine.shared.checkpointIdentity)

        XCTAssertEqual(CohereEngine.Variant.legacy.decoderVariant, .v2)
        XCTAssertFalse(CohereEngine.Variant.legacy.supportsWordTimestamps)
        XCTAssertEqual(CohereEngine.shared.speakerAttribution, .regions)
        XCTAssertFalse(CohereEngine.shared.providesWordTimings)
    }

    func testAlignedWordsOffsetClampSkipPunctuationAndAttributeAcrossSpeakers() throws {
        let text = "Hello there — yes, I agree."
        let timings: [AlignedWordTiming] = [
            .init(text: "Hello", start: -0.05, end: 0.4),
            .init(text: "there", start: 0.4, end: 0.8),
            .init(text: "—", start: 0.8, end: 0.9),
            .init(text: "yes,", start: 1.2, end: 1.5),
            .init(text: "I", start: 1.5, end: 1.6),
            .init(text: "agree.", start: 1.6, end: 2.5),
        ]
        let segment = try XCTUnwrap(CohereEngine.wordTimedSegment(
            text: text, wordTimings: timings, start: 10.0, end: 12.2, timingPrecision: .span))
        let words = try XCTUnwrap(segment.words)
        XCTAssertEqual(words.map(\.text), ["Hello", "there", "yes,", "I", "agree."])
        XCTAssertEqual(words.first?.start, 10.0)
        XCTAssertEqual(words.last?.end, 12.2)

        let attributed = AttributedTrackTranscriber.attribute(
            [.init(segment: segment.segment, words: words)],
            duration: 20,
            turns: [
                .init(start: 10.0, end: 11.0, speakerId: "A"),
                .init(start: 11.1, end: 12.5, speakerId: "B"),
            ],
            source: .system,
            contentRange: nil)
        XCTAssertEqual(attributed.map(\.text), ["Hello there —", "yes, I agree."])
        XCTAssertEqual(attributed.map(\.speaker), ["them 1", "them 2"])
        XCTAssertEqual(attributed.map(\.timingPrecision), [.token, .token])

        let mismatched = CohereEngine.alignedWords(
            from: [.init(text: "unrelated", start: 0.1, end: 0.4)],
            offset: 0, limit: 2, in: text)
        XCTAssertNil(mismatched)
    }

    func testSupersededNanoComponentsAreRemovedWithoutTouchingActiveFilesOrSymlinks() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("cohere2-nano-cleanup-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        let oldEncoder = root.appendingPathComponent(ModelNames.CohereTranscribe.encoderCompiledFile)
        let oldDecoder = root.appendingPathComponent(ModelNames.CohereTranscribe.decoderCacheExternalV3CompiledFile)
        let activeEncoder = root.appendingPathComponent(ModelNames.CohereTranscribe.encoderV3CompiledFile)
        for url in [oldEncoder, oldDecoder, activeEncoder] {
            try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            try Data("x".utf8).write(to: url.appendingPathComponent("coremldata.bin"))
        }

        XCTAssertEqual(CohereEngine.Variant.legacy.removeSupersededComponents(in: root), [])
        XCTAssertTrue(FileManager.default.fileExists(atPath: oldEncoder.path))

        let removed = Set(CohereEngine.Variant.transcribe2Nano.removeSupersededComponents(in: root))
        XCTAssertEqual(removed, [
            ModelNames.CohereTranscribe.encoderCompiledFile,
            ModelNames.CohereTranscribe.decoderCacheExternalV3CompiledFile,
        ])
        XCTAssertFalse(FileManager.default.fileExists(atPath: oldEncoder.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: oldDecoder.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: activeEncoder.path))

        try FileManager.default.createSymbolicLink(at: oldEncoder, withDestinationURL: activeEncoder)
        XCTAssertEqual(CohereEngine.Variant.transcribe2Nano.removeSupersededComponents(in: root), [])
        XCTAssertTrue(FileManager.default.fileExists(atPath: activeEncoder.path))
    }

    @MainActor
    func testNativeWordTimingEngineNeverPreparesQwenAligner() async throws {
        struct FakeNativeWordTimingEngine: TranscriptionEngine {
            let displayName = "Cohere Transcribe 2 Nano"
            let supportsStreaming = false
            let speakerAttribution: SpeakerAttributionStrategy = .alignedWords
            let providesWordTimings = true

            func prepare(progress: ModelPreparationProgressHandler?) async throws {}

            func transcribe(audio: URL, language: String?) async throws -> Transcript {
                Transcript(segments: [], engine: displayName)
            }

            func transcribeForWordAttribution(
                audio: URL,
                language: String?,
                prompt: String?
            ) async throws -> WordTimedTranscript {
                let first = try XCTUnwrap(CohereEngine.wordTimedSegment(
                    text: "Hello there. Yes indeed.",
                    wordTimings: [
                        .init(text: "Hello", start: 0.1, end: 0.4),
                        .init(text: "there.", start: 0.4, end: 0.8),
                        .init(text: "Yes", start: 1.2, end: 1.5),
                        .init(text: "indeed.", start: 1.5, end: 1.9),
                    ],
                    start: 0, end: 2.0, timingPrecision: .span))
                let untimed = WordTimedTranscript.Segment(
                    segment: .init(start: 2.5, end: 3.5, speaker: "speaker", text: "Trailing.", timingPrecision: .span),
                    words: nil)
                return WordTimedTranscript(
                    segments: [first, untimed],
                    engine: displayName,
                    trackLanguage: language,
                    allowsForcedAlignment: false)
            }
        }

        var alignerPrepared = false
        let transcript = try await AttributedTrackTranscriber.transcribe(
            url: URL(fileURLWithPath: "/nonexistent/audio.wav"),
            duration: 5,
            diarization: [
                .init(start: 0, end: 1.0, speakerId: "A"),
                .init(start: 1.1, end: 4.0, speakerId: "B"),
            ],
            source: .system,
            engine: FakeNativeWordTimingEngine(),
            language: "en",
            prompt: nil,
            prepareAligner: { alignerPrepared = true })

        XCTAssertFalse(alignerPrepared)
        XCTAssertEqual(transcript.segments.map(\.text), ["Hello there.", "Yes indeed.", "Trailing."])
        XCTAssertEqual(transcript.segments.map(\.speaker), ["them 1", "them 2", "them 2"])
        XCTAssertEqual(transcript.segments.map(\.timingPrecision), [.token, .token, .span])
    }
}
