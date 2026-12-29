import XCTest
@testable import LokalBot

private final class StubScreenMemoryReader: ScreenMemoryReading {
    var timestamp = Date(timeIntervalSince1970: 1_780_000_000)
    var lastSearchRequest: ScreenMemorySearchRequest?
    var searchHits: [ScreenMemorySearchHit]?
    var lastTimelineStart: Date?

    func search(_ request: ScreenMemorySearchRequest) throws -> [ScreenMemorySearchHit] {
        lastSearchRequest = request
        return searchHits ?? [ScreenMemorySearchHit(
            snapshotID: 7, capturedAt: timestamp, app: "Safari",
            windowTitle: "Report", textSource: "ocr", snippet: "«revenue» grew")]
    }

    func timeline(from start: Date, to end: Date, limit: Int) throws -> ScreenMemoryTimeline {
        lastTimelineStart = start
        return ScreenMemoryTimeline(
            start: start,
            end: end,
            activity: [ScreenMemoryActivityBlock(
                id: 3, app: "Safari", windowTitle: "Report",
                startedAt: timestamp, endedAt: timestamp.addingTimeInterval(60),
                durationSeconds: 60)],
            screenshots: [ScreenMemoryScreenshotSummary(
                snapshotID: 7, capturedAt: timestamp, app: "Safari",
                windowTitle: "Report", captureTrigger: "window_change",
                hasOCR: true, isSaved: true)])
    }

    func recentActivity(since: Date, limit: Int) throws -> [ScreenMemoryActivityBlock] {
        [ScreenMemoryActivityBlock(
            id: 3, app: "Safari", windowTitle: "Report",
            startedAt: timestamp, endedAt: timestamp.addingTimeInterval(60),
            durationSeconds: 60)]
    }

    func appUsage(from start: Date, to end: Date, limit: Int) throws
        -> [ScreenMemoryAppUsage] {
        [ScreenMemoryAppUsage(app: "Safari", durationSeconds: 60, blockCount: 1)]
    }

    func screenshotDetail(snapshotID: Int64) throws -> ScreenMemoryScreenshotDetail? {
        guard snapshotID == 7 else { return nil }
        return ScreenMemoryScreenshotDetail(
            snapshotID: 7, capturedAt: timestamp, app: "Safari", windowTitle: "Report",
            captureTrigger: "window_change", hasEncryptedPixels: true,
            textSources: ["ocr"], ocrText: "Revenue grew", isSaved: true,
            savedNote: "Review", savedAt: timestamp)
    }

    func savedMoments(from start: Date, to end: Date, limit: Int) throws
        -> [ScreenMemorySavedMoment] { [] }

    func daySummary(from start: Date, to end: Date) throws -> ScreenMemoryDaySummary {
        ScreenMemoryDaySummary(
            trackedSeconds: 60, appCount: 1, activityBlockCount: 1,
            screenshotCount: 1, savedMomentCount: 1)
    }

    func activityBlocks(from start: Date, to end: Date) throws
        -> [ScreenMemoryActivityBlock] {
        [ScreenMemoryActivityBlock(
            id: 3,
            app: "Safari",
            windowTitle: "Report",
            startedAt: timestamp,
            endedAt: timestamp.addingTimeInterval(60),
            durationSeconds: 60)]
    }

    func screenContexts(
        from start: Date,
        to end: Date,
        maxCharactersPerCapture: Int
    ) throws -> [ScreenMemoryTextContext] {
        [ScreenMemoryTextContext(
            snapshotID: 7,
            capturedAt: timestamp,
            app: "Safari",
            windowTitle: "Report",
            text: String("Revenue grew".prefix(maxCharactersPerCapture)))]
    }

    func latestEvidenceAt(from start: Date, to end: Date) throws -> Date? {
        timestamp
    }
}

final class FileLibraryToolProviderTests: XCTestCase {
    private var root: URL!
    private var previousStorageRoot: String?
    private var gate: AgentAccessGate!
    private var screenGate: ScreenMemoryAccessGate!
    private var screenReader: StubScreenMemoryReader!
    private var askedQuestions: [String] = []

