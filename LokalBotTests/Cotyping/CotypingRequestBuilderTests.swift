import AppKit
import XCTest
@testable import LokalBot

final class CotypingPrefixWindowTests: XCTestCase {
    func testShouldGenerateRequiresNonWhitespace() {
        XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: "   \n"))
        XCTAssertTrue(CotypingPrefixWindow.shouldGenerate(for: "hi"))
    }

    func testNumbersWithoutLettersGetNoSuggestion() {
        for text in ["4", "482913", "482 913", "+382 67 123 456", "12.50", "10:30", "٤٨٢"] {
            XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: text), text)
        }
        for text in ["Meet at 5", "5 min", "Soba 12", "Код 4821", "?", "👍"] {
            XCTAssertTrue(CotypingPrefixWindow.shouldGenerate(for: text), text)
        }
    }

    func testKeepsTrailingWords() {
        let windowed = CotypingPrefixWindow.truncatedPrefix(
            from: "one two three four", maxCharacters: 100, maxWords: 2)
        XCTAssertEqual(windowed, "three four")
    }

    func testCharacterWindowBoundsLongText() {
        let windowed = CotypingPrefixWindow.truncatedPrefix(
            from: String(repeating: "a", count: 50), maxCharacters: 5, maxWords: 10)
        XCTAssertEqual(windowed, "aaaaa")
    }

    func testPreservesParagraphsListsAndCaretIndentation() {
        let text = "Hi Ana,\n\nNext steps:\n  1. Review\n  2. "
        XCTAssertEqual(CotypingPrefixWindow.truncatedPrefix(
            from: text, maxCharacters: 2500, maxWords: 500), text)
        XCTAssertEqual(CotypingPrefixWindow.truncatedPrefix(
            from: text, maxCharacters: 2500, maxWords: 3), "1. Review\n  2. ")
    }

    func testALongDraftsWindowStartStaysPutWhileTyping() {
        let sentence = "We reviewed the onboarding funnel again this week. "
        let draft = String(repeating: sentence, count: 80) + "The next step is to share"
        var starts = Set<String>()
        for typed in ["", " t", " the", " the res", " the results"] {
            let window = CotypingPrefixWindow.truncatedPrefix(from: draft + typed, maxCharacters: 2500, maxWords: 500)
            XCTAssertTrue(window.hasPrefix("We reviewed"))
            XCTAssertTrue(window.hasSuffix("share" + typed))
            XCTAssertLessThanOrEqual(window.count, 2500)
            starts.insert(String(window.prefix(200)))
        }
        XCTAssertEqual(starts.count, 1)
    }

    func testZeroBudgetDoesNotCrashOrRetainContext() {
        XCTAssertEqual(CotypingPrefixWindow.truncatedPrefix(from: "hello", maxCharacters: 0, maxWords: 3), "")
        XCTAssertEqual(CotypingPrefixWindow.truncatedPrefix(from: "hello", maxCharacters: 3, maxWords: 0), "")
    }
}

final class CotypingRequestBuilderTests: XCTestCase {
    private func field(preceding: String, trailing: String = "") -> CotypingField {
        CotypingField(
            appName: "Notes", bundleID: "com.apple.Notes", processID: 1, role: "AXTextArea",
            precedingText: preceding, trailingText: trailing, selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true)
    }

    func testNilForBlankContext() {
        let request = CotypingRequestBuilder.build(
            field: field(preceding: "   "), config: .standard,
            personalization: .none, generation: 1)
        XCTAssertNil(request)
    }

    func testBuildsRequestWithPrefixAndGeneration() throws {
        var config = CotypingConfiguration.standard
        config.maxResponseWords = 12
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: field(preceding: "Hello there"), config: config,
            personalization: .none, generation: 7))
        XCTAssertEqual(request.prefixText, "Hello there")
        XCTAssertEqual(request.prompt, "Hello there")
        XCTAssertEqual(request.generation, 7)
        XCTAssertEqual(request.maxTokens, CotypingConfiguration.standard.maxResponseTokens)
        XCTAssertEqual(request.maxWords, 12)
        XCTAssertFalse(request.isMultiLine)
        XCTAssertNil(request.conditioningPreface)
    }

    func testPersonalizationEntersPrompt() throws {
        let personalization = CotypingPersonalization(
            userName: "Sam", styleNote: nil, languageHint: nil, isMultiLine: true, appContextEnabled: false)
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: field(preceding: "Dear team"), config: .standard,
            personalization: personalization, generation: 0))
        XCTAssertTrue(request.prompt.hasPrefix("Written by Sam."))
        XCTAssertEqual(request.conditioningPreface, "Written by Sam.")
        XCTAssertTrue(request.isMultiLine)
    }

    func testCapturesWordPrefixAtCaretWithSpellVerdict() throws {
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: field(preceding: "I want to rec"), config: .standard,
            personalization: .none, generation: 0, wordPrefixIsValidWord: false))
        XCTAssertEqual(request.wordPrefixAtCaret, "rec")
        XCTAssertFalse(request.wordPrefixIsValidWord)
    }

    func testWordPrefixIsEmptyAtWordBoundary() throws {
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: field(preceding: "I want to "), config: .standard,
            personalization: .none, generation: 0))
        XCTAssertEqual(request.wordPrefixAtCaret, "")
        XCTAssertTrue(request.prompt.hasSuffix("I want to "))
    }

    func testProductionRequestKeepsEarlierDocumentFacts() throws {
        let text = "Release owner: Irena.\n\n" + String(repeating: "reviewed item ", count: 100) + "\nAsk "
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: field(preceding: text), config: .standard, personalization: .none, generation: 0))
        XCTAssertEqual(request.prefixText, text)
        XCTAssertEqual(request.prompt, text)
    }

    func testBuildRedactsPrecedingTrailingAndSurfaceMetadataCredentials() throws {
        var richField = field(
            preceding: "Using API_KEY=supersecretvalue123 for the deployment. Next step: ",
            trailing: "backup ghp_abcdefghijklmnopqrstuvwxyz123456 later")
        richField.windowTitle = "Notes sk-proj-abcdefghijklmnopqrstuvwxyz123456"
        richField.fieldPlaceholder = "token=mysecretfieldtoken99"
        let personalization = CotypingPersonalization(
            userName: nil, styleNote: nil, languageHint: nil, isMultiLine: false, appContextEnabled: true)
        let request = try XCTUnwrap(CotypingRequestBuilder.build(
            field: richField, config: .standard, personalization: personalization, generation: 1))
        for secret in ["supersecretvalue123", "ghp_abcdefghijklmnopqrstuvwxyz123456",
                       "sk-proj-abcdefghijklmnopqrstuvwxyz123456", "mysecretfieldtoken99"] {
            XCTAssertFalse(request.prompt.contains(secret), secret)
            XCTAssertFalse(request.prefixText.contains(secret), secret)
            XCTAssertFalse(request.trailingText.contains(secret), secret)
            XCTAssertFalse(request.conditioningPreface?.contains(secret) == true, secret)
        }
        XCTAssertTrue(request.prompt.contains("[REDACTED"))
    }
}
