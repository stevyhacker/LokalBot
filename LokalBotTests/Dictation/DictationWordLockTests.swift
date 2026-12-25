import XCTest
@testable import LokalBot

final class DictationWordLockTests: XCTestCase {
    private func broken(_ spoken: String, _ cleaned: String, glossary: String? = nil) -> [DictationWordLock.Reason] {
        DictationWordLock.broken(spoken: spoken, cleaned: cleaned, glossary: glossary)
    }

    func testFluentCleanupPasses() {
        XCTAssertEqual(broken("um so the meeting is at 3 tomorrow", "The meeting is at 3 tomorrow."), [])
        XCTAssertEqual(broken("lets ship the 6 fixes tomorrow", "Let's ship the 6 fixes tomorrow."), [])
        XCTAssertEqual(broken("we are not ready we are not ready yet", "We are not ready yet."), [])
        XCTAssertEqual(broken("call 14:30 with Orion", "Call at 14:30 with Orion."), [])
    }

    func testDigitsMustStayAsSpoken() {
        XCTAssertEqual(broken("Can you send me the 4 slides before noon?", "Can you send me the four slides before noon?"),
                       [.digits], "spelled out")
        XCTAssertEqual(broken("Javi mi sutra da li dolaziš na 3 sastanka.", "Javi mi sutra da li dolaziš na tri sastanka."),
                       [.digits], "in any language")
        XCTAssertEqual(broken("we meet at 3", "We meet at 3 or 4."), [.digits], "a digit is never invented")
        XCTAssertEqual(broken("the budget is 120", "The budget is 1,200."), [.digits])
    }

    func testNegationMustNotDisappear() {
        XCTAssertEqual(broken("i'm not ready to sign yet", "I'm ready to sign."), [.negation])
        XCTAssertEqual(broken("don't send the draft", "Send the draft."), [.negation])
        XCTAssertEqual(broken("we never ship on fridays", "We ship on Fridays."), [.negation])
        XCTAssertEqual(broken("i can't make the call", "I cannot make the call."), [], "same negation, other spelling")
        XCTAssertEqual(broken("don't merge it", "Do not merge it."), [])
        XCTAssertEqual(broken("uh no I don't think that works", "I don't think that works."), [],
                       "an opening \"no\" is an answer, not a negation")
        XCTAssertEqual(broken("there is no budget left", "There is budget left."), [.negation])
    }

    func testNamesMustSurviveUnlessRespelledFromTheGlossary() {
        XCTAssertEqual(broken("send it to Mila Novak today", "Send it to Mila today."), [.names])
        XCTAssertEqual(broken("send it to Mila Novack today", "Send it to Mila Novak today.", glossary: "Mila Novak, Orion"),
                       [], "a respelling to a glossary term is a fix")
        XCTAssertEqual(broken("send it to Mila Novack today", "Send it to Mila Novak today."), [.names])
        XCTAssertEqual(broken("I think I'll call later", "I'll call later."), [], "\"I\" is not a name")
        XCTAssertEqual(broken("Marko said yes", "He said yes."), [], "a sentence's first word isn't treated as a name")
    }

    func testNameCorrectionsCanReassignAnEarlierMatchWithoutSharingIt() {
        let joined = "Check CotypingWindowText today."
        XCTAssertEqual(broken("check Co Typing Window Text today", joined, glossary: "CotypingWindowText"), [])
        XCTAssertEqual(broken("check Co Typing in Window Text today", joined, glossary: "CotypingWindowText"), [.names])
        let spoken = "tell Nadia and Nadjia about it"
        for cleaned in ["Tell Nadja and Nida about it.", "Tell Nida and Nadja about it."] {
            XCTAssertEqual(broken(spoken, cleaned, glossary: "Nadja Nida"), [])
            XCTAssertEqual(DictationWordLock.broken(
                spoken: spoken, cleaned: cleaned, screenTerms: ["Nadja", "Nida"]), [])
        }
        XCTAssertEqual(broken(spoken, "Tell Nadja about it.", glossary: "Nadja Nida"), [.names])
        XCTAssertEqual(broken("check Co Typing today", "Check Cotyping today.", glossary: "Cotyping"), [])
        XCTAssertEqual(broken("check Co Typing and Cotypin today", "Check Cotyping today.", glossary: "Cotyping"), [.names])
    }

