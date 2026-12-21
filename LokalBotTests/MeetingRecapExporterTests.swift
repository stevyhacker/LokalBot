import Foundation
import XCTest
@testable import LokalBot

final class MeetingRecapExporterTests: XCTestCase {
    private func sampleMeeting() -> Meeting {
        Meeting(
            id: UUID(uuidString: "11111111-2222-3333-4444-555555555555")!,
            title: "API Launch & <Review>",
            appName: "Zoom",
            startedAt: Date(timeIntervalSince1970: 1_763_540_000),
            endedAt: Date(timeIntervalSince1970: 1_763_541_800),
            relativePath: "2026-11-19/sample")
    }

    func testSlackOrEmailRecapIncludesDecisionsActionsAndSummary() {
        let meeting = sampleMeeting()
        let action = MeetingOutcomes.ActionItem(
            text: "Ship v2 rate limiter",
            owner: "Maya",
            due: "2026-11-20",
            isForUser: false)
        let outcomes = MeetingOutcomes(
            actionItems: [action],
            decisions: ["Cap retries at 3 attempts"],
            openQuestions: ["Should legacy webhooks warn for 30 days?"])
        let projection = MeetingOutcomeProjection(
            meeting: meeting,
            outcomes: outcomes,
            state: MeetingOutcomeState(),
            followUp: FollowUpDraft.seeded(for: meeting, outcomes: outcomes))

        let input = MeetingRecapExporter.input(
            meeting: meeting,
            summary: "## Overview\n- Agreed on rollout plan",
            projection: projection, presentation: MeetingSpeakerPresentation(transcript: nil))
        let recap = MeetingShareSelection(format: .recap).render(input).text

        XCTAssertTrue(recap.contains("*API Launch & <Review>*"))
        XCTAssertTrue(recap.contains("*Decisions*\n• Cap retries at 3 attempts"))
        XCTAssertTrue(recap.contains("*Action items*\n• [ ] Ship v2 rate limiter (Maya, due 2026-11-20)"))
        XCTAssertTrue(recap.contains("*Open questions*\n• Should legacy webhooks warn for 30 days?"))
        XCTAssertTrue(recap.contains("• Agreed on rollout plan"))
        XCTAssertFalse(recap.contains("lokalbot.com"))

        let withAttribution = MeetingShareSelection(format: .recap, includeAttribution: true).render(input).text
        XCTAssertTrue(withAttribution.contains("lokalbot.com"))
    }

    func testStaticHTMLIsSelfContainedAndEscapesMarkup() {
        let meeting = sampleMeeting()
        let outcomes = MeetingOutcomes(
            actionItems: [MeetingOutcomes.ActionItem(text: "Audit <script>alert(1)</script>", owner: "Sam", due: "Monday")],
            decisions: ["Use local-only processing"])
        let projection = MeetingOutcomeProjection(
            meeting: meeting,
            outcomes: outcomes,
            state: MeetingOutcomeState(),
            followUp: FollowUpDraft.seeded(for: meeting, outcomes: outcomes))
        let transcript = Transcript(
            segments: [
                Transcript.Segment(start: 12, end: 18, speaker: "Maya", text: "Let's keep it <local>."),
            ],
            engine: "test")

        let input = MeetingRecapExporter.input(
            meeting: meeting,
            summary: "### Summary\n- Ready to ship [screen:426]",
            projection: projection,
            notes: "Personal notes",
            transcript: transcript, presentation: MeetingSpeakerPresentation(transcript: transcript))
        let plain = MeetingShareSelection(format: .html).render(input).text
        XCTAssertFalse(plain.contains("screen:426"))
        XCTAssertFalse(plain.contains("Full transcript"))
        XCTAssertFalse(plain.contains("Personal notes"))
        XCTAssertFalse(plain.contains("lokalbot.com"))
        let html = MeetingShareSelection(format: .html, includeNotes: true, includeTranscript: true, includeAttribution: true).render(input).text

        XCTAssertTrue(html.hasPrefix("<!doctype html>"))
        XCTAssertTrue(html.contains("API Launch &amp; &lt;Review&gt;"))
        XCTAssertTrue(html.contains("Audit &lt;script&gt;alert(1)&lt;/script&gt;"))
        XCTAssertFalse(html.contains("<script>alert(1)</script>"))
        XCTAssertTrue(html.contains("Full transcript (1 segment)"))
        XCTAssertTrue(html.contains("Personal notes"))
        XCTAssertTrue(html.contains("Let&#39;s keep it &lt;local&gt;."))
        XCTAssertTrue(html.contains("https://www.lokalbot.com/"))
        XCTAssertFalse(html.contains("<script"))
        XCTAssertFalse(html.contains("<link"))
    }

