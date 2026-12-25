import AppKit
import FluidAudio
import SwiftUI
import XCTest
@testable import LokalBot

final class FilmedBugRegressionTests: XCTestCase {
    private func token(_ text: String, _ start: TimeInterval, _ end: TimeInterval) -> TokenTiming {
        TokenTiming(token: text, tokenId: 0, startTime: start, endTime: end, confidence: 0.9)
    }

    func testPunctuationTimedAfterAPauseStaysWithItsSentence() {
        let result = ASRResult(text: "", confidence: 0.9, duration: 8, processingTime: 0, tokenTimings: [
            token("Great", 0, 0.5), token(" by", 0.6, 0.8), token(" Wednesday", 0.9, 1.4),
            token(".", 3.0, 3.1),
            token(" Are", 3.2, 3.4), token(" we", 3.5, 3.6), token(" keeping", 3.7, 4.0), token("?", 4.1, 4.2),
        ])
        let segments = ParakeetEngine.segments(from: result, speaker: "them")
        XCTAssertEqual(segments.map(\.text), ["Great by Wednesday.", "Are we keeping?"])
        XCTAssertEqual(segments.first?.end, 1.4, "the pause after the words is not part of the segment")
        XCTAssertEqual(segments.last?.start, 3.2)
    }

    func testAPauseStillSplitsWhenNoPunctuationArrives() {
        let result = ASRResult(text: "", confidence: 0.9, duration: 8, processingTime: 0, tokenTimings: [
            token("One", 0, 0.5), token(" Two", 2.0, 2.5),
        ])
        XCTAssertEqual(ParakeetEngine.segments(from: result, speaker: "them").map(\.text), ["One", "Two"])
    }

    func testStatedDecisionsComeFromTheFilmedLines() {
        XCTAssertEqual(ExplicitDecisions.statements(
            in: "Agreed. Decision made, we shoot in the studio, can you book it for the 12th?"),
            ["We shoot in the studio."])
        XCTAssertEqual(ExplicitDecisions.statements(in: "Yes, we decided the launch stays on the 20th."),
                       ["We decided the launch stays on the 20th."])
    }

    func testOpenOrPastWordingIsNotADecision() {
        for line in [
            "Let's decide that after the test shoot on Monday",
            "Have we decided on the venue?",
            "If we decided to move it, the crew would need a week.",
            "We haven't decided on the second camera yet.",
            "Last year we decided to move the launch to the spring.",
            "There was no decision, we ran out of time.",
        ] {
            XCTAssertEqual(ExplicitDecisions.statements(in: line), [], line)
        }
    }

    func testAStatedDecisionTheModelFiledElsewhereIsAddedOnceTheScanIsDone() throws {
        let transcript = Transcript(segments: [
            .init(start: 0, end: 5, speaker: "Me", text: "Are we shooting on location or in the studio?"),
            .init(start: 6, end: 10, speaker: "Them", text: "The studio, it's half the budget."),
            .init(start: 11, end: 15, speaker: "Me", text: "Agreed. Decision made, we shoot in the studio."),
        ], engine: "test")
        let evidence = MeetingNotesEvidence(transcript: transcript)
        let stated = try XCTUnwrap(evidence.statedDecisions(after: [], template: .meeting, meetingID: UUID()))
        XCTAssertEqual(stated.outcomes.decisionRecords.map(\.text), ["We shoot in the studio."])
        XCTAssertEqual(stated.outcomes.decisionRecords.first?.citations.first?.excerpt,
                       "Agreed. Decision made, we shoot in the studio.")
        XCTAssertEqual(stated.claims.map(\.section), ["Decisions"])
        XCTAssertNil(evidence.statedDecisions(after: stated.claims, template: .meeting, meetingID: UUID()),
                     "a decision already listed is not added again")
        XCTAssertNil(evidence.statedDecisions(after: [], template: .lecture, meetingID: UUID()),
                     "only meetings make decisions")
    }