    func testWhatRealSpeechRecognitionLooksLikeDoesNotTripTheLock() {
        XCTAssertEqual(broken("we checked the items Related to the order Was it shipped",
                              "We checked the items related to the order. Was it shipped?"), [],
                       "a capital that only marks a missed sentence start may be lowered")
        XCTAssertEqual(broken("the bill came to 1500 dollars", "The bill came to 1,500 dollars."), [], "grouping only")
        XCTAssertEqual(broken("the bill came to 1500 dollars", "The bill came to 1 500 dollars."), [])
        XCTAssertEqual(broken("it was twelve hundred dollars", "It was 1200 dollars."), [], "spoken numbers may become digits")
        XCTAssertEqual(broken("meet me at 930 tomorrow", "Meet me at 9:30 tomorrow."), [], "same digits, a time's colon added")
        XCTAssertEqual(broken("the code is 213 292", "The code is 213-292."), [])
        XCTAssertEqual(broken("there was not anything left", "There was nothing left."), [], "negation by meaning")
        XCTAssertEqual(broken("we are not done", "We are done."), [.negation])
        XCTAssertEqual(broken("ask Zorana to call", "Ask Zarana to call."), [.names], "a respelled name still counts")
    }

    func testASelfCorrectionMayDropWhatItCorrects() {
        XCTAssertEqual(broken("let's meet at 3, no, 4", "Let's meet at 4."), [])
        XCTAssertEqual(broken("send it to Ana I mean Mila", "Send it to Mila."), [])
        XCTAssertEqual(broken("let's meet at 3, no, 4", "Let's meet at 4 or 5."), [.digits], "inventing a digit still breaks it")
    }

    func testATimeOrDecimalSpelledOutKeepsTheTranscriptInsteadOfLosingItsSeparator() {
        let lock = DictationWordLock.digitsNamesNegation
        let time = lock.kept(spoken: "um the call is at 3:30 tomorrow", cleaned: "The call is at three thirty tomorrow.")
        XCTAssertEqual(time.text, "um the call is at 3:30 tomorrow")
        XCTAssertEqual(time.broken, [.digits])
        let decimal = lock.kept(spoken: "it grew 2.5 percent", cleaned: "It grew two point five percent.")
        XCTAssertEqual(decimal.text, "it grew 2.5 percent")
        let mixed = lock.kept(spoken: "at 3:30 for 2 weeks", cleaned: "At 3:30 for two weeks.")
        XCTAssertEqual(mixed.text, "At 3:30 for 2 weeks.")
    }

    func testSpelledOutNumbersAreTurnedBackIntoTheSpokenDigits() {
        let lock = DictationWordLock.production
        XCTAssertEqual(lock.kept(spoken: "uh the last 3 releases slipped", cleaned: "The last three releases slipped.").text,
                       "The last 3 releases slipped.", "cleanup is kept and the digit comes back")
        XCTAssertEqual(lock.kept(spoken: "we need 2 or 3 people for about 25 minutes",
                                 cleaned: "We need two or three people for about twenty-five minutes.").text,
                       "We need 2 or 3 people for about 25 minutes.")
        XCTAssertEqual(lock.kept(spoken: "one of us will call at 3", cleaned: "One of us will call at three.").text,
                       "One of us will call at 3.", "a pronoun \"one\" is left alone")
        let serbian = lock.kept(spoken: "Javi mi sutra da li dolaziš na 3 sastanka.", cleaned: "Javi mi sutra da li dolaziš na tri sastanka.")
        XCTAssertEqual(serbian.text, "Javi mi sutra da li dolaziš na 3 sastanka.")
        XCTAssertEqual(serbian.broken, [.digits], "only English number words are turned back")
        XCTAssertEqual(lock.kept(spoken: "we meet at 3", cleaned: "We meet at three or 4.").broken, [.digits],
                       "an invented digit still keeps the transcript")
        XCTAssertNil(DictationWordLock.restoringDigits(spoken: "no digits here", cleaned: "No digits here."))
        XCTAssertEqual(lock.kept(spoken: "honestly the last 3 releases slipped and I would rather wait",
                                 cleaned: "Honestly, the last three releases slipped, and I would rather wait.").text,
                       "Honestly, the last 3 releases slipped, and I would rather wait.",
                       "an everyday \"rather\" or \"wait\" doesn't let a spelled-out digit through")
        XCTAssertEqual(lock.kept(spoken: "let's meet at 3, no, 4", cleaned: "Let's meet at 4.").text, "Let's meet at 4.",
                       "a real self-correction is left as cleaned")
    }

