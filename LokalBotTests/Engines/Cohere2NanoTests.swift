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
        XCTAssertEqual(TranscriptionModelChoice.cohere2Nano.sizeLabel, "0.53 GB")
        XCTAssertEqual(
            ModelSettingsPresentation.estimatedTranscriptionBytes(.cohere2Nano, granite: .defaultModel),
            529_794_507)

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
    }
}
