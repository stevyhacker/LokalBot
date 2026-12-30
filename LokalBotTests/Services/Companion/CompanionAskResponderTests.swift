import XCTest
@testable import LokalBot

@MainActor
final class CompanionAskResponderTests: XCTestCase {
    private let meeting = Meeting(
        id: UUID(uuidString: "3F6C2A10-8A4E-4D2B-9B1E-0A1B2C3D4E01")!,
        title: "Design review — onboarding", appName: "Zoom",
        startedAt: Date().addingTimeInterval(-86_400), endedAt: Date().addingTimeInterval(-84_000),
        relativePath: "meetings/2026/10/30-design-review")

    private var shortID: String { SessionLookup.shortID(meeting.id) }

    func testMeetingMarkersBecomeNumberedCitations() throws {
        let answer = "You agreed to cut onboarding to three steps [meeting:\(shortID)@00:12:04]. "
            + "Maya asked for the deck [meeting:\(shortID)@00:12:04] and the notes [meeting:\(shortID)]."
        let mapped = CompanionAskCitations.map(answer, meetings: [meeting])
        XCTAssertEqual(mapped.answer, "You agreed to cut onboarding to three steps [1]. Maya asked for the deck [1] and the notes [2].")
        XCTAssertEqual(mapped.citations.count, 2)
        let first = try XCTUnwrap(mapped.citations.first)
        XCTAssertEqual(first.index, 1)
        XCTAssertEqual(first.meetingId, meeting.id.uuidString.lowercased())
        XCTAssertEqual(first.at, 724)
        XCTAssertEqual(first.label, "Design review — onboarding · 12:04")
        XCTAssertEqual(mapped.citations[1].index, 2)
        XCTAssertNil(mapped.citations[1].at)
        XCTAssertTrue(mapped.citations[1].label.hasPrefix("Design review — onboarding · "))
    }

    func testScreenFileAndUnknownCitationsCarryNoMeeting() {
        let mapped = CompanionAskCitations.map(
            "Seen on screen [screen:42]. In a file [file:7]. Unknown [meeting:deadbeef].", meetings: [meeting])
        XCTAssertEqual(mapped.answer, "Seen on screen [1]. In a file [2]. Unknown [3].")
        XCTAssertEqual(mapped.citations.map(\.label), ["Screen moment", "File", "Meeting"])
        XCTAssertTrue(mapped.citations.allSatisfy { $0.meetingId == nil })
    }

    func testClockLabels() {
        XCTAssertEqual(CompanionAskCitations.clock(724), "12:04")
        XCTAssertEqual(CompanionAskCitations.clock(3723), "1:02:03")
    }

    func testStreamSendsOnlyNewNumberedText() {
        let stream = CompanionAnswerStream()
        XCTAssertEqual(stream.next("You agreed"), "You agreed")
        XCTAssertEqual(stream.next("You agreed to three steps [meeting:\(shortID)@00:12:04]"), " to three steps [1]")
        XCTAssertNil(stream.next("You agreed to three steps [meeting:\(shortID)@00:12:04]"))
        XCTAssertNil(stream.next("Different"))
    }

    func testToolsFollowTheSharedClasses() {
        XCTAssertEqual(CompanionAskResponder.scopes(for: .all), [.meetings, .today])
        XCTAssertTrue(CompanionAskResponder.scopes(for: .all).isDisjoint(with: [.screen, .files]))
        var classes = CompanionSharing.DataClasses.all
        classes.windowTitles = false
        XCTAssertEqual(CompanionAskResponder.scopes(for: classes), [.meetings],
                       "the activity summary names windows")
        classes.meetings = false
        XCTAssertEqual(CompanionAskResponder.scopes(for: classes), [])
    }