    func testASpokenNumberWordIsNotMistakenForTheDigitToRestore() {
        let lock = DictationWordLock.production
        XCTAssertEqual(lock.kept(spoken: "one of us needs 1 ticket", cleaned: "One of us needs one ticket.").text,
                       "One of us needs 1 ticket.", "the spoken \"one\" stays a word; the spoken digit comes back")
        XCTAssertEqual(lock.kept(spoken: "book 2 rooms for two nights", cleaned: "Book two rooms for two nights.").text,
                       "Book 2 rooms for two nights.")
        let dropped = lock.kept(spoken: "one one of us needs 1 ticket", cleaned: "Of us needs one ticket.")
        XCTAssertEqual(dropped.text, "one one of us needs 1 ticket", "when the words don't line up the transcript is kept")
        XCTAssertEqual(dropped.broken, [.digits])
        let ambiguous = lock.kept(spoken: "one of us needs 1 ticket and one pass", cleaned: "Someone needs one ticket and one pass.")
        XCTAssertEqual(ambiguous.text, "one of us needs 1 ticket and one pass",
                       "a spoken number word that cleanup dropped leaves no way to tell which word was the digit")
        XCTAssertEqual(ambiguous.broken, [.digits])
    }

    func testAddedDigitsMustComeFromTheSpokenNumberWords() {
        let lock = DictationWordLock.production
        let invented = lock.kept(spoken: "we need 3 slides and one summary", cleaned: "We need 34 slides and one summary.")
        XCTAssertEqual(invented.broken, [.digits], "a number word elsewhere doesn't excuse an invented digit")
        XCTAssertEqual(invented.text, "we need 3 slides and one summary")
        let stillSaid = lock.kept(spoken: "we need 3 slides and four summaries", cleaned: "We need 34 slides and four summaries.")
        XCTAssertEqual(stillSaid.broken, [.digits], "a number word that is still there as a word explains no digit")
        XCTAssertEqual(lock.kept(spoken: "twelve of them arrive at 3", cleaned: "12 of them arrive at 3.").broken, [])
        XCTAssertEqual(lock.kept(spoken: "it was twenty twenty six by then", cleaned: "It was 2026 by then.").broken, [])
        XCTAssertEqual(lock.kept(spoken: "about twelve hundred dollars", cleaned: "About 1200 dollars.").broken, [],
                       "hundreds and thousands are not converted, so they stay allowed")
    }

    func testTheLockKeepsTheTranscriptOnlyWhenOn() {
        let spoken = "Can you send me the 4 slides?"
        let cleaned = "Can you send me the 4 or 5 slides?"
        XCTAssertEqual(DictationWordLock.production, .digitsNamesNegation)
        XCTAssertEqual(DictationWordLock.production.kept(spoken: spoken, cleaned: cleaned).text, spoken)
        XCTAssertEqual(DictationWordLock.production.kept(spoken: spoken, cleaned: cleaned).broken, [.digits])
        XCTAssertEqual(DictationWordLock.off.kept(spoken: spoken, cleaned: cleaned).text, cleaned)
        XCTAssertEqual(DictationWordLock.production.kept(spoken: spoken, cleaned: "Can you send me the 4 slides?").text,
                       "Can you send me the 4 slides?")
    }