    func testAModelDecisionOnTheSameFactIsNotDoubled() {
        XCTAssertTrue(ExplicitDecisions.missing(listedTexts: ["We shoot in the studio"],
                                                in: ["s1": "Decision made, we shoot in the studio."]).isEmpty)
    }

    func testStreamingTextHidesMarkersStillArriving() {
        XCTAssertEqual(StreamingMarkdown.displayable("Plain so far"), "Plain so far")
        XCTAssertEqual(StreamingMarkdown.displayable("The **studio"), "The **studio**")
        XCTAssertEqual(StreamingMarkdown.displayable("The **"), "The ")
        XCTAssertEqual(StreamingMarkdown.displayable("The **studio*"), "The **studio**")
        XCTAssertEqual(StreamingMarkdown.displayable("The **studio**"), "The **studio**")
        XCTAssertEqual(StreamingMarkdown.displayable("Run `make"), "Run `make`")
        XCTAssertEqual(StreamingMarkdown.displayable("An *aside"), "An *aside*")
        XCTAssertEqual(StreamingMarkdown.displayable("2 * 3"), "2 * 3")
        XCTAssertEqual(StreamingMarkdown.displayable("* item"), "* item")
        XCTAssertEqual(StreamingMarkdown.displayable("```\ncode **"), "```\ncode **")
        XCTAssertEqual(StreamingMarkdown.displayable("**Done** first\n\nThen **next"), "**Done** first\n\nThen **next**")
    }

    func testPartialBoldRendersWithNoMarkersOnScreen() {
        let rendered = SelectableDigestText.attributedText(from: StreamingMarkdown.displayable("Shoot in the **studio"),
                                                           style: .editorial)
        XCTAssertEqual(String(rendered.characters), "Shoot in the studio")
    }

    private func screen(window: String = "Spring campaign — Edited") -> DictationScreenContext {
        DictationScreenContext(appName: "TextEdit", bundleID: "com.apple.TextEdit", windowTitle: window, visibleText: "")
    }

