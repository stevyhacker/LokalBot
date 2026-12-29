import XCTest
@testable import LokalBot

@MainActor
final class AskRoutingTests: XCTestCase {

    func testTypingOnANewQuestionListsMatchesUnderTheField() {
        let phase = AskRouter.phase(query: "failover", hasMessages: false)
        XCTAssertEqual(phase.page, .newQuestion)
        XCTAssertEqual(phase.matchesPlacement, .underField)
        XCTAssertFalse(phase.showsSuggestions)
    }

    func testTypingInAConversationKeepsItAndRaisesATray() {
        let phase = AskRouter.phase(query: "failover", hasMessages: true)
        XCTAssertEqual(phase.page, .conversation, "the thread stays on screen while a follow-up is typed")
        XCTAssertEqual(phase.matchesPlacement, .trayAboveField)
    }

    func testEmptyFieldShowsTheConversationOrSuggestions() {
        let conversation = AskRouter.phase(query: "", hasMessages: true)
        XCTAssertEqual(conversation.page, .conversation)
        XCTAssertNil(conversation.matchesPlacement)
        XCTAssertFalse(conversation.showsSuggestions)

        let empty = AskRouter.phase(query: "", hasMessages: false)
        XCTAssertEqual(empty.page, .newQuestion)
        XCTAssertNil(empty.matchesPlacement)
        XCTAssertTrue(empty.showsSuggestions)
    }

    func testWhitespaceOnlyQueryCountsAsEmpty() {
        XCTAssertEqual(AskRouter.phase(query: "  \n ", hasMessages: true),
                       AskPhase(page: .conversation, isTyping: false))
        XCTAssertEqual(AskRouter.phase(query: "  ", hasMessages: false),
                       AskPhase(page: .newQuestion, isTyping: false))
    }

    func testFacetKindMapping() {
        XCTAssertNil(AskFacet.all.kind)
        XCTAssertNil(AskFacet.screen.kind)
        XCTAssertEqual(AskFacet.transcripts.kind, .segment)
        XCTAssertEqual(AskFacet.summaries.kind, .summary)
    }

    func testSubmittingAskHandoffCarriesQueryAndContext() {
        let app = AppState()
        app.openAsk(
            query: "What was I looking at?",
            screenSnapshotIDs: [42],
            submit: true)

        let handoff = app.navigationHandoff.consumeAsk()
        XCTAssertEqual(app.navSection, .ask)
        XCTAssertEqual(handoff?.query, "What was I looking at?")
        XCTAssertEqual(handoff?.screenSnapshotIDs, [42])
        XCTAssertTrue(handoff?.submit == true)
        XCTAssertNil(app.navigationHandoff.consumeAsk())
    }

    func testReturningFromEvidenceRestoresOriginatingMeetingSelection() {
        let app = AppState()
        let origin = UUID()
        let evidence = UUID()
        app.navSection = .timeline
        app.selectedMeetingIDs = [origin]
        app.openMeeting(evidence, seek: 30)
        XCTAssertEqual(app.selectedMeetingIDs, [evidence])
        app.returnFromEvidence()
        XCTAssertEqual(app.navSection, .timeline)
        XCTAssertEqual(app.selectedMeetingIDs, [origin])
        XCTAssertNil(app.evidenceReturnSection)

        app.navSection = .ask
        app.selectedMeetingIDs = []
        app.openScreenSnapshot(42)
        app.returnFromEvidence()
        XCTAssertEqual(app.navSection, .ask)
        XCTAssertTrue(app.selectedMeetingIDs.isEmpty)
    }

