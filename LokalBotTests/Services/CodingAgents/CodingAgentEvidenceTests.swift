import XCTest
@testable import LokalBot

@MainActor
final class CodingAgentEvidenceTests: XCTestCase {
    private var root: URL!
    private var calendar: Calendar!
    private var day: Date!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("CodingAgentEvidenceTests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        day = try date("2026-09-29T00:00:00Z")
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    func testStoreKeepsBurstsByStartDayAndAdvancesTheWatermark() throws {
        let store = makeStore()
        let morning = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        let nextDay = try burst("B", start: "2026-09-30T08:00:00Z", end: "2026-09-30T08:30:00Z")
        try store.upsertCodingAgentBursts([morning, nextDay])

        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [morning])
        XCTAssertEqual(try store.codingAgentBurstStarts().count, 2)

        try store.deleteCodingAgentBursts(ids: [morning.id])
        XCTAssertTrue(store.codingAgentBursts(in: dayInterval).isEmpty)
    }

    func testReadOnlyConnectionToADatabaseWithoutTheTableReadsNothing() throws {
        let url = root.appendingPathComponent("older.sqlite")
        let database = try XCTUnwrap(SQLiteDatabase(url: url, readOnly: false))
        try database.execute("CREATE TABLE unrelated (value INTEGER);")

        XCTAssertTrue(ActivityStore(databaseURL: url, readOnly: true).codingAgentBursts(in: dayInterval).isEmpty)
    }

    func testApplyStoresOnlySettledWorkAndRevokesRemovalsAndCorrections() throws {
        let store = makeStore()
        var revoked: [[Date]] = []
        var changed: [[Date]] = []
        let configuration = CodingAgentEvidenceIngestor.Configuration(agents: [.claudeCode])
        let ingestor = makeIngestor(store: store, configuration: configuration,
                                    revoked: { revoked.append($0) }, changed: { changed.append($0) })
        let scannedAt = try date("2026-09-29T20:00:00Z")
        let settled = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        let live = try burst("B", start: "2026-09-29T19:52:00Z", end: "2026-09-29T19:55:00Z")

        try ingestor.apply(scan([settled, live]), configuration: configuration, scannedAt: scannedAt)
        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [settled], "work still in progress waits")
        XCTAssertTrue(revoked.isEmpty, "new work is an addition, not a revocation")
        XCTAssertEqual(changed, [[day]])

        try ingestor.apply(scan([settled, live]), configuration: configuration, scannedAt: scannedAt)
        XCTAssertTrue(revoked.isEmpty)
        XCTAssertEqual(changed, [[day]], "an unchanged scan changes nothing")

