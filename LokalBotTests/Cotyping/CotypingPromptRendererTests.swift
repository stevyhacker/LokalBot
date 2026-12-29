import AppKit
import XCTest
@testable import LokalBot

final class CotypingPromptRendererTests: XCTestCase {
    func testBarePrefixWhenNoPreface() {
        XCTAssertEqual(CotypingPromptRenderer.prompt(prefixText: "Hello wo"), "Hello wo")
        XCTAssertNil(CotypingPromptRenderer.render(prefixText: "Hello wo").conditioningPreface)
    }

    func testCaretWhitespaceIsPreserved() {
        XCTAssertEqual(CotypingPromptRenderer.prompt(prefixText: "Hello wo  \n\t"), "Hello wo  \n\t")
    }

    func testPersonaPreface() {
        XCTAssertEqual(
            CotypingPromptRenderer.prompt(prefixText: "x", userName: "Jacob"),
            "Written by Jacob.\n\nx")
    }

    func testFullPrefaceOrder() {
        let prompt = CotypingPromptRenderer.prompt(
            prefixText: "the caret text",
            userName: "Ada", styleNote: "concise", languageHint: "Writes in German.")
        XCTAssertEqual(prompt, "Written by Ada.\nWriting style: concise.\nWrites in German.\n\nthe caret text")
    }

    func testRenderExposesExactHiddenPreface() {
        let rendered = CotypingPromptRenderer.render(
            prefixText: "the caret text",
            surfaceLines: ["An email being written in Mail."],
            userName: "Ada",
            clipboardContext: "release plan")

        XCTAssertEqual(
            rendered.conditioningPreface,
            "An email being written in Mail.\nWritten by Ada.\nOn the clipboard: release plan")
        XCTAssertEqual(rendered.prompt, rendered.conditioningPreface! + "\n\nthe caret text")
    }

    func testBlankPersonaIgnored() {
        XCTAssertEqual(CotypingPromptRenderer.prompt(prefixText: "x", userName: "   "), "x")
    }

    func testLearnedExamplesEnterPrefaceBeforePrefix() {
        let prompt = CotypingPromptRenderer.prompt(
            prefixText: "Thanks for",
            learnedExamples: ["following up with the final numbers"])
        XCTAssertEqual(
            prompt,
            "Previously accepted completion: following up with the final numbers\n\nThanks for")
    }

    func testRendererHonorsAllProvidedLearnedExamples() {
        let examples = (1...5).map { "example \($0)" }
        let prompt = CotypingPromptRenderer.prompt(prefixText: "Thanks", learnedExamples: examples)
        for example in examples {
            XCTAssertTrue(prompt.contains("Previously accepted completion: \(example)"))
        }
    }

    func testStaticProfileLinesPrecedeVolatileSavedFactsAndClipboard() throws {
        let rendered = CotypingPromptRenderer.render(
            prefixText: "Sure, ",
            surfaceLines: ["Topic: Q3 planning"],
            userName: "Ada",
            styleNote: "concise",
            languageHint: "The text is usually written in English.",
            extendedContext: "Atlas = billing service",
            clipboardContext: "release plan",
            memoryContext: "Atlas owner is Priya.")
        let preface = try XCTUnwrap(rendered.conditioningPreface)
        let lines = preface.components(separatedBy: "\n")
        XCTAssertEqual(lines, [
            "Topic: Q3 planning",
            "Written by Ada.",
            "Writing style: concise.",
            "The text is usually written in English.",
            "Notes the writer keeps in mind: Atlas = billing service",
            "Relevant saved facts: Atlas owner is Priya.",
            "On the clipboard: release plan",
        ])
    }

    func testOverflowingStaticProfilePrefixStaysStableWhenMemoryChanges() throws {
        let oversizedStyle = String(repeating: "concise clear prose ", count: 60)
        let noMemory = try XCTUnwrap(CotypingPromptRenderer.render(
            prefixText: "Hi ",
            styleNote: oversizedStyle).conditioningPreface)
        let shortMemory = try XCTUnwrap(CotypingPromptRenderer.render(
            prefixText: "Hi ",
            styleNote: oversizedStyle,
            memoryContext: "A").conditioningPreface)
        let fullMemory = try XCTUnwrap(CotypingPromptRenderer.render(
            prefixText: "Hi ",
            styleNote: oversizedStyle,
            memoryContext: String(repeating: "m", count: 360)).conditioningPreface)

        XCTAssertTrue(shortMemory.hasPrefix(noMemory + "\nRelevant saved facts: A"))
        XCTAssertTrue(fullMemory.hasPrefix(noMemory + "\nRelevant saved facts: "))
        XCTAssertLessThanOrEqual(fullMemory.count, CotypingPromptRenderer.maxPrefaceCharacters)
    }

    func testRendererRedactsCredentialsAcrossPrefixSurfaceAndTrailingContext() {
        let rendered = CotypingPromptRenderer.render(
            prefixText: "Auth Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijkl next ",
            surfaceLines: ["Window: API_KEY=supersecretvalue123"],
            trailingContext: "card 4111 1111 1111 1111")
        XCTAssertFalse(rendered.prompt.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9"))
        XCTAssertFalse(rendered.prompt.contains("supersecretvalue123"))
        XCTAssertFalse(rendered.prompt.contains("4111 1111 1111 1111"))
        XCTAssertTrue(rendered.prompt.contains("[REDACTED"))
    }
}

final class CotypingContextPromptTests: XCTestCase {
    func testLanguageAndNotesEnterPreface() {
        let prompt = CotypingPromptRenderer.prompt(
            prefixText: "Dear team",
            languageHint: "The text is usually written in German.",
            extendedContext: "Acme = our product")
        XCTAssertTrue(prompt.contains("The text is usually written in German."))
        XCTAssertTrue(prompt.contains("Notes the writer keeps in mind: Acme = our product"))
        XCTAssertTrue(prompt.hasSuffix("Dear team"))
    }

    func testPersonalizationDerivesLanguageAndNotes() {
        var settings = AppSettings()
        settings.cotypingLanguages = "English, German"
        settings.cotypingExtendedContext = "Acme = our product"
        let personalization = settings.cotypingPersonalization
        XCTAssertEqual(personalization.languageHint, "The text is usually written in English, German.")
        XCTAssertEqual(personalization.extendedContext, "Acme = our product")
    }
}