    func testComposeDropsAWindowTitleEchoedAsTheFirstLine() {
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "Spring campaign — Edited\nHi Sam, the shoot is on the 12th.",
            spokenText: "Reply that the shoot is on the 12th", context: screen()),
            "Hi Sam, the shoot is on the 12th.")
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "# Spring campaign — Edited\n\nHi Sam.", spokenText: "Say hi to Sam", context: screen()), "Hi Sam.")
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "Window: Spring campaign — Edited", spokenText: "Reply yes", context: screen()), "",
            "nothing but the title is an empty result, which Compose reports instead of inserting it")
    }

    func testComposeKeepsATitleThePersonAskedFor() {
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "Spring campaign — Edited\nNext line", spokenText: "Write spring campaign — edited as a heading",
            context: screen()), "Spring campaign — Edited\nNext line")
        for (spoken, expected) in [
            ("Write Café as a heading, then welcome", "Café\nWelcome"),
            ("Write the current window title on the first line, then say welcome", "Café\nWelcome"),
            ("Napiši naslov prozora, pa dobrodošlicu", "Café\nWelcome"),
            ("Write the name of this window, then welcome", "Café\nWelcome"),
            ("Напиши заголовок окна", "Café\nWelcome"),
            ("Write a reply without a title, then say welcome", "Welcome"),
            ("Write a welcome without the window title", "Welcome"),
            ("Don't include the window title, write a welcome", "Welcome"),
            ("Napiši dobrodošlicu bez naslova prozora", "Welcome"),
            ("Reply that I approve the application, my name is Sam", "Welcome"),
            ("Write a welcome line", "Welcome"),
            ("Write that they are entitled to a welcome", "Welcome"),
        ] {
            XCTAssertEqual(DictationComposePrompt.insertableText(
                "Café\nWelcome", spokenText: spoken, context: screen(window: "Café")), expected, spoken)
        }
    }

    func testComposeWritesPlainTextUnlessMarkdownWasAsked() {
        let markdown = "## Plan\nWe **shoot** in the *studio* on __Monday__.\n- 2 * 3 stays\n* bullets stay"
        XCTAssertEqual(DictationComposePrompt.insertableText(markdown, spokenText: "Draft the plan", context: nil),
                       "Plan\nWe shoot in the studio on Monday.\n- 2 * 3 stays\n* bullets stay")
        XCTAssertEqual(DictationComposePrompt.insertableText(markdown, spokenText: "Draft the plan in markdown", context: nil),
                       markdown)
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "Look for *config* files.", spokenText: "look for *config* files", context: nil), "Look for *config* files.")
        XCTAssertEqual(DictationComposePrompt.insertableText("```\n**keep**\n```", spokenText: "Draft it", context: nil),
                       "```\n**keep**\n```")
    }

    func testComposeKeepsOperatorsInCode() {
        for code in [
            "x**2 + y**2", "(a)**(b) * (c)**(d)", "v[0]**2 + v[1]**2", "(x)*(y)*(z)", "a*b*c",
            "f(**a,**b)", "f(**a,**{'b': 1})", "f(**a, **b)", "f(*args, **kwargs)", "{**a,**b}", "[*a,*[1]]", "src/**/*.ts and lib/**/*.ts",
            "if __name__ == \"__main__\":", "def __init__(self):",
        ] {
            XCTAssertEqual(DictationComposePrompt.insertableText(code, spokenText: "Write the code", context: nil), code)
        }
        XCTAssertEqual(DictationComposePrompt.insertableText(
            "**Note:** use x**2 + y**2 and **not** x*2", spokenText: "Explain it", context: nil),
            "Note: use x**2 + y**2 and not x*2")
        for (written, expected) in [
            ("这是**重点**内容", "这是重点内容"),
            ("(**bold**) and **First,** then", "(bold) and First, then"),
            ("f(**a,**b) and **bold**", "f(**a,**b) and bold"),
            ("(**Note,**) and \"*Hi,*\"", "(Note,) and \"Hi,\""),
        ] {
            XCTAssertEqual(DictationComposePrompt.insertableText(written, spokenText: "Draft it", context: nil), expected)
        }
    }

    func testAFreshlyBootedMacGetsMinutesToLoadAModel() {
        let seconds = Double(LlamaServer.startupHealthAttempts)
            * Double(LlamaServer.startupHealthInterval.components.seconds * 1_000
                     + LlamaServer.startupHealthInterval.components.attoseconds / 1_000_000_000_000_000) / 1_000
        XCTAssertEqual(seconds, 300, accuracy: 0.001)
    }

    func testHardwareAcronymsAreNotSuggestedProjects() {
        let meetings = (1...4).map { index in
            Meeting(id: UUID(), title: "Weekly sync", appName: "Meet",
                    startedAt: Date(timeIntervalSince1970: 1_780_000_000 + Double(index) * 86_400),
                    endedAt: Date(timeIntervalSince1970: 1_780_001_800 + Double(index) * 86_400),
                    relativePath: "meetings/\(index)")
        }
        var summaries: [UUID: String] = [:]
        for meeting in meetings {
            summaries[meeting.id] = "## Notes\n- The render machine needs a bigger SSD before Kestrel ships."
        }
        let topics = ProjectTopicDetector.topics(meetings: meetings, summaries: summaries, projections: [], excludedWords: [])
        XCTAssertEqual(topics.map(\.name), ["Kestrel"])
    }

    func testEvidenceFormatIsRemovedFromANote() {
        XCTAssertEqual(ProjectStatusGenerator.removingEvidenceFormat(
            "Book the studio (owner: Other speaker, due: Friday, open)."), "Book the studio.")
        XCTAssertEqual(ProjectStatusGenerator.removingEvidenceFormat(
            "Send the shot list, owner: Other speaker, open"), "Send the shot list")
        XCTAssertEqual(ProjectStatusGenerator.removingEvidenceFormat("Waiting on the script (deferred)."),
                       "Waiting on the script.")
        let ownWords = "The owner of the shoot is still open to a second camera (see the budget)."
        XCTAssertEqual(ProjectStatusGenerator.removingEvidenceFormat(ownWords), ownWords)
    }

    private struct NoteReply: TextEngine {
        var displayName: String { "Stub" }
        let onGenerate: @Sendable () -> Void
        func generate(system: String, prompt: String, context: [String]) async throws -> String {
            onGenerate()
            return #"{"overview": "Book it (owner: Sam, open).", "points": [], "open_questions": []}"#
        }
    }

    func testANoteIsStampedWhenWritingFinishes() async throws {
        let started = Date(timeIntervalSince1970: 1_780_000_000)
        let finished = started.addingTimeInterval(480)
        let evidence = ProjectStatusGenerator.Evidence(
            projectName: "Northwind", otherNames: [],
            meetings: [.init(id: UUID(), label: "M1", title: "Call", date: started, lines: ["Northwind passed."],
                             decisions: [], actions: [])],
            otherActions: [], reviewNotes: [])
        let summary = try await ProjectStatusGenerator.generate(
            evidence: evidence, projectID: UUID(), engine: NoteReply(onGenerate: {}), location: "this Mac",
            now: started, finishedAt: { finished })
        XCTAssertEqual(summary.generatedAt, finished)
        XCTAssertEqual(summary.overview, "Book it.")
    }

    private func profile(id: String, name: String, kind: ProjectProfile.Kind) -> ProjectProfile {
        ProjectProfile(id: id, name: name, kind: kind, otherNames: [], meetings: [], myActions: [], othersActions: [],
                       olderOthersActions: [], decisions: [], reviewNotes: [], days: [], windows: [], people: [],
                       lastActive: nil)
    }

    func testAJustTrackedSuggestionStaysOnScreenAsTracked() throws {
        let trackedID = UUID()
        let selection = ProjectsWorkspaceView.trackedSelectionID(trackedID)
        var curation = ProjectCuration()
        curation.tracked = [.init(id: trackedID, name: "Northwind", otherNames: [], createdAt: Date())]
        let suggestion = profile(id: "topic:northwind", name: "Northwind", kind: .suggestedTopic)
        let settling = try XCTUnwrap(ProjectsWorkspaceView.settlingProfile(
            selection: selection, curation: curation, projects: [suggestion]))
        XCTAssertEqual(settling.id, selection)
        XCTAssertEqual(settling.trackedID, trackedID)
        XCTAssertEqual(settling.name, "Northwind")
        let refreshed = profile(id: selection, name: "Northwind", kind: .tracked(trackedID))
        XCTAssertNil(ProjectsWorkspaceView.settlingProfile(selection: selection, curation: curation, projects: [refreshed]),
                     "the refreshed profile takes over")
    }
}

@MainActor
final class ProjectWritingStateTests: XCTestCase {
    private struct Never: TextEngine {
        var displayName: String { "Stub" }
        func generate(system: String, prompt: String, context: [String]) async throws -> String {
            #"{"overview": "Passed review.", "points": [], "open_questions": []}"#
        }
    }

    func testWritingIsVisibleBeforeTheWriteTaskRuns() async throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("ProjectWritingStateTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Larkspur"))
        let project = ProjectProfile(
            id: "tracked:" + id.uuidString, name: "Larkspur", kind: .tracked(id), otherNames: [],
            meetings: [.init(id: UUID(), title: "Standup", startedAt: Date(),
                             mentions: [.init(text: "Larkspur passed review.", seek: nil)])],
            myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
        let task = store.startWritingSummary(for: project, automatic: true, location: "this Mac") { Never() }
        XCTAssertTrue(store.writing.contains(id))
        await task?.value
        XCTAssertFalse(store.writing.contains(id))
        XCTAssertNotNil(store.summaries[id])
    }
}