        try ingestor.apply(
            scan([], unreadable: ["/x/broken.jsonl"]), configuration: configuration, scannedAt: scannedAt)
        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [settled], "a read failure is not a deletion")

        var renamed = settled
        renamed.title = "Renamed session"
        try ingestor.apply(scan([renamed]), configuration: configuration, scannedAt: scannedAt)
        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [renamed])
        XCTAssertEqual(revoked, [[day]], "a correction revokes what used the old record")

        try ingestor.apply(scan([]), configuration: configuration, scannedAt: scannedAt)
        XCTAssertTrue(store.codingAgentBursts(in: dayInterval).isEmpty)
        XCTAssertEqual(revoked, [[day], [day]])
    }

    func testApplyRemovesDisabledAgentsAndSkipsExpiredText() throws {
        let store = makeStore()
        var revoked: [[Date]] = []
        let claude = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        try store.upsertCodingAgentBursts([claude])
        let configuration = CodingAgentEvidenceIngestor.Configuration(agents: [.codex], retentionDays: 1)
        let ingestor = makeIngestor(store: store, configuration: configuration, revoked: { revoked.append($0) })
        let expired = try burst("C", agent: .codex, start: "2026-09-29T08:00:00Z", end: "2026-09-29T08:10:00Z")
        let recent = try burst("D", agent: .codex, start: "2026-09-29T21:00:00Z", end: "2026-09-29T21:10:00Z")

        try ingestor.apply(
            scan([expired, recent]), configuration: configuration, scannedAt: try date("2026-09-30T12:00:00Z"))

        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [recent],
                       "a disabled agent's stored rows are removed; text past retention is never stored")
        XCTAssertEqual(revoked, [[day]])
    }

    func testDisablingSingleAgentRemovesStoredRowsAcrossAllDaysAndKeepsEnabledAgents() throws {
        let store = makeStore()
        var revoked: [[Date]] = []
        let olderDay = try date("2026-09-05T00:00:00Z")
        let olderInterval = DateInterval(start: olderDay, duration: 86_400)
        let oldCodex = try burst("O1", agent: .codex, start: "2026-09-05T10:00:00Z", end: "2026-09-05T10:20:00Z")
        let recentCodex = try burst("R1", agent: .codex, start: "2026-09-29T10:00:00Z", end: "2026-09-29T10:20:00Z")
        let claude = try burst("C1", agent: .claudeCode, start: "2026-09-29T11:00:00Z", end: "2026-09-29T11:20:00Z")
        try store.upsertCodingAgentBursts([oldCodex, recentCodex, claude])

        let ingestor = makeIngestor(
            store: store,
            configuration: .init(agents: [.claudeCode]),
            revoked: { revoked.append($0) })
        try ingestor.removeBursts(for: [.codex])

        XCTAssertTrue(store.codingAgentBursts(in: olderInterval).isEmpty)
        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [claude])
        XCTAssertEqual(revoked, [[olderDay, day]])
    }

    func testAppStateDisablingSingleCodingAgentDeletesItsStoredRows() throws {
        let appRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("CodingAgentAppState-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: appRoot, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: appRoot) }

        let app = AppState(storage: StorageManager(rootURL: appRoot))
        let olderDay = try date("2026-09-05T00:00:00Z")
        let oldCodex = try burst("O1", agent: .codex, start: "2026-09-05T10:00:00Z", end: "2026-09-05T10:20:00Z")
        let recentCodex = try burst("R1", agent: .codex, start: "2026-09-29T10:00:00Z", end: "2026-09-29T10:20:00Z")
        let claude = try burst("C1", agent: .claudeCode, start: "2026-09-29T11:00:00Z", end: "2026-09-29T11:20:00Z")
        try app.activityStore.upsertCodingAgentBursts([oldCodex, recentCodex, claude])

        var previous = app.settings
        previous.codingAgentEvidenceEnabled = true
        previous.codingAgentReadsCodex = true
        previous.codingAgentReadsClaudeCode = true
        var next = previous
        next.codingAgentReadsCodex = false
        app.settings = next
        app.applyCodingAgentEvidenceSetting(previous: previous)

        XCTAssertTrue(app.activityStore.codingAgentBursts(in: DateInterval(start: olderDay, duration: 86_400)).isEmpty)
        XCTAssertEqual(app.activityStore.codingAgentBursts(in: dayInterval), [claude])
    }

    func testSameWorkReadAgainLeavesAFinishedDayAloneButChangedWorkReopensIt() throws {
        let store = makeStore()
        var revoked: [[Date]] = []
        var changed: [[Date]] = []
        let configuration = CodingAgentEvidenceIngestor.Configuration(agents: [.claudeCode])
        let ingestor = makeIngestor(store: store, configuration: configuration,
                                    revoked: { revoked.append($0) }, changed: { changed.append($0) })
        let saved = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        try ingestor.apply(scan([saved]), configuration: configuration, scannedAt: try date("2026-09-29T20:00:00Z"))
        let nextDay = try date("2026-09-30T12:00:00Z")

        var reread = try burst("A", start: "2026-09-29T08:59:30Z", end: "2026-09-29T09:20:30Z")
        reread.title = "Renamed session"
        reread.project = "Mojo"
        reread.branch = "mojo-branding"
        reread.changedFiles = ["Views/DayDigestCard.swift"]
        XCTAssertNotEqual(reread.id, saved.id, "a moved first event is a new id")
        try ingestor.apply(scan([reread]), configuration: configuration, scannedAt: nextDay)

        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [saved], "the day keeps what it was digested with")
        XCTAssertTrue(revoked.isEmpty)
        XCTAssertEqual(changed, [[day]], "nothing new to report")

        var continued = saved
        continued.prompts.append("And the empty state")
        continued.promptCount += 1
        try ingestor.apply(scan([continued]), configuration: configuration, scannedAt: nextDay)

        XCTAssertEqual(store.codingAgentBursts(in: dayInterval), [continued])
        XCTAssertEqual(revoked, [[day]], "changed work revokes what used the old record")
    }

    func testASessionMovingOnLeavesAnEarlierDaysEvidenceAndDigestCurrent() async throws {
        let claude = root.appendingPathComponent("claude", isDirectory: true)
        let file = claude.appendingPathComponent("-Users-me-Code-LokalBot/S1.jsonl")
        let app = "/Users/me/Code/LokalBot", mojo = "/Users/me/Code/Mojo"
        var lines = [
            claudeRecord("user", uuid: "u1", at: "2026-09-29T09:00:00Z", cwd: app, branch: "claude/fix-badge",
                         content: #""Fix the stale digest badge""#),
            claudeRecord("assistant", uuid: "a1", at: "2026-09-29T09:05:00Z", cwd: app, branch: "claude/fix-badge",
                         content: #"[{"type":"text","text":"Fixed the badge."}]"#),
        ]
        try writeTranscript(lines, to: file, modified: "2026-09-29T09:05:00Z")
        let store = makeStore()
        var now = try date("2026-09-29T20:00:00Z")
        var revoked: [[Date]] = []
        let utc: Calendar = calendar
        let ingestor = CodingAgentEvidenceIngestor(
            store: store,
            configuration: { .init(agents: [.claudeCode]) },
            scan: { configuration, first, last, cache in
                CodingAgentSessionScanner(readers: [ClaudeCodeSessionReader(root: claude)])
                    .scan(from: first, through: last, calendar: utc, cache: cache)
            },
            mutateEvidence: { days, body in
                revoked.append(days)
                try body()
            },
            now: { now }, calendar: calendar)
        await ingestor.refresh()
        let lifecycle = DayDigestLifecycle(
            storageRoot: root, calendar: calendar, now: { now },
            blocks: { _ in [] }, screenContexts: { _ in [] },
            codingAgentBursts: { store.codingAgentBursts(on: $0) },
            meetings: { [] }, latestActivityEvidenceAt: { _ in nil }, settings: AppSettings.init,
            generator: { _, _, _, _ in throw CancellationError() })
        let evidence = try FileDailyEvidenceSource(root: root, calendar: calendar)
            .snapshot(for: day, meetings: [], activityBlocks: [], screenContexts: [],
                      codingAgentBursts: store.codingAgentBursts(on: day), includeScreenSummary: false)
            .digestEvidence(calendar: calendar)
        try DayDigestJournalWriter.write("Fixed the stale digest badge.", to: lifecycle.journalURL(for: day),
                                        replacing: .init(digest: nil), evidence: evidence, quality: .complete)
        XCTAssertEqual(store.codingAgentBursts(on: day).map(\.branch), ["claude/fix-badge"])
        XCTAssertFalse(lifecycle.snapshot(for: day).isStale)

        lines += [
            claudeRecord("user", uuid: "u2", at: "2026-09-30T10:00:00Z", cwd: mojo, branch: "mojo-branding",
                         content: #""Apply the Mojo branding""#),
            claudeRecord("assistant", uuid: "a2", at: "2026-09-30T10:05:00Z", cwd: mojo, branch: "mojo-branding",
                         content: #"[{"type":"text","text":"Applied it."}]"#),
        ]
        try writeTranscript(lines, to: file, modified: "2026-09-30T10:05:00Z")
        now = try date("2026-09-30T15:00:00Z")
        await ingestor.refresh()

        XCTAssertTrue(revoked.isEmpty, "the earlier day's work did not change")
        XCTAssertFalse(lifecycle.snapshot(for: day).isStale, "so its digest stays current")
        let nextDay = store.codingAgentBursts(on: try date("2026-09-30T00:00:00Z"))
        XCTAssertEqual(nextDay.map(\.project), ["Mojo"])
        XCTAssertEqual(nextDay.map(\.branch), ["mojo-branding"])
    }

    func testRefreshScansTheDigestWindowAndAnOlderRequestedDay() async throws {
        let store = makeStore()
        let recorder = ScanRecorder()
        let now = try date("2026-09-29T15:00:00Z")
        var configuration = CodingAgentEvidenceIngestor.Configuration(agents: [])
        let ingestor = CodingAgentEvidenceIngestor(
            store: store,
            configuration: { configuration },
            scan: { _, first, last, _ in
                recorder.record(first, last)
                return CodingAgentDayScan(
                    interval: DateInterval(start: first, end: last.addingTimeInterval(86_400)), bursts: [],
                    sessionCount: 0, filesRead: 0, bytesRead: 0, unreadableFiles: [], excludedSessions: 0)
            },
            mutateEvidence: { _, body in try body() },
            now: { now }, calendar: calendar)

        await ingestor.refresh()
        XCTAssertTrue(recorder.ranges.isEmpty, "nothing is read while the feature is off")

        configuration = .init(agents: [.claudeCode, .codex])
        await ingestor.refresh(including: try date("2026-09-10T12:00:00Z"))
        XCTAssertEqual(recorder.ranges.map { $0.0 }, [try date("2026-09-23T00:00:00Z"), try date("2026-09-10T00:00:00Z")])
        XCTAssertEqual(recorder.ranges.map { $0.1 }, [try date("2026-09-29T00:00:00Z"), try date("2026-09-10T00:00:00Z")])
    }

    func testTheFirstScanWaitsUntilTheLibraryIsReady() async throws {
        let recorder = ScanRecorder()
        let scanned = expectation(description: "first scan")
        let libraryReady = AsyncStream<Void>.makeStream()
        let now = try date("2026-09-29T15:00:00Z")
        let ingestor = CodingAgentEvidenceIngestor(
            store: makeStore(),
            configuration: { .init(agents: [.claudeCode]) },
            scan: { _, first, last, _ in
                recorder.record(first, last)
                scanned.fulfill()
                return CodingAgentDayScan(
                    interval: DateInterval(start: first, end: last.addingTimeInterval(86_400)), bursts: [],
                    sessionCount: 0, filesRead: 0, bytesRead: 0, unreadableFiles: [], excludedSessions: 0)
            },
            mutateEvidence: { _, body in try body() },
            waitUntilReady: { for await _ in libraryReady.stream { return } },
            now: { now }, calendar: calendar)
        defer { ingestor.stop() }

        ingestor.start()
        for _ in 0..<10 { await Task.yield() }
        XCTAssertTrue(recorder.ranges.isEmpty, "nothing is read while the library loads")

        libraryReady.continuation.yield()
        await fulfillment(of: [scanned], timeout: 5)
        XCTAssertEqual(recorder.ranges.map { $0.0 }, [try date("2026-09-23T00:00:00Z")])
    }

    func testAScanFinishingAfterTheFeatureIsTurnedOffStoresNothing() async throws {
        let store = makeStore()
        let switchBox = ConfigurationBox(.init(agents: [.claudeCode]))
        let settled = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        let now = try date("2026-09-29T15:00:00Z")
        let ingestor = CodingAgentEvidenceIngestor(
            store: store,
            configuration: { switchBox.value },
            scan: { [dayInterval] _, _, _, _ in
                switchBox.value = .init(agents: [])
                return CodingAgentDayScan(
                    interval: dayInterval, bursts: [settled], sessionCount: 1, filesRead: 1,
                    bytesRead: 1, unreadableFiles: [], excludedSessions: 0)
            },
            mutateEvidence: { _, body in try body() },
            now: { now }, calendar: calendar)

        await ingestor.refresh()

        XCTAssertTrue(store.codingAgentBursts(in: dayInterval).isEmpty)
    }

    func testANewInstallReadsNoSessionUntilSetupIsFinished() async throws {
        let store = makeStore()
        let recorder = ScanRecorder()
        let now = try date("2026-09-29T15:00:00Z")
        let (defaults, suite) = try isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings()
        let ingestor = CodingAgentEvidenceIngestor(
            store: store,
            configuration: { AppState.codingAgentConfiguration(settings, defaults: defaults) },
            scan: { _, first, last, _ in
                recorder.record(first, last)
                return CodingAgentDayScan(
                    interval: DateInterval(start: first, end: last.addingTimeInterval(86_400)), bursts: [],
                    sessionCount: 0, filesRead: 0, bytesRead: 0, unreadableFiles: [], excludedSessions: 0)
            },
            mutateEvidence: { _, body in try body() },
            now: { now }, calendar: calendar)

        XCTAssertTrue(settings.codingAgentEvidenceEnabled, "reading stays on by default for new installs")
        await ingestor.refresh(including: try date("2026-09-10T12:00:00Z"))
        XCTAssertTrue(recorder.ranges.isEmpty, "a digest's refresh reads nothing before setup is finished")

        defaults.set(true, forKey: AppState.onboardingShownKey)
        await ingestor.refresh()
        XCTAssertEqual(recorder.ranges.map { $0.0 }, [try date("2026-09-23T00:00:00Z")],
                       "finishing setup with the default kept starts reading")
    }

    func testRetentionReviewExpiresAgentRecordsWithScreenText() throws {
        let store = makeStore()
        let now = try date("2026-09-29T12:00:00Z")
        let old = try burst("A", start: "2026-09-01T09:00:00Z", end: "2026-09-01T09:20:00Z")
        let recent = try burst("B", start: "2026-09-28T09:00:00Z", end: "2026-09-28T09:20:00Z")
        try store.upsertCodingAgentBursts([old, recent])

        let review = try store.retentionReview(days: 14, keepTextForever: false, now: now)
        XCTAssertEqual(review.codingAgentBursts.map(\.id), [old.id])
        XCTAssertTrue(review.evidenceDates.contains(old.start))
        XCTAssertTrue(try store.retentionReview(days: 14, keepTextForever: true, now: now).codingAgentBursts.isEmpty)

        var expanded = review
        expanded.codingAgentBursts.append(.init(id: "claude-code:new:1", start: now))
        XCTAssertFalse(review.covers(expanded), "more agent records need a fresh review")
        XCTAssertTrue(expanded.covers(review), "a record that disappeared may shrink a review")
    }

    func testSnapshotLoadsStoredBurstsWithDetailedActivityOnly() throws {
        let store = ActivityStore(databaseURL: root.appendingPathComponent("lokalbotv3.sqlite"))
        let saved = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        try store.upsertCodingAgentBursts([saved])
        let source = FileDailyEvidenceSource(root: root, calendar: calendar)

        let detailed = try source.snapshot(for: day, meetings: [], includeScreenSummary: false)
        XCTAssertEqual(detailed.codingAgentBursts, [saved])
        XCTAssertEqual(detailed.digestEvidence(calendar: calendar).codingAgentBursts, [saved])
        XCTAssertEqual(detailed.latestEvidenceAt, saved.end)

        let summaryOnly = try source.snapshot(
            for: day, meetings: [], includeDetailedActivity: false, includeScreenSummary: false)
        XCTAssertTrue(summaryOnly.codingAgentBursts.isEmpty)
    }

    func testJournalListsAgentSessionsFromRecordedFactsOnly() throws {
        let first = try burst(
            "A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z", active: 15 * 60,
            actions: [.commit(message: "Keep the digest badge fresh"), .pushed],
            pullRequests: ["https://github.com/stevyhacker/LokalBot/pull/118"])
        let second = try burst(
            "A", start: "2026-09-29T11:00:00Z", end: "2026-09-29T11:10:00Z", active: 10 * 60,
            prompts: ["/code-review high"], actions: [.pushed])
        let evidence = DayDigestEvidence.build(
            day: day, blocks: [], screenContexts: [], meetings: [],
            codingAgentBursts: [second, first], calendar: calendar)

        let document = evidence.renderDocument(summary: "### Tasks\n- **Work**", calendar: calendar)

        let meetings = try XCTUnwrap(document.range(of: "## Meetings"))
        let agents = try XCTUnwrap(document.range(of: "## Agent sessions"))
        let time = try XCTUnwrap(document.range(of: "## Time allocation"))
        XCTAssertTrue(meetings.lowerBound < agents.lowerBound && agents.lowerBound < time.lowerBound)
        XCTAssertTrue(document.contains("""
            ### 09:00 — Fix digest freshness (Claude Code)
            - Project: LokalBot (branch claude/fix-badge)
            - Time: 09:00–09:20, 11:00–11:10 (25m active)
            - Requests: Fix the stale digest badge; /code-review high
            - Recorded actions: commit: Keep the digest badge fresh; pushed
            - Pull requests: [stevyhacker/LokalBot#118](https://github.com/stevyhacker/LokalBot/pull/118)
            - Changed files (1): LokalBot/Views/DayDigestCard.swift
            """), document)
        XCTAssertFalse(document.contains("Opened the PR"), "the agent's report is a claim, not a journal fact")
        XCTAssertTrue(document.contains("— **Claude Code** — Fix digest freshness (LokalBot)"))

        let presentation = DayDigestPresentation(markdown: document)
        XCTAssertTrue(presentation.agentSessionsMarkdown?.contains("Fix digest freshness") == true)
        XCTAssertNil(DayDigestPresentation(markdown: "## Meetings\n\n_None._").agentSessionsMarkdown)
    }

    func testDaysWithoutAgentWorkKeepTheirJournalShapeAndSignature() throws {
        let block = ActivityBlock(
            id: 7, app: "Xcode", title: "LokalBot", start: try date("2026-09-29T10:00:00Z"),
            end: try date("2026-09-29T10:30:00Z"))
        let plain = DayDigestEvidence.build(
            day: day, blocks: [block], screenContexts: [], meetings: [], calendar: calendar)
        let explicitlyEmpty = DayDigestEvidence.build(
            day: day, blocks: [block], screenContexts: [], meetings: [], codingAgentBursts: [],
            calendar: calendar)
        let otherDay = DayDigestEvidence.build(
            day: day, blocks: [block], screenContexts: [], meetings: [],
            codingAgentBursts: [try burst("Z", start: "2026-09-30T09:00:00Z", end: "2026-09-30T09:10:00Z")],
            calendar: calendar)
        let withAgent = DayDigestEvidence.build(
            day: day, blocks: [block], screenContexts: [], meetings: [],
            codingAgentBursts: [try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")],
            calendar: calendar)

        XCTAssertEqual(plain.contentSignature, explicitlyEmpty.contentSignature)
        XCTAssertEqual(plain.contentSignature, otherDay.contentSignature, "another day's burst is not evidence")
        XCTAssertNotEqual(plain.contentSignature, withAgent.contentSignature)
        XCTAssertFalse(plain.renderDocument(summary: "", calendar: calendar).contains("Agent sessions"))
        XCTAssertFalse(DayDigestEvidence.build(
            day: day, blocks: [], screenContexts: [], meetings: [],
            codingAgentBursts: withAgent.codingAgentBursts, calendar: calendar).isEmpty,
            "a day with only agent work still has evidence")
    }

    func testFallbackNamesAgentSessionsWithTheirRecordedActions() throws {
        let evidence = DayDigestEvidence.build(
            day: day, blocks: [], screenContexts: [], meetings: [],
            codingAgentBursts: [try burst(
                "A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z",
                actions: [.commit(message: "Keep the digest badge fresh"), .mergedPullRequest(number: 118)])],
            calendar: calendar)

        let fallback = DayDigestOverviewGenerator.fallback(evidence)

        XCTAssertTrue(fallback.contains("Fix digest freshness"), fallback)
        XCTAssertTrue(fallback.contains(
            "Worked with Claude Code in LokalBot. Recorded actions: commit: Keep the digest badge fresh; merged PR #118."),
            fallback)
    }

    func testPullRequestLinksNameTheRepository() {
        XCTAssertEqual(
            DayDigestEvidence.pullRequestLink("https://github.com/localhostinc/app/pull/186"),
            "[localhostinc/app#186](https://github.com/localhostinc/app/pull/186)")
        XCTAssertEqual(DayDigestEvidence.pullRequestLink("https://example.com/x"), "<https://example.com/x>")
    }

    func testGenerationAcceptsNewWorkButRejectsAChangedOriginal() async throws {
        let original = try burst("A", start: "2026-09-29T09:00:00Z", end: "2026-09-29T09:20:00Z")
        let arriving = try burst("B", start: "2026-09-29T19:00:00Z", end: "2026-09-29T19:10:00Z")
        var bursts = [original]
        var preparedDays: [Date] = []
        let lifecycle = DayDigestLifecycle(
            storageRoot: root, calendar: calendar,
            blocks: { _ in [] }, screenContexts: { _ in [] },
            codingAgentBursts: { _ in bursts },
            prepareEvidence: { preparedDays.append($0) },
            meetings: { [] }, latestActivityEvidenceAt: { _ in nil }, settings: { AppSettings() },
            generator: { [root] evidence, _, validateEvidence, _ in
                XCTAssertEqual(evidence.codingAgentBursts, [original])
                bursts.append(arriving)
                XCTAssertNoThrow(try validateEvidence(), "new settled work makes the digest stale, not invalid")
                var renamed = original
                renamed.title = "Renamed session"
                bursts[0] = renamed
                XCTAssertThrowsError(try validateEvidence())
                bursts[0] = original
                return DayDigestGenerationResult(
                    text: "fixture", url: root!.appendingPathComponent("journal.md"), quality: .complete)
            })

        _ = try await lifecycle.generate(for: day)

        XCTAssertEqual(preparedDays, [day], "agent evidence is refreshed before the day is read")
    }

    func testSettingsDefaultOnAndRoundTrip() throws {
        XCTAssertTrue(AppSettings().codingAgentEvidenceEnabled)
        XCTAssertEqual(AppSettings().enabledCodingAgents, [.claudeCode, .codex, .antigravity, .t3Code])
        var off = AppSettings()
        off.codingAgentEvidenceEnabled = false
        XCTAssertTrue(off.enabledCodingAgents.isEmpty)

        var settings = AppSettings()
        settings.codingAgentEvidenceEnabled = true
        settings.codingAgentReadsCodex = false
        settings.codingAgentReadsT3Code = false
        settings.codingAgentExcludedFolders = "~/Client, /tmp/private"
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))

        XCTAssertEqual(decoded.enabledCodingAgents, [.claudeCode, .antigravity])
        XCTAssertEqual(decoded.codingAgentExcludedFolderList, ["~/Client", "/tmp/private"])
        let configuration = CodingAgentEvidenceIngestor.Configuration(settings: decoded)
        XCTAssertEqual(configuration.retentionDays, decoded.retentionDays)
        settings.keepOCRTextForever = true
        XCTAssertNil(CodingAgentEvidenceIngestor.Configuration(settings: settings).retentionDays)
    }

    func testFinishedSetupKeepsTheSavedChoicesOfExistingInstalls() throws {
        let (defaults, suite) = try isolatedDefaults()
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(true, forKey: AppState.onboardingShownKey)
        let saved = try JSONDecoder().decode(AppSettings.self, from: Data(
            #"{"codingAgentReadsCodex": false, "codingAgentExcludedFolders": "~/Client"}"#.utf8))
        let configuration = AppState.codingAgentConfiguration(saved, defaults: defaults)
        XCTAssertEqual(configuration, CodingAgentEvidenceIngestor.Configuration(settings: saved),
                       "settings alone decide once setup is finished")
        XCTAssertEqual(configuration.agents, [.claudeCode, .antigravity, .t3Code])
        XCTAssertEqual(configuration.excludedFolders, ["~/Client"])

        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertEqual(
            AppState.codingAgentConfiguration(legacy, defaults: defaults).agents,
            [.claudeCode, .codex, .antigravity, .t3Code],
            "settings saved before setup offered this choice keep reading")
        var off = saved
        off.codingAgentEvidenceEnabled = false
        XCTAssertTrue(AppState.codingAgentConfiguration(off, defaults: defaults).agents.isEmpty)
    }

    func testScannerSplitsASessionAtMidnight() throws {
        let transcript = CodingAgentTranscript(
            agent: .codex, sessionID: "T1", workingDirectory: "/Users/me/Code/App",
            events: [
                CodingAgentEvent(at: try date("2026-09-29T23:58:00Z"), kind: .prompt("Ship it")),
                CodingAgentEvent(at: try date("2026-09-30T00:02:00Z"), kind: .reply("Shipped.")),
            ])
        let scanner = CodingAgentSessionScanner(readers: [FixedReader(transcript: transcript)])

        let result = scanner.scan(from: day, through: try date("2026-09-30T00:00:00Z"), calendar: calendar)

        XCTAssertEqual(result.bursts.map { calendar.component(.day, from: $0.start) }, [29, 30])
        XCTAssertEqual(result.sessionCount, 1)
    }

    private struct FixedReader: CodingAgentSessionReader {
        var agent: CodingAgentKind { .codex }
        let transcript: CodingAgentTranscript
        func transcripts(in interval: DateInterval) -> CodingAgentReadResult {
            CodingAgentReadResult(transcripts: [transcript])
        }
    }

    private final class ConfigurationBox: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: CodingAgentEvidenceIngestor.Configuration
        init(_ value: CodingAgentEvidenceIngestor.Configuration) { stored = value }
        var value: CodingAgentEvidenceIngestor.Configuration {
            get { lock.withLock { stored } }
            set { lock.withLock { stored = newValue } }
        }
    }

    private final class ScanRecorder: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: [(Date, Date)] = []
        var ranges: [(Date, Date)] { lock.withLock { stored } }
        func record(_ first: Date, _ last: Date) { lock.withLock { stored.append((first, last)) } }
    }

    private var dayInterval: DateInterval { DateInterval(start: day, duration: 86_400) }

    private func isolatedDefaults() throws -> (UserDefaults, String) {
        let suite = "CodingAgentEvidenceTests.\(UUID().uuidString)"
        return (try XCTUnwrap(UserDefaults(suiteName: suite)), suite)
    }

    private func makeStore() -> ActivityStore {
        ActivityStore(databaseURL: root.appendingPathComponent("\(UUID().uuidString).sqlite"))
    }

    private func makeIngestor(
        store: ActivityStore,
        configuration: CodingAgentEvidenceIngestor.Configuration,
        revoked: @escaping ([Date]) -> Void = { _ in },
        changed: @escaping ([Date]) -> Void = { _ in }
    ) -> CodingAgentEvidenceIngestor {
        CodingAgentEvidenceIngestor(
            store: store,
            configuration: { configuration },
            scan: { _, _, _, _ in
                preconditionFailure("apply tests pass scans directly")
            },
            mutateEvidence: { days, body in
                revoked(days)
                try body()
            },
            onChange: changed,
            calendar: calendar)
    }

    private func scan(_ bursts: [CodingAgentBurst], unreadable: [String] = []) -> CodingAgentDayScan {
        CodingAgentDayScan(
            interval: dayInterval, bursts: bursts, sessionCount: Set(bursts.map(\.sessionID)).count,
            filesRead: 1, bytesRead: 1, unreadableFiles: unreadable, excludedSessions: 0)
    }

    private func burst(
        _ session: String,
        agent: CodingAgentKind = .claudeCode,
        start: String,
        end: String,
        active: TimeInterval? = nil,
        prompts: [String] = ["Fix the stale digest badge"],
        actions: [CodingAgentAction] = [],
        pullRequests: [String] = []
    ) throws -> CodingAgentBurst {
        let startDate = try date(start)
        let endDate = try date(end)
        return CodingAgentBurst(
            agent: agent, sessionID: session, title: "Fix digest freshness", project: "LokalBot",
            branch: "claude/fix-badge", start: startDate, end: endDate,
            activeDuration: active ?? endDate.timeIntervalSince(startDate),
            prompts: prompts, promptCount: prompts.count, finalReply: "Opened the PR and pushed.",
            changedFiles: ["LokalBot/Views/DayDigestCard.swift"], changedFileCount: 1,
            actions: actions, pullRequests: pullRequests, toolCallCount: 3)
    }

    private func claudeRecord(
        _ type: String, uuid: String, at timestamp: String, cwd: String, branch: String, content: String
    ) -> String {
        #"{"parentUuid":null,"isSidechain":false,"type":"\#(type)","message":{"role":"\#(type)","content":\#(content)},"#
            + #""uuid":"\#(uuid)","timestamp":"\#(timestamp)","cwd":"\#(cwd)","gitBranch":"\#(branch)","sessionId":"S1"}"#
    }

    private func writeTranscript(_ lines: [String], to url: URL, modified: String) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data((lines.joined(separator: "\n") + "\n").utf8).write(to: url)
        try FileManager.default.setAttributes(
            [.creationDate: try date("2026-09-29T08:00:00Z"), .modificationDate: try date(modified)],
            ofItemAtPath: url.path)
    }

    private func date(_ value: String) throws -> Date {
        try XCTUnwrap(ISO8601DateFormatter().date(from: value), value)
    }
}
