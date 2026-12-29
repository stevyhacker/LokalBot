import XCTest

final class AutocompleteRehearsalUITests: XCTestCase {
    private static let draft = "Hi Sarah, thanks for the update. I wanted to follow"
    private static let opening = " up on the migration timeline we scoped yesterday."
    private static let following = " up on the synthetic review."

    private var app: XCUIApplication!
    private var fixture: SyntheticFixture.Library!
    private var defaultsSuiteName: String?

    override func setUpWithError() throws {
        continueAfterFailure = false
        fixture = try SyntheticFixture.plant()
    }

    override func tearDownWithError() throws {
        app?.terminate()
        fixture?.cleanUp()
        UITestHarness.cleanUp(defaultsSuiteName: defaultsSuiteName)
    }

    func testTabTakesOneWordAndKeepsTheRest() throws {
        let editor = try openRehearsal()
        XCTAssertTrue(UITestHarness.staticText(containing: "Tab accepts the next word", in: app).exists)
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertTrue(wait(editor, holds: Self.draft + " up"), "Tab must insert exactly one word")
        XCTAssertTrue(waitForGhost(" on the migration timeline we scoped yesterday."),
                      "the rest of the suggestion must stay on offer")
        usleep(400_000)
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertTrue(wait(editor, holds: Self.draft + " up on"))
        XCTAssertTrue(waitForGhost(" the migration timeline we scoped yesterday."))
    }

    func testFullAcceptKeyAndButtonTakeEverythingThatIsLeft() throws {
        let editor = try openRehearsal(fullAcceptKey: 50)
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertTrue(wait(editor, holds: Self.draft + " up"))
        editor.typeText("`")
        XCTAssertTrue(wait(editor, holds: Self.draft + String(Self.opening.dropLast())),
                      "the full-accept key must insert the rest without trailing punctuation, not a backtick")
        XCTAssertTrue(waitForGhost("."))
        editor.typeText("`")
        XCTAssertTrue(wait(editor, holds: Self.draft + Self.opening))
        XCTAssertTrue(waitForGhost(Self.following))
        app.buttons["Insert suggestion"].click()
        XCTAssertTrue(wait(editor, holds: Self.draft + Self.opening + String(Self.following.dropLast())))
        XCTAssertTrue(waitForGhost("."))
        app.buttons["Insert suggestion"].click()
        XCTAssertTrue(wait(editor, holds: Self.draft + Self.opening + Self.following))
    }

    func testTypingTheSuggestionWalksThroughItAndOtherTextReplacesIt() throws {
        let editor = try openRehearsal()
        editor.typeText(" up")
        XCTAssertTrue(waitForGhost(" on the migration timeline we scoped yesterday."),
                      "typing the suggested characters must keep the rest")
        XCTAssertEqual(editor.value as? String, Self.draft + " up")
        editor.typeText("x")
        XCTAssertTrue(waitForGhost(Self.following), "text that departs from the suggestion needs a new one")
        XCTAssertEqual(editor.value as? String, Self.draft + " upx")
    }

    func testTabImmediatelyAfterTypingAcceptsTheNextWord() throws {
        let editor = try openRehearsal()
        editor.typeText(" up")
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertTrue(wait(editor, holds: Self.draft + " up on"))
        XCTAssertTrue(waitForGhost(" the migration timeline we scoped yesterday."))
    }

    func testMovingTheCaretLeavesTheSuggestionBehind() throws {
        let editor = try openRehearsal()
        editor.typeKey(.leftArrow, modifierFlags: [])
        XCTAssertTrue(waitForGhost(""), "a suggestion continues the end of the text only")
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertEqual(editor.value as? String, Self.draft, "Tab without a suggestion must not insert")
    }

    func testPhraseSettingTakesTheWholeSentence() throws {
        let editor = try openRehearsal(granularity: "phrase")
        XCTAssertTrue(UITestHarness.staticText(containing: "Tab accepts the next phrase", in: app).exists)
        editor.typeKey(.tab, modifierFlags: [])
        XCTAssertTrue(wait(editor, holds: Self.draft + Self.opening))
    }

    func testRehearsalShowsItsSampleConversationAndContextSources() throws {
        _ = try openRehearsal()
        let conversation = app.descendants(matching: .any)["autocomplete.rehearsal.conversation"]
        XCTAssertTrue(conversation.waitForExistence(timeout: 5))
        for source in ["visible", "meetings", "screen"] {
            let row = app.descendants(matching: .any)["autocomplete.rehearsal.context.\(source)"]
            XCTAssertTrue(row.exists, "missing context row: \(source)")
            let text = row.label.isEmpty ? (row.value as? String ?? "") : row.label
            XCTAssertTrue(text.hasSuffix(": Off"), "\(source) should read as off, not '\(text)'")
        }
    }

    private func openRehearsal(granularity: String = "word", fullAcceptKey: Int? = nil) throws -> XCUIElement {
        let fullAcceptField = fullAcceptKey.map { ",\n          \"cotypingFullAcceptKey\": \($0)" } ?? ""
        let settings = """
        {
          "menuBarOnly": false,
          "trackingEnabled": true,
          "screenshotsEnabled": false,
          "calendarDetectionEnabled": false,
          "semanticSearchEnabled": false,
          "cotypingEnabled": false,
          "cotypingAcceptGranularity": "\(granularity)"\(fullAcceptField)
        }
        """
        let launch = try UITestHarness.launch(
            storageRoot: fixture.root,
            suitePrefix: "AutocompleteRehearsal",
            settingsJSON: settings,
            environment: ["LOKALBOT_COTYPING_DEMO": "1"])
        app = launch.app
        defaultsSuiteName = launch.defaultsSuiteName
        XCTAssertTrue(app.descendants(matching: .any)["today.header"]
            .waitForExistence(timeout: 10), "main window never rendered")
        UITestHarness.clickSidebar("sidebar.settings", in: app)
        UITestHarness.selectSettingsCategory("Autocomplete", in: app)
        let editor = app.textViews["autocomplete.rehearsal.editor"]
        XCTAssertFalse(editor.exists, "The rehearsal opens over the page; it is not part of it")
        let tryIt = app.buttons["settings.header.writing.tryIt"]
        XCTAssertTrue(tryIt.waitForExistence(timeout: 6), "Autocomplete's header has no Try it… button")
        tryIt.click()
        XCTAssertTrue(editor.waitForExistence(timeout: 6), "Try it… did not open the rehearsal")
        editor.click()
        XCTAssertEqual(editor.value as? String, Self.draft)
        XCTAssertTrue(waitForGhost(Self.opening), "the demo suggestion never appeared")
        return editor
    }

    private func waitForGhost(_ expected: String) -> Bool {
        UITestHarness.waitUntil {
            (self.app.buttons["Insert suggestion"].value as? String ?? "") == expected
        }
    }

    private func wait(_ editor: XCUIElement, holds expected: String) -> Bool {
        UITestHarness.waitUntil { editor.value as? String == expected }
    }
}
