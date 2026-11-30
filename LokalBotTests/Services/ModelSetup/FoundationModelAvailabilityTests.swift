import XCTest
@testable import LokalBot

final class FoundationModelAvailabilityTests: XCTestCase {
    private let supported = FoundationModelAvailability.knownSupportedLanguageCodes

    func testNormalizedLanguageCodeHandlesRegionsScriptsAndNorwegian() {
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("en-US"), "en")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("zh_Hans_CN"), "zh")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("zh-Hant"), "zh")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("pt-PT"), "pt")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("sr-Latn"), "sr")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("no"), "nb")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("nb-NO"), "nb")
        XCTAssertEqual(FoundationModelAvailability.normalizedLanguageCode("nn"), "nn")
        XCTAssertNil(FoundationModelAvailability.normalizedLanguageCode("   "))
    }

    func testSupportedSettingsAndLocalesProduceNoWarning() {
        let englishDefaults = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .auto,
            summaryLanguage: .matchTranscript,
            appLanguage: .system,
            supportedCodes: supported,
            locale: Locale(identifier: "en_US")
        )
        XCTAssertNil(englishDefaults)

        let englishMontenegroRegion = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .auto,
            summaryLanguage: .matchTranscript,
            appLanguage: .system,
            supportedCodes: supported,
            locale: Locale(identifier: "en_ME")
        )
        XCTAssertNil(englishMontenegroRegion)

        let germanExplicit = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .de,
            summaryLanguage: .de,
            appLanguage: .german,
            supportedCodes: supported,
            locale: Locale(identifier: "de_DE")
        )
        XCTAssertNil(germanExplicit)

        let norwegianAndChineseVariants = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .no,
            summaryLanguage: .zhHant,
            appLanguage: .traditionalChinese,
            supportedCodes: supported,
            locale: Locale(identifier: "nb_NO")
        )
        XCTAssertNil(norwegianAndChineseVariants)

        let customSupportedName = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .en,
            summaryLanguage: .custom("German"),
            appLanguage: .english,
            supportedCodes: supported,
            locale: Locale(identifier: "en_US")
        )
        XCTAssertNil(customSupportedName)

        let customSupportedCode = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .en,
            summaryLanguage: .custom("pt-PT"),
            appLanguage: .english,
            supportedCodes: supported,
            locale: Locale(identifier: "en_US")
        )
        XCTAssertNil(customSupportedCode)
    }

    func testUnsupportedConfiguredLanguagesProduceClearWarning() throws {
        let serbianSummary = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .auto,
                summaryLanguage: .sr,
                appLanguage: .system,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(serbianSummary.contains("Serbian"))
        XCTAssertTrue(serbianSummary.contains("language list"))
        XCTAssertTrue(serbianSummary.contains("safety filter"))
        XCTAssertTrue(serbianSummary.contains("built-in downloaded model"))

        let croatianSummary = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .en,
                summaryLanguage: .hr,
                appLanguage: .english,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(croatianSummary.contains("Croatian"))

        let bosnianSummary = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .en,
                summaryLanguage: .bs,
                appLanguage: .english,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(bosnianSummary.contains("Bosnian"))

        let serbianTranscription = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .language(.sr),
                summaryLanguage: .matchTranscript,
                appLanguage: .english,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(serbianTranscription.contains("Serbian"))

        let serbianAppLanguage = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .en,
                summaryLanguage: .en,
                appLanguage: .serbianLatin,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(serbianAppLanguage.contains("Serbian"))

        let customUnsupported = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .en,
                summaryLanguage: .custom("Finnish"),
                appLanguage: .english,
                supportedCodes: supported,
                locale: Locale(identifier: "en_US")
            )
        )
        XCTAssertTrue(customUnsupported.contains("Finnish"))
    }

    func testUnsupportedSystemLocaleWarnsWhenSettingsFollowSystem() throws {
        var defaults = AppSettings()
        let warning = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                for: defaults,
                supportedCodes: supported,
                locale: Locale(identifier: "sr_RS")
            )
        )
        XCTAssertTrue(warning.contains("Serbian"))

        defaults.transcriptionLanguage = .en
        defaults.summaryLanguage = .matchTranscript
        defaults.appLanguage = .english
        XCTAssertNil(
            FoundationModelAvailability.languageWarning(
                for: defaults,
                supportedCodes: supported,
                locale: Locale(identifier: "sr_RS")
            )
        )

        defaults.appLanguage = .system
        XCTAssertNotNil(
            FoundationModelAvailability.languageWarning(
                for: defaults,
                supportedCodes: supported,
                locale: Locale(identifier: "hr_HR")
            )
        )
    }

    func testDuplicateUnsupportedLanguagesAreDeduplicated() throws {
        let warning = try XCTUnwrap(
            FoundationModelAvailability.languageWarning(
                transcriptionLanguage: .language(.sr),
                summaryLanguage: .sr,
                appLanguage: .serbianLatin,
                supportedCodes: supported,
                locale: Locale(identifier: "sr_RS")
            )
        )
        let occurrences = warning.components(separatedBy: "Serbian").count - 1
        XCTAssertEqual(occurrences, 1)
    }

    func testEmptySupportedCodesProducesNoWarning() {
        let warning = FoundationModelAvailability.languageWarning(
            transcriptionLanguage: .language(.sr),
            summaryLanguage: .hr,
            appLanguage: .serbianLatin,
            supportedCodes: [],
            locale: Locale(identifier: "sr_RS")
        )
        XCTAssertNil(warning)
    }
}