    func testPrepareLocksCleanedDirectSpeechButNotWritingRequests() async throws {
        var settings = AppSettings()
        settings.dictationIntent = .compose
        let engine = WordLockTestEngine(reply: "Can you send me the four slides before noon?")
        let restored = try await DictationTextPreparation.prepare(
            speech: "can you send me the 4 slides before noon", settings: settings,
            screenContext: { nil }, makeEngine: { _ in engine })
        XCTAssertEqual(restored.text, "Can you send me the 4 slides before noon?")

        let inventing = WordLockTestEngine(reply: "Can you send me the 4 or 5 slides before noon?")
        let locked = try await DictationTextPreparation.prepare(
            speech: "can you send me the 4 slides before noon", settings: settings,
            screenContext: { nil }, makeEngine: { _ in inventing })
        XCTAssertEqual(locked.text, "can you send me the 4 slides before noon")

        let unlocked = try await DictationTextPreparation.prepare(
            speech: "can you send me the 4 slides before noon", settings: settings,
            screenContext: { nil }, wordLock: .off, makeEngine: { _ in engine })
        XCTAssertEqual(unlocked.text, "Can you send me the four slides before noon?")

        let request = WordLockTestEngine(reply: "The session starts at 14:30.")
        let composed = try await DictationTextPreparation.prepare(
            speech: "Reply with the start time from the message above.", settings: settings,
            screenContext: { nil }, makeEngine: { _ in request })
        XCTAssertEqual(composed.text, "The session starts at 14:30.", "a writing request's answer is not locked")
    }

    func testComposeInsertsAFencedReplyAsItWasWritten() async throws {
        var settings = AppSettings()
        settings.dictationIntent = .compose
        for (reply, expected) in [
            ("```python\n# **Squares**\ntotal = f(**a,**b) + x**2\n```", "# **Squares**\ntotal = f(**a,**b) + x**2"),
            ("```\nx**2 + y**2\n```", "x**2 + y**2"),
            ("```markdown\n# Plan\nWe **shoot** on Monday.\n```", "Plan\nWe shoot on Monday."),
            ("```\nfirst\n```\nSome **bold** text.\n```\nsecond\n```",
             "```\nfirst\n```\nSome bold text.\n```\nsecond\n```"),
            ("```markdown\n# Plan\n```python\nx = **a\n```\n```", "Plan\n```python\nx = **a\n```"),
        ] {
            let prepared = try await DictationTextPreparation.prepare(
                speech: "Write a Python expression for the sum of squares of x and y", settings: settings,
                screenContext: { nil }, makeEngine: { _ in WordLockTestEngine(reply: reply) })
            XCTAssertEqual(prepared.text, expected)
        }
    }

