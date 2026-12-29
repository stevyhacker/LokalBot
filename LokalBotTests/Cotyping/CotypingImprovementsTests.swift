import AppKit
import CoreGraphics
import XCTest
@testable import LokalBot

final class CotypingImprovementsTests: XCTestCase {
    func testStructuredTokenHealingCoversURLsPathsEmailsAndSections() {
        let urlSplit = CotypingTokenHealing.split(prompt: "Open https://github.com/stevy")
        XCTAssertEqual(urlSplit?.healedPrompt, "Open https://github.com")
        XCTAssertEqual(urlSplit?.requiredPrefix, "/stevy")

        let trailingSlash = CotypingTokenHealing.split(prompt: "Open https://github.com/")
        XCTAssertEqual(trailingSlash?.healedPrompt, "Open https://github.com")
        XCTAssertEqual(trailingSlash?.requiredPrefix, "/")

        let emailSplit = CotypingTokenHealing.split(prompt: "Send to stevan@")
        XCTAssertEqual(emailSplit?.healedPrompt, "Send to stevan")
        XCTAssertEqual(emailSplit?.requiredPrefix, "@")

        let fileSplit = CotypingTokenHealing.split(prompt: "Edit CotypingEngine.sw")
        XCTAssertEqual(fileSplit?.healedPrompt, "Edit CotypingEngine")
        XCTAssertEqual(fileSplit?.requiredPrefix, ".sw")

        let pathDotSplit = CotypingTokenHealing.split(prompt: "Edit src/CotypingEngine.")
        XCTAssertEqual(pathDotSplit?.healedPrompt, "Edit src/CotypingEngine")
        XCTAssertEqual(pathDotSplit?.requiredPrefix, ".")

        let sectionSplit = CotypingTokenHealing.split(prompt: "Section 2.3.")
        XCTAssertEqual(sectionSplit?.healedPrompt, "Section 2.3")
        XCTAssertEqual(sectionSplit?.requiredPrefix, ".")

        XCTAssertNil(CotypingTokenHealing.split(prompt: "end."))
        XCTAssertEqual(CotypingTokenHealing.split(prompt: "(follo")?.requiredPrefix, "follo")
    }