    func testActivitySourceDoesNotGrantMeetingOrScreenAccess() async throws {
        let base = RecordingToolRunner()
        let day = try XCTUnwrap(Calendar.current.date(from: DateComponents(
            year: 2026, month: 8, day: 31, hour: 12)))
        let scoped = ScopedChatToolRunner(base: base, scopes: [.today], dayScope: day)

        XCTAssertEqual(scoped.libraryOverview(), "")
        XCTAssertEqual(scoped.specs.map(\.name), ["activity_summary"])
        let denied = await scoped.run(.init(
            name: "search_meetings", arguments: ["query": "roadmap"]))
        XCTAssertEqual(denied.summary, "source not enabled")
        XCTAssertNil(base.lastCall)

        _ = await scoped.run(.init(
            name: "activity_summary", arguments: ["day": "yesterday"]))
        XCTAssertEqual(base.lastCall?.string("day"), "2026-08-31")
        XCTAssertEqual(base.lastCall?.string("_lokalbot_include_meetings"), "false")
    }

    func testCalendarDayScopeIsAppliedIndependentlyToEveryEnabledSource() async throws {
        let base = RecordingToolRunner()
        let day = try XCTUnwrap(Calendar.current.date(from: DateComponents(
            year: 2026, month: 8, day: 31, hour: 12)))
        let scoped = ScopedChatToolRunner(
            base: base,
            scopes: AskSourceScope.defaults,
            dayScope: day)

        XCTAssertEqual(scoped.libraryOverview(), "",
                       "day-scoped questions must not receive ambient titles from other days")
        _ = await scoped.run(.init(
            name: "search_meetings", arguments: ["query": "roadmap"]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_day_scope"), "2026-08-31")

        _ = await scoped.run(.init(
            name: "search_screen", arguments: ["query": "roadmap"]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_day_scope"), "2026-08-31")

        _ = await scoped.run(.init(
            name: "activity_summary", arguments: ["day": "yesterday"]))
        XCTAssertEqual(base.lastCall?.string("day"), "2026-08-31")
        XCTAssertEqual(base.lastCall?.string("_lokalbot_include_meetings"), "true")
    }

    func testSourceStorageKeepsLegacyTodayRawValueWhileDisplayingActivity() throws {
        XCTAssertEqual(AskSourceScope.today.rawValue, "Today")
        XCTAssertEqual(AskSourceScope.today.displayName, "Activity")

        let selected: Set<AskSourceScope> = [.meetings, .today]
        let stored = AskSourceScope.storageValue(for: selected)
        XCTAssertEqual(AskSourceScope.scopes(fromStorageValue: stored), selected)
        XCTAssertEqual(
            AskSourceScope.scopes(fromStorageValue: "unknown"),
            AskSourceScope.defaults)
    }

    func testDisabledSourceIsAbsentAndDeniedAtExecution() async {
        let base = RecordingToolRunner()
        let scoped = ScopedChatToolRunner(base: base, scopes: [.meetings])

        XCTAssertFalse(scoped.specs.contains { $0.name == "search_screen" })
        let result = await scoped.run(.init(
            name: "search_screen", arguments: ["query": "secret" ]))
        XCTAssertEqual(result.summary, "source not enabled")
        XCTAssertNil(base.lastCall)
    }

    func testCivilDayKeySurvivesTimeZoneChange() throws {
        var origin = Calendar(identifier: .gregorian)
        origin.timeZone = try XCTUnwrap(TimeZone(secondsFromGMT: 14 * 3_600))
        let selected = try XCTUnwrap(origin.date(from: DateComponents(
            year: 2026, month: 9, day: 1, hour: 12)))
        let key = AskDayScope.key(for: selected, calendar: origin)

        var destination = Calendar(identifier: .gregorian)
        destination.timeZone = try XCTUnwrap(TimeZone(secondsFromGMT: -10 * 3_600))
        let restored = try XCTUnwrap(AskDayScope.date(for: key, calendar: destination))

        XCTAssertEqual(key, "2026-09-01")
        XCTAssertEqual(AskDayScope.key(for: restored, calendar: destination), key)
    }

    func testExplicitMeetingAndScreenScopesCannotBeOverriddenByToolArguments() async {
        let base = RecordingToolRunner()
        let meetingID = UUID()
        let scoped = ScopedChatToolRunner(base: base, scopes: [.meetings, .screen],
                                          meetingIDs: [meetingID], screenSnapshotIDs: [42])
        XCTAssertEqual(scoped.libraryOverview(), "")
        _ = await scoped.run(.init(name: "search_meetings", arguments: [
            "query": "roadmap", "_lokalbot_meeting_ids": UUID().uuidString]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_meeting_ids"), meetingID.uuidString)
        _ = await scoped.run(.init(name: "search_screen", arguments: ["query": "roadmap"]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_screen_ids"), "42")
    }

    func testMessageScopeSurvivesPersistenceIncludingEmptyBoundary() throws {
        let meetingID = UUID()
        let message = ChatMessage(role: .user, text: "What was decided?",
                                  meetingIDs: [meetingID], screenSnapshotIDs: [])
        let decoded = try JSONDecoder().decode(ChatMessage.self, from: JSONEncoder().encode(message))
        XCTAssertEqual(decoded.meetingIDs, [meetingID])
        XCTAssertEqual(decoded.screenSnapshotIDs, [])
    }

    func testDateRangeIsEnforcedOnAllSourcesAndCannotBeOverridden() async {
        let base = RecordingToolRunner()
        let key = "2026-09-01...2026-09-07"
        let runner = ScopedChatToolRunner(base: base, scopes: AskSourceScope.defaults, dayScopeKey: key)
        for tool in ["search_meetings", "search_screen", "activity_summary"] {
            _ = await runner.run(.init(name: tool, arguments: ["day": "today", "_lokalbot_day_scope": "2020-01-01"]))
            XCTAssertEqual(base.lastCall?.string("_lokalbot_day_scope"), key)
        }
        XCTAssertEqual(base.lastCall?.string("day"), key)
        XCTAssertEqual(runner.libraryOverview(), "")
    }

    func testLimitedQuestionNamesItsLimitToTheModel() async throws {
        let base = RecordingToolRunner()
        let everything = ScopedChatToolRunner(base: base, scopes: AskSourceScope.defaults)
        XCTAssertEqual(everything.questionScope(), "")
        XCTAssertFalse(ChatPrompt.systemPrompt(tools: everything.specs, libraryOverview: everything.libraryOverview(),
                                               questionScope: everything.questionScope()).contains("Question scope:"))
        let unlimited = await everything.run(.init(name: "list_meetings", arguments: [:]))
        XCTAssertEqual(unlimited.text, "ok")

        let dates = try XCTUnwrap(AskDateScope(storageKey: "2026-11-04"))
        let day = ScopedChatToolRunner(base: base, scopes: AskSourceScope.defaults, dayScopeKey: dates.storageKey)
        XCTAssertEqual(day.limit, "what happened \(dates.phrase)")
        let scope = day.questionScope()
        XCTAssertTrue(scope.hasPrefix("This question is limited to what happened \(dates.phrase). "), scope)
        XCTAssertTrue(scope.hasSuffix("remove the date limit to ask about other days."), scope)
        XCTAssertTrue(ChatPrompt.systemPrompt(tools: day.specs, libraryOverview: day.libraryOverview(),
                                              questionScope: scope).contains("Question scope:\n\(scope)"))
        for tool in ["list_meetings", "search_meetings", "get_action_items"] {
            let result = await day.run(.init(name: tool, arguments: ["query": "standup"]))
            XCTAssertEqual(result.text, "Limited to what happened \(dates.phrase) for this question; "
                + "nothing outside that limit is shown.\nok", tool)
            XCTAssertEqual(result.summary, "ok", "the visible tool summary stays as it was")
        }
        let screen = await day.run(.init(name: "search_screen", arguments: ["query": "standup"]))
        XCTAssertEqual(screen.text, "ok")

        let chosen = ScopedChatToolRunner(base: base, scopes: [.meetings], meetingIDs: [UUID(), UUID()])
        XCTAssertEqual(chosen.limit, "the 2 meetings chosen for it")
        XCTAssertTrue(chosen.questionScope().hasSuffix("this question is limited to the 2 meetings chosen for it."))
        let named = ScopedChatToolRunner(base: base, scopes: [.meetings], dayScopeKey: dates.storageKey,
                                         meetingIDs: [UUID()], meetingScope: "the meeting “Standup”")
        XCTAssertEqual(named.limit, "what happened \(dates.phrase), and to the meeting “Standup”")

        let focused = ScopedChatToolRunner(base: base, scopes: [.meetings], focus: "the day 4 Nov 2026")
        XCTAssertNil(focused.limit)
        XCTAssertTrue(focused.questionScope().hasPrefix(
            "The user started this conversation from the day 4 Nov 2026, so a question"), focused.questionScope())
        let listed = await focused.run(.init(name: "list_meetings", arguments: [:]))
        XCTAssertEqual(listed.text, "ok")
        XCTAssertNil(base.lastCall?.string("_lokalbot_day_scope"))
    }

    func testInvalidDateScopeNeverReachesRetrievalTools() async {
        let base = RecordingToolRunner()
        let runner = ScopedChatToolRunner(base: base, scopes: AskSourceScope.defaults, dayScopeKey: "invalid")
        let result = await runner.run(.init(name: "search_meetings", arguments: ["query": "private"]))
        XCTAssertEqual(result.summary, "invalid date scope")
        XCTAssertNil(base.lastCall)
    }

    func testAttachedScreensKeepTheQuestionsSourcePinsAndDates() {
        let base = RecordingToolRunner()
        let meetingsOnly = ScopedChatToolRunner(base: base, scopes: [.meetings])
        XCTAssertTrue(meetingsOnly.attachedScreenEvidence(ids: [42], dayScopeKey: nil).screenIDs.isEmpty)
        XCTAssertNil(base.attachedIDs, "a question without the screen source must not look up screens")

        let pinned = ScopedChatToolRunner(base: base, scopes: [.screen], dayScopeKey: "2026-08-31",
                                          screenSnapshotIDs: [42])
        XCTAssertEqual(pinned.attachedScreenEvidence(ids: [42, 99], dayScopeKey: "2020-01-01").screenIDs, [42])
        XCTAssertEqual(base.attachedIDs, [42])
        XCTAssertEqual(base.attachedDay, "2026-08-31", "a caller cannot replace the question's own dates")

        let undated = ScopedChatToolRunner(base: base, scopes: [.screen])
        XCTAssertEqual(undated.attachedScreenEvidence(ids: [7], dayScopeKey: "2026-09-03").screenIDs, [7])
        XCTAssertEqual(base.attachedDay, "2026-09-03")
    }

    func testTranscriptExclusionCannotBeOverriddenByToolArguments() async {
        let base = RecordingToolRunner()
        let scoped = ScopedChatToolRunner(
            base: base,
            scopes: [.meetings],
            includeTranscripts: false)
        _ = await scoped.run(.init(name: "search_meetings", arguments: [
            "query": "roadmap",
            "_lokalbot_include_transcripts": "true",
        ]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_include_transcripts"), "false")

        _ = await scoped.run(.init(name: "get_meeting", arguments: [
            "id": "latest",
            "include": "transcript",
            "_lokalbot_include_transcripts": "true",
        ]))
        XCTAssertEqual(base.lastCall?.string("_lokalbot_include_transcripts"), "false")
    }

    private final class RecordingToolRunner: ChatToolRunner {
        let specs = [
            ChatToolSpec(name: "search_meetings", summary: "meetings", arguments: []),
            ChatToolSpec(name: "get_meeting", summary: "meeting", arguments: []),
            ChatToolSpec(name: "search_screen", summary: "screen", arguments: []),
            ChatToolSpec(name: "activity_summary", summary: "today", arguments: []),
        ]
        var lastCall: ChatToolCall?
        var attachedIDs: Set<Int64>?
        var attachedDay: String?

        func attachedScreenEvidence(ids: Set<Int64>, dayScopeKey: String?) -> ChatEvidence {
            attachedIDs = ids
            attachedDay = dayScopeKey
            return ChatEvidence(screenIDs: ids)
        }

        func libraryOverview() -> String { "all meeting titles" }
        func run(_ call: ChatToolCall) async -> ChatToolResult {
            lastCall = call
            return ChatToolResult(text: "ok", summary: "ok")
        }
    }
}