    func testSharingUsesTheReviewedOwnerAndStatusAndScopesNotesToTheRequestedFormat() {
        let meeting = sampleMeeting()
        let action = MeetingOutcomes.ActionItem(text: "Old task")
        let outcomes = MeetingOutcomes(actionItems: [action])
        var state = MeetingOutcomeState()
        state.actions[action.id] = .init(status: .done, ownerOverride: "Maya", textCorrection: "Send the plan", userEdited: true)
        let projection = MeetingOutcomeProjection(
            meeting: meeting, outcomes: outcomes, state: state,
            followUp: FollowUpDraft.seeded(for: meeting, outcomes: outcomes))
        let input = MeetingRecapExporter.input(
            meeting: meeting, summary: "## Recap\nReady\n## Action items\n- Old task",
            projection: projection, notes: "Private", presentation: MeetingSpeakerPresentation(transcript: nil))
        XCTAssertFalse(input.shareFormats.contains(.actions))
        XCTAssertFalse(input.shareFormats.contains(.transcript))
        let doc = MeetingShareSelection(format: .markdown).render(input)
        XCTAssertTrue(doc.text.contains("- [x] Send the plan (Maya)"))
        XCTAssertFalse(doc.text.contains("Old task"))
        XCTAssertFalse(doc.text.contains("Private"))
        XCTAssertEqual(MeetingShareSelection(format: .notes).render(input).text, "Private")
        let recap = MeetingShareSelection(format: .recap, includeNotes: true).render(input).text
        XCTAssertFalse(recap.contains("Private"))
        XCTAssertFalse(recap.contains("Send the plan"))
        XCTAssertFalse(recap.contains("Old task"))
    }

    func testRecapAttributionSettingIsOffByDefaultAndRoundTrips() throws {
        let fresh = AppSettings()
        XCTAssertFalse(fresh.includeRecapAttribution)

        var optedIn = fresh
        optedIn.includeRecapAttribution = true
        let encoded = try JSONEncoder().encode(optedIn)
        let decoded = try JSONDecoder().decode(AppSettings.self, from: encoded)
        XCTAssertTrue(decoded.includeRecapAttribution)

        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertFalse(legacy.includeRecapAttribution)
    }

    func testFollowUpCopyTextOmitsAttributionByDefaultAndIncludesItWhenEnabled() {
        let plain = MeetingRecapExporter.followUpCopyText(
            subject: "Orders API notes",
            body: "Here are the next steps.")
        XCTAssertEqual(plain, "Subject: Orders API notes\n\nHere are the next steps.")
        XCTAssertFalse(plain.contains("lokalbot.com"))

        let attributed = MeetingRecapExporter.followUpCopyText(
            subject: "Orders API notes",
            body: "Here are the next steps.",
            includeAttribution: true)
        XCTAssertTrue(attributed.contains(MeetingRecapExporter.plainAttributionLine))
        XCTAssertTrue(attributed.contains("lokalbot.com"))
    }

    @MainActor
    func testLocalStatsSummaryAndCardContainOnlyAggregateCountsAndRenderPNG() throws {
        let stats = LocalStatsSummary(
            periodLabel: "30 days",
            wordsAutocompleted: 4_250,
            acceptanceRate: 0.64,
            timeSavedSeconds: 2_700,
            meetingsCaptured: 18)

        let text = stats.plainTextSummary()
        XCTAssertTrue(text.contains(4_250.formatted()))
        XCTAssertTrue(text.contains(AutocompleteStatisticsPresentation.percent(0.64)))
        XCTAssertTrue(text.contains("18 meetings (0 bots)"))
        XCTAssertTrue(text.contains("$0"))
        XCTAssertTrue(text.contains("lokalbot.com"))

        let png = try XCTUnwrap(LocalStatsCardRenderer.pngData(for: stats))
        XCTAssertGreaterThan(png.count, 1_000)
        XCTAssertEqual(Array(png.prefix(4)), [0x89, 0x50, 0x4E, 0x47])
    }
}