    func testScreenTermsAllowRespellingsAndBlockUnspokenInjections() {
        let lock = DictationWordLock.production
        XCTAssertEqual(
            lock.kept(
                spoken: "send it to Bogosavlevic today",
                cleaned: "Send it to Bogosavljević today.",
                screenTerms: ["Bogosavljević"]).text,
            "Send it to Bogosavljević today.")
        XCTAssertEqual(
            lock.kept(
                spoken: "check Co Typing in lokalbot",
                cleaned: "Check Cotyping in LokalBot.",
                screenTerms: ["Cotyping", "LokalBot"]).text,
            "Check Cotyping in LokalBot.")
        XCTAssertEqual(
            lock.kept(
                spoken: "try queue wen next",
                cleaned: "Try Qwen next.",
                screenTerms: ["Qwen"]).text,
            "Try Qwen next.")
        XCTAssertEqual(
            lock.kept(
                spoken: "the Linux app renders with gee pee you eye",
                cleaned: "The Linux app renders with GPUI.",
                screenTerms: ["GPUI"]).text,
            "The Linux app renders with GPUI.")
        XCTAssertEqual(
            lock.kept(
                spoken: "we should reuse co typing window text for dictation",
                cleaned: "We should reuse CotypingWindowText for dictation.",
                screenTerms: ["CotypingWindowText"]).text,
            "We should reuse CotypingWindowText for dictation.")
        XCTAssertEqual(
            lock.kept(
                spoken: "local bot keeps everything on device",
                cleaned: "LokalBot keeps everything on device.",
                screenTerms: ["LokalBot"]).text,
            "LokalBot keeps everything on device.")

        let swappedWithDrop = lock.kept(
            spoken: "I will bring all the chairs.",
            cleaned: "Ana, I will bring the chairs.",
            screenTerms: ["Ana"])
        XCTAssertEqual(swappedWithDrop.broken, [.screenTerm])
        XCTAssertEqual(swappedWithDrop.text, "I will bring all the chairs.")

        let injected = lock.kept(
            spoken: "I will bring 7 chairs.",
            cleaned: "Ana, I will bring 7 chairs.",
            screenTerms: ["Ana"])
        XCTAssertEqual(injected.broken, [.screenTerm])
        XCTAssertEqual(injected.text, "I will bring 7 chairs.")

        let expanded = lock.kept(
            spoken: "send it to Bogosavlevic",
            cleaned: "Send it to Stevan Bogosavljević.",
            screenTerms: ["Stevan", "Bogosavljević"])
        XCTAssertEqual(expanded.broken, [.screenTerm])
        XCTAssertEqual(expanded.text, "send it to Bogosavlevic")

        let smuggled = lock.kept(
            spoken: "send it to Nadjia",
            cleaned: "Send the Juniper draft to Nadja.",
            screenTerms: ["Nadja", "Juniper"])
        XCTAssertEqual(smuggled.broken, [.screenTerm])
        XCTAssertEqual(smuggled.text, "send it to Nadjia")

        let partialContainment = lock.kept(
            spoken: "ask anna about the release",
            cleaned: "Ask Annabelle about the release.",
            screenTerms: ["Annabelle"])
        XCTAssertEqual(partialContainment.broken, [.screenTerm])
        XCTAssertEqual(partialContainment.text, "ask anna about the release")

        let reusedSpoken = lock.kept(
            spoken: "send it to Nadjia",
            cleaned: "Send it to Nadja and Nadya.",
            screenTerms: ["Nadja", "Nadya"])
        XCTAssertEqual(reusedSpoken.broken, [.screenTerm])
        XCTAssertEqual(reusedSpoken.text, "send it to Nadjia")

        let duplicateWordPreserved = lock.kept(
            spoken: "we should reuse co typing before typing",
            cleaned: "We should reuse Cotyping before typing.",
            screenTerms: ["Cotyping"])
        XCTAssertEqual(duplicateWordPreserved.broken, [])
        XCTAssertEqual(duplicateWordPreserved.text, "We should reuse Cotyping before typing.")

        let splitCompound = lock.kept(
            spoken: "check lokalbot today",
            cleaned: "Check Lokal Bot today.",
            screenTerms: ["Lokal", "Bot"])
        XCTAssertEqual(splitCompound.broken, [])
        XCTAssertEqual(splitCompound.text, "Check Lokal Bot today.")

        let splitCompoundWithExtra = lock.kept(
            spoken: "check lokalbot today",
            cleaned: "Check Lokal Bot Annabelle today.",
            screenTerms: ["Lokal", "Bot", "Annabelle"])
        XCTAssertEqual(splitCompoundWithExtra.broken, [.screenTerm])
        XCTAssertEqual(splitCompoundWithExtra.text, "check lokalbot today")

        let repeatedSameTerm = lock.kept(
            spoken: "send it to Nadjia",
            cleaned: "Send it to Nadja and Nadja.",
            screenTerms: ["Nadja"])
        XCTAssertEqual(repeatedSameTerm.broken, [.screenTerm])
        XCTAssertEqual(repeatedSameTerm.text, "send it to Nadjia")

        let collapsedTwoNames = lock.kept(
            spoken: "tell Nadjia and Nadya about it",
            cleaned: "Tell Nadja about it.",
            screenTerms: ["Nadja"])
        XCTAssertTrue(collapsedTwoNames.broken.contains(.names))
        XCTAssertEqual(collapsedTwoNames.text, "tell Nadjia and Nadya about it")

        let collapsedWithLiteralName = lock.kept(
            spoken: "tell Nadja and Nadya about it",
            cleaned: "Tell Nadja about it.",
            screenTerms: ["Nadja"])
        XCTAssertTrue(collapsedWithLiteralName.broken.contains(.names))
        XCTAssertEqual(collapsedWithLiteralName.text, "tell Nadja and Nadya about it")
    }
}

private final class WordLockTestEngine: TextEngine {
    let reply: String
    init(reply: String) { self.reply = reply }
    var displayName: String { "Synthetic" }
    func generate(system: String, prompt: String, context: [String]) async throws -> String { reply }
}
