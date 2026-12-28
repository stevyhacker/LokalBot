import XCTest
@testable import LokalBot

final class DreamingTests: XCTestCase {
    private var calendar: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 0)!
        return calendar
    }

    private func date(_ value: String) throws -> Date {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        return try XCTUnwrap(formatter.date(from: value))
    }

    private func temporaryRoot() throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("dreaming-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        return url
    }

    private func sampleEvidence() throws -> DreamEvidence {
        var outcomes = MeetingOutcomes()
        outcomes.actionItems = [
            .init(text: "Send the launch checklist", owner: "Me", due: "Friday"),
            .init(text: "Review the appcast", owner: "Ana"),
        ]
        outcomes.decisions = ["Ship 0.5 next week"]
        outcomes.openQuestions = ["Who owns the release notes?"]
        return DreamEvidence(
            day: try date("2026-07-18T00:00:00Z"),
            dayKey: "2026-07-18",
            digest: "## What I worked on\n- Release prep",
            meetings: [.init(
                shortID: "abcd1234",
                title: "Release sync",
                durationLabel: "42 min",
                startedAt: try date("2026-07-18T09:00:00Z"),
                outcomes: outcomes)],
            appUsage: [],
            stats: ScreenMemoryDaySummary(
                trackedSeconds: 4 * 3600,
                appCount: 6,
                activityBlockCount: 12,
                screenshotCount: 30,
                savedMomentCount: 1),
            savedMoments: [],
            priorMeetings: [.init(dayKey: "2026-07-17", title: "Release sync")],
            openActions: ["- [ ] Fix flaky UI test — `98761234`"])
    }


    private actor LanguageRequests {
        struct Entry: Sendable {
            var system: String
            var prompt: String
            var context: [String]
            var localPrefix: LocalPromptPrefix?
        }
        private(set) var entries: [Entry] = []
        var systems: [String] { entries.map(\.system) }
        func record(_ system: String, prompt: String, context: [String], options: TextGenerationOptions) -> Int {
            entries.append(Entry(system: system, prompt: prompt, context: context, localPrefix: options.localPrefix))
            return entries.count
        }
    }

    private struct LanguageEngine: TextEngine {
        let requests: LanguageRequests
        var displayName: String { "daily-language-test" }
        func generate(system: String, prompt: String, context: [String]) async throws -> String { "unused" }
        func generate(system: String, prompt: String, context: [String],
                      schema: [String: Any], options: TextGenerationOptions) async throws -> String {
            if await requests.record(system, prompt: prompt, context: context, options: options) == 1 {
                throw TextEngineError.outputTruncated
            }
            return #"{"narrative":"Проверили выпуск.","attention":[],"repeated_work":[],"suggested_checks":[],"frictions":[],"top_actions":[],"active_projects":[],"work_goals":[],"recurring_patterns":[]}"#
        }
    }

    func testDailyLanguageUsesExplicitNotesBeforeInterfaceAndResolvesSystem() {
        let french = DailySummaryLanguage(notes: .fr, interface: .russian)
        XCTAssertEqual(french.name, "French")
        XCTAssertEqual(french.fallbackLanguage, .french)
        let russian = DailySummaryLanguage(notes: .matchTranscript, interface: .system,
                                          preferredLanguages: ["ru-RU", "en"])
        XCTAssertEqual(russian.name, "Russian")
        XCTAssertEqual(russian.fallbackLanguage, .russian)
        let custom = DailySummaryLanguage(notes: .custom("Klingon"), interface: .russian)
        XCTAssertEqual(custom.name, "Klingon")
        XCTAssertEqual(custom.fallbackLanguage, .russian)
    }

    func testDreamRequestsKeepRussianAfterOutputLimitAndParseTheReply() async throws {
        let requests = LanguageRequests()
        let evidence = try sampleEvidence()
        let root = try temporaryRoot()
        let service = DreamService(
            storageRoot: root,
            makeEngine: { (LanguageEngine(requests: requests), DreamInferenceProvenance(location: .local)) },
            language: DailySummaryLanguage(notes: .ru, interface: .english),
            compileEvidence: { _, _ in evidence })
        let report = try await service.dream(target: DreamScheduler.Target(
            day: evidence.day, dayKey: evidence.dayKey, calendar: calendar))
        XCTAssertEqual(report.narrative, "Проверили выпуск.")
        XCTAssertEqual(DreamStore(root: root).report(forDayKey: evidence.dayKey)?.narrative, "Проверили выпуск.")
        let systems = await requests.systems
        XCTAssertEqual(systems.count, 2)
        XCTAssertTrue(systems.allSatisfy { $0.contains("memory text in Russian.") })
        XCTAssertTrue(systems.allSatisfy { $0.contains("quoted source text unchanged") })
        let entries = await requests.entries
        XCTAssertTrue(entries.allSatisfy { $0.prompt.isEmpty })
        XCTAssertEqual(entries[0].context, entries[1].context)
        XCTAssertTrue(entries[0].context.last?.contains("Conduct the retrospective of \(evidence.dayKey)") == true)
        let prefix = try XCTUnwrap(entries[0].localPrefix)
        XCTAssertEqual(prefix, entries[1].localPrefix)
        XCTAssertEqual(prefix.userBytes, entries[0].context.joined(separator: "\n\n").utf8.count)
    }

    func testDreamRollupDoesNotStampCooldownWhenGenerationFailsOrReturnsEmpty() async throws {
        struct ScriptedRollupEngine: TextEngine {
            var displayName: String { "Rollup test" }
            var result: Result<String, Error>
            func generate(system: String, prompt: String, context: [String]) async throws -> String {
                try result.get()
            }
        }
        let root = try temporaryRoot()
        let now = try date("2026-10-15T03:00:00Z")
        try DreamStore(root: root).save(DreamReport(
            day: "2026-10-06", generatedAt: try date("2026-10-06T22:00:00Z"),
            engineName: "test", narrative: "Shipped the rollup fix."))

        do {
            _ = try await DreamRollupService.run(root: root, now: now, calendar: calendar) {
                ScriptedRollupEngine(result: .failure(TextEngineError.serverUnreachable("http://127.0.0.1", transportCode: nil)))
            }
            XCTFail("expected generation error")
        } catch {}
        XCTAssertNil(DreamRollupService.lastGeneration(root: root))

        let emptyOutcome = try await DreamRollupService.run(root: root, now: now, calendar: calendar) {
            ScriptedRollupEngine(result: .success("   \n  "))
        }
        XCTAssertTrue(emptyOutcome.written.isEmpty)
        XCTAssertNil(DreamRollupService.lastGeneration(root: root))

        let successOutcome = try await DreamRollupService.run(root: root, now: now, calendar: calendar) {
            ScriptedRollupEngine(result: .success("Shipped the rollup fix."))
        }
        XCTAssertEqual(successOutcome.written.map(\.key), ["2026-W41"])
        XCTAssertEqual(DreamRollupService.lastGeneration(root: root), now)
    }

    func testRussianFallbackLocalizesAppTextAndPreservesEvidenceAndIDs() throws {
        let evidence = try sampleEvidence()
        let generatedAt = try date("2026-07-19T04:01:00Z")
        let english = DreamCompiler.fallbackReport(
            from: evidence, generatedAt: generatedAt, reason: .engineUnavailable, note: "No model.")
        let russian = DreamCompiler.fallbackReport(
            from: evidence, generatedAt: generatedAt, reason: .engineUnavailable, note: "No model.",
            language: DailySummaryLanguage(notes: .ru, interface: .english))
        XCTAssertTrue(russian.narrative.contains("Встречи: 1"))
        XCTAssertTrue(russian.narrative.contains("4 ч отслежено"), russian.narrative)
        XCTAssertFalse(russian.narrative.contains("4h"))
        XCTAssertFalse(russian.narrative.contains("No model"))
        XCTAssertEqual(russian.attention, english.attention)
        XCTAssertEqual(russian.topActions, english.topActions)
        XCTAssertTrue(russian.attention.contains("Who owns the release notes? — `abcd1234`"))
        XCTAssertEqual(russian.fallbackReason, .engineUnavailable)
    }


    func testTodayCardProvenanceFollowsTheInterfaceLanguageWhileMarkdownStaysCanonical() throws {
        let evidence = try sampleEvidence()
        let report = DreamCompiler.fallbackReport(
            from: evidence, generatedAt: try date("2026-07-19T04:01:00Z"),
            reason: .engineUnavailable, note: "No model.",
            language: DailySummaryLanguage(notes: .ru, interface: .english))
        XCTAssertEqual(report.provenanceDescription(localized: { AppLanguage.russian.localized($0) }),
                       "Ночью не было доступной модели; эта сводка только по материалам сохранена локально.")
        XCTAssertEqual(report.provenanceDescription,
                       "No model was reachable overnight; this evidence-only brief was saved locally.")
        XCTAssertTrue(report.markdown().contains("_No model was reachable overnight;"))

        var local = report
        local.engineName = "Qwen"
        local.inferenceProvenance = DreamInferenceProvenance(location: .local, origin: nil)
        XCTAssertEqual(local.provenanceDescription(localized: { AppLanguage.russian.localized($0) }),
                       "Dream выполнен моделью Qwen на этом Mac.")
        XCTAssertEqual(local.provenanceDescription, "Dreamed by Qwen on this Mac.")
    }

    func testShouldRunWaitsForHourAndSkipsDreamedDays() throws {
        XCTAssertFalse(DreamScheduler.shouldRun(
            at: try date("2026-07-19T03:59:00Z"), hour: 4,
            hasReportForPreviousDay: false, calendar: calendar))
        XCTAssertTrue(DreamScheduler.shouldRun(
            at: try date("2026-07-19T04:00:00Z"), hour: 4,
            hasReportForPreviousDay: false, calendar: calendar))
        XCTAssertTrue(DreamScheduler.shouldRun(
            at: try date("2026-07-19T09:30:00Z"), hour: 4,
            hasReportForPreviousDay: false, calendar: calendar))
        XCTAssertFalse(DreamScheduler.shouldRun(
            at: try date("2026-07-19T09:30:00Z"), hour: 4,
            hasReportForPreviousDay: true, calendar: calendar))
        XCTAssertFalse(DreamScheduler.shouldRun(
            at: try date("2026-07-19T12:00:00Z"), hour: 99,
            hasReportForPreviousDay: false, calendar: calendar))
    }

    func testPreviousDayCrossesMonthBoundary() throws {
        XCTAssertEqual(
            DreamScheduler.previousDay(of: try date("2026-07-01T10:15:00Z"),
                                       calendar: calendar),
            try date("2026-06-30T00:00:00Z"))
    }

    func testCatchUpLooksBackAtMostSevenDaysFromYesterday() throws {
        let target = try XCTUnwrap(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "2026-07-01",
            through: try date("2026-07-20T00:00:00Z"),
            hasReport: { _ in false },
            calendar: calendar))
        XCTAssertEqual(target.dayKey, "2026-07-14")

        let completed: Set<String> = ["2026-07-14", "2026-07-15"]
        XCTAssertEqual(try XCTUnwrap(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "2026-07-01",
            through: try date("2026-07-20T00:00:00Z"),
            hasReport: { completed.contains($0) },
            calendar: calendar)).dayKey, "2026-07-16")
    }

    func testMissingDayCountCountsOnlyLaterUndreamedDays() throws {
        let completed: Set<String> = ["2026-07-18"]
        XCTAssertEqual(DreamScheduler.missingDayCount(
            after: try date("2026-07-16T00:00:00Z"),
            through: try date("2026-07-20T00:00:00Z"),
            hasReport: { completed.contains($0) },
            calendar: calendar), 3)
        XCTAssertEqual(DreamScheduler.missingDayCount(
            after: try date("2026-07-20T00:00:00Z"),
            through: try date("2026-07-20T00:00:00Z"),
            hasReport: { _ in false },
            calendar: calendar), 0)
    }

    @MainActor
    func testAutomaticCatchUpPublishesActiveDayAndRemainingDays() async throws {
        let current = try date("2026-07-21T04:00:00Z")
        let scheduler = DreamScheduler(calendar: calendar, now: { current })
        let started = expectation(description: "dream started")
        let release = AsyncStream<Void>.makeStream()

        scheduler.configure(
            .init(enabled: true, hour: 4, firstEligibleDayKey: "2026-07-18"),
            hasReport: { $0 == "2026-07-19" },
            canRun: { true },
            dream: { _ in
                started.fulfill()
                for await _ in release.stream { break }
            },
            onError: { XCTFail($0) })

        await fulfillment(of: [started], timeout: 5)
        XCTAssertEqual(scheduler.activeDayKey, "2026-07-18")
        XCTAssertEqual(scheduler.remainingCatchUpDays, 1)
        scheduler.stop()
        release.continuation.finish()
        XCTAssertNil(scheduler.activeDayKey)
        XCTAssertEqual(scheduler.remainingCatchUpDays, 0)
    }

    func testOldestMissingTargetCatchesUpGapAcrossMultipleDays() throws {
        let completed: Set<String> = ["2026-07-15", "2026-07-16", "2026-07-18"]
        let target = try XCTUnwrap(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "2026-07-15",
            through: try date("2026-07-21T00:00:00Z"),
            hasReport: { completed.contains($0) },
            calendar: calendar))

        XCTAssertEqual(target.dayKey, "2026-07-17")
        XCTAssertEqual(target.day, try date("2026-07-17T00:00:00Z"))
        XCTAssertEqual(target.calendar.timeZone, calendar.timeZone)
    }

    func testOldestMissingTargetReturnsNilWhenCatchUpIsComplete() throws {
        let completed: Set<String> = ["2026-07-18", "2026-07-19", "2026-07-20"]
        XCTAssertNil(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "2026-07-18",
            through: try date("2026-07-20T00:00:00Z"),
            hasReport: { completed.contains($0) },
            calendar: calendar))
    }

    func testInvalidBoundaryClampsButFutureOptInBoundaryWaits() throws {
        let yesterday = try date("2026-07-20T00:00:00Z")
        let malformedTarget = try XCTUnwrap(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "not-a-day",
            through: yesterday,
            hasReport: { _ in false },
            calendar: calendar))
        XCTAssertEqual(malformedTarget.dayKey, "2026-07-20")

        XCTAssertNil(DreamScheduler.oldestMissingTarget(
            firstEligibleDayKey: "2026-08-01",
            through: yesterday,
            hasReport: { _ in false },
            calendar: calendar))
    }

    @MainActor
    func testStopCancelsInFlightDream() async throws {
        let current = try date("2026-07-19T04:00:00Z")
        let scheduler = DreamScheduler(calendar: calendar, now: { current })
        let started = expectation(description: "dream started")
        let cancelled = expectation(description: "dream cancelled")
        let reportedError = expectation(description: "cancellation reported as error")
        reportedError.isInverted = true

        scheduler.configure(
            .init(enabled: true, hour: 4, firstEligibleDayKey: "2026-07-18"),
            hasReport: { _ in false },
            canRun: { true },
            dream: { _ in
                started.fulfill()
                do {
                    while true { try await Task.sleep(for: .seconds(60)) }
                } catch is CancellationError {
                    cancelled.fulfill()
                    throw CancellationError()
                }
            },
            onError: { _ in reportedError.fulfill() })

        await fulfillment(of: [started], timeout: 5)
        scheduler.stop()
        await fulfillment(of: [cancelled], timeout: 5)
        await fulfillment(of: [reportedError], timeout: 0.5)
        XCTAssertFalse(scheduler.isDreaming)
    }

    @MainActor
    func testSuccessfulCatchUpDoesNotApplyFailureBackoffToNextDay() async throws {
        let current = try date("2026-07-21T04:00:00Z")
        let scheduler = DreamScheduler(calendar: calendar, now: { current })
        var completed: Set<String> = ["2026-07-20"]
        var dreamed: [String] = []
        let first = expectation(description: "first missing day dreamed")
        let second = expectation(description: "second missing day dreamed")

        scheduler.configure(
            .init(enabled: true, hour: 4, firstEligibleDayKey: "2026-07-18"),
            hasReport: { completed.contains($0) },
            canRun: { true },
            dream: { target in
                XCTAssertTrue(target.isAutomatic)
                dreamed.append(target.dayKey)
                completed.insert(target.dayKey)
                if dreamed.count == 1 { first.fulfill() }
                if dreamed.count == 2 { second.fulfill() }
            },
            onError: { XCTFail($0) })

        await fulfillment(of: [first], timeout: 5)
        while scheduler.isDreaming { await Task.yield() }
        scheduler.tick()
        await fulfillment(of: [second], timeout: 5)
        XCTAssertEqual(dreamed, ["2026-07-18", "2026-07-19"])
        scheduler.stop()
    }

    @MainActor
    func testCaughtUpSchedulerDoesNotRescanHistoryEveryMinute() throws {
        let current = try date("2026-07-21T04:00:00Z")
        let scheduler = DreamScheduler(calendar: calendar, now: { current })
        var reportChecks = 0

        scheduler.configure(
            .init(enabled: true, hour: 4, firstEligibleDayKey: "2026-07-18"),
            hasReport: { _ in
                reportChecks += 1
                return true
            },
            canRun: { true },
            dream: { _ in XCTFail("All days are already complete") },
            onError: { XCTFail($0) })

        XCTAssertEqual(reportChecks, 3)
        scheduler.tick()
        XCTAssertEqual(reportChecks, 3)
        scheduler.stop()
    }

    @MainActor
    func testManualDreamRunsWhenAutomationIsDisabledAndBypassesScheduleGates() async throws {
        let current = try date("2026-07-19T12:00:00Z")
        let scheduler = DreamScheduler(calendar: calendar, now: { current })
        let started = expectation(description: "manual dream started")
        var dreamedDayKey: String?

        scheduler.configure(
            .init(enabled: false, hour: 23, firstEligibleDayKey: ""),
            hasReport: { _ in true },
            canRun: { false },
            dream: { target in
                XCTAssertFalse(target.isAutomatic)
                dreamedDayKey = target.dayKey
                started.fulfill()
            },
            onError: { XCTFail($0) })

        scheduler.dreamNow()

        await fulfillment(of: [started], timeout: 5)
        while scheduler.isDreaming { await Task.yield() }
        XCTAssertEqual(dreamedDayKey, "2026-07-18")
        scheduler.stop()
    }

    func testDreamingActivationBoundaryDefaultsAndRoundTrips() throws {
        let defaults = AppSettings()
        XCTAssertTrue(defaults.dreamingEnabled)
        XCTAssertNil(defaults.dreamingFirstEligibleDayKey)

        var settings = AppSettings()
        settings.dreamingEnabled = true
        settings.dreamingFirstEligibleDayKey = "2026-07-18"
        let decoded = try JSONDecoder().decode(
            AppSettings.self,
            from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded.dreamingFirstEligibleDayKey, "2026-07-18")

        let legacy = try JSONDecoder().decode(
            AppSettings.self,
            from: Data(#"{"autoTranscribe":false}"#.utf8))
        XCTAssertTrue(legacy.dreamingEnabled)
        XCTAssertNil(legacy.dreamingFirstEligibleDayKey)
    }

    func testStoreRoundTripPermissionsAndLatest() throws {
        let root = try temporaryRoot()
        let store = DreamStore(root: root)
        let report = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A focused day.",
            attention: ["CI is red — `abcd1234`"],
            topActions: ["Fix CI first"])
        XCTAssertFalse(store.hasReport(forDayKey: "2026-07-18"))
        try store.save(report)
        XCTAssertTrue(store.hasReport(forDayKey: "2026-07-18"))
        XCTAssertEqual(store.report(forDayKey: "2026-07-18"), report)

        let attributes = try FileManager.default.attributesOfItem(
            atPath: store.reportJSONURL(forDayKey: "2026-07-18").path)
        let permissions = (attributes[.posixPermissions] as? NSNumber)?.intValue ?? 0
        XCTAssertEqual(permissions & 0o777, 0o600)

        var newer = report
        newer.day = "2026-07-19"
        try store.save(newer)
        XCTAssertEqual(store.latestReport()?.day, "2026-07-19")

        let memory = DreamMemory(
            updatedAt: try date("2026-07-19T04:01:00Z"),
            lastDreamDay: "2026-07-18",
            activeProjects: [.init(name: "Atlas", status: "in review",
                                   lastActiveDay: "2026-07-18", evidence: ["`abcd1234`"])])
        XCTAssertNil(try store.loadMemory())
        try store.save(memory)
        XCTAssertEqual(try store.loadMemory(), memory)

        let markdown = try String(
            contentsOf: store.dreamsDirectory.appendingPathComponent("2026-07-18.md"),
            encoding: .utf8)
        XCTAssertTrue(markdown.hasPrefix(DreamStore.generatedMarker))
        XCTAssertTrue(markdown.contains("Morning brief — 2026-07-18"))
    }

    func testCombinedSaveWritesReportMarkerOnlyAfterMemorySucceeds() throws {
        let root = try temporaryRoot()
        let store = DreamStore(root: root)
        let report = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A focused day.")
        let memory = DreamMemory(updatedAt: try date("2026-07-19T04:01:00Z"))

        try Data("blocked".utf8).write(to: store.memoryDirectory)
        XCTAssertThrowsError(try store.save(report: report, memory: memory))
        XCTAssertFalse(store.hasReport(forDayKey: report.day))
    }

    func testCorruptOrUnsupportedMemoryIsNeverTreatedAsAbsent() throws {
        let store = DreamStore(root: try temporaryRoot())
        try FileManager.default.createDirectory(
            at: store.memoryDirectory,
            withIntermediateDirectories: true)
        let memoryURL = store.memoryDirectory.appendingPathComponent(
            "\(DreamStore.memoryFileName).json")
        let corrupt = Data(#"{"version":1,"activeProjects":"broken"}"#.utf8)
        try corrupt.write(to: memoryURL)

        XCTAssertThrowsError(try store.loadMemory()) { error in
            guard let storeError = error as? DreamStoreError,
                  case .invalidJSON = storeError else {
                return XCTFail("Expected invalidJSON, got \(error)")
            }
        }
        XCTAssertEqual(try Data(contentsOf: memoryURL), corrupt)

        var future = DreamMemory(updatedAt: try date("2026-07-19T04:01:00Z"))
        future.version = DreamMemory.currentVersion + 1
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        try encoder.encode(future).write(to: memoryURL)
        XCTAssertThrowsError(try store.loadMemory()) { error in
            guard let storeError = error as? DreamStoreError,
                  case .unsupportedMemoryVersion = storeError else {
                return XCTFail("Expected unsupportedMemoryVersion, got \(error)")
            }
        }
    }

    func testMalformedOrDayMismatchedReportIsNotACompletionMarker() throws {
        let store = DreamStore(root: try temporaryRoot())
        let report = DreamReport(
            day: "2026-07-17",
            generatedAt: try date("2026-07-18T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A focused day.")
        try store.save(report)

        let mismatchedKey = "2026-07-18"
        try Data(contentsOf: store.reportJSONURL(forDayKey: report.day))
            .write(to: store.reportJSONURL(forDayKey: mismatchedKey))
        XCTAssertFalse(store.hasReport(forDayKey: mismatchedKey))

        let malformedKey = "2026-07-19"
        try Data("{not json".utf8).write(
            to: store.reportJSONURL(forDayKey: malformedKey))
        XCTAssertFalse(store.hasReport(forDayKey: malformedKey))
        XCTAssertEqual(store.latestReport()?.day, report.day)
    }

    func testInvalidatingReportRemovesDurableMarkerAndRendering() throws {
        let store = DreamStore(root: try temporaryRoot())
        let report = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "Before recovered processing finished.")
        try store.save(report)

        try store.invalidateReport(forDayKey: report.day)

        XCTAssertFalse(store.hasReport(forDayKey: report.day))
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: store.dreamsDirectory.appendingPathComponent("\(report.day).md").path))
    }

    func testDreamServiceUsesScheduledCalendarThroughPersistence() async throws {
        let root = try temporaryRoot()
        var targetCalendar = Calendar(identifier: .gregorian)
        targetCalendar.timeZone = TimeZone(secondsFromGMT: 14 * 3_600)!
        let target = DreamScheduler.target(
            for: try date("2026-07-18T12:00:00Z"),
            calendar: targetCalendar)
        let ambientKey = DreamDay.key(for: target.day, calendar: calendar)
        XCTAssertNotEqual(ambientKey, target.dayKey)
        let journalDirectory = root.appendingPathComponent("journal", isDirectory: true)
        try FileManager.default.createDirectory(
            at: journalDirectory,
            withIntermediateDirectories: true)
        try Data("correct target digest".utf8).write(
            to: journalDirectory.appendingPathComponent("\(target.dayKey).md"))
        try Data("wrong adjacent digest".utf8).write(
            to: journalDirectory.appendingPathComponent("\(ambientKey).md"))
        let snapshot = try FileDailyEvidenceSource(root: root, calendar: target.calendar)
            .snapshot(for: target.day)
        try DayDigestGenerationMetadataStore.record(
            quality: .complete, evidenceLatestAt: snapshot.latestEvidenceAt,
            evidenceSignature: snapshot.digestEvidence(calendar: target.calendar).contentSignature,
            for: journalDirectory.appendingPathComponent("\(target.dayKey).md"))

        let evidence = try DreamCompiler.compile(
            day: target.day,
            storageRoot: root,
            calendar: target.calendar)
        XCTAssertEqual(evidence.digest, "correct target digest")
        XCTAssertEqual(
            DreamPrompts.context(evidence: evidence, memory: DreamMemory(updatedAt: Date())).first,
            "Analyzed local day: \(target.dayKey)")

        let generatedAt = try date("2026-07-19T04:01:00Z")
        let service = DreamService(
            storageRoot: root,
            makeEngine: { throw TextEngineError.unavailable("Test backend offline") },
            now: { generatedAt })

        let report = try await service.dream(target: target)

        XCTAssertEqual(report.day, target.dayKey)
        XCTAssertTrue(DreamStore(root: root).hasReport(forDayKey: target.dayKey))
    }

    func testDreamServiceRefusesToOverwriteCorruptMemory() async throws {
        let root = try temporaryRoot()
        let store = DreamStore(root: root)
        try FileManager.default.createDirectory(
            at: store.memoryDirectory,
            withIntermediateDirectories: true)
        let memoryURL = store.memoryDirectory.appendingPathComponent(
            "\(DreamStore.memoryFileName).json")
        let corrupt = Data(#"{"version":1,"workGoals":"broken"}"#.utf8)
        try corrupt.write(to: memoryURL)
        let target = DreamScheduler.target(
            for: try date("2026-07-18T12:00:00Z"),
            calendar: calendar)
        let service = DreamService(
            storageRoot: root,
            makeEngine: {
                XCTFail("The engine must not run when durable memory is corrupt")
                throw TextEngineError.unavailable("unused")
            })

        do {
            _ = try await service.dream(target: target)
            XCTFail("Expected corrupt memory to abort the dream")
        } catch let error as DreamStoreError {
            guard case .invalidJSON = error else {
                return XCTFail("Expected invalidJSON, got \(error)")
            }
        }

        XCTAssertEqual(try Data(contentsOf: memoryURL), corrupt)
        XCTAssertFalse(store.hasReport(forDayKey: target.dayKey))
    }

    func testHistoricalReportRepairNeverRegressesNewerMemory() async throws {
        let root = try temporaryRoot()
        let store = DreamStore(root: root)
        let newerMemory = DreamMemory(
            updatedAt: try date("2026-07-19T04:01:00Z"),
            lastDreamDay: "2026-07-18",
            activeProjects: [.init(
                name: "Atlas",
                status: "released",
                lastActiveDay: "2026-07-18",
                evidence: ["release verified"])],
            workGoals: [.init(
                text: "Ship 0.5",
                horizon: "done",
                lastReinforcedDay: "2026-07-18")],
            recurringPatterns: ["Protect the current state"])
        try store.save(newerMemory)
        let historicalTarget = DreamScheduler.target(
            for: try date("2026-07-17T12:00:00Z"),
            calendar: calendar)
        let regeneratedAt = try date("2026-07-20T04:01:00Z")
        let service = DreamService(
            storageRoot: root,
            makeEngine: { throw TextEngineError.unavailable("Test backend offline") },
            now: { regeneratedAt })

        _ = try await service.dream(target: historicalTarget)

        XCTAssertTrue(store.hasReport(forDayKey: historicalTarget.dayKey))
        XCTAssertEqual(try store.loadMemory(), newerMemory)
    }

    func testTodayDreamSelectionUsesCurrentDateWhenViewCrossedMidnight() throws {
        let store = DreamStore(root: try temporaryRoot())
        let latest = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "Yesterday's report.")

        let selected = TodayDreamSelection.report(
            referenceDate: try date("2026-07-19T04:02:00Z"),
            latest: latest,
            store: store,
            calendar: calendar)
        XCTAssertEqual(selected, latest)
    }

    func testDreamPromptRequestsHumanMorningBriefCopy() {
        XCTAssertTrue(DreamPrompts.system.contains("never write \"yesterday\", \"today\", or a raw ISO date"))
        XCTAssertFalse(DreamPrompts.system.contains("Mac"))
        XCTAssertTrue(DreamPrompts.system.contains("never say \"the user\""))
        XCTAssertTrue(DreamPrompts.system.contains("never invent generic productivity advice"))
    }

    func testProjectFreshnessFollowsTheDaysEvidenceNotItsWording() throws {
        let existing = DreamMemory(
            updatedAt: try date("2026-10-01T04:00:00Z"),
            lastDreamDay: "2026-09-30",
            activeProjects: [
                .init(name: "Atlas", status: "in review", lastActiveDay: "2026-08-31", evidence: ["PR open"]),
                .init(name: "Dormant", status: "paused", lastActiveDay: "2026-08-31", evidence: []),
            ])
        let update = DreamMemoryUpdate(activeProjects: [
            .init(name: "Atlas", status: "in review", evidence: ["PR open"], activeToday: true),
            .init(name: "Dormant", status: "paused for now", evidence: [], activeToday: false),
            .init(name: "Echo", status: "mentioned last week", evidence: [], activeToday: false),
        ])

        let merged = existing.merging(update, dreamDay: "2026-10-02",
                                      at: try date("2026-10-03T04:00:00Z"), calendar: calendar)

        let atlas = try XCTUnwrap(merged.activeProjects.first { $0.name == "Atlas" })
        XCTAssertEqual(atlas.lastActiveDay, "2026-10-02", "an active project repeated verbatim stays fresh")
        XCTAssertFalse(merged.activeProjects.contains { $0.name == "Dormant" },
                       "rewording alone is not activity, so 32 idle days age it out")
        XCTAssertFalse(merged.activeProjects.contains { $0.name == "Echo" },
                       "a project with no work today is not inserted")
    }

    func testParseReadsProjectActivityAndToleratesItsAbsence() throws {
        let output = """
        {"narrative": "Release day.", "attention": [], "repeated_work": [], "suggested_checks": [],
         "frictions": [], "top_actions": [],
         "active_projects": [{"name": "Atlas", "status": "in review", "active_today": true, "evidence": ["PR"]},
                             {"name": "Older", "status": "paused", "evidence": ["notes"]}],
         "work_goals": [], "recurring_patterns": []}
        """
        let synthesis = try XCTUnwrap(DreamPrompts.parse(output))
        XCTAssertEqual(synthesis.memory.activeProjects.map(\.activeToday), [true, nil])
        XCTAssertTrue(DreamPrompts.system.contains("Every active project must include active_today"))
    }

    func testParseToleratesFencedJSONAndAppliesCaps() throws {
        let output = """
        Sure! Here is the retrospective:
        ```json
        {"narrative": "Busy release day.",
         "attention": ["CI red on lokalbot — `abcd1234`"],
         "repeated_work": [], "suggested_checks": [], "frictions": [],
         "top_actions": ["Fix CI", "Merge the PR", "Draft notes", "Extra item"],
         "active_projects": [{"name": "Atlas", "status": "in review",
                              "evidence": ["`abcd1234`", "e2", "e3", "e4", "e5"]}],
         "work_goals": [{"text": "Ship 0.5", "horizon": "next week",
                          "reinforced_today": true}],
         "recurring_patterns": ["Mornings go to review"]}
        ```
        """
        let synthesis = try XCTUnwrap(DreamPrompts.parse(output))
        XCTAssertEqual(synthesis.narrative, "Busy release day.")
        XCTAssertEqual(synthesis.attention, ["CI red on lokalbot — `abcd1234`"])
        XCTAssertEqual(synthesis.topActions.count, DreamPrompts.maxTopActions)
        XCTAssertEqual(synthesis.memory.activeProjects.first?.name, "Atlas")
        XCTAssertEqual(synthesis.memory.activeProjects.first?.evidence.count,
                       DreamMemory.maxEvidencePerProject)
        XCTAssertEqual(synthesis.memory.workGoals,
                       [.init(text: "Ship 0.5", horizon: "next week",
                              reinforcedToday: true)])
    }

    func testParseRejectsUnusableOutput() {
        XCTAssertNil(DreamPrompts.parse("I could not find anything to analyze."))
        XCTAssertNil(DreamPrompts.parse("""
        {"narrative": "", "attention": [], "repeated_work": [], "suggested_checks": [],
         "frictions": [], "top_actions": [], "active_projects": [], "work_goals": [],
         "recurring_patterns": []}
        """))
    }

    func testParseRejectsPartialMistypedOrSemanticallyEmptyPayloads() {
        XCTAssertNil(DreamPrompts.parse("""
        {"narrative": "A focused day.", "attention": [], "repeated_work": [],
         "suggested_checks": [], "frictions": [], "top_actions": [],
         "active_projects": [], "work_goals": []}
        """))
        XCTAssertNil(DreamPrompts.parse("""
        {"narrative": "A focused day.", "attention": [], "repeated_work": [],
         "suggested_checks": [], "frictions": [], "top_actions": "none",
         "active_projects": [], "work_goals": [], "recurring_patterns": []}
        """))
        XCTAssertNil(DreamPrompts.parse("""
        {"narrative": "A focused day.", "attention": [], "repeated_work": [],
         "suggested_checks": [], "frictions": [], "top_actions": [],
         "active_projects": [{"name": "Atlas", "status": "   ", "evidence": []}],
         "work_goals": [], "recurring_patterns": []}
        """))
        XCTAssertNil(DreamPrompts.parse("""
        {"narrative": "A focused day.", "attention": [], "repeated_work": [],
         "suggested_checks": [], "frictions": [], "top_actions": [],
         "active_projects": [],
         "work_goals": [{"text": "Ship 0.5", "horizon": "Q3"}],
         "recurring_patterns": []}
        """))
    }

    func testStrictSchemaClosesEveryObjectShape() throws {
        let schema = DreamPrompts.schema
        XCTAssertEqual(schema["additionalProperties"] as? Bool, false)
        let properties = try XCTUnwrap(schema["properties"] as? [String: Any])

        for key in ["active_projects", "work_goals"] {
            let arraySchema = try XCTUnwrap(properties[key] as? [String: Any])
            let itemSchema = try XCTUnwrap(arraySchema["items"] as? [String: Any])
            XCTAssertEqual(itemSchema["additionalProperties"] as? Bool, false, key)
        }
    }

    func testInferenceProvenanceDistinguishesLocalAndApprovedRemoteBackends() {
        var local = AppSettings()
        local.summarizerBackend = .builtIn
        XCTAssertEqual(
            DreamInferenceProvenance(settings: local),
            .init(location: .local))

        var remote = AppSettings()
        remote.summarizerBackend = .openAICompatible
        remote.openAIBaseURL = "https://inference.example.com/v1"
        remote.approvedRemoteInferenceOrigins = ["https://inference.example.com"]
        XCTAssertEqual(
            DreamInferenceProvenance(settings: remote),
            .init(location: .remote, origin: "https://inference.example.com"))
    }

    func testReportProvenanceExplainsRemoteAndUnparseableGeneration() throws {
        let generatedAt = try date("2026-07-19T04:01:00Z")
        let remote = DreamReport(
            day: "2026-07-18",
            generatedAt: generatedAt,
            engineName: "OpenAI-compatible — test",
            inferenceProvenance: .init(
                location: .remote,
                origin: "https://inference.example.com"),
            narrative: "A focused day.")
        XCTAssertTrue(remote.provenanceDescription.contains("approved remote inference"))
        XCTAssertTrue(remote.provenanceDescription.contains("https://inference.example.com"))
        XCTAssertFalse(remote.provenanceDescription.contains("Nothing left this Mac"))

        let fallback = DreamReport(
            day: "2026-07-18",
            generatedAt: generatedAt,
            engineName: nil,
            fallbackReason: .unparseableResponse,
            narrative: "Evidence only.")
        XCTAssertTrue(fallback.provenanceDescription.contains("response could not be read"))
        XCTAssertFalse(fallback.provenanceDescription.contains("No model was reachable"))
    }

    func testFallbackReportIsEvidenceOnlyAndDeterministic() throws {
        let evidence = try sampleEvidence()
        let generatedAt = try date("2026-07-19T04:01:00Z")
        let report = DreamCompiler.fallbackReport(
            from: evidence, generatedAt: generatedAt,
            reason: .engineUnavailable, note: "No model.")
        XCTAssertNil(report.engineName)
        XCTAssertTrue(report.isFallback)
        XCTAssertEqual(report.fallbackReason, .engineUnavailable)
        XCTAssertEqual(report.day, "2026-07-18")
        XCTAssertTrue(report.narrative.contains("1 recorded meeting"))
        XCTAssertTrue(report.narrative.contains("4h 0m"))
        XCTAssertEqual(report.attention,
                       ["Who owns the release notes? — `abcd1234`"])
        XCTAssertEqual(report.topActions.count, 1)
        XCTAssertTrue(try XCTUnwrap(report.topActions.first)
            .contains("Send the launch checklist"))
        XCTAssertFalse(try XCTUnwrap(report.topActions.first)
            .contains("completion not tracked"))
        XCTAssertTrue(report.repeatedWork.isEmpty)
        XCTAssertTrue(report.suggestedChecks.isEmpty)
        XCTAssertTrue(report.frictions.isEmpty)
        XCTAssertEqual(
            report,
            DreamCompiler.fallbackReport(from: evidence, generatedAt: generatedAt,
                                         reason: .engineUnavailable, note: "No model."))
    }

    func testFallbackDoesNotPromoteAnotherOwnersAction() throws {
        var evidence = try sampleEvidence()
        evidence.meetings[0].outcomes.actionItems = [
            .init(text: "Review the appcast", owner: "Ana"),
        ]
        evidence.openActions = ["- [ ] Review the appcast (owner: Ana) — `abcd1234`"]

        let report = DreamCompiler.fallbackReport(
            from: evidence,
            generatedAt: try date("2026-07-19T04:01:00Z"),
            reason: .engineUnavailable,
            note: "No model.")
        XCTAssertTrue(report.topActions.isEmpty)
    }

    func testEvidencePackCitesMeetingsAndKeepsWindowLabeled() throws {
        let pack = DreamCompiler.evidencePack(try sampleEvidence())
        XCTAssertTrue(pack.contains("Release sync (`abcd1234`, 42 min)"))
        XCTAssertTrue(pack.contains("decision: Ship 0.5 next week"))
        XCTAssertTrue(pack.contains("comparison window only"))
        XCTAssertTrue(pack.contains("using saved corrections and status"))
        XCTAssertLessThanOrEqual(pack.count, DreamCompiler.evidenceCharacterLimit)
    }

    func testEvidencePackKeepsLaterSectionsWhenTheJournalLogIsHuge() throws {
        var evidence = try sampleEvidence()
        var log: [String] = []
        for index in 0..<4_000 {
            log.append("- 09:\(String(format: "%02d", index % 60)) Safari — research page \(index)")
        }
        evidence.digest = "## Day summary\n\n- Shipped the release notes.\n\n## Time allocation\n\n- Xcode: 3h\n\n"
            + "## Full activity log\n\n" + log.joined(separator: "\n")
        let pack = DreamCompiler.evidencePack(evidence)
        XCTAssertTrue(pack.contains("Shipped the release notes."))
        XCTAssertTrue(pack.contains("Xcode: 3h"))
        XCTAssertTrue(pack.contains("…(activity log truncated)"))
        XCTAssertTrue(pack.contains("comparison window only"))
        XCTAssertTrue(pack.contains("using saved corrections and status"))
        XCTAssertLessThanOrEqual(pack.count, DreamCompiler.evidenceCharacterLimit)
        XCTAssertEqual(DreamCompiler.digestForDream(try XCTUnwrap(evidence.digest)).count,
                       DreamCompiler.digestCharacterLimit)
        XCTAssertEqual(DreamCompiler.digestForDream("## Day summary\n\n- Short day."), "## Day summary\n\n- Short day.")
    }

    func testMemoryMergeInsertsUpdatesPrunesAndKeepsUnchangedStamps() throws {
        let existing = DreamMemory(
            updatedAt: try date("2026-07-18T04:00:00Z"),
            lastDreamDay: "2026-07-17",
            activeProjects: [
                .init(name: "Atlas", status: "waiting on review",
                      lastActiveDay: "2026-07-17", evidence: ["PR open"]),
                .init(name: "Steady", status: "background refactor",
                      lastActiveDay: "2026-07-16", evidence: []),
                .init(name: "Dusty", status: "paused",
                      lastActiveDay: "2026-05-01", evidence: []),
            ],
            workGoals: [.init(text: "Ship 0.5", horizon: "Q3",
                              lastReinforcedDay: "2026-07-10")],
            recurringPatterns: ["Mornings go to email"])
        let update = DreamMemoryUpdate(
            activeProjects: [
                .init(name: "atlas", status: "merged, awaiting release",
                      evidence: ["`abcd1234`"]),
                .init(name: "Steady", status: "background refactor", evidence: []),
                .init(name: "Beacon", status: "kickoff scheduled", evidence: []),
            ],
            workGoals: [.init(text: "ship 0.5", horizon: "next week",
                              reinforcedToday: true)],
            recurringPatterns: ["Deep work lands after 15:00"])

        let merged = existing.merging(update, dreamDay: "2026-07-18",
                                      at: try date("2026-07-19T04:01:00Z"),
                                      calendar: calendar)

        XCTAssertEqual(merged.lastDreamDay, "2026-07-18")
        let names = merged.activeProjects.map(\.name)
        XCTAssertTrue(names.contains("Atlas"))
        XCTAssertTrue(names.contains("Beacon"))
        XCTAssertTrue(names.contains("Steady"))
        XCTAssertFalse(names.contains("Dusty"))

        let atlas = try XCTUnwrap(merged.activeProjects.first { $0.name == "Atlas" })
        XCTAssertEqual(atlas.status, "merged, awaiting release")
        XCTAssertEqual(atlas.lastActiveDay, "2026-07-18")
        let steady = try XCTUnwrap(merged.activeProjects.first { $0.name == "Steady" })
        XCTAssertEqual(steady.lastActiveDay, "2026-07-16")

        XCTAssertEqual(merged.workGoals.count, 1)
        XCTAssertEqual(merged.workGoals.first?.lastReinforcedDay, "2026-07-18")
        XCTAssertEqual(merged.workGoals.first?.horizon, "next week")
        XCTAssertEqual(merged.recurringPatterns, ["Deep work lands after 15:00"])

        let cleared = merged.merging(DreamMemoryUpdate(), dreamDay: "2026-07-19",
                                     at: try date("2026-07-20T04:01:00Z"),
                                     calendar: calendar)
        XCTAssertTrue(cleared.recurringPatterns.isEmpty)
    }

    func testUnreinforcedGoalEchoDoesNotRefreshOrInsertAndStillAgesOut() throws {
        let existing = DreamMemory(
            updatedAt: try date("2026-07-17T04:00:00Z"),
            workGoals: [
                .init(text: "Ship 0.5", horizon: "Q3",
                      lastReinforcedDay: "2026-07-10"),
                .init(text: "Retire legacy API", horizon: "someday",
                      lastReinforcedDay: "2026-05-01"),
            ])
        let update = DreamMemoryUpdate(workGoals: [
            .init(text: "Ship 0.5", horizon: "next week", reinforcedToday: false),
            .init(text: "Retire legacy API", horizon: "someday", reinforcedToday: false),
            .init(text: "Invented carry-forward", horizon: "unknown", reinforcedToday: false),
        ])

        let merged = existing.merging(
            update,
            dreamDay: "2026-07-18",
            at: try date("2026-07-19T04:01:00Z"),
            calendar: calendar)

        XCTAssertEqual(merged.workGoals.map(\.text), ["Ship 0.5"])
        XCTAssertEqual(merged.workGoals.first?.horizon, "Q3")
        XCTAssertEqual(merged.workGoals.first?.lastReinforcedDay, "2026-07-10")
    }

    func testSubstantivelyEmptyDayIsDetected() throws {
        var evidence = try sampleEvidence()
        XCTAssertFalse(evidence.isSubstantivelyEmpty)

        evidence.meetings = []
        evidence.digest = nil
        evidence.savedMoments = []
        evidence.stats = ScreenMemoryDaySummary(
            trackedSeconds: 0, appCount: 0, activityBlockCount: 0,
            screenshotCount: 0, savedMomentCount: 0)
        XCTAssertTrue(evidence.isSubstantivelyEmpty)

        evidence.stats = ScreenMemoryDaySummary(
            trackedSeconds: 200, appCount: 1, activityBlockCount: 1,
            screenshotCount: 2, savedMomentCount: 0)
        XCTAssertTrue(evidence.isSubstantivelyEmpty)

        evidence.stats = ScreenMemoryDaySummary(
            trackedSeconds: 3_600, appCount: 4, activityBlockCount: 6,
            screenshotCount: 20, savedMomentCount: 0)
        XCTAssertFalse(evidence.isSubstantivelyEmpty)
        evidence.stats = ScreenMemoryDaySummary(
            trackedSeconds: 0, appCount: 0, activityBlockCount: 0,
            screenshotCount: 0, savedMomentCount: 0)
        evidence.digest = "## What I worked on"
        XCTAssertFalse(evidence.isSubstantivelyEmpty)
        evidence.digest = nil
        XCTAssertFalse(evidence.priorMeetings.isEmpty)
        XCTAssertFalse(evidence.openActions.isEmpty)
        XCTAssertTrue(evidence.isSubstantivelyEmpty)
    }

    func testDreamServiceSkipsEngineForEmptyDayAndWritesDurableStub() async throws {
        let root = try temporaryRoot()
        let target = DreamScheduler.target(
            for: try date("2026-07-18T12:00:00Z"),
            calendar: calendar)
        let generatedAt = try date("2026-07-19T04:01:00Z")
        let service = DreamService(
            storageRoot: root,
            makeEngine: {
                XCTFail("The engine must not run for a substantively empty day")
                throw TextEngineError.unavailable("unused")
            },
            now: { generatedAt })

        let report = try await service.dream(target: target)

        XCTAssertTrue(report.isFallback)
        XCTAssertEqual(report.fallbackReason, .emptyDay)
        let store = DreamStore(root: root)
        XCTAssertTrue(store.hasReport(forDayKey: target.dayKey))
        XCTAssertEqual(try store.loadMemory()?.lastDreamDay, target.dayKey)
    }

    func testTodaySelectionFallsBackToLatestSubstantiveReportWithinFiveDays() throws {
        let store = DreamStore(root: try temporaryRoot())
        let substantive = DreamReport(
            day: "2026-07-16",
            generatedAt: try date("2026-07-17T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A real working day.")
        try store.save(substantive)
        let emptyStub = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: nil,
            fallbackReason: .emptyDay,
            narrative: "Nothing was recorded.")
        try store.save(emptyStub)

        let selected = TodayDreamSelection.report(
            referenceDate: try date("2026-07-19T08:00:00Z"),
            latest: nil,
            store: store,
            calendar: calendar)
        XCTAssertEqual(selected?.day, "2026-07-16")

        XCTAssertNil(TodayDreamSelection.report(
            referenceDate: try date("2026-07-25T08:00:00Z"),
            latest: nil,
            store: store,
            calendar: calendar))
    }

    func testTodaySelectionMarksReportsFromEarlierDays() throws {
        let report = DreamReport(
            day: "2026-07-16",
            generatedAt: try date("2026-07-17T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A real working day.")
        XCTAssertTrue(TodayDreamSelection.isCurrent(
            report,
            referenceDate: try date("2026-07-17T08:00:00Z"),
            calendar: calendar))
        XCTAssertFalse(TodayDreamSelection.isCurrent(
            report,
            referenceDate: try date("2026-07-19T08:00:00Z"),
            calendar: calendar))
    }

    func testTodayRetryIsLimitedToCurrentModelFailureFallbacks() throws {
        let referenceDate = try date("2026-07-19T08:00:00Z")
        var report = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: nil,
            fallbackReason: .engineUnavailable,
            narrative: "Evidence only.")

        XCTAssertTrue(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))
        report.fallbackReason = .unparseableResponse
        XCTAssertTrue(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))
        report.fallbackReason = nil
        XCTAssertTrue(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))

        report.fallbackReason = .emptyDay
        XCTAssertFalse(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))
        report.fallbackReason = .engineUnavailable
        report.engineName = "Built-in — Test"
        XCTAssertFalse(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))
        report.engineName = nil
        report.day = "2026-07-17"
        XCTAssertFalse(TodayDreamSelection.isRetryableFailure(
            report, referenceDate: referenceDate, calendar: calendar))
    }

    func testPrioritiesHeadingFramesStaleBriefsByTheirDay() throws {
        let report = DreamReport(
            day: "2026-07-16",
            generatedAt: try date("2026-07-17T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A real working day.",
            topActions: ["Fix CI first"])

        XCTAssertEqual(
            TodayDreamSelection.prioritiesHeading(
                for: report,
                referenceDate: try date("2026-07-17T08:00:00Z"),
                calendar: calendar),
            "Priorities for today")

        let staleHeading = TodayDreamSelection.prioritiesHeading(
            for: report,
            referenceDate: try date("2026-07-19T08:00:00Z"),
            calendar: calendar)
        XCTAssertNotEqual(staleHeading, "Priorities for today")
        let day = try XCTUnwrap(DreamDay.date(fromKey: report.day))
        XCTAssertEqual(
            staleHeading,
            "Priorities from \(day.formatted(.dateTime.weekday(.wide)))")

        XCTAssertEqual(
            TodayDreamSelection.prioritiesHeading(
                for: report,
                referenceDate: try date("2026-08-01T08:00:00Z"),
                calendar: calendar),
            "Priorities from \(day.formatted(date: .abbreviated, time: .omitted))")
    }

    func testPrioritiesSourceIsTodayOnlyForYesterdaysBrief() throws {
        let report = DreamReport(
            day: "2026-07-16",
            generatedAt: try date("2026-07-17T04:01:00Z"),
            engineName: "Built-in — Test",
            inferenceProvenance: .init(location: .local),
            narrative: "A real working day.",
            topActions: ["Fix CI first"])
        let day = try XCTUnwrap(DreamDay.date(fromKey: report.day))
        func source(_ reference: String, _ report: DreamReport) throws -> TodayDreamSelection.PrioritiesSource {
            TodayDreamSelection.prioritiesSource(for: report, referenceDate: try date(reference), calendar: calendar)
        }
        XCTAssertEqual(try source("2026-07-17T08:00:00Z", report), .today)
        XCTAssertEqual(try source("2026-07-19T08:00:00Z", report),
                       .day(day.formatted(.dateTime.weekday(.wide))))
        XCTAssertEqual(try source("2026-08-01T08:00:00Z", report),
                       .day(day.formatted(date: .abbreviated, time: .omitted)))
        var unreadable = report
        unreadable.day = "not-a-day"
        XCTAssertEqual(try source("2026-07-17T08:00:00Z", unreadable), .previousWorkday)
    }

    func testEmptyDayProvenanceSaysNoModelRan() throws {
        let stub = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: nil,
            fallbackReason: .emptyDay,
            narrative: "Nothing was recorded.")
        XCTAssertTrue(stub.isFallback)
        XCTAssertTrue(stub.provenanceDescription.contains("no model ran"))
        XCTAssertFalse(stub.provenanceDescription.contains("No model was reachable"))
    }

    func testExpiredGoalIsRemovedAndNeverInserted() throws {
        let existing = DreamMemory(
            updatedAt: try date("2026-07-18T04:00:00Z"),
            workGoals: [
                .init(text: "Ship 0.5", horizon: "next week",
                      lastReinforcedDay: "2026-07-17"),
                .init(text: "Keep inbox at zero", horizon: "ongoing",
                      lastReinforcedDay: "2026-07-17"),
            ])
        let update = DreamMemoryUpdate(workGoals: [
            .init(text: "ship 0.5", horizon: "done",
                  reinforcedToday: true, expired: true),
            .init(text: "Never existed", horizon: "unknown",
                  reinforcedToday: true, expired: true),
        ])

        let merged = existing.merging(update, dreamDay: "2026-07-18",
                                      at: try date("2026-07-19T04:01:00Z"),
                                      calendar: calendar)

        XCTAssertEqual(merged.workGoals.map(\.text), ["Keep inbox at zero"])
    }

    func testParseReadsOptionalExpiredFlag() throws {
        let output = """
        {"narrative": "Wrapped up the release.", "attention": [], "repeated_work": [],
         "suggested_checks": [], "frictions": [], "top_actions": [],
         "active_projects": [],
         "work_goals": [
            {"text": "Ship 0.5", "horizon": "done", "reinforced_today": true, "expired": true},
            {"text": "Plan 0.6", "horizon": "next month", "reinforced_today": true}],
         "recurring_patterns": []}
        """
        let synthesis = try XCTUnwrap(DreamPrompts.parse(output))
        XCTAssertEqual(synthesis.memory.workGoals.map(\.expired), [true, false])
    }

    func testSystemPromptAndStrictSchemaRequireExpiredGoals() throws {
        XCTAssertTrue(DreamPrompts.system.contains("expired"))

        let properties = try XCTUnwrap(DreamPrompts.schema["properties"] as? [String: Any])
        let goals = try XCTUnwrap(properties["work_goals"] as? [String: Any])
        let items = try XCTUnwrap(goals["items"] as? [String: Any])
        let goalProperties = try XCTUnwrap(items["properties"] as? [String: Any])
        XCTAssertNotNil(goalProperties["expired"])
        let required = try XCTUnwrap(items["required"] as? [String])
        XCTAssertTrue(required.contains("expired"))
    }

    func testPinnedEntriesSurviveRetentionCapsAndExpiry() throws {
        let existing = DreamMemory(
            updatedAt: try date("2026-07-18T04:00:00Z"),
            activeProjects: [.init(name: "Anchor", status: "long-running",
                                   lastActiveDay: "2026-01-01", evidence: [],
                                   pinned: true)],
            workGoals: [.init(text: "North star", horizon: "always",
                              lastReinforcedDay: "2026-01-01", pinned: true)])
        var update = DreamMemoryUpdate(
            activeProjects: (1...DreamMemory.maxProjects).map {
                .init(name: "Project \($0)", status: "active", evidence: [])
            },
            workGoals: (1...DreamMemory.maxGoals).map {
                .init(text: "Goal \($0)", horizon: "soon", reinforcedToday: true)
            })
        update.workGoals.append(.init(text: "North star", horizon: "gone",
                                      reinforcedToday: true, expired: true))

        let merged = existing.merging(update, dreamDay: "2026-07-18",
                                      at: try date("2026-07-19T04:01:00Z"),
                                      calendar: calendar)

        XCTAssertTrue(merged.activeProjects.contains { $0.name == "Anchor" })
        XCTAssertTrue(merged.workGoals.contains { $0.text == "North star" })
        XCTAssertLessThanOrEqual(merged.activeProjects.count, DreamMemory.maxProjects)
        XCTAssertLessThanOrEqual(merged.workGoals.count, DreamMemory.maxGoals)
    }

    func testLegacyMemoryFilesWithoutPinnedKeyStillDecode() throws {
        let legacy = Data("""
        {"version": 1, "updatedAt": "2026-07-19T04:01:00Z", "lastDreamDay": "2026-07-18",
         "activeProjects": [{"name": "Atlas", "status": "in review",
                             "lastActiveDay": "2026-07-18", "evidence": []}],
         "workGoals": [{"text": "Ship 0.5", "horizon": "next week",
                        "lastReinforcedDay": "2026-07-18"}],
         "recurringPatterns": []}
        """.utf8)
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let memory = try decoder.decode(DreamMemory.self, from: legacy)
        XCTAssertEqual(memory.activeProjects.first?.pinned, false)
        XCTAssertEqual(memory.workGoals.first?.pinned, false)
    }

    func testMarkdownMarksPinnedEntries() throws {
        let memory = DreamMemory(
            updatedAt: try date("2026-07-19T04:01:00Z"),
            activeProjects: [.init(name: "Anchor", status: "long-running",
                                   lastActiveDay: "2026-07-18", evidence: [],
                                   pinned: true)],
            workGoals: [.init(text: "North star", horizon: "always",
                              lastReinforcedDay: "2026-07-18", pinned: true)])
        let markdown = memory.markdown()
        let pinMentions = markdown.components(separatedBy: "pinned").count - 1
        XCTAssertEqual(pinMentions, 2)
    }

    func testStorePersistsProjectAndGoalPins() throws {
        let store = DreamStore(root: try temporaryRoot())
        let initial = DreamMemory(
            updatedAt: try date("2026-07-19T04:01:00Z"),
            activeProjects: [.init(name: "Anchor", status: "long-running",
                                   lastActiveDay: "2026-07-18")],
            workGoals: [.init(text: "North star", horizon: "always",
                              lastReinforcedDay: "2026-07-18")])
        try store.save(initial)

        let projectUpdate = try XCTUnwrap(store.setPinned(
            true,
            for: .project(name: "anchor"),
            at: try date("2026-07-19T05:00:00Z")))
        XCTAssertTrue(try XCTUnwrap(projectUpdate.activeProjects.first).pinned)

        let goalUpdate = try XCTUnwrap(store.setPinned(
            true,
            for: .goal(text: "north star"),
            at: try date("2026-07-19T05:01:00Z")))
        XCTAssertTrue(try XCTUnwrap(goalUpdate.workGoals.first).pinned)

        let reloaded = try XCTUnwrap(store.loadMemory())
        XCTAssertTrue(try XCTUnwrap(reloaded.activeProjects.first).pinned)
        XCTAssertTrue(try XCTUnwrap(reloaded.workGoals.first).pinned)
        XCTAssertEqual(reloaded.updatedAt, try date("2026-07-19T05:01:00Z"))
    }

    func testDreamingRequiresACPower() {
        XCTAssertTrue(DreamScheduler.powerAllowsDreaming(isOnBattery: false))
        XCTAssertFalse(DreamScheduler.powerAllowsDreaming(isOnBattery: true))
    }

    func testHeadlessDreamFlagParsesOptionalDay() {
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--dream"]),
                       .dream(dayKey: nil))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--dream", "2026-07-18"]),
                       .dream(dayKey: "2026-07-18"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--dream", "--verbose"]),
                       .dream(dayKey: nil))
    }

    func testHeadlessDigestFlagParsesOptionalDay() {
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--digest"]),
                       .digest(dayKey: nil))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--digest", "2026-08-04"]),
                       .digest(dayKey: "2026-08-04"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--digest", "--verbose"]),
                       .digest(dayKey: nil))
    }

    func testHeadlessDreamTargetDefaultsToYesterdayAndAcceptsOlderDays() throws {
        let now = try date("2026-07-20T12:00:00Z")
        let defaultTarget = try HeadlessCommand.validatedDreamTarget(
            dayKey: nil,
            now: now,
            calendar: calendar)
        XCTAssertEqual(defaultTarget.dayKey, "2026-07-19")

        let historicalTarget = try HeadlessCommand.validatedDreamTarget(
            dayKey: "2026-07-18",
            now: now,
            calendar: calendar)
        XCTAssertEqual(historicalTarget.dayKey, "2026-07-18")
    }

    func testHeadlessDreamTargetRejectsCurrentAndFutureDays() throws {
        let now = try date("2026-07-20T12:00:00Z")
        for dayKey in ["2026-07-20", "2026-07-21"] {
            XCTAssertThrowsError(try HeadlessCommand.validatedDreamTarget(
                dayKey: dayKey,
                now: now,
                calendar: calendar)) { error in
                    XCTAssertEqual(error as? DreamDayArgumentError, .notHistorical(dayKey))
                }
        }
    }

    func testHeadlessDreamTargetRejectsNonCanonicalDay() throws {
        XCTAssertThrowsError(try HeadlessCommand.validatedDreamTarget(
            dayKey: "2026-7-18",
            now: try date("2026-07-20T12:00:00Z"),
            calendar: calendar)) { error in
                XCTAssertEqual(error as? DreamDayArgumentError, .invalidFormat("2026-7-18"))
            }
    }

    func testRedactionScrubsCredentialsFromReportAndMemory() throws {
        let report = DreamReport(
            day: "2026-07-18",
            generatedAt: try date("2026-07-19T04:01:00Z"),
            engineName: "Built-in — Test",
            narrative: "Saw password: hunter2secret in a screenshot.",
            topActions: ["Rotate api_key = sk-abcdef1234567890abcd"]).redacted()
        XCTAssertFalse(report.narrative.contains("hunter2secret"))
        XCTAssertTrue(report.narrative.contains("[REDACTED]"))
        XCTAssertFalse(try XCTUnwrap(report.topActions.first).contains("sk-abcdef"))

        let memory = DreamMemory(
            updatedAt: try date("2026-07-19T04:01:00Z"),
            activeProjects: [.init(name: "Atlas", status: "token ghp_0123456789abcdefghij noted",
                                   lastActiveDay: "2026-07-18", evidence: [])]).redacted()
        XCTAssertFalse(try XCTUnwrap(memory.activeProjects.first).status.contains("ghp_"))
    }
}