    func testAnswerStreamsAndFinishesWithMappedCitations() async throws {
        let engine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "onboarding"}}"#,
            "FINAL_ANSWER:\nYou agreed to cut onboarding to three steps [meeting:\(shortID)@00:12:04].",
        ])
        var evidence = ChatEvidence()
        evidence.addMeeting(meeting.id, seconds: 724)
        let runner = CompanionFakeRunner(evidence: evidence)
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        let meeting = meeting
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { runner }, meetings: { [meeting] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r1", conversationId: "c1", question: "What did we decide about onboarding?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        XCTAssertEqual(runner.calls, ["search_meetings"])
        let result = try JSONDecoder().decode(CompanionAskResult.self, from: Data(try XCTUnwrap(output.result).utf8))
        XCTAssertEqual(result.requestId, "r1")
        XCTAssertEqual(result.answer, "You agreed to cut onboarding to three steps [1].")
        XCTAssertEqual(result.citations.first?.meetingId, meeting.id.uuidString.lowercased())
        XCTAssertEqual(result.citations.first?.at, 724)
        XCTAssertEqual(result.location, "mac")
        XCTAssertEqual(result.engineLabel, settings.thinkModelDisplayName)
        XCTAssertEqual(output.deltas.joined(), result.answer)
    }

    func testDayFromADeviceIsAStartingPointNotALimit() async throws {
        let engine = CompanionScriptedEngine([
            #"{"tool": "list_meetings", "arguments": {}}"#,
            "FINAL_ANSWER:\nYes, there are more.",
        ])
        let runner = CompanionFakeRunner(evidence: ChatEvidence())
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionHistory = .all
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { runner }, meetings: { [] }))
        let day = AskDayScope.key(for: Date())
        let label = try XCTUnwrap(AskDateScope(storageKey: day)).dateLabel
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r4", question: "Do you see other meetings in the library?",
            scope: .init(day: day))), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        XCTAssertEqual(runner.calls, ["list_meetings"])
        XCTAssertNil(runner.arguments.first?["_lokalbot_day_scope"], "the day must not limit the tools")
        let system = try XCTUnwrap(engine.systems.first)
        XCTAssertTrue(system.contains("Question scope:\nThe user started this conversation from the day \(label),"), system)
        XCTAssertTrue(system.contains("It is a starting point, not a limit"), system)
        XCTAssertFalse(system.contains("This question is limited to"), system)
        let observation = try XCTUnwrap(engine.contexts.last?.last)
        XCTAssertFalse(observation.contains("Limited to"), observation)
    }

    func testMeetingFromADeviceIsAStartingPointNotALimit() async throws {
        let engine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "onboarding"}}"#,
            "FINAL_ANSWER:\nThree steps.",
        ])
        let runner = CompanionFakeRunner(evidence: ChatEvidence())
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionHistory = .all
        let meeting = meeting
        let other = Meeting(
            id: UUID(), title: "Planning", appName: "Zoom",
            startedAt: Date().addingTimeInterval(-400_000), endedAt: Date().addingTimeInterval(-399_000),
            relativePath: "meetings/2026/10/26-planning")
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { runner }, meetings: { [meeting, other] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r6", question: "What did we decide?",
            scope: .init(meetingId: meeting.id.uuidString.lowercased()))), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        XCTAssertEqual(runner.arguments.first?["_lokalbot_meeting_ids"],
                       [meeting.id, other.id].map(\.uuidString).sorted().joined(separator: ","),
                       "the tools reach every shared meeting, not only the one the question started from")
        let system = try XCTUnwrap(engine.systems.first)
        XCTAssertFalse(system.contains("This question is limited to"), system)
        XCTAssertTrue(system.contains(
            "The user started this conversation from the meeting “Design review — onboarding” [\(shortID)] on "),
                      system)

        let unknown = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r7", question: "What did we decide?",
            scope: .init(meetingId: UUID().uuidString))), output: unknown)
        await fulfillment(of: [unknown.finished], timeout: 1)
        XCTAssertEqual(unknown.failure, "That meeting is not shared with this device.")
    }

    func testSharedHistoryWindowIsNamedAsTheLimit() async throws {
        let engine = CompanionScriptedEngine(["FINAL_ANSWER:\nOnly the last 30 days are shared."])
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionHistory = .days30
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine },
            tools: { CompanionFakeRunner(evidence: ChatEvidence()) }, meetings: { [] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r5", question: "How many meetings do I have?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        let system = try XCTUnwrap(engine.systems.first)
        XCTAssertTrue(system.contains(
            "This question is limited to meetings from the last 30 days, the history the user shares with this device."),
                      system)
        XCTAssertFalse(system.contains("remove the date limit"), "the device cannot widen what the Mac shares")
    }

    func testToolsReachOnlySharedMeetingsWithAllHistory() async throws {
        let engine = CompanionScriptedEngine([
            #"{"tool": "list_meetings", "arguments": {}}"#,
            "FINAL_ANSWER:\nOne meeting.",
        ])
        let runner = CompanionFakeRunner(evidence: ChatEvidence())
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        XCTAssertEqual(settings.companionHistory, .days90)
        settings.companionHistory = .all
        let meeting = meeting
        var sample = Meeting(
            id: UUID(), title: "Sample meeting", appName: "LokalBot",
            startedAt: Date().addingTimeInterval(-7_200), endedAt: Date().addingTimeInterval(-3_600),
            relativePath: "meetings/2026/11/sample")
        sample.sampleID = "tour"
        let recording = Meeting(
            id: UUID(), title: "Still recording", appName: "Zoom",
            startedAt: Date().addingTimeInterval(-600), endedAt: nil,
            relativePath: "meetings/2026/11/recording")
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { runner },
            meetings: { [recording, sample, meeting] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r8", question: "Which meetings do I have?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        XCTAssertEqual(runner.arguments.first?["_lokalbot_meeting_ids"], meeting.id.uuidString)
        let system = try XCTUnwrap(engine.systems.first)
        XCTAssertFalse(system.contains("This question is limited to"), system)

        let fromSample = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r9", question: "What was decided?",
            scope: .init(meetingId: sample.id.uuidString))), output: fromSample)
        await fulfillment(of: [fromSample.finished], timeout: 1)
        XCTAssertEqual(fromSample.failure, "That meeting is not shared with this device.")
    }

    func testALibraryWithNothingSharedAnswersFromNoMeeting() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-companion-empty-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let sqlite = root.appendingPathComponent("lokalbotv3.sqlite")
        var sample = Meeting(
            id: UUID(), title: "Sample walkthrough", appName: "LokalBot",
            startedAt: Date().addingTimeInterval(-7_200), endedAt: Date().addingTimeInterval(-3_600),
            relativePath: "meetings/2026/11/sample")
        sample.sampleID = "tour"
        let folder = sample.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("## TL;DR\nThe sample orchard conversation.".utf8)
            .write(to: folder.appendingPathComponent("summary.md"))
        let searchIndex = SearchIndex(databaseURL: sqlite)
        searchIndex.reindex(sample, storage: storage)
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.semanticSearchEnabled = false
        let library = [sample]
        let tools = MeetingChatTools(
            meetings: { library }, storage: storage, searchIndex: searchIndex,
            embeddingIndex: EmbeddingIndex(databaseURL: sqlite, storage: storage),
            activityStore: ActivityStore(databaseURL: sqlite), settings: { settings })

        let engine = CompanionScriptedEngine([
            #"{"tool": "list_meetings", "arguments": {}}"#,
            #"{"tool": "get_meeting", "arguments": {"id": "latest"}}"#,
            #"{"tool": "search_meetings", "arguments": {"query": "orchard"}}"#,
            "FINAL_ANSWER:\nNo meetings are shared with this device yet.",
        ])
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { tools }, meetings: { library }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r11", question: "What meetings do I have?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        let seen = engine.contexts.flatMap { $0 }.joined(separator: "\n") + engine.systems.joined(separator: "\n")
        XCTAssertFalse(seen.contains("Sample walkthrough"), seen)
        XCTAssertFalse(seen.contains("sample orchard"), seen)
        XCTAssertEqual(engine.contexts.count, 4, "all three tools were called")
    }

    func testActivityBeforeTheSharedWindowIsNotRead() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-companion-ask-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let sqlite = root.appendingPathComponent("lokalbotv3.sqlite")
        let storage = StorageManager(rootURL: root)
        let activityStore = ActivityStore(databaseURL: sqlite)
        let calendar = Calendar.current
        let now = Date()
        let oldNoon = try XCTUnwrap(calendar.date(
            byAdding: .day, value: -45, to: calendar.startOfDay(for: now))).addingTimeInterval(12 * 3_600)
        let recentNoon = try XCTUnwrap(calendar.date(
            byAdding: .day, value: -2, to: calendar.startOfDay(for: now))).addingTimeInterval(12 * 3_600)
        activityStore.insert(ActivityBlock(app: "Safari", title: "Old private window",
                                           start: oldNoon, end: oldNoon.addingTimeInterval(1_800)))
        activityStore.insert(ActivityBlock(app: "Xcode", title: "Recent window",
                                           start: recentNoon, end: recentNoon.addingTimeInterval(1_800)))
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionShareWindowTitles = true
        settings.companionHistory = .days30
        settings.semanticSearchEnabled = false
        let tools = MeetingChatTools(
            meetings: { [] }, storage: storage,
            searchIndex: SearchIndex(databaseURL: sqlite),
            embeddingIndex: EmbeddingIndex(databaseURL: sqlite, storage: storage),
            activityStore: activityStore,
            settings: { settings })
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"

        let engine = CompanionScriptedEngine([
            #"{"tool": "activity_summary", "arguments": {"day": "\#(formatter.string(from: oldNoon))"}}"#,
            #"{"tool": "activity_summary", "arguments": {"day": "\#(formatter.string(from: recentNoon))"}}"#,
            "FINAL_ANSWER:\nNothing from that day is shared.",
        ])
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { tools }, meetings: { [] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r10", question: "What was I doing 45 days ago?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        let seen = engine.contexts.flatMap { $0 }.joined(separator: "\n")
        XCTAssertFalse(seen.contains("Old private window"), seen)
        XCTAssertTrue(seen.contains("outside the history this question can read"), seen)
        XCTAssertTrue(seen.contains("Recent window"), "a day inside the window is still read: \(seen)")
    }

    func testAnsweringOffFailsWithoutRunningTheModel() async throws {
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionAnswersQuestions = false
        var engineMade = false
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings },
            makeEngine: { engineMade = true; return CompanionScriptedEngine([]) },
            tools: { CompanionFakeRunner(evidence: ChatEvidence()) }, meetings: { [] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(requestId: "r2", question: "Anything?")),
                         output: output)
        await fulfillment(of: [output.finished], timeout: 1)
        XCTAssertEqual(output.failure, "Answering questions from your devices is turned off on your Mac.")
        XCTAssertFalse(engineMade)
    }

    func testOutOfWindowScopeIsRefused() async throws {
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionHistory = .days30
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { CompanionScriptedEngine([]) },
            tools: { CompanionFakeRunner(evidence: ChatEvidence()) }, meetings: { [] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r3", question: "What happened?", scope: .init(day: "2020-01-01"))), output: output)
        await fulfillment(of: [output.finished], timeout: 1)
        XCTAssertEqual(output.failure, "That day is not shared with this device.")
    }

    func testStreamDoesNotStallOnWhitespaceAroundCitationsAndPunctuation() {
        let stream = CompanionAnswerStream()
        var streamed = ""
        for partial in [
            "We agreed ",
            "We agreed [meeting:",
            "We agreed [meeting:\(shortID)]",
            "We agreed [meeting:\(shortID)].",
            "We agreed [meeting:\(shortID)]. Next ",
            "We agreed [meeting:\(shortID)]. Next  step [screen:42] .",
        ] {
            if let delta = stream.next(partial) {
                streamed += delta
            }
        }
        XCTAssertEqual(streamed, "We agreed [1]. Next step [2].")
    }

    func testCitationsExcludeUnsharedMeetingsOutsideHistoryWindow() async throws {
        let oldMeeting = Meeting(
            id: UUID(uuidString: "99999999-8A4E-4D2B-9B1E-0A1B2C3D4E01")!,
            title: "Secret old meeting",
            appName: "Zoom",
            startedAt: Date().addingTimeInterval(-90 * 86_400),
            endedAt: Date().addingTimeInterval(-90 * 86_400 + 1_800),
            relativePath: "meetings/2026/07/old")
        let oldShortID = SessionLookup.shortID(oldMeeting.id)
        var evidence = ChatEvidence()
        evidence.addMeeting(oldMeeting.id)
        let engine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "earlier"}}"#,
            "FINAL_ANSWER:\nMentioned earlier [meeting:\(oldShortID)].",
        ])
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionHistory = .days30
        let shared = meeting
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings },
            makeEngine: { engine },
            tools: { CompanionFakeRunner(evidence: evidence) },
            meetings: { [shared, oldMeeting] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-unshared",
            conversationId: "c-unshared",
            question: "What happened?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        let result = try JSONDecoder().decode(
            CompanionAskResult.self,
            from: Data(try XCTUnwrap(output.result).utf8))
        XCTAssertEqual(result.citations.count, 1)
        XCTAssertNil(result.citations.first?.meetingId)
        XCTAssertEqual(result.citations.first?.label, "Meeting")
    }

    func testStreamDoesNotStallOnGraphemeExtension() {
        let stream = CompanionAnswerStream()
        var streamed = ""
        for partial in [
            "Done 👍",
            "Done 👍🏽",
            "Done 👍🏽 here [meeting:\(shortID)].",
        ] {
            if let delta = stream.next(partial) {
                streamed += delta
            }
        }
        XCTAssertEqual(streamed, "Done 👍🏽 here [1].")
    }

    func testMeetingsDisabledExcludesMeetingIDsAndRejectsMeetingScope() async throws {
        var evidence = ChatEvidence()
        evidence.addMeeting(meeting.id)
        let engine = CompanionScriptedEngine([
            #"{"tool": "activity_summary", "arguments": {}}"#,
            "FINAL_ANSWER:\nActivity only [meeting:\(shortID)].",
        ])
        let runner = CompanionFakeRunner(evidence: evidence)
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionShareMeetings = false
        settings.companionShareTimeline = true
        settings.companionShareWindowTitles = true
        let meeting = meeting
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings },
            makeEngine: { engine },
            tools: { runner },
            meetings: { [meeting] }))

        let refused = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-meeting-off-scope",
            question: "What happened in that meeting?",
            scope: .init(meetingId: meeting.id.uuidString.lowercased()))), output: refused)
        await fulfillment(of: [refused.finished], timeout: 1)
        XCTAssertEqual(refused.failure, "That meeting is not shared with this device.")

        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-meeting-off-timeline",
            question: "What did I work on today?")), output: output)
        await fulfillment(of: [output.finished], timeout: 10)
        XCTAssertNil(output.failure)
        XCTAssertEqual(runner.arguments.first?["_lokalbot_include_meetings"], "false")
        XCTAssertEqual(runner.arguments.first?["_lokalbot_meeting_ids"], "")
        let result = try JSONDecoder().decode(
            CompanionAskResult.self,
            from: Data(try XCTUnwrap(output.result).utf8))
        XCTAssertEqual(result.citations.count, 1)
        XCTAssertNil(result.citations.first?.meetingId)
        XCTAssertEqual(result.citations.first?.label, "Meeting")
    }

    func testCancelledOlderTaskDoesNotUnregisterReplacementWithSameRequestID() async throws {
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        let firstStarted = XCTestExpectation(description: "first task started")
        let secondStarted = XCTestExpectation(description: "second task started")
        var engineCalls = 0
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings },
            makeEngine: {
                engineCalls += 1
                let current = engineCalls
                if current == 1 {
                    firstStarted.fulfill()
                } else {
                    secondStarted.fulfill()
                }
                try await Task.sleep(for: .seconds(30))
                return CompanionScriptedEngine([])
            },
            tools: { CompanionFakeRunner(evidence: ChatEvidence()) },
            meetings: { [] }))
        let request = try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-same",
            conversationId: "c-same",
            question: "Still running?"))

        let firstOutput = CompanionCollectingOutput()
        responder.answer(request, output: firstOutput)
        await fulfillment(of: [firstStarted], timeout: 2)

        let secondOutput = CompanionCollectingOutput()
        responder.answer(request, output: secondOutput)
        await fulfillment(of: [firstOutput.finished, secondStarted], timeout: 2)
        XCTAssertEqual(firstOutput.failure, "Your Mac stopped answering this question.")
        XCTAssertNil(secondOutput.failure)

        responder.cancelAll()
        await fulfillment(of: [secondOutput.finished], timeout: 2)
        XCTAssertEqual(secondOutput.failure, "Your Mac stopped answering this question.")
    }

    func testMidAnswerSharingRevocationAndMeetingDeletionBlockDelivery() async throws {
        var settings = AppSettings()
        settings.companionSharingEnabled = true
        let meeting = meeting
        let shortID = SessionLookup.shortID(meeting.id)
        var currentSettings = settings
        var currentMeetings = [meeting]

        let revokeEngine = CompanionScriptedEngine(["FINAL_ANSWER:\nLeaked response."])
        var evidence = ChatEvidence()
        evidence.addMeeting(meeting.id)
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { currentSettings },
            makeEngine: {
                currentSettings.companionSharingEnabled = false
                return revokeEngine
            },
            tools: { CompanionFakeRunner(evidence: evidence) },
            meetings: { currentMeetings }))
        let revokedOutput = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-revoke", question: "What happened?")), output: revokedOutput)
        await fulfillment(of: [revokedOutput.finished], timeout: 5)
        XCTAssertEqual(revokedOutput.failure, "Your Mac stopped answering this question.")
        XCTAssertNil(revokedOutput.result)

        currentSettings = settings
        let deleteEngine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "design"}}"#,
            "FINAL_ANSWER:\nSecret plan [meeting:\(shortID)].",
        ])
        let deleteRunner = CompanionFakeRunner(evidence: evidence)
        let deleteResponder = CompanionAskResponder(dependencies: .init(
            settings: { currentSettings },
            makeEngine: { deleteEngine },
            tools: {
                let runner = deleteRunner
                currentMeetings = []
                return runner
            },
            meetings: { currentMeetings }))
        let deletedOutput = CompanionCollectingOutput()
        deleteResponder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-delete", question: "What is the plan?")), output: deletedOutput)
        await fulfillment(of: [deletedOutput.finished], timeout: 5)
        XCTAssertEqual(deletedOutput.failure, "That meeting is no longer available.")
        XCTAssertNil(deletedOutput.result)
    }

    func testShareTranscriptsOffOmitsVerbatimTranscriptFromSearchAndGetMeeting() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-companion-notranscript-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let sqlite = root.appendingPathComponent("lokalbotv3.sqlite")
        let sharedMeeting = Meeting(
            id: UUID(), title: "Roadmap sync", appName: "Zoom",
            startedAt: Date().addingTimeInterval(-7_200), endedAt: Date().addingTimeInterval(-3_600),
            relativePath: "meetings/2026/11/roadmap")
        let folder = sharedMeeting.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("## Recap\nSummary milestone alpha approved.\n".utf8)
            .write(to: folder.appendingPathComponent("summary.md"))
        let transcript = Transcript(segments: [
            .init(start: 10, end: 15, speaker: "me",
                  text: "The passcode is VERBATIM_SECRET_PASSCODE_991 and stays off the phone.", confidence: nil),
        ], engine: "fixture")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))
        try Data(transcript.markdown.utf8).write(to: folder.appendingPathComponent("transcript.md"))
        let searchIndex = SearchIndex(databaseURL: sqlite)
        searchIndex.reindex(sharedMeeting, storage: storage)

        var settings = AppSettings()
        settings.companionSharingEnabled = true
        settings.companionShareMeetings = true
        settings.companionShareTranscripts = false
        settings.semanticSearchEnabled = false
        let tools = MeetingChatTools(
            meetings: { [sharedMeeting] }, storage: storage, searchIndex: searchIndex,
            embeddingIndex: EmbeddingIndex(databaseURL: sqlite, storage: storage),
            activityStore: ActivityStore(databaseURL: sqlite), settings: { settings })

        let short = SessionLookup.shortID(sharedMeeting.id)
        let engine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "passcode"}}"#,
            #"{"tool": "search_meetings", "arguments": {"query": "milestone"}}"#,
            #"{"tool": "get_meeting", "arguments": {"id": "\#(short)", "include": "transcript"}}"#,
            #"{"tool": "get_meeting", "arguments": {"id": "\#(short)", "include": "all"}}"#,
            "FINAL_ANSWER:\nSummary milestone alpha was approved.",
        ])
        let responder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { engine }, tools: { tools }, meetings: { [sharedMeeting] }))
        let output = CompanionCollectingOutput()
        responder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-no-transcript", question: "What was said about the passcode and milestone?")),
                         output: output)
        await fulfillment(of: [output.finished], timeout: 10)

        XCTAssertNil(output.failure)
        let seen = engine.contexts.flatMap { $0 }.joined(separator: "\n")
        XCTAssertFalse(seen.contains("VERBATIM_SECRET_PASSCODE_991"), seen)
        XCTAssertFalse(seen.contains("stays off the phone"), seen)
        XCTAssertTrue(seen.contains("No matches for “passcode”."), seen)
        XCTAssertTrue(seen.contains("Transcripts are not shared for this question."), seen)
        XCTAssertTrue(seen.contains("Summary milestone alpha approved."), seen)

        settings.companionShareTranscripts = true
        let withTranscriptEngine = CompanionScriptedEngine([
            #"{"tool": "search_meetings", "arguments": {"query": "passcode"}}"#,
            #"{"tool": "get_meeting", "arguments": {"id": "\#(short)", "include": "transcript"}}"#,
            "FINAL_ANSWER:\nFound it.",
        ])
        let withTranscriptResponder = CompanionAskResponder(dependencies: .init(
            settings: { settings }, makeEngine: { withTranscriptEngine },
            tools: { tools }, meetings: { [sharedMeeting] }))
        let withTranscriptOutput = CompanionCollectingOutput()
        withTranscriptResponder.answer(try CompanionJSON.encode(CompanionAskRequest(
            requestId: "r-with-transcript", question: "Read the transcript.")),
                                       output: withTranscriptOutput)
        await fulfillment(of: [withTranscriptOutput.finished], timeout: 10)
        XCTAssertNil(withTranscriptOutput.failure)
        let seenWithTranscript = withTranscriptEngine.contexts.flatMap { $0 }.joined(separator: "\n")
        XCTAssertTrue(seenWithTranscript.contains("VERBATIM_SECRET_PASSCODE_991"), seenWithTranscript)
    }
}