    private var provider: FileLibraryToolProvider {
        FileLibraryToolProvider(
            gate: gate,
            screenGate: screenGate,
            screenReader: screenReader,
            now: { Date(timeIntervalSince1970: 1_780_000_000) }
        ) { question in
            self.askedQuestions.append(question)
            return .text("stub answer")
        }
    }

    override func setUpWithError() throws {
        previousStorageRoot = ProcessInfo.processInfo.environment["LOKALBOT_STORAGE_ROOT"]
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("toolprovider-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        setenv("LOKALBOT_STORAGE_ROOT", root.path, 1)
        gate = AgentAccessGate(root: root)
        try gate.enable()
        screenGate = ScreenMemoryAccessGate(root: root)
        screenReader = StubScreenMemoryReader()
        askedQuestions = []

        try MeetingFixture.write([
            .init(
                id: UUID(uuidString: "AAAAAAAA-1111-4222-8333-444444444444")!,
                title: "Cache planning",
                startedAt: Date(timeIntervalSince1970: 1_780_000_000),
                summary: "## TL;DR\nWe chose Redis for the caching layer.",
                transcriptLines: ["Let us decide on caching.", "Redis it is."]),
            .init(
                id: UUID(uuidString: "AAAAAAAB-2222-4333-8444-555555555555")!,
                title: "Old sync",
                startedAt: Date(timeIntervalSince1970: 1_770_000_000),
                summary: "## TL;DR\nAncient history.",
                transcriptLines: ["Nothing to see."]),
        ], under: root)
    }

    override func tearDown() {
        if let previousStorageRoot {
            setenv("LOKALBOT_STORAGE_ROOT", previousStorageRoot, 1)
        } else {
            unsetenv("LOKALBOT_STORAGE_ROOT")
        }
        try? FileManager.default.removeItem(at: root)
        super.tearDown()
    }

    func testAdvertisesMeetingScreenAndPersonalContextTools() {
        XCTAssertEqual(
            provider.tools.map(\.name),
            [
                "get_briefing",
                "list_meetings", "get_meeting", "search_meetings", "ask_library",
                "get_action_items", "list_people", "get_person",
                "search_screen", "get_timeline", "get_recent_activity", "get_app_usage",
                "get_screenshot_detail", "get_personal_context", "search_files", "search_agent_notes",
            ])
        for tool in provider.tools {
            XCTAssertFalse(tool.description.isEmpty, tool.name)
        }
    }

    func testEveryToolRefusedWhenGateDisabled() async {
        gate.disable()
        for name in ["list_meetings", "get_meeting", "search_meetings", "ask_library", "get_action_items",
                     "list_people", "get_person"] {
            let result = await provider.call(
                name: name,
                arguments: ["id": "latest", "query": "x", "question": "x"])
            XCTAssertTrue(result.isError, name)
            XCTAssertTrue(result.text.hasPrefix("[access_disabled]"), name)
        }
        XCTAssertTrue(askedQuestions.isEmpty)
    }

    func testScreenToolsUseIndependentGate() async throws {
        for name in [
            "search_screen", "get_timeline", "get_recent_activity", "get_app_usage",
            "get_screenshot_detail",
        ] {
            let result = await provider.call(
                name: name,
                arguments: ["query": "revenue", "snapshot_id": 7])
            XCTAssertTrue(result.isError, name)
            XCTAssertTrue(result.text.hasPrefix("[screen_access_disabled]"), name)
        }

        try screenGate.enable()
        gate.disable()
        let screenResult = await provider.call(
            name: "search_screen", arguments: ["query": "revenue"])
        XCTAssertFalse(screenResult.isError)
        XCTAssertTrue(screenResult.text.contains("\"snapshot_id\" : 7"))

        let meetingResult = await provider.call(name: "list_meetings", arguments: nil)
        XCTAssertTrue(meetingResult.text.hasPrefix("[access_disabled]"))
    }

    func testActionItemsApplySavedCorrectionsStatusAndOwnerFilter() async throws {
        let meetings = try SessionLookup.loadAllMeetings(root: root)
        let cache = try XCTUnwrap(meetings.first { $0.title == "Cache planning" })
        let folder = root.appendingPathComponent(cache.relativePath, isDirectory: true)
        let mine = MeetingOutcomes.ActionItem(text: "Draft the synthetic caching memo", owner: "Me", due: "2026-05-20")
        let theirs = MeetingOutcomes.ActionItem(text: "Benchmark the synthetic cluster", owner: "Ana")
        let finished = MeetingOutcomes.ActionItem(text: "Book the synthetic review room", owner: "Me")
        try MeetingOutcomes(actionItems: [mine, theirs, finished]).write(to: folder)
        var state = MeetingOutcomeState()
        state.actions[finished.id] = .init(status: .done, userEdited: true)
        state.actions[theirs.id] = .init(textCorrection: "Benchmark the synthetic Redis cluster", userEdited: true)
        try MeetingOutcomeStore.writeState(state, to: folder)

        let active = await provider.call(name: "get_action_items", arguments: ["days": 365])
        XCTAssertFalse(active.isError, active.text)
        XCTAssertTrue(active.text.contains("Draft the synthetic caching memo"))
        XCTAssertTrue(active.text.contains("Benchmark the synthetic Redis cluster"))
        XCTAssertFalse(active.text.contains("Book the synthetic review room"))
        XCTAssertTrue(active.text.contains("\"due_date\" : \"2026-05-20\""))
        XCTAssertTrue(active.text.contains("\"overdue\" : true"))

        let mineOnly = await provider.call(
            name: "get_action_items", arguments: ["owner": "me", "status": "all", "days": 365])
        XCTAssertTrue(mineOnly.text.contains("Book the synthetic review room"))
        XCTAssertFalse(mineOnly.text.contains("Redis cluster"))

        let named = await provider.call(
            name: "get_action_items", arguments: ["owner": "ana", "meeting_id": "aaaaaaaa"])
        XCTAssertTrue(named.text.contains("Redis cluster"))
        XCTAssertFalse(named.text.contains("caching memo"))

        let invalid = await provider.call(name: "get_action_items", arguments: ["status": "pending"])
        XCTAssertTrue(invalid.text.hasPrefix("[invalid_arguments]"), invalid.text)
    }

    func testPeopleToolsReturnNamesButNeverEmailAddresses() async throws {
        let meetings = try SessionLookup.loadAllMeetings(root: root)
        var cache = try XCTUnwrap(meetings.first { $0.title == "Cache planning" })
        cache.calendarParticipantIdentities = [
            try XCTUnwrap(CalendarParticipantIdentity(name: "Mila Novak", emailAddress: "mila@example.com")),
        ]
        let folder = root.appendingPathComponent(cache.relativePath, isDirectory: true)
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        try encoder.encode(cache).write(to: folder.appendingPathComponent("meta.json"))
        let action = MeetingOutcomes.ActionItem(text: "Benchmark the synthetic replica set", owner: "Mila")
        try MeetingOutcomes(actionItems: [action]).write(to: folder)

        let list = await provider.call(name: "list_people", arguments: nil)
        XCTAssertFalse(list.isError, list.text)
        XCTAssertTrue(list.text.contains("Mila Novak"))
        XCTAssertTrue(list.text.contains("\"they_owe\" : 1"))
        XCTAssertFalse(list.text.contains("@"))

        let person = await provider.call(name: "get_person", arguments: ["person": "mila"])
        XCTAssertFalse(person.isError, person.text)
        XCTAssertTrue(person.text.contains("Benchmark the synthetic replica set"))
        XCTAssertFalse(person.text.contains("mila@example.com"))

        let missing = await provider.call(name: "get_person", arguments: ["person": "nobody"])
        XCTAssertTrue(missing.isError)
    }

    func testListMeetingsReturnsBothNewestFirst() async {
        let result = await provider.call(name: "list_meetings", arguments: nil)
        XCTAssertFalse(result.isError)
        guard let cache = result.text.range(of: "Cache planning"),
              let old = result.text.range(of: "Old sync") else {
            return XCTFail("both meetings expected in: \(result.text)")
        }
        XCTAssertLessThan(cache.lowerBound, old.lowerBound)
    }

    func testMeetingToolsHideMergedSourcesAndRestoreThemAfterUndo() async throws {
        let storage = StorageManager(rootURL: root)
        let sources = storage.loadMeetings()
        let merged = try await MeetingMergeService.merge(
            meetings: sources, title: "Combined planning", storage: storage)
        let list = await provider.call(name: "list_meetings", arguments: nil)
        XCTAssertFalse(list.isError)
        let rows = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(list.text.utf8)) as? [[String: Any]])
        XCTAssertEqual(rows.compactMap { $0["uuid"] as? String }, [merged.meeting.id.uuidString.lowercased()])
        let search = await provider.call(name: "search_meetings", arguments: ["query": "Redis"])
        XCTAssertFalse(search.isError)
        let hits = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(search.text.utf8)) as? [[String: Any]])
        XCTAssertFalse(hits.isEmpty)
        XCTAssertEqual(Set(hits.compactMap { $0["meeting_id"] as? String }), [SessionLookup.shortID(merged.meeting.id)])
        for source in sources {
            let hidden = await provider.call(name: "get_meeting", arguments: ["id": .string(source.id.uuidString)])
            XCTAssertTrue(hidden.isError)
        }

        try storage.deleteMeeting(merged.meeting)
        for source in sources {
            let restored = await provider.call(name: "get_meeting", arguments: ["id": .string(source.id.uuidString)])
            XCTAssertFalse(restored.isError)
        }
        let restoredList = await provider.call(name: "list_meetings", arguments: nil)
        let restoredRows = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(restoredList.text.utf8)) as? [[String: Any]])
        XCTAssertEqual(restoredRows.count, 2)
    }

    func testGetMeetingReturnsALongTranscriptInWindows() async throws {
        let lines = (0..<400).map { "Line \($0): " + String(repeating: "status update on the migration ", count: 6) }
        try MeetingFixture.write([
            .init(title: "Marathon sync", startedAt: Date(timeIntervalSince1970: 1_790_000_000), transcriptLines: lines),
        ], under: root)

        let first = await provider.call(name: "get_meeting", arguments: ["id": "latest", "max_characters": 5_000])

        XCTAssertFalse(first.isError, first.text)
        XCTAssertTrue(first.text.contains("Line 0:"))
        XCTAssertFalse(first.text.contains("Line 399:"))
        let marker = try XCTUnwrap(first.text.range(of: "transcript_from \""))
        let stamp = String(first.text[marker.upperBound...].prefix(8))
        let next = await provider.call(name: "get_meeting",
                                       arguments: ["id": "latest", "max_characters": 5_000, "transcript_from": .string(stamp)])
        XCTAssertFalse(next.text.contains("Line 0:"))
        let resumed = try XCTUnwrap(SessionFormatter.seconds(fromStamp: stamp))
        XCTAssertTrue(next.text.contains("Line \(Int(resumed) / 10):"), "resumes at the first line left out")

        let short = await provider.call(name: "get_meeting", arguments: ["id": "latest", "include": "transcript",
                                                                         "max_characters": 200_000])
        XCTAssertTrue(short.text.contains("Line 399:"))
        XCTAssertFalse(short.text.contains("Transcript continues"))
        let invalid = await provider.call(name: "get_meeting", arguments: ["id": "latest", "transcript_from": "soon"])
        XCTAssertTrue(invalid.text.hasPrefix("[invalid_arguments]"), invalid.text)
    }

    func testListMeetingsFiltersByQuerySinceAndLimit() async {
        let byQuery = await provider.call(
            name: "list_meetings",
            arguments: ["query": "cache"])
        XCTAssertTrue(byQuery.text.contains("Cache planning"))
        XCTAssertFalse(byQuery.text.contains("Old sync"))

        let bySince = await provider.call(
            name: "list_meetings",
            arguments: ["since": "2026-04-01"])
        XCTAssertTrue(bySince.text.contains("Cache planning"))
        XCTAssertFalse(bySince.text.contains("Old sync"))

        let badSince = await provider.call(
            name: "list_meetings",
            arguments: ["since": "April 1st"])
        XCTAssertTrue(badSince.isError)
        XCTAssertTrue(badSince.text.hasPrefix("[invalid_arguments]"))

        let byUntil = await provider.call(
            name: "list_meetings",
            arguments: ["until": "2026-03-31"])
        XCTAssertTrue(byUntil.text.contains("Old sync"), byUntil.text)
        XCTAssertFalse(byUntil.text.contains("Cache planning"), byUntil.text)
        let between = await provider.call(
            name: "list_meetings",
            arguments: ["since": "2026-04-01", "until": "2026-12-31"])
        XCTAssertTrue(between.text.contains("Cache planning"))
        XCTAssertFalse(between.text.contains("Old sync"))
        let badUntil = await provider.call(
            name: "list_meetings",
            arguments: ["until": "end of March"])
        XCTAssertTrue(badUntil.text.hasPrefix("[invalid_arguments]"), badUntil.text)

        let capped = await provider.call(
            name: "list_meetings",
            arguments: ["limit": 1])
        XCTAssertTrue(capped.text.contains("Cache planning"))
        XCTAssertFalse(capped.text.contains("Old sync"))

        for invalid: JSONValue in [0, -1, .number(1.5), 1_001] {
            let result = await provider.call(
                name: "list_meetings", arguments: ["limit": invalid])
            XCTAssertTrue(result.text.hasPrefix("[invalid_arguments]"), "\(invalid)")
        }
    }

    func testListMeetingsIncludesSummariesWithinOneBudget() async throws {
        let withSummaries = await provider.call(name: "list_meetings", arguments: ["include": "summary"])
        XCTAssertFalse(withSummaries.isError, withSummaries.text)
        let rows = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(withSummaries.text.utf8)) as? [[String: Any]])
        XCTAssertEqual(rows.compactMap { $0["summary"] as? String },
                       ["## TL;DR\nWe chose Redis for the caching layer.", "## TL;DR\nAncient history."])
        XCTAssertTrue(rows.allSatisfy { $0["summary_truncated"] == nil })

        let plain = await provider.call(name: "list_meetings", arguments: ["include": "metadata"])
        XCTAssertFalse(plain.text.contains("\"summary\""), plain.text)
        let transcript = await provider.call(name: "list_meetings", arguments: ["include": "summary,transcript"])
        XCTAssertEqual(transcript.text,
                       "[invalid_arguments] list_meetings doesn't include transcripts. Read one meeting's with get_meeting.")
        let unknown = await provider.call(name: "list_meetings", arguments: ["include": "audio"])
        XCTAssertEqual(unknown.text,
                       "[invalid_arguments] Unknown include value(s): audio. list_meetings takes \"summary\".")
        let over = await provider.call(name: "list_meetings", arguments: ["include": "summary", "limit": 51])
        XCTAssertEqual(over.text, "[invalid_arguments] \"limit\" must be an integer between 1 and 50.")

        let meetings = try SessionLookup.loadAllMeetings()
        let table = SessionFormatter.listTable(meetings, includeSummary: true)
        XCTAssertTrue(table.hasPrefix("ID        Date"), table)
        XCTAssertTrue(table.contains("\n\n── aaaaaaaa · Cache planning\n## TL;DR\nWe chose Redis"), table)
        XCTAssertFalse(SessionFormatter.listTable(meetings).contains("TL;DR"))
    }

    func testListSummariesShareOneBudget() throws {
        XCTAssertEqual(SessionFormatter.summaryShares([100, 9_000, 30_000], budget: 10_000, cap: 5_000),
                       [100, 4_950, 4_950])
        XCTAssertEqual(SessionFormatter.summaryShares([300, 200], budget: 20_000, cap: 5_000), [300, 200])
        XCTAssertEqual(SessionFormatter.summaryShares(Array(repeating: 8_000, count: 4), budget: 20_000, cap: 5_000),
                       Array(repeating: 5_000, count: 4))
        let fifty = SessionFormatter.summaryShares(Array(repeating: 18_000, count: 50),
                                                   budget: SessionFormatter.listSummaryBudget,
                                                   cap: SessionFormatter.listSummaryCap)
        XCTAssertEqual(Set(fifty), [400])

        XCTAssertEqual(SessionFormatter.shortened("short", to: 10).text, "short")
        let cut = SessionFormatter.shortened("## TL;DR\nWe chose Redis.\n\n## Key points\n- one\n- two", to: 30)
        XCTAssertTrue(cut.truncated)
        XCTAssertEqual(cut.text, "## TL;DR\nWe chose Redis.\n…")
        let line = SessionFormatter.shortened("a\n" + String(repeating: "b", count: 100), to: 20)
        XCTAssertEqual(line.text, "a\n" + String(repeating: "b", count: 16) + "\n…")

        let listed = SessionFormatter.listSummaries([
            "  ## TL;DR\nShort.\n", nil, "   ", String(repeating: "x", count: SessionFormatter.listSummaryCap + 1),
        ])
        XCTAssertEqual(listed[0]?.text, "## TL;DR\nShort.")
        XCTAssertEqual(listed[0]?.truncated, false)
        XCTAssertNil(listed[1])
        XCTAssertNil(listed[2])
        let long = try XCTUnwrap(listed[3])
        XCTAssertTrue(long.truncated && long.text.hasSuffix("\n…"))
        XCTAssertLessThanOrEqual(long.text.count, SessionFormatter.listSummaryCap)

        XCTAssertFalse(try SessionFormatter.listIncludesSummary("metadata"))
        XCTAssertFalse(try SessionFormatter.listIncludesSummary(""))
        XCTAssertTrue(try SessionFormatter.listIncludesSummary(" Summary "))
        XCTAssertTrue(try SessionFormatter.listIncludesSummary("metadata,summary"))
        XCTAssertThrowsError(try SessionFormatter.listIncludesSummary("summary,transcript")) {
            XCTAssertEqual($0 as? SessionFormatter.ListIncludeError, .transcript)
        }
        XCTAssertThrowsError(try SessionFormatter.listIncludesSummary("summary,audio,notes")) {
            XCTAssertEqual($0 as? SessionFormatter.ListIncludeError, .unknown(["audio", "notes"]))
        }
    }

    func testGetMeetingRefusesIncludeValuesItDoesNotKnow() async {
        let refused = await provider.call(
            name: "get_meeting",
            arguments: ["id": "latest", "include": "summary, Transcripts,notes"])
        XCTAssertTrue(refused.isError)
        XCTAssertEqual(
            refused.text,
            "[invalid_arguments] Unknown include value(s): notes, transcripts. "
                + "get_meeting takes \"metadata\", \"summary\" and \"transcript\".")

        let known = await provider.call(
            name: "get_meeting",
            arguments: ["id": "latest", "include": "Summary, transcript"])
        XCTAssertFalse(known.isError, known.text)
        XCTAssertTrue(known.text.contains("Redis"))
    }

    func testGetMeetingLatestReturnsMarkdownSections() async {
        let result = await provider.call(
            name: "get_meeting",
            arguments: ["id": "latest"])
        XCTAssertFalse(result.isError)
        XCTAssertTrue(result.text.contains("# Cache planning"))
        XCTAssertTrue(result.text.contains("Redis"))

        let summaryOnly = await provider.call(
            name: "get_meeting",
            arguments: ["id": "latest", "include": "summary"])
        XCTAssertTrue(summaryOnly.text.contains("Redis"))
        XCTAssertFalse(summaryOnly.text.contains("# Cache planning"))
    }

    func testGetMeetingErrorCodes() async {
        let missingID = await provider.call(name: "get_meeting", arguments: nil)
        XCTAssertTrue(missingID.text.hasPrefix("[invalid_arguments]"))

        let notFound = await provider.call(
            name: "get_meeting",
            arguments: ["id": "ffffffff"])
        XCTAssertTrue(notFound.text.hasPrefix("[meeting_not_found]"))

        let ambiguous = await provider.call(
            name: "get_meeting",
            arguments: ["id": "aaaaaaa"])
        XCTAssertTrue(ambiguous.text.hasPrefix("[ambiguous_id]"))
    }

    func testSearchMeetingsReturnsHitJSON() async {
        let result = await provider.call(
            name: "search_meetings",
            arguments: ["query": "redis"])
        XCTAssertFalse(result.isError)
        XCTAssertTrue(result.text.contains("\"match_kind\""))
        XCTAssertTrue(result.text.contains("Cache planning"))

        let missing = await provider.call(name: "search_meetings", arguments: nil)
        XCTAssertTrue(missing.text.hasPrefix("[invalid_arguments]"))

        let badLimit = await provider.call(
            name: "search_meetings", arguments: ["query": "redis", "limit": -4])
        XCTAssertTrue(badLimit.text.hasPrefix("[invalid_arguments]"))
    }

    func testAskLibraryDelegatesToClosure() async {
        let result = await provider.call(
            name: "ask_library",
            arguments: ["question": "What did we decide about caching?"])
        XCTAssertEqual(result.text, "stub answer")
        XCTAssertEqual(askedQuestions, ["What did we decide about caching?"])

        let empty = await provider.call(
            name: "ask_library",
            arguments: ["question": "   "])
        XCTAssertTrue(empty.text.hasPrefix("[invalid_arguments]"))
    }

    func testScreenToolsReturnOnlyOCRAndMetadata() async throws {
        try screenGate.enable(profile: ScreenMemoryAccessProfile(scope: .recentWeek))

        let search = await provider.call(
            name: "search_screen",
            arguments: ["query": "revenue", "day": "2026-05-27", "limit": 10])
        XCTAssertFalse(search.isError)
        XCTAssertTrue(search.text.contains("«revenue»"))

        let timeline = await provider.call(
            name: "get_timeline", arguments: ["day": "2026-05-27"])
        XCTAssertFalse(timeline.isError)
        XCTAssertTrue(timeline.text.contains("\"activity\""))
        XCTAssertTrue(timeline.text.contains("\"screenshots\""))

        let recent = await provider.call(
            name: "get_recent_activity", arguments: ["minutes": 60])
        XCTAssertFalse(recent.isError)
        XCTAssertTrue(recent.text.contains("\"duration_seconds\""))

        let usage = await provider.call(
            name: "get_app_usage", arguments: ["day": "2026-05-27"])
        XCTAssertFalse(usage.isError)
        XCTAssertTrue(usage.text.contains("Safari"))

        let detail = await provider.call(
            name: "get_screenshot_detail", arguments: ["snapshot_id": 7])
        XCTAssertFalse(detail.isError)
        XCTAssertTrue(detail.text.contains("Revenue grew"))
        XCTAssertTrue(detail.text.contains("\"has_encrypted_pixels\" : true"))
        XCTAssertFalse(detail.text.contains("path"))
        XCTAssertFalse(detail.text.contains("image"))
        XCTAssertFalse(detail.text.contains("base64"))
    }

    func testScreenToolArgumentErrorsAndMissingScreenshot() async throws {
        try screenGate.enable()

        let emptyQuery = await provider.call(name: "search_screen", arguments: ["query": " "])
        XCTAssertTrue(emptyQuery.text.hasPrefix("[invalid_arguments]"))

        let badDay = await provider.call(
            name: "get_timeline", arguments: ["day": "2026-02-30"])
        XCTAssertTrue(badDay.text.hasPrefix("[invalid_arguments]"))

        let badMinutes = await provider.call(
            name: "get_recent_activity", arguments: ["minutes": 0])
        XCTAssertTrue(badMinutes.text.hasPrefix("[invalid_arguments]"))

        let badID = await provider.call(
            name: "get_screenshot_detail", arguments: ["snapshot_id": -1])
        XCTAssertTrue(badID.text.hasPrefix("[invalid_arguments]"))

        let missing = await provider.call(
            name: "get_screenshot_detail", arguments: ["snapshot_id": 99])
        XCTAssertTrue(missing.text.hasPrefix("[screenshot_not_found]"))
    }

    func testTimelineContinuesAfterATimeAndSearchCountsRepeatedCapturesOnce() async throws {
        try screenGate.enable(profile: ScreenMemoryAccessProfile(scope: .recentWeek))
        let repeated = ScreenMemorySearchHit(
            snapshotID: 7, capturedAt: screenReader.timestamp, app: "Safari",
            windowTitle: "Report", textSource: "ocr", snippet: "«revenue» grew")
        var other = repeated
        other.snapshotID = 9
        other.snippet = "«revenue» target"
        screenReader.searchHits = [repeated, repeated, repeated, other]

        let search = await provider.call(name: "search_screen", arguments: ["query": "revenue", "limit": 10])

        XCTAssertEqual(search.text.components(separatedBy: "\"snapshot_id\"").count - 1, 2, search.text)
        XCTAssertEqual(screenReader.lastSearchRequest?.limit, 40, "reads past repeats to fill the limit")

        var noon = DateComponents()
        noon.year = 2026
        noon.month = 5
        noon.day = 27
        noon.hour = 12
        let after = try XCTUnwrap(Calendar.current.date(from: noon))
        let timeline = await provider.call(
            name: "get_timeline",
            arguments: ["day": "2026-05-27", "after": .string(ISO8601DateFormatter().string(from: after))])
        XCTAssertFalse(timeline.isError, timeline.text)
        XCTAssertEqual(screenReader.lastTimelineStart, after)
        let invalid = await provider.call(name: "get_timeline", arguments: ["day": "2026-05-27", "after": "noon"])
        XCTAssertTrue(invalid.text.hasPrefix("[invalid_arguments]"), invalid.text)
    }

    func testScreenScopeBoundsSearchAndRejectsOlderDetail() async throws {
        try screenGate.enable(profile: ScreenMemoryAccessProfile(scope: .today))
        screenReader.timestamp = Date(timeIntervalSince1970: 1_780_000_000 - 86_400)

        let search = await provider.call(
            name: "search_screen", arguments: ["query": "revenue"])
        XCTAssertFalse(search.isError)
        XCTAssertFalse(search.text.contains("\"snapshot_id\" : 7"))
        let expectedCutoff = Calendar.current.startOfDay(
            for: Date(timeIntervalSince1970: 1_780_000_000))
        XCTAssertEqual(screenReader.lastSearchRequest?.start, expectedCutoff)

        let detail = await provider.call(
            name: "get_screenshot_detail", arguments: ["snapshot_id": 7])
        XCTAssertTrue(detail.text.hasPrefix("[screenshot_not_found]"))
    }

    func testUnknownToolName() async {
        let result = await provider.call(name: "delete_everything", arguments: nil)
        XCTAssertTrue(result.text.hasPrefix("[unknown_tool]"))
    }

    func testCallRechecksGrantsBeforeReturningResults() async throws {
        try screenGate.enable(profile: ScreenMemoryAccessProfile(scope: .retainedHistory))

        let revokedMeeting = await provider.call(name: "list_meetings", arguments: nil) {
            self.gate.disable()
        }
        XCTAssertTrue(revokedMeeting.isError)
        XCTAssertTrue(revokedMeeting.text.hasPrefix("[access_disabled]"))

        try gate.enable()
        let rotatedMeeting = await provider.call(name: "list_meetings", arguments: nil) {
            self.gate.disable()
            try? self.gate.enable()
        }
        XCTAssertTrue(rotatedMeeting.isError)
        XCTAssertTrue(rotatedMeeting.text.hasPrefix("[access_disabled]"))

        let narrowedScreen = await provider.call(name: "get_recent_activity", arguments: nil) {
            try? self.screenGate.enable(profile: ScreenMemoryAccessProfile(scope: .today))
        }
        XCTAssertTrue(narrowedScreen.isError)
        XCTAssertTrue(narrowedScreen.text.hasPrefix("[screen_access_disabled]"))

        try gate.enable()
        let briefingAfterRevoke = await provider.call(name: Briefing.toolName, arguments: nil) {
            self.gate.disable()
        }
        XCTAssertFalse(briefingAfterRevoke.isError)
        XCTAssertFalse(briefingAfterRevoke.text.contains("Cache planning"))
    }
}