    func testSectionNumberHeadingBypassesNumbersOnlySuppression() {
        XCTAssertTrue(CotypingPrefixWindow.shouldGenerate(for: "1. "))
        XCTAssertTrue(CotypingPrefixWindow.shouldGenerate(for: "2.3. "))
        XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: "4"))
        XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: "12.50"))
        XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: "10:30"))
        XCTAssertFalse(CotypingPrefixWindow.shouldGenerate(for: "482 913"))
    }

    private func makeRequest(
        prefix: String,
        trailing: String = "",
        isMultiLine: Bool = false,
        maxWords: Int = 6,
        currentWordOnly: Bool = false
    ) -> CotypingRequest {
        CotypingRequest(
            prompt: CotypingPromptRenderer.prompt(prefixText: prefix),
            prefixText: prefix,
            trailingText: trailing,
            isMultiLine: isMultiLine,
            maxTokens: 24,
            maxWords: maxWords,
            temperature: 0.1,
            topP: 0.7,
            topK: 20,
            minP: 0.08,
            repeatPenalty: 1.05,
            seed: 0,
            generation: 0,
            currentWordOnly: currentWordOnly)
    }

    func testNormalizerDoesNotInjectSpaceAfterDotInStructuredTokens() {
        let file = CotypingTextNormalizer.normalizeDetailed(
            ".swift",
            for: makeRequest(prefix: "Open CotypingEngine", maxWords: 4))
        XCTAssertEqual(file.text, ".swift")

        let domain = CotypingTextNormalizer.normalizeDetailed(
            ".com/docs",
            for: makeRequest(prefix: "Visit https://lokalbot", maxWords: 4))
        XCTAssertEqual(domain.text, ".com/docs")

        let decimal = CotypingTextNormalizer.normalizeDetailed(
            ".5",
            for: makeRequest(prefix: "Version 2", maxWords: 4))
        XCTAssertEqual(decimal.text, ".5")

        let sentence = CotypingTextNormalizer.normalizeDetailed(
            ".Next",
            for: makeRequest(prefix: "It is done", maxWords: 4))
        XCTAssertEqual(sentence.text, ".")
    }

    func testCurrentWordOnlyModeTruncatesAndSkipsWhitespaceBoundary() {
        var config = CotypingConfiguration.standard
        config.currentWordOnly = true
        let midWordField = CotypingField(
            appName: "Notes", bundleID: "com.apple.Notes", processID: 1, role: "AXTextArea",
            precedingText: "I wanted to follo", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true)
        let midReq = CotypingRequestBuilder.build(
            field: midWordField, config: config, personalization: .none, generation: 1)
        XCTAssertNotNil(midReq)
        XCTAssertEqual(midReq?.currentWordOnly, true)
        XCTAssertEqual(midReq?.maxWords, 1)

        var afterSpaceField = midWordField
        afterSpaceField.precedingText = "I wanted to "
        XCTAssertNil(CotypingRequestBuilder.build(
            field: afterSpaceField, config: config, personalization: .none, generation: 2))

        let normalized = CotypingTextNormalizer.normalizeDetailed(
            "w up tomorrow",
            for: makeRequest(prefix: "I wanted to follo", maxWords: 1, currentWordOnly: true))
        XCTAssertEqual(normalized.text, "w")

        let stop = CotypingDecodeStopPolicy.verdict(
            accumulated: "w ",
            tokensGenerated: 1,
            currentWordOnly: true)
        XCTAssertEqual(stop, .currentWordComplete)
    }

    func testSuffixAwarePromptAndTrailingOverlapTrim() {
        let rendered = CotypingPromptRenderer.render(
            prefixText: "We should ship ",
            trailingContext: "before Friday evening.")
        XCTAssertTrue(rendered.prompt.contains("Continues into: before Friday evening."))
        XCTAssertEqual(
            CotypingPromptRenderer.render(prefixText: "We should ship ").prompt,
            "We should ship ")

        let trimmed = CotypingTextNormalizer.normalizeDetailed(
            "the release before Friday",
            for: makeRequest(prefix: "We should ship ", trailing: "before Friday evening.", maxWords: 6))
        XCTAssertEqual(trimmed.text, "the release ")

        let alreadySpaced = CotypingTextNormalizer.normalizeDetailed(
            "the release before Friday",
            for: makeRequest(prefix: "We should ship ", trailing: " before Friday evening.", maxWords: 6))
        XCTAssertEqual(alreadySpaced.text, "the release")
    }

    func testSmartQuotesFollowSystemOrDocumentAndSkipCodeAndBackticks() {
        XCTAssertEqual(
            CotypingSmartQuotes.apply(
                to: " \"hello\" and it's fine",
                precedingText: "She said"),
            " \u{201C}hello\u{201D} and it\u{2019}s fine")
        XCTAssertEqual(
            CotypingSmartQuotes.apply(
                to: " `\"literal\"`",
                precedingText: "Use"),
            " `\"literal\"`")
        XCTAssertFalse(CotypingSmartQuotes.shouldUseSmartQuotes(
            surfaceClass: .codeEditor,
            precedingText: "let x = ",
            trailingText: "",
            systemSmartQuotesEnabled: true))
        XCTAssertTrue(CotypingSmartQuotes.shouldUseSmartQuotes(
            surfaceClass: .other,
            precedingText: "He said \u{201C}hi",
            trailingText: "",
            systemSmartQuotesEnabled: false))
    }

    func testPersonalizationBoosterLearnsCrossAppRejectsSecretsAndUsesMemoryVocab() {
        var booster = CotypingPersonalizationBooster()
        let now = Date()
        XCTAssertTrue(booster.record(precedingText: "Deploy to ", acceptedText: "ovhcloud cluster", now: now))
        XCTAssertTrue(booster.record(precedingText: "Deploy to ", acceptedText: "ovhcloud cluster", now: now))
        let boosts = booster.logitBoosts(for: "Deploy to ", memoryVocabulary: ["Podgorica"], now: now)
        XCTAssertTrue(boosts.contains { $0.text == "ovhcloud" })
        XCTAssertTrue(boosts.contains { $0.text == "Podgorica" })

        XCTAssertFalse(booster.record(
            precedingText: "key=",
            acceptedText: "sk-ant-api03-secretvalue1234567890",
            now: now))
    }

    func testPersonalizationBoosterPruneTracksRemovalsInPlace() {
        var booster = CotypingPersonalizationBooster()
        let now = Date()
        let stale = now.addingTimeInterval(-31 * 24 * 60 * 60)
        XCTAssertFalse(booster.prune(now: now))
        XCTAssertTrue(booster.record(precedingText: "Deploy to ", acceptedText: "OldCluster now", now: stale))
        XCTAssertTrue(booster.record(precedingText: "Deploy to ", acceptedText: "FreshCluster now", now: now))
        XCTAssertTrue(booster.prune(now: now))
        XCTAssertFalse(booster.prune(now: now))
        XCTAssertNil(booster.snapshot.unigrams["oldcluster"])
        XCTAssertNotNil(booster.snapshot.unigrams["freshcluster"])
    }

    func testEmojiIncludesMacKeySymbolsAndMultiMatchHighlighting() {
        XCTAssertEqual(CotypingEmoji.match(trailing: "Press :cmd")?.glyph, "⌘")
        XCTAssertEqual(CotypingEmoji.match(trailing: "Press :opt")?.glyph, "⌥")
        XCTAssertEqual(CotypingEmoji.match(trailing: "Press :shift")?.glyph, "⇧")
        XCTAssertEqual(CotypingEmoji.match(trailing: "Press :ret")?.glyph, "↩")

        let matches = CotypingEmoji.matches(trailing: "Hello :he", limit: 5)
        XCTAssertGreaterThan(matches.count, 1)
        XCTAssertTrue(matches.allSatisfy { match in
            guard let range = match.matchRange else { return false }
            return range.lowerBound < range.upperBound
        })
    }

    func testInserterChunksLongStringsAndIsolatesEmojiGraphemes() {
        let longText = String(repeating: "a", count: 45)
        let chunks = CotypingInserter.typingChunks(longText)
        XCTAssertEqual(chunks.joined(), longText)
        XCTAssertTrue(chunks.allSatisfy { $0.utf16.count <= 20 })

        let withEmoji = "hi 👨‍👩‍👧‍👦 ok"
        let emojiChunks = CotypingInserter.typingChunks(withEmoji)
        XCTAssertEqual(emojiChunks, ["hi ", "👨‍👩‍👧‍👦", " ok"])
    }

    func testNumberKeyResolverHandlesLayoutIndependentTopRowAndNumpad() {
        XCTAssertEqual(
            CotypingNumberKeyResolver.digit(keyCode: 18, characters: "&", flags: []),
            1)
        XCTAssertEqual(
            CotypingNumberKeyResolver.digit(keyCode: 23, characters: "(", flags: []),
            5)
        XCTAssertEqual(
            CotypingNumberKeyResolver.digit(keyCode: 85, characters: "3", flags: []),
            3)
        XCTAssertNil(
            CotypingNumberKeyResolver.digit(keyCode: 18, characters: "1", flags: [.maskCommand]))
    }

    func testSynonymsEligibilityParsingAndCaseTransfer() {
        XCTAssertEqual(CotypingSynonyms.eligibleSelection("quick"), "quick")
        XCTAssertEqual(CotypingSynonyms.eligibleSelection("in a hurry"), "in a hurry")
        XCTAssertNil(CotypingSynonyms.eligibleSelection("https://example.com"))
        XCTAssertNil(CotypingSynonyms.eligibleSelection("foo_bar"))
        XCTAssertNil(CotypingSynonyms.eligibleSelection("line one\nline two"))

        let raw = "1. swift\n2. rapid (fast)\n3. Quick\n4. brisk - lively\n5. speedy\n6. extra"
        let parsed = CotypingSynonyms.parseCandidates(from: raw, original: "Quick", limit: 5)
        XCTAssertEqual(parsed, ["Swift", "Rapid", "Brisk", "Speedy", "Extra"])

        let synonymPrompt = CotypingSynonyms.prompt(
            before: "Export API_KEY=supersecretvalue123 and make this ",
            selected: "quick",
            after: " before rotating ghp_abcdefghijklmnopqrstuvwxyz123456")
        XCTAssertFalse(synonymPrompt.contains("supersecretvalue123"))
        XCTAssertFalse(synonymPrompt.contains("ghp_abcdefghijklmnopqrstuvwxyz123456"))
        XCTAssertTrue(synonymPrompt.contains("[REDACTED"))
    }

    func testPerAppOverridesTerminalOptInCodeEditorGateAndForceActivate() {
        let terminalFocus = CotypingFocus(
            appName: "Ghostty",
            bundleID: "com.mitchellh.ghostty",
            capability: .supported,
            field: CotypingField(
                appName: "Ghostty", bundleID: "com.mitchellh.ghostty", processID: 1, role: "AXTextArea",
                precedingText: "❯ fix the ", trailingText: "", selectionLength: 0,
                caretRect: .zero, isSecure: false, caretIsExact: true, windowTitle: "claude — tmux"))
        XCTAssertEqual(
            CotypingAvailability.disabledReason(
                enabled: true, excludedApps: ["Ghostty"], selfBundleID: nil, focus: terminalFocus),
            "Disabled in Ghostty.")

        let terminalOptIn = [CotypingAppOverride(
            appIdentifier: "com.mitchellh.ghostty",
            displayName: "Ghostty",
            mode: .default,
            completeInCodeEditors: false,
            completeInTerminal: true)]
        XCTAssertNil(
            CotypingAvailability.disabledReason(
                enabled: true, excludedApps: ["Ghostty"], appOverrides: terminalOptIn,
                selfBundleID: nil, focus: terminalFocus))

        let codeField = CotypingField(
            appName: "Code", bundleID: "com.microsoft.VSCode", processID: 2, role: "AXTextArea",
            precedingText: "return ", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, isCodeBuffer: true, caretIsExact: true)
        let codeFocus = CotypingFocus(
            appName: "Code", bundleID: "com.microsoft.VSCode", capability: .supported, field: codeField)
        XCTAssertNotNil(
            CotypingAvailability.disabledReason(
                enabled: true, excludedApps: [], selfBundleID: nil, focus: codeFocus))
        XCTAssertNil(
            CotypingAvailability.disabledReason(
                enabled: true, excludedApps: [], forceActivated: true, selfBundleID: nil, focus: codeFocus))

        let passwordFocus = CotypingFocus(
            appName: "1Password", bundleID: "com.1password.1password", capability: .supported, field: nil)
        let badOverride = [CotypingAppOverride(
            appIdentifier: "com.1password.1password",
            displayName: "1Password",
            mode: .enabled,
            completeInCodeEditors: true,
            completeInTerminal: true)]
        XCTAssertNotNil(
            CotypingAvailability.disabledReason(
                enabled: true, excludedApps: [], appOverrides: badOverride, forceActivated: true,
                selfBundleID: nil, focus: passwordFocus))
    }

    func testTerminalPromptDetectorStripsCodingAgentPrompts() {
        XCTAssertTrue(CotypingTerminalPromptDetector.looksLikeCodingAgentTerminal(
            windowTitle: "codex · zellij", precedingText: "refactor"))
        XCTAssertEqual(
            CotypingTerminalPromptDetector.cleanedPromptText(from: "previous line\n❯ add unit tests"),
            "add unit tests")
    }

    func testOverlayGeometryAnchorsRTLAndClampsToVisibleScreen() {
        let visible = CGRect(x: 0, y: 0, width: 1000, height: 800)
        let rtlCaret = CGRect(x: 900, y: 400, width: 2, height: 18)
        let rtlFrame = CotypingOverlayGeometry.mirrorFrame(
            caret: rtlCaret,
            content: CGSize(width: 200, height: 30),
            visible: visible,
            isRightToLeft: true)
        XCTAssertEqual(rtlFrame.maxX, rtlCaret.maxX, accuracy: 0.5)

        let clamped = CotypingOverlayGeometry.mirrorFrame(
            caret: CGRect(x: 990, y: 5, width: 2, height: 18),
            content: CGSize(width: 240, height: 120),
            visible: visible)
        XCTAssertGreaterThanOrEqual(clamped.minX, visible.minX)
        XCTAssertLessThanOrEqual(clamped.maxX, visible.maxX)
        XCTAssertGreaterThanOrEqual(clamped.minY, visible.minY)
        XCTAssertLessThanOrEqual(clamped.maxY, visible.maxY)
    }

    func testEventTapDiagnosticsFlagsLeakedThirdPartyTaps() {
        let entries = [
            CotypingEventTapEntry(tappingPID: 10, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 10, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 10, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 10, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 99, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 99, enabled: true, watchesKeyboard: true),
            CotypingEventTapEntry(tappingPID: 99, enabled: true, watchesKeyboard: true),
        ]
        let report = CotypingEventTapDiagnostics.evaluate(
            entries: entries,
            selfPID: 99,
            nameForPID: { $0 == 10 ? "Karabiner" : "Other" })
        XCTAssertTrue(report.hasLeakWarning)
        XCTAssertEqual(report.totalExternalKeyboardTaps, 4)
        XCTAssertEqual(report.culprits.first?.appName, "Karabiner")
        XCTAssertEqual(report.culprits.first?.activeTapCount, 4)
    }

    func testFileDialogDetectorRecognizesOpenAndSaveXPCService() {
        XCTAssertTrue(CotypingFileDialogDetector.isFileDialog(
            windowIdentifiers: [],
            bundleID: "com.apple.appkit.xpc.openAndSavePanelService"))
        XCTAssertTrue(CotypingAXHelper.isElectronEditor(bundleID: "com.tinyspeck.slackmacgap"))
        XCTAssertTrue(CotypingAXHelper.isElectronEditor(bundleID: "com.hnc.DiscordPTB"))
        XCTAssertTrue(CotypingAXHelper.isElectronEditor(bundleID: "im.beeper.desktop"))
    }

    func testFocusPollBackoffSuspendsAtCap() {
        var backoff = CotypingFocusPollBackoff()
        for _ in 0..<(CotypingFocusPollBackoff.idleCaptureCountCap - 1) {
            backoff.recordCapture(didChange: false)
            XCTAssertFalse(backoff.shouldSuspendPolling)
        }
        backoff.recordCapture(didChange: false)
        XCTAssertTrue(backoff.shouldSuspendPolling)
        backoff.reset()
        XCTAssertFalse(backoff.shouldSuspendPolling)
    }
}