private final class CompanionScriptedEngine: TextEngine {
    private var outputs: [String]
    private(set) var systems: [String] = []
    private(set) var contexts: [[String]] = []

    init(_ outputs: [String]) { self.outputs = outputs }

    var displayName: String { "Scripted" }

    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        outputs.isEmpty ? "" : outputs.removeFirst()
    }

    func generateStreaming(system: String, prompt: String, context: [String],
                           options: TextGenerationOptions,
                           onPartial: @escaping @MainActor (String) -> Void) async throws -> String {
        systems.append(system)
        contexts.append(context)
        let output = outputs.isEmpty ? "" : outputs.removeFirst()
        for fraction in [0.4, 0.7, 1.0] {
            let partial = String(output.prefix(Int(Double(output.count) * fraction)))
            await MainActor.run { onPartial(partial) }
        }
        return output
    }
}

@MainActor
private final class CompanionFakeRunner: ChatToolRunner {
    let evidence: ChatEvidence
    private(set) var calls: [String] = []
    private(set) var arguments: [[String: String]] = []

    init(evidence: ChatEvidence) { self.evidence = evidence }

    var specs: [ChatToolSpec] {
        ["search_meetings", "list_meetings", "activity_summary", "search_screen"].map {
            ChatToolSpec(name: $0, summary: "test", arguments: [])
        }
    }

    func libraryOverview() -> String { "" }

    func run(_ call: ChatToolCall) async -> ChatToolResult {
        calls.append(call.name)
        arguments.append(call.arguments)
        return ChatToolResult(text: "Design review: three steps agreed @ 00:12:04", summary: "1 hit", evidence: evidence)
    }
}

private final class CompanionCollectingOutput: CompanionAskOutput, @unchecked Sendable {
    let finished = XCTestExpectation(description: "answer finished")
    private(set) var deltas: [String] = []
    private(set) var result: String?
    private(set) var failure: String?

    func delta(_ text: String) { deltas.append(text) }
    func done(_ resultJSON: String) { result = resultJSON; finished.fulfill() }
    func failed(_ message: String) { failure = message; finished.fulfill() }
}
