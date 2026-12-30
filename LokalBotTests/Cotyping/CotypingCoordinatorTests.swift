import AppKit
import XCTest
@testable import LokalBot

@MainActor
private final class ScriptedCotypingEngine: CotypingCompleting {
    var result: Result<String, Error> = .success("")
    var suppression: CotypingSuppressionReason?
    private(set) var requests: [CotypingRequest] = []
    private(set) var prewarmRequests: [CotypingRequest] = []
    private(set) var warmRequests = 0
    var beforeReturning: (() -> Void)?

    func prewarm(for request: CotypingRequest) async throws {
        prewarmRequests.append(request)
    }

    func warmAfterPause() async {
        warmRequests += 1
    }

    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        requests.append(request)
        beforeReturning?()
        return CotypingNormalizationResult(text: try result.get(), suppression: suppression)
    }
}

private struct EngineBoom: Error {}

private actor DiscardingCotypingStatsPersistence: CotypingStatsPersisting {
    func persist(_ stats: CotypingStats) {}
    func remove() {}
    func persistUsage(_ usage: CotypingUsageHistory) {}
    func removeUsage() {}
}

private final class CotypingSettingsBox {
    var value: AppSettings
    var focusReads = 0

    init(_ value: AppSettings) {
        self.value = value
    }
}

@MainActor
final class CotypingCoordinatorTests: XCTestCase {
    private var tempDir: URL!
    private var engine: ScriptedCotypingEngine!
    private var settings = AppSettings()
    private var statsSuiteName: String!
    private var stats: CotypingStatsStore!

    override func setUpWithError() throws {
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-cotyping-coordinator-\(UUID().uuidString)",
                                    isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        engine = ScriptedCotypingEngine()
        settings = AppSettings()
        statsSuiteName = "cotyping-coordinator-stats-\(UUID().uuidString)"
        let suite = try XCTUnwrap(UserDefaults(suiteName: statsSuiteName))
        stats = CotypingStatsStore(defaults: suite, persistence: DiscardingCotypingStatsPersistence())
    }

    override func tearDownWithError() throws {
        if let statsSuiteName {
            UserDefaults(suiteName: statsSuiteName)?.removePersistentDomain(forName: statsSuiteName)
        }
        try? FileManager.default.removeItem(at: tempDir)
    }

    private func makeCoordinator() -> CotypingCoordinator {
        CotypingCoordinator(
            engine: engine,
            settingsProvider: { [settings] in settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
    }

    private func makeCoordinator(
        settingsBox: CotypingSettingsBox,
        memoryProvider: @escaping (CotypingField, AppSettings) async -> CotypingMemoryContextProvider.Snapshot = { _, _ in .empty }
    ) -> CotypingCoordinator {
        CotypingCoordinator(
            engine: engine,
            settingsProvider: { settingsBox.value },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            memoryContextProvider: memoryProvider,
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
    }

    func testChangedVisibleContextInvalidatesPendingAndCachedSuggestion() throws {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        let snapshot = try XCTUnwrap(CotypingVisibleContextReplay(CotypingVisibleContextTests.fixture()).capture(enabled: true))
        coordinator.activeVisibleContext = snapshot
        coordinator.lastSuggestion = "Thursday"
        coordinator.state = .generating
        let work = coordinator.generation
        coordinator.handleFocusChange(.none)
        XCTAssertGreaterThan(coordinator.generation, work)
        XCTAssertNil(coordinator.activeVisibleContext)
        XCTAssertNil(coordinator.lastSuggestion)
        XCTAssertNil(coordinator.session)
    }

    func testVisibleContextAcceptanceDoesNotEnterLearnedExamples() throws {
        let coordinator = makeCoordinator()
        let snapshot = try XCTUnwrap(CotypingVisibleContextReplay(CotypingVisibleContextTests.fixture()).capture(enabled: true))
        coordinator.activeVisibleContext = snapshot
        let field = CotypingField(appName: "Mail", processID: 123, role: "AXTextArea",
                                  precedingText: "I'll send it by ", trailingText: "", selectionLength: 0,
                                  caretRect: .zero, isSecure: false, caretIsExact: true)
        coordinator.recordAcceptedText("Thursday", field: field, settings: settings)
        XCTAssertNil(coordinator.acceptedSuggestionBatch.complete()?.learningRecord)
    }

    func testSharedCaptureExclusionAndVisibleConsentChangesInvalidateLifecycle() {
        let original = AppSettings()
        var changed = original
        changed.cotypingUseVisibleContext.toggle()
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changed))
        changed = original
        changed.excludedApps += ", Mail"
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changed))
        changed = original
        changed.excludedScreenDomains = "private.example"
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changed))
    }

    func testApplySettingsWithCotypingOffDisablesWithoutRunning() {
        settings.cotypingEnabled = false
        let coordinator = makeCoordinator()

        coordinator.applySettings()

        XCTAssertFalse(coordinator.isRunning)
        XCTAssertEqual(coordinator.state, .disabled("Cotyping is off."))
    }

    func testTurningLearningOrAutocompleteOffDropsLearnedTermsAndKeepsTheExamples() {
        defer { CotypingAXHelper.configureAppReadPolicy(CotypingAppReadPolicy()) }
        settings.cotypingEnabled = true
        settings.cotypingUseLocalLearning = true
        let field = CotypingField(appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 0,
            role: "AXTextArea", precedingText: "renewal contract review", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true, learningScopeKey: "document-a")
        for turnOff in [\AppSettings.cotypingUseLocalLearning, \AppSettings.cotypingEnabled] {
            let box = CotypingSettingsBox(settings)
            let coordinator = makeCoordinator(settingsBox: box)
            let store = coordinator.learningStore
            store.recordCompletedSuggestion(field: field, acceptedText: "the usual next step")
            XCTAssertEqual(store.examples(for: field, limit: 1), ["the usual next step"])
            XCTAssertEqual(store.learned.map(\.hasReadText), [true])

            box.value[keyPath: turnOff] = false
            XCTAssertTrue(AppState.cotypingLifecycleChanged(from: settings, to: box.value))
            coordinator.applySettings()
            coordinator.stop()

            XCTAssertEqual(store.learned.map(\.hasReadText), [false])
            XCTAssertEqual(store.exampleCount, 1)
        }
    }

    private func learnedField() -> CotypingField {
        CotypingField(appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 42, role: "AXTextArea",
                      precedingText: "renewal contract review ", trailingText: "", selectionLength: 0,
                      caretRect: .zero, isSecure: false, caretIsExact: true, learningScopeKey: "document-a")
    }

    private func coordinatorThatStopsLearning(
        duringFocusRead read: Int, _ box: CotypingSettingsBox
    ) -> CotypingCoordinator {
        let store = CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init())
        store.recordCompletedSuggestion(field: learnedField(), acceptedText: "the usual next step")
        XCTAssertEqual(store.examples(for: learnedField(), limit: 1), ["the usual next step"])
        let focus = CotypingFocus(appName: "TextEdit", bundleID: "com.apple.TextEdit",
                                  capability: .supported, field: learnedField())
        let turnOff: @MainActor @Sendable () -> Void = {
            box.focusReads += 1
            guard box.focusReads == read else { return }
            box.value.cotypingUseLocalLearning = false
            store.dropRankingTerms()
        }
        let executor = CotypingAXSnapshotExecutor(deadlineMilliseconds: 30_000) { _ in
            DispatchQueue.main.sync { MainActor.assumeIsolated(turnOff) }
            return focus
        }
        let coordinator = CotypingCoordinator(
            engine: engine, settingsProvider: { box.value }, learningStore: store,
            isLowPowerModeProvider: { false }, selfBundleID: "me.dotenv.LokalBot.tests",
            focusTracker: CotypingFocusTracker(snapshotExecutor: executor), stats: stats)
        coordinator.isRunning = true
        coordinator.state = .idle
        return coordinator
    }

    private func learningSettings() -> CotypingSettingsBox {
        settings.cotypingEnabled = true
        settings.cotypingUseLocalLearning = true
        settings.cotypingUseClipboard = false
        settings.cotypingAutocorrect = false
        return CotypingSettingsBox(settings)
    }

    func testGenerationThatOutlivesLearningDoesNotReadExamplesAgain() async throws {
        let box = learningSettings()
        let coordinator = coordinatorThatStopsLearning(duringFocusRead: 2, box)
        engine.beforeReturning = { coordinator.isRunning = false }
        coordinator.forceActivate()
        await coordinator.generationTask?.value
        XCTAssertEqual(box.focusReads, 2, "the second read is the one generation waits for")
        XCTAssertEqual(engine.requests.count, 1)
        XCTAssertEqual(coordinator.learningStore.learned.map(\.hasReadText), [false])
    }

    func testFocusPrewarmThatOutlivesLearningDoesNotReadExamplesAgain() async throws {
        let coordinator = coordinatorThatStopsLearning(duringFocusRead: 1, learningSettings())
        coordinator.scheduleFocusPrewarm(for: CotypingFocus(
            appName: "TextEdit", bundleID: "com.apple.TextEdit", capability: .supported, field: learnedField()))
        await coordinator.focusPrewarmTask?.value
        XCTAssertEqual(engine.prewarmRequests.count, 1)
        XCTAssertEqual(coordinator.learningStore.learned.map(\.hasReadText), [false])
    }

    func testTopUpThatOutlivesLearningOrAutocompleteDoesNotReadExamplesAgain() async {
        for turnOff in [\AppSettings.cotypingUseLocalLearning, \AppSettings.cotypingEnabled] {
            let box = learningSettings()
            let captured = box.value
            let coordinator = makeCoordinator(settingsBox: box)
            coordinator.learningStore.recordCompletedSuggestion(field: learnedField(), acceptedText: "the usual next step")
            box.value[keyPath: turnOff] = false
            _ = await coordinator.suggestionExtension(
                for: CotypingSession(field: learnedField(), fullText: "of the numbers"), settings: captured)
            XCTAssertEqual(coordinator.learningStore.learned.map(\.hasReadText), [false])
        }
        XCTAssertEqual(engine.requests.count, 2)
    }

    func testStopWithoutReasonReturnsToIdle() {
        settings.cotypingEnabled = false
        let coordinator = makeCoordinator()
        coordinator.applySettings()

        coordinator.stop()

        XCTAssertFalse(coordinator.isRunning)
        XCTAssertEqual(coordinator.state, .idle)
    }

    func testExclusionChangesRefreshCachedAppReadPolicy() {
        defer { CotypingAXHelper.configureAppReadPolicy(CotypingAppReadPolicy()) }
        settings.cotypingEnabled = true
        let box = CotypingSettingsBox(settings)
        let coordinator = makeCoordinator(settingsBox: box)
        coordinator.applySettings()

        box.value.cotypingExcludedApps = "Mail"
        coordinator.applySettings()

        let expected = CotypingAppReadPolicy(
            enabled: true,
            excludedApps: box.value.excludedAppList + ["Mail"],
            selfBundleID: "me.dotenv.LokalBot.tests")
        XCTAssertFalse(
            CotypingAXHelper.configureAppReadPolicy(expected),
            "applySettings must install the updated exclusion policy before the next AX read")
    }

    func testAppStateReconcilesCotypingWhenExclusionListsChange() {
        var original = AppSettings()
        original.cotypingEnabled = true

        var changed = original
        changed.cotypingExcludedApps = "Mail"
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changed))

        changed = original
        changed.cotypingExcludedDomains = "bank.example"
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changed))
    }

    func testPreviewSuggestionRunsThePipelineAgainstTheEngine() async throws {
        engine.result = .success("ld, how are you?")

        let text = try await makeCoordinator()
            .previewSuggestion(precedingText: "Hello wor", trailingText: "ld!")

        XCTAssertEqual(text, "ld, how are you?")
        XCTAssertEqual(engine.requests.count, 1)
        let request = try XCTUnwrap(engine.requests.first)
        XCTAssertTrue(request.prefixText.hasSuffix("Hello wor"),
                      "the caret prefix must reach the engine")
        XCTAssertTrue(request.prompt.contains("Hello wor"))
        XCTAssertEqual(request.trailingText, "ld!")
        XCTAssertTrue(request.forceWordContinuation,
                      "word characters on both sides of the caret must force word continuation")
    }

    func testPreviewSuggestionWithBlankPrefixSkipsTheEngine() async throws {
        let text = try await makeCoordinator()
            .previewSuggestion(precedingText: "   \n  ")

        XCTAssertEqual(text, "")
        XCTAssertTrue(engine.requests.isEmpty,
                      "a blank-before-caret field must never hit the model")
    }

    func testSetupCheckUsesSampleTextWithoutPersonalization() async throws {
        settings.cotypingUserName = "PRIVATE TEST NAME"
        settings.cotypingStyleNote = "PRIVATE STYLE NOTE"
        settings.cotypingExtendedContext = "PRIVATE VOCABULARY"
        let coordinator = makeCoordinator()

        _ = try await coordinator.previewSuggestion(precedingText: "The local model setup is", sampleOnly: true)
        let sample = try XCTUnwrap(engine.requests.last)
        XCTAssertTrue(sample.prompt.contains("The local model setup is"))
        XCTAssertFalse(sample.prompt.contains("PRIVATE TEST NAME"))
        XCTAssertFalse(sample.prompt.contains("PRIVATE STYLE NOTE"))
        XCTAssertFalse(sample.prompt.contains("PRIVATE VOCABULARY"))

        _ = try await coordinator.previewSuggestion(precedingText: "The local model setup is")
        let personalized = try XCTUnwrap(engine.requests.last)
        XCTAssertTrue(personalized.prompt.contains("PRIVATE TEST NAME"))
        XCTAssertTrue(personalized.prompt.contains("PRIVATE VOCABULARY"))
    }

    func testPreviewSuggestionPropagatesEngineFailure() async {
        engine.result = .failure(EngineBoom())

        do {
            _ = try await makeCoordinator().previewSuggestion(precedingText: "Hello wor")
            XCTFail("an engine failure must surface to the playground caller")
        } catch is EngineBoom {
        } catch {
            XCTFail("unexpected error type: \(error)")
        }
    }

    private func memorySnapshot() -> CotypingMemoryContextProvider.Snapshot {
        .init(selection: .init(items: [
            .init(id: "atlas", title: "Atlas", text: "Atlas owner is Priya.",
                  updatedAt: Date(), requiresMeetings: true),
        ]), policy: .init(meetings: true, screenDerived: false))
    }

    func testMemoryPreviewIsOptInAndSampleNeverRetrieves() async throws {
        let box = CotypingSettingsBox(settings)
        let snapshot = memorySnapshot()
        var calls = 0
        let coordinator = makeCoordinator(settingsBox: box) { _, _ in
            calls += 1
            return snapshot
        }
        _ = try await coordinator.previewSuggestion(precedingText: "Atlas owner is ")
        XCTAssertEqual(calls, 0)
        box.value.cotypingUseMeetingMemory = true
        _ = try await coordinator.previewSuggestion(precedingText: "Atlas owner is ", sampleOnly: true)
        XCTAssertEqual(calls, 0)
        XCTAssertFalse(try XCTUnwrap(engine.requests.last).prompt.contains("Priya"))
        _ = try await coordinator.previewSuggestion(precedingText: "Atlas owner is ")
        XCTAssertEqual(calls, 1)
        XCTAssertTrue(try XCTUnwrap(engine.requests.last).prompt.contains("Priya"))
        XCTAssertEqual(coordinator.memoryContextSources, ["Atlas"])
    }

    func testMemoryPermissionRevokedDuringInferenceDropsPreview() async throws {
        settings.cotypingUseMeetingMemory = true
        let box = CotypingSettingsBox(settings)
        let snapshot = memorySnapshot()
        let coordinator = makeCoordinator(settingsBox: box) { _, _ in snapshot }
        engine.result = .success("Priya")
        engine.beforeReturning = { box.value.cotypingUseMeetingMemory = false }
        let text = try await coordinator.previewSuggestion(precedingText: "Atlas owner is ")
        XCTAssertEqual(text, "")
        XCTAssertTrue(coordinator.memoryContextSources.isEmpty)
    }

    func testMemorySourceMutationDuringInferenceDropsPreview() async throws {
        settings.cotypingUseMeetingMemory = true
        let box = CotypingSettingsBox(settings)
        let snapshot = memorySnapshot()
        let coordinator = makeCoordinator(settingsBox: box) { _, _ in snapshot }
        engine.result = .success("Priya")
        engine.beforeReturning = { coordinator.invalidateMemoryContext() }
        let text = try await coordinator.previewSuggestion(precedingText: "Atlas owner is ")
        XCTAssertEqual(text, "")
    }

    func testMemoryInvalidationDropsCachedTextAndFencesPendingGeneration() {
        settings.cotypingUseMeetingMemory = true
        let coordinator = makeCoordinator()
        coordinator.activeMemoryContext = memorySnapshot()
        coordinator.memoryContextSources = ["Atlas"]
        coordinator.lastSuggestion = "Priya"
        coordinator.suggestionAnchorCache.record(identityKey: "field", requestFingerprint: "request",
                                                   precedingText: "Atlas owner is ", fullText: "Priya")
        let generation = coordinator.generation
        coordinator.invalidateMemoryContext()
        XCTAssertGreaterThan(coordinator.generation, generation)
        XCTAssertNil(coordinator.lastSuggestion)
        XCTAssertTrue(coordinator.memoryContextSources.isEmpty)
        XCTAssertTrue(coordinator.activeMemoryContext.selection.items.isEmpty)
        XCTAssertNil(coordinator.suggestionAnchorCache.remainder(
            identityKey: "field", requestFingerprint: "request", precedingText: "Atlas owner is "))
    }

    func testRehearsalOffersTheSampleConversationOnlyWithTheVisibleTextGrant() async throws {
        let box = CotypingSettingsBox(settings)
        box.value.cotypingUseVisibleContext = false
        let coordinator = makeCoordinator(settingsBox: box)
        let sample = CotypingRehearsalConversation.sample
        engine.result = .success(" up on the timeline")

        var preview = try await coordinator.preview(precedingText: "I wanted to follow", conversation: sample)
        XCTAssertFalse(preview.use.visibleText)
        XCTAssertFalse(try XCTUnwrap(engine.requests.last).prompt.contains("Sarah"))

        box.value.cotypingUseVisibleContext = true
        preview = try await coordinator.preview(precedingText: "I wanted to follow", conversation: sample)
        XCTAssertEqual(preview.text, " up on the timeline")
        XCTAssertTrue(preview.use.visibleText)
        let prompt = try XCTUnwrap(engine.requests.last).prompt
        XCTAssertTrue(prompt.contains("Current visible text above the field: Sarah: The migration timeline"))
        XCTAssertTrue(prompt.hasSuffix("I wanted to follow"), "context never changes the text at the caret")

        _ = try await coordinator.preview(precedingText: "The local model setup is", conversation: sample,
                                          sampleOnly: true)
        XCTAssertFalse(try XCTUnwrap(engine.requests.last).prompt.contains("Sarah"))
    }

    func testVisibleTextGrantRevokedDuringInferenceDropsThePreview() async throws {
        settings.cotypingUseVisibleContext = true
        let box = CotypingSettingsBox(settings)
        let coordinator = makeCoordinator(settingsBox: box)
        engine.result = .success(" up on the timeline")
        engine.beforeReturning = { box.value.cotypingUseVisibleContext = false }
        let preview = try await coordinator.preview(precedingText: "I wanted to follow",
                                                    conversation: CotypingRehearsalConversation.sample)
        XCTAssertEqual(preview, CotypingPreview())
    }

    func testKeysTypedIntoTheRehearsalDoNotDropItsSuggestion() async throws {
        let coordinator = makeCoordinator()
        engine.result = .success(" up on the timeline")
        engine.beforeReturning = { coordinator.cancelPendingGenerationWork() }
        let preview = try await coordinator.preview(precedingText: "I wanted to follow")
        XCTAssertEqual(preview.text, " up on the timeline")
        XCTAssertNil(preview.suppression)
    }

    func testRehearsalSaysWhyAnAnswerBecameNoSuggestion() async throws {
        let coordinator = makeCoordinator()
        engine.result = .success("")
        engine.suppression = .echoesPrecedingText
        let preview = try await coordinator.preview(precedingText: "I wanted to follow")
        XCTAssertEqual(preview.text, "")
        XCTAssertEqual(preview.suppression, .echoesPrecedingText)
    }

    func testStoppingAutocompleteDropsARehearsalInFlight() async throws {
        let coordinator = makeCoordinator()
        engine.result = .success(" up on the timeline")
        engine.beforeReturning = { coordinator.stop() }
        let preview = try await coordinator.preview(precedingText: "I wanted to follow")
        XCTAssertEqual(preview, CotypingPreview())
    }

    func testRehearsalReportsAMemoryLookupThatFoundNothing() async throws {
        settings.cotypingUseMeetingMemory = true
        let box = CotypingSettingsBox(settings)
        let nothing = CotypingMemoryContextProvider.Snapshot(
            selection: .init(), policy: .init(meetings: true, screenDerived: false))
        let coordinator = makeCoordinator(settingsBox: box) { _, _ in nothing }
        engine.result = .success("you")
        let preview = try await coordinator.preview(precedingText: "I'll get back to ")
        XCTAssertTrue(preview.use.searchedMemory)
        XCTAssertTrue(preview.use.meetingSources.isEmpty)
        XCTAssertTrue(coordinator.memoryContextSearched)
        XCTAssertTrue(coordinator.memoryContextSources.isEmpty)
        coordinator.invalidateMemoryContext()
        XCTAssertFalse(coordinator.memoryContextSearched)

        box.value.cotypingUseMeetingMemory = false
        let ungranted = try await coordinator.preview(precedingText: "I'll get back to ")
        XCTAssertFalse(ungranted.use.searchedMemory)
        XCTAssertFalse(coordinator.memoryContextSearched)
    }

    private func liveField(_ text: String, bundleID: String = "com.apple.Notes") -> CotypingField {
        CotypingField(appName: "Notes", bundleID: bundleID, processID: 42, role: "AXTextArea",
                      precedingText: text, trailingText: "", selectionLength: 0, caretRect: .zero,
                      isSecure: false, caretIsExact: true)
    }

    func testAcceptedTextIsConfirmedOnceTheFieldShowsIt() {
        let coordinator = makeCoordinator()
        coordinator.noteAcceptance(field: liveField("I wanted to follow"), inserted: " up", charsAccepted: 3)
        XCTAssertEqual(stats.stats.accepts, 1)
        XCTAssertEqual(stats.stats.live["other"]?.accepts, 1)
        coordinator.resolveInsertionCheck(live: liveField("I wanted to follow"))
        XCTAssertNotNil(coordinator.pendingInsertionCheck, "the app has not published the insert yet")
        coordinator.resolveInsertionCheck(live: liveField("I wanted to follow up"))
        XCTAssertNil(coordinator.pendingInsertionCheck)
        XCTAssertEqual(stats.stats.live["other"]?.insertionsConfirmed, 1)
    }

    func testAcceptsSentBeforeTheAppCatchesUpAreConfirmedTogether() {
        let coordinator = makeCoordinator()
        let before = liveField("I wanted to follow", bundleID: "com.tinyspeck.slackmacgap")
        coordinator.noteAcceptance(field: before, inserted: " up", charsAccepted: 3)
        coordinator.noteAcceptance(field: before, inserted: " on", charsAccepted: 3)
        XCTAssertEqual(coordinator.pendingInsertionCheck?.count, 2)
        coordinator.resolveInsertionCheck(
            live: liveField("I wanted to follow up on", bundleID: "com.tinyspeck.slackmacgap"))
        XCTAssertEqual(stats.stats.live["chat"]?.accepts, 2)
        XCTAssertEqual(stats.stats.live["chat"]?.insertionsConfirmed, 2)
    }

    func testAnInsertionCheckExpiresWithoutAnotherEvent() async throws {
        let coordinator = makeCoordinator()
        coordinator.insertionCheckExpiryMilliseconds = 40
        coordinator.noteAcceptance(field: liveField("I wanted to follow"), inserted: " up", charsAccepted: 3)
        XCTAssertNotNil(coordinator.pendingInsertionCheck)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNil(coordinator.pendingInsertionCheck, "the compared text must not outlive the timeout")
        XCTAssertEqual(stats.stats.live["other"]?.insertionsUnconfirmed, 1)
        XCTAssertEqual(stats.stats.live["other"]?.insertionsConfirmed, 0)
    }

    func testAKeyThatChangesTheTextBeforeTheCaretClosesAnOpenCheck() {
        let coordinator = makeCoordinator()
        let before = liveField("I wanted to follow")
        let backspace = CotypingInputEvent(kind: .textMutation, characters: "")

        coordinator.noteAcceptance(field: before, inserted: " up", charsAccepted: 3)
        coordinator.noteKey(CotypingInputEvent(kind: .textMutation, characters: " "), live: before)
        XCTAssertNotNil(coordinator.pendingInsertionCheck)
        coordinator.noteKey(CotypingInputEvent(kind: .textMutation, characters: "o"),
                            live: liveField("I wanted to follow up o"))
        XCTAssertNil(coordinator.pendingInsertionCheck)
        XCTAssertEqual(stats.stats.live["other"]?.insertionsConfirmed, 1)

        for key in [backspace, CotypingInputEvent(kind: .navigation, characters: ""),
                    CotypingInputEvent(kind: .shortcut, characters: "", isUndo: true)] {
            coordinator.noteAcceptance(field: before, inserted: " up", charsAccepted: 3)
            coordinator.noteKey(key, live: before)
            XCTAssertNil(coordinator.pendingInsertionCheck)
        }
        XCTAssertEqual(stats.stats.live["other"]?.insertionsUnconfirmed, 3)
        XCTAssertEqual(stats.stats.live["other"]?.insertionsMismatched, 0)
        XCTAssertEqual(stats.stats.live["other"]?.acceptsCorrected, 2, "the deletion and the undo")
    }

    func testOnlyAnImmediateDeletionOrUndoCountsAsACorrection() {
        let coordinator = makeCoordinator()
        let field = liveField("I wanted to follow")
        let backspace = CotypingInputEvent(kind: .textMutation, characters: "")

        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3)
        coordinator.noteKeyAfterAcceptance(CotypingInputEvent(kind: .acceptance, characters: ""))
        coordinator.noteKeyAfterAcceptance(backspace)
        coordinator.noteKeyAfterAcceptance(backspace)
        XCTAssertEqual(stats.stats.live["other"]?.acceptsCorrected, 1, "only the first key after an accept counts")

        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3)
        coordinator.noteKeyAfterAcceptance(CotypingInputEvent(kind: .textMutation, characters: " "))
        coordinator.noteKeyAfterAcceptance(backspace)
        XCTAssertEqual(stats.stats.live["other"]?.acceptsCorrected, 1, "typing on keeps the accepted text")

        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3)
        coordinator.noteKeyAfterAcceptance(CotypingInputEvent(kind: .shortcut, characters: "", isUndo: true))
        XCTAssertEqual(stats.stats.live["other"]?.acceptsCorrected, 2)

        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3)
        coordinator.acceptAwaitingNextKey?.uptimeNanoseconds = 0
        coordinator.noteKeyAfterAcceptance(backspace)
        XCTAssertEqual(stats.stats.live["other"]?.acceptsCorrected, 2, "a late deletion is ordinary editing")
    }

    func testASuggestionCountsAsUsedOnceHoweverManyPressesTakeIt() {
        settings.cotypingBuiltInModelID = "gemma-e2b"
        let coordinator = makeCoordinator()
        let field = liveField("I wanted to follow", bundleID: "com.tinyspeck.slackmacgap")
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: " up on the plan"))
        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3, words: 1)
        coordinator.noteAcceptance(field: field, inserted: " on", charsAccepted: 3, words: 1)
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: " tomorrow"))

        let total = stats.usage.summary(.week).total
        XCTAssertEqual(total.suggestions.shown, 2)
        XCTAssertEqual(total.suggestions.used, 1)
        XCTAssertEqual(total.suggestions.accepts, 2)
        XCTAssertEqual(total.suggestions.words, 2)
        XCTAssertEqual(total.surfaces["chat"]?.used, 1)
        XCTAssertEqual(total.models["gemma-e2b"]?.shown, 2)
    }

    func testCorrectionsAndEmojiAreNotSuggestionsShown() {
        let coordinator = makeCoordinator()
        let field = liveField("teh")
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: "the", kind: .correction(typoWord: "teh")))
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: "🎉", kind: .emoji(shortcode: "tada")))
        XCTAssertEqual(stats.usage.summary(.week).total.suggestions.shown, 0)
        XCTAssertNil(coordinator.shownSuggestion)
    }

    func testAnAcceptWithoutAShownSuggestionIsNotCountedAsUsed() {
        let coordinator = makeCoordinator()
        coordinator.noteAcceptance(field: liveField("I wanted to follow"), inserted: " up", charsAccepted: 3, words: 1)
        let counts = stats.usage.summary(.week).total.suggestions
        XCTAssertEqual(counts.used, 0)
        XCTAssertEqual(counts.words, 1)
    }

    func testAnAcceptDeletedStraightAwayIsTakenBackForItsModel() {
        settings.cotypingBuiltInModelID = "gemma-e4b"
        let coordinator = makeCoordinator()
        let field = liveField("I wanted to follow")
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: " up"))
        coordinator.noteAcceptance(field: field, inserted: " up", charsAccepted: 3, words: 1)
        coordinator.noteKeyAfterAcceptance(CotypingInputEvent(kind: .textMutation, characters: ""))
        let total = stats.usage.summary(.week).total
        XCTAssertEqual(total.suggestions.takenBack, 1)
        XCTAssertEqual(total.models["gemma-e4b"]?.takenBack, 1)
    }

    func testTypingIsCountedOnlyWhereAutocompleteCouldSuggest() {
        settings.cotypingEnabled = true
        let coordinator = makeCoordinator()
        let notes = CotypingFocus(appName: "Notes", bundleID: "com.apple.Notes", capability: .supported,
                                  field: liveField("Hello"))
        let letter = CotypingInputEvent(kind: .textMutation, characters: "a")

        coordinator.noteTyping(letter, in: notes)
        coordinator.noteTyping(letter, in: notes)
        coordinator.noteTyping(CotypingInputEvent(kind: .textMutation, characters: ""), in: notes)
        coordinator.noteTyping(letter, in: notes)
        var total = stats.usage.summary(.week).total
        XCTAssertEqual(total.typedCharacters, 3)
        XCTAssertEqual(total.typingGaps, 1)

        var password = liveField("")
        password.isSecure = true
        coordinator.noteTyping(letter, in: CotypingFocus(appName: "Notes", bundleID: "com.apple.Notes",
                                                         capability: .supported, field: password))
        coordinator.noteTyping(letter, in: CotypingFocus(appName: "LokalBot", bundleID: "me.dotenv.LokalBot.tests",
                                                         capability: .supported, field: liveField("")))
        coordinator.noteTyping(letter, in: CotypingFocus(appName: "Terminal", bundleID: "com.apple.Terminal",
                                                         capability: .supported, field: liveField("")))
        coordinator.noteTyping(letter, in: .none)
        total = stats.usage.summary(.week).total
        XCTAssertEqual(total.typedCharacters, 3, "password fields, LokalBot, terminals and no field do not count")

        settings.cotypingEnabled = false
        makeCoordinator().noteTyping(letter, in: notes)
        XCTAssertEqual(stats.usage.summary(.week).total.typedCharacters, 3, "nor typing while autocomplete is off")
    }

    func testKeystrokeToVisibleIsMeasuredOncePerKeystroke() {
        let coordinator = makeCoordinator()
        let field = liveField("I wanted to follow", bundleID: "com.apple.Safari")
        let session = CotypingSession(field: field, fullText: " up")
        coordinator.noteSuggestionShown(session)
        XCTAssertNil(stats.stats.live["browser"], "nothing was waiting on a keystroke")

        coordinator.pendingKeystrokeUptime = DispatchTime.now().uptimeNanoseconds
        coordinator.noteSuggestionShown(CotypingSession(field: field, fullText: "follow", kind: .correction(typoWord: "folow")))
        XCTAssertNil(stats.stats.live["browser"])
        coordinator.noteSuggestionShown(session)
        coordinator.noteSuggestionShown(session)
        XCTAssertEqual(stats.stats.live["browser"]?.shown, 1)
        XCTAssertEqual(stats.stats.live["browser"]?.visibleLatenciesMs.count, 1)

        coordinator.pendingKeystrokeUptime = 1
        coordinator.noteSuggestionShown(session)
        XCTAssertEqual(stats.stats.live["browser"]?.shown, 1, "a stale wait is not typing latency")
        XCTAssertNil(coordinator.pendingKeystrokeUptime)
    }

    func testMemoryGroundedAcceptanceDoesNotCreateLearningCopy() {
        settings.cotypingUseLocalLearning = true
        let coordinator = makeCoordinator()
        let field = CotypingField(appName: "Notes", bundleID: "com.apple.Notes", processID: 0,
            role: "AXTextArea", precedingText: "Atlas owner is ", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true, learningScopeKey: "document:atlas")
        coordinator.activeMemoryContext = memorySnapshot()
        coordinator.recordAcceptedText("Priya leads the release.", field: field, settings: settings)
        coordinator.clearSuggestion()
        XCTAssertEqual(coordinator.learningStore.exampleCount, 0)
        coordinator.activeMemoryContext = .empty
        coordinator.recordAcceptedText("Our usual next step.", field: field, settings: settings)
        coordinator.clearSuggestion()
        XCTAssertEqual(coordinator.learningStore.exampleCount, 1, "control proves the field supports learning")
    }

    private func shownSession(_ suggestion: String, after text: String) -> CotypingSession {
        var session = CotypingSession(field: liveField(text, bundleID: "com.apple.TextEdit"), fullText: suggestion)
        session.isOpenEnded = true
        return session
    }

    func testATopUpContinuesFromTheEndOfTheSuggestionWithItsContext() async throws {
        settings.cotypingUseClipboard = false
        let coordinator = makeCoordinator()
        let shown = shownSession(" between the number", after: "The main tradeoff is")
            .advanced(by: " between".count)
        engine.result = .success(" of menu items")
        let addition = await coordinator.suggestionExtension(for: shown, settings: settings)
        XCTAssertEqual(addition, " of menu items")
        let request = try XCTUnwrap(engine.requests.last)
        XCTAssertEqual(request.prefixText, "The main tradeoff is between the number")
        XCTAssertEqual(request.maxWords, settings.cotypingMaxWords - 1, "a top-up is one word shorter")
    }

    func testATopUpThatWouldRewriteAVisibleWordIsDropped() async {
        settings.cotypingUseClipboard = false
        let coordinator = makeCoordinator()
        let shown = shownSession(" between the number", after: "The main tradeoff is")
        engine.result = .success("s of items")
        let lengthened = await coordinator.suggestionExtension(for: shown, settings: settings)
        XCTAssertNil(lengthened)
        engine.result = .failure(EngineBoom())
        let failed = await coordinator.suggestionExtension(for: shown, settings: settings)
        XCTAssertNil(failed, "a failed top-up leaves the suggestion as it is")
    }

    func testATopUpIsOnlyAppliedToTheSuggestionOnScreen() {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        let shown = shownSession(" between the number", after: "The main tradeoff is")
        coordinator.session = shown
        XCTAssertNil(coordinator.extendedSession(adding: " of menu items", to: shown, settings: settings))
        coordinator.extendSuggestionIfNeeded()
        XCTAssertNil(coordinator.extensionTask, "three words ahead need no top-up")
        coordinator.clearSuggestion()
        XCTAssertNil(coordinator.extensionTask)
    }

    func testAKeyThatLeavesTheSuggestionTakesItDownAtOnce() {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        defer { coordinator.stop() }
        for key in [CotypingInputEvent(kind: .textMutation, characters: "x"),
                    CotypingInputEvent(kind: .textMutation, characters: "")] {
            coordinator.session = shownSession(" up on the timeline", after: "I wanted to follow")
            coordinator.markReady(" up on the timeline")
            coordinator.handleKey(key)
            XCTAssertNil(coordinator.session, key.characters.debugDescription)
            XCTAssertEqual(coordinator.state, .idle)
            XCTAssertFalse(coordinator.inputMonitor.isAcceptActive)
        }
    }

    func testASuggestionWithNowhereToBeShownIsDropped() {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        defer { coordinator.stop() }
        var field = liveField("I wanted to follow", bundleID: "com.google.Chrome")
        field.caretIsExact = false
        coordinator.pendingKeystrokeUptime = DispatchTime.now().uptimeNanoseconds
        coordinator.present(CotypingSession(field: field, fullText: " up on the timeline"), overlayText: " up on the timeline")
        XCTAssertNil(coordinator.session)
        XCTAssertEqual(coordinator.state, .idle)
        XCTAssertFalse(coordinator.inputMonitor.isAcceptActive)
        XCTAssertNil(stats.stats.live["browser"], "nothing was shown, so no wait is measured")
    }

    func testASuggestionLeftAloneIsTakenDownSoTabReachesTheApp() async throws {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        coordinator.idleSuggestionLifetimeMilliseconds = 2_000
        coordinator.session = shownSession(" up on the timeline", after: "I wanted to follow")
        coordinator.markReady(" up on the timeline")
        try await Task.sleep(for: .milliseconds(1_200))
        coordinator.markReady(" on the timeline")
        try await Task.sleep(for: .milliseconds(1_200))
        XCTAssertNotNil(coordinator.session, "typed through 1.2 s ago, inside the lifetime; shown 2.4 s ago, past it")
        let deadline = ContinuousClock.now + .seconds(6)
        while coordinator.session != nil, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertNil(coordinator.session)
        XCTAssertEqual(coordinator.state, .idle)
        XCTAssertNil(coordinator.suggestionExpiryTask)
        XCTAssertFalse(coordinator.inputMonitor.isAcceptActive)
    }

    func testFocusLeavingAShownSuggestionGoesIdleAndPrewarmsTheNewField() {
        settings.cotypingEnabled = true
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        coordinator.session = shownSession(" up on the timeline", after: "I wanted to follow")
        coordinator.markReady(" up on the timeline")

        coordinator.handleFocusChange(CotypingFocus(
            appName: "Notes", bundleID: "com.apple.Notes", capability: .supported, field: liveField("Dear Ana,")))
        let prewarmedField = coordinator.focusPrewarmFieldIdentity
        coordinator.focusPrewarmTask?.cancel()

        XCTAssertNil(coordinator.session)
        XCTAssertEqual(coordinator.state, .idle)
        XCTAssertNotNil(prewarmedField, "The new field is read before its first key")
    }

    func testTheMeetingPauseLabelSurvivesAFocusChange() {
        settings.cotypingEnabled = true
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { [settings] in settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isMeetingRecordingActive: { true },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        coordinator.isRunning = true
        coordinator.meetingRecordingStateChanged(active: true)
        XCTAssertEqual(coordinator.state, .disabled(CotypingMeetingPause.reason))

        coordinator.handleFocusChange(CotypingFocus(
            appName: "Notes", bundleID: "com.apple.Notes", capability: .supported, field: liveField("Dear Ana,")))

        XCTAssertEqual(coordinator.state, .disabled(CotypingMeetingPause.reason))
    }

    func testClearingASuggestionStopsItsIdleClock() {
        let coordinator = makeCoordinator()
        coordinator.session = shownSession(" up", after: "I wanted to follow")
        coordinator.markReady(" up")
        XCTAssertNotNil(coordinator.suggestionExpiryTask)
        coordinator.clearSuggestion()
        XCTAssertNil(coordinator.suggestionExpiryTask)
        XCTAssertNil(coordinator.lastSuggestionActivity)
    }

    func testOnlyTheLatestCaretRereadRuns() {
        let coordinator = makeCoordinator()
        coordinator.session = shownSession(" up", after: "I wanted to follow")
        coordinator.refreshCaretSoon()
        let first = coordinator.caretRefreshTask
        coordinator.refreshCaretSoon()
        XCTAssertTrue(first?.isCancelled ?? false, "a newer key replaces the read")
        let second = coordinator.caretRefreshTask
        coordinator.clearSuggestion()
        XCTAssertTrue(second?.isCancelled ?? false)
        XCTAssertNil(coordinator.caretRefreshTask)
    }

    func testAKeyAfterAPauseReadiesTheModel() async {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        defer { coordinator.stop() }
        coordinator.handleKey(CotypingInputEvent(kind: .navigation, characters: ""))
        await waitForWarmRequests(1)
        XCTAssertEqual(engine.warmRequests, 1)
    }

    func testActivityAsksToReadyTheModelAtMostOncePerInterval() async {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        let start = ContinuousClock.now
        coordinator.warmModelAfterPause(now: start)
        coordinator.warmModelAfterPause(now: start + .seconds(1))
        coordinator.warmModelAfterPause(now: start + CotypingCoordinator.modelWarmRequestInterval + .seconds(1))
        await waitForWarmRequests(2)
        XCTAssertEqual(engine.warmRequests, 2)
    }

    func testTheScreenWakingReadiesTheModel() async {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        coordinator.observeReturnToTheMac()
        defer { coordinator.stopObservingReturnToTheMac() }
        NSWorkspace.shared.notificationCenter.post(name: NSWorkspace.screensDidWakeNotification, object: nil)
        await waitForWarmRequests(1)
        XCTAssertEqual(engine.warmRequests, 1)
    }

    func testTheModelIsLeftAloneWhileStoppedOrRecording() async {
        let stopped = makeCoordinator()
        stopped.warmModelAfterPause()
        let recording = CotypingCoordinator(
            engine: engine,
            settingsProvider: { [settings] in settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isMeetingRecordingActive: { true },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        recording.isRunning = true
        recording.warmModelAfterPause()
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(engine.warmRequests, 0)
    }

    private func waitForWarmRequests(_ count: Int) async {
        let deadline = ContinuousClock.now + .seconds(2)
        while engine.warmRequests < count, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    func testEscapeHoldsOnlyTheFieldItWasPressedInAndOnlyBriefly() {
        let coordinator = makeCoordinator()
        let field = liveField("I wanted to follow", bundleID: "com.apple.TextEdit")
        var other = field
        other.focusIdentityKey = "another-field"
        let now = Date()
        XCTAssertFalse(coordinator.isPausedByEscape(in: field, now: now))

        coordinator.escapePause = (
            fieldAnchor: CotypingFieldIdentity.suggestionAnchor(for: field),
            until: now.addingTimeInterval(CotypingEscapeBehavior.pauseSeconds))
        XCTAssertTrue(coordinator.isPausedByEscape(in: field, now: now.addingTimeInterval(9)))
        XCTAssertFalse(coordinator.isPausedByEscape(in: other, now: now.addingTimeInterval(1)))
        XCTAssertFalse(coordinator.isPausedByEscape(in: field, now: now.addingTimeInterval(11)))
        XCTAssertNil(coordinator.escapePause, "an expired hold is forgotten")
    }

    func testEscapeIsLeftAloneWhenNoSuggestionIsShowing() {
        let coordinator = makeCoordinator()
        coordinator.isRunning = true
        XCTAssertFalse(coordinator.dismissFromTap(), "Escape must reach the app")
        XCTAssertNil(coordinator.escapePause)
        coordinator.session = shownSession(" up", after: "I wanted to follow")
        XCTAssertFalse(coordinator.dismissFromTap())
        XCTAssertNil(coordinator.escapePause)
    }

    func testHostPublishPollIntervalUsesFastThenSlowPhase() {
        XCTAssertEqual(CotypingCoordinator.hostPublishFirstPollIntervalMs, 6)
        XCTAssertEqual(CotypingCoordinator.hostPublishPollIntervalMs(elapsedMilliseconds: 0), 8)
        XCTAssertEqual(CotypingCoordinator.hostPublishPollIntervalMs(elapsedMilliseconds: 59), 8)
        XCTAssertEqual(CotypingCoordinator.hostPublishPollIntervalMs(elapsedMilliseconds: 60), 25)
        XCTAssertEqual(CotypingCoordinator.hostPublishPollIntervalMs(elapsedMilliseconds: 250), 25)
    }

    func testLowPowerModePausesSkipsWarmthAndResumesWhenCleared() async {
        settings.cotypingEnabled = true
        settings.cotypingPauseInLowPowerMode = true
        var lowPower = true
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { [settings] in settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isLowPowerModeProvider: { lowPower },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        coordinator.isRunning = true
        coordinator.lowPowerModeChanged()
        XCTAssertEqual(coordinator.state, .disabled(CotypingLowPowerPause.reason))

        coordinator.warmModelAfterPause()
        try? await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(engine.warmRequests, 0)

        coordinator.handleFocusChange(CotypingFocus(
            appName: "Notes", bundleID: "com.apple.Notes", capability: .supported, field: liveField("Dear Ana,")))
        XCTAssertEqual(coordinator.state, .disabled(CotypingLowPowerPause.reason))
        XCTAssertNil(coordinator.focusPrewarmFieldIdentity)

        lowPower = false
        coordinator.lowPowerModeChanged()
        XCTAssertEqual(coordinator.state, .idle)
    }

    func testSelectionSynonymsRespectPrivacyRecordingAndUseRawPrompt() async throws {
        settings.cotypingEnabled = true
        settings.cotypingSelectionSynonyms = true
        settings.cotypingExcludedApps = "SecretApp"
        settings.cotypingExcludedDomains = "bank.example.com"
        engine.result = .success(" rapid\n2. swift\n3. quick")

        func selectionFocus(
            appName: String = "Safari",
            bundleID: String = "com.apple.Safari",
            host: String? = "docs.example.com",
            isPrivateWindow: Bool = false
        ) -> CotypingFocus {
            let snapshot = CotypingSelectionSnapshot(
                appName: appName,
                bundleID: bundleID,
                processID: 42,
                role: "AXTextArea",
                focusIdentityKey: "field-1",
                selectedText: "fast",
                precedingText: "This was very ",
                trailingText: " today.",
                selectionRect: CGRect(x: 10, y: 10, width: 40, height: 18),
                inputFrameRect: CGRect(x: 0, y: 0, width: 400, height: 200),
                fieldStyle: nil,
                caretIsExact: true)
            return CotypingFocus(
                appName: appName,
                bundleID: bundleID,
                capability: .blocked("Text selected."),
                field: nil,
                focusIdentityKey: "field-1",
                host: host,
                isPrivateWindow: isPrivateWindow,
                selection: snapshot)
        }

        var recording = true
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { self.settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isMeetingRecordingActive: { recording },
            isLowPowerModeProvider: { false },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        coordinator.isRunning = true
        defer { coordinator.stop() }

        coordinator.requestSynonymsNow(for: selectionFocus(), forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled(CotypingMeetingPause.reason))
        XCTAssertTrue(engine.requests.isEmpty)

        recording = false
        coordinator.requestSynonymsNow(for: selectionFocus(isPrivateWindow: true), forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled("Disabled in private browser windows."))

        coordinator.requestSynonymsNow(for: selectionFocus(host: "app.bank.example.com"), forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled("Disabled on app.bank.example.com."))

        coordinator.requestSynonymsNow(for: selectionFocus(host: nil), forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled("Cannot verify this browser site — Cotyping paused."))

        coordinator.requestSynonymsNow(
            for: selectionFocus(appName: "SecretApp", bundleID: "com.example.secret", host: nil),
            forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled("Disabled in SecretApp."))

        settings.cotypingSelectionSynonyms = false
        coordinator.requestSynonymsNow(for: selectionFocus(), forceActivated: true)
        XCTAssertEqual(coordinator.state, .disabled("Selection synonyms are off."))
        XCTAssertTrue(engine.requests.isEmpty)

        settings.cotypingSelectionSynonyms = true
        coordinator.requestSynonymsNow(for: selectionFocus(), forceActivated: true)
        let deadline = ContinuousClock.now + .seconds(2)
        while engine.requests.isEmpty, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(engine.requests.count, 1)
        XCTAssertEqual(engine.requests.first?.isRawPrompt, true)
    }

    func testAutomaticSynonymsRespectIntegratedTerminalAndCodeBufferRestrictions() {
        settings.cotypingEnabled = true
        settings.cotypingSelectionSynonyms = true
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { self.settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isLowPowerModeProvider: { false },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)

        func editorFocus(isIntegratedTerminal: Bool, isCodeBuffer: Bool) -> CotypingFocus {
            let snapshot = CotypingSelectionSnapshot(
                appName: "Visual Studio Code",
                bundleID: "com.microsoft.VSCode",
                processID: 42,
                role: "AXTextArea",
                focusIdentityKey: "code-field",
                selectedText: "fast",
                precedingText: "This was very ",
                trailingText: " today.",
                selectionRect: CGRect(x: 10, y: 10, width: 40, height: 18),
                inputFrameRect: CGRect(x: 0, y: 0, width: 400, height: 200),
                fieldStyle: nil,
                caretIsExact: true,
                isIntegratedTerminal: isIntegratedTerminal,
                isCodeBuffer: isCodeBuffer)
            return CotypingFocus(
                appName: "Visual Studio Code",
                bundleID: "com.microsoft.VSCode",
                capability: .blocked("Text selected."),
                field: nil,
                focusIdentityKey: "code-field",
                selection: snapshot)
        }

        let terminalFocus = editorFocus(isIntegratedTerminal: true, isCodeBuffer: false)
        XCTAssertEqual(
            coordinator.synonymsDisabledReason(for: terminalFocus, settings: settings, forceActivated: false),
            "Not available in the integrated terminal.")
        XCTAssertNil(
            coordinator.synonymsDisabledReason(for: terminalFocus, settings: settings, forceActivated: true))

        let codeFocus = editorFocus(isIntegratedTerminal: false, isCodeBuffer: true)
        XCTAssertEqual(
            coordinator.synonymsDisabledReason(for: codeFocus, settings: settings, forceActivated: false),
            "Code editor completions are off for Visual Studio Code.")
        XCTAssertNil(
            coordinator.synonymsDisabledReason(for: codeFocus, settings: settings, forceActivated: true))
    }

    func testBrowserDwellSynonymValidationDoesNotSelfCancelWhenHostResolves() async throws {
        settings.cotypingEnabled = true
        settings.cotypingSelectionSynonyms = true
        settings.cotypingSelectionSynonymsDelayMs = 200
        settings.cotypingExcludedDomains = "bank.example.com"
        engine.result = .success(" rapid\n2. swift")

        let snapshot = CotypingSelectionSnapshot(
            appName: "Safari",
            bundleID: "com.apple.Safari",
            processID: 42,
            role: "AXTextArea",
            focusIdentityKey: "safari-field",
            selectedText: "fast",
            precedingText: "This was very ",
            trailingText: " today.",
            selectionRect: CGRect(x: 10, y: 10, width: 40, height: 18),
            inputFrameRect: CGRect(x: 0, y: 0, width: 400, height: 200),
            fieldStyle: nil,
            caretIsExact: true)
        let withoutHost = CotypingFocus(
            appName: "Safari",
            bundleID: "com.apple.Safari",
            capability: .blocked("Text selected."),
            field: nil,
            focusIdentityKey: "safari-field",
            host: nil,
            selection: snapshot)
        let allowedHost = CotypingFocus(
            appName: "Safari",
            bundleID: "com.apple.Safari",
            capability: .blocked("Text selected."),
            field: nil,
            focusIdentityKey: "safari-field",
            host: "docs.example.com",
            selection: snapshot)

        let executor = CotypingAXSnapshotExecutor(deadlineMilliseconds: 1_000) { options in
            options.contains(.url) ? allowedHost : withoutHost
        }
        let tracker = CotypingFocusTracker(snapshotExecutor: executor)
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { self.settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isLowPowerModeProvider: { false },
            selfBundleID: "me.dotenv.LokalBot.tests",
            focusTracker: tracker,
            stats: stats)
        tracker.onChange = { [weak coordinator] focus in
            coordinator?.handleFocusChange(focus)
        }
        coordinator.isRunning = true
        defer { coordinator.stop() }

        _ = await tracker.refreshNow(includeURL: false)
        let deadline = ContinuousClock.now + .seconds(2)
        while engine.requests.isEmpty, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertEqual(engine.requests.count, 1)
        XCTAssertEqual(engine.requests.first?.isRawPrompt, true)
        XCTAssertNil(tracker.focus.host)
    }

    func testSynonymParseCandidatesStripsCompleteAndDanglingThinkingBlocks() {
        XCTAssertEqual(
            CotypingSynonyms.parseCandidates(from: "<think>reasoning</think>rapid\n2. swift", original: "fast"),
            ["rapid", "swift"])
        XCTAssertEqual(
            CotypingSynonyms.parseCandidates(from: "<think>first</think>rapid\n<think>second</think>2. swift", original: "fast"),
            ["rapid", "swift"])
        XCTAssertEqual(
            CotypingSynonyms.parseCandidates(from: "<think>unterminated reasoning\n2. leaked", original: "fast"),
            [])
    }

    func testGlobalExcludedAppsAndDomainsApplyAcrossCotypingPrivacySynonymsAndMonitoring() async throws {
        defer { CotypingAXHelper.configureAppReadPolicy(CotypingAppReadPolicy()) }
        settings.cotypingEnabled = true
        settings.cotypingSelectionSynonyms = true
        settings.cotypingExcludedApps = ""
        settings.cotypingExcludedDomains = ""
        settings.excludedApps = "SecretGlobalApp"
        settings.excludedScreenDomains = "vault.example.com"

        let privacy = CotypingPrivacySettings(settings: settings, selfBundleID: "me.dotenv.LokalBot.tests")
        XCTAssertTrue(privacy.appReadPolicy.excludedApps.contains("SecretGlobalApp"))
        XCTAssertTrue(privacy.excludedDomains.contains("vault.example.com"))
        XCTAssertFalse(privacy.appReadPolicy.allows(appName: "SecretGlobalApp", bundleID: "com.example.secret"))

        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { self.settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isLowPowerModeProvider: { false },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        coordinator.isRunning = true
        defer { coordinator.stop() }

        let excludedAppField = CotypingField(
            appName: "SecretGlobalApp", bundleID: "com.example.secret", processID: 42, role: "AXTextArea",
            precedingText: "Hello ", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true)
        let excludedAppFocus = CotypingFocus(
            appName: "SecretGlobalApp", bundleID: "com.example.secret",
            capability: .supported, field: excludedAppField)
        XCTAssertFalse(coordinator.typingCounts(in: excludedAppFocus))

        let excludedDomainField = CotypingField(
            appName: "Safari", bundleID: "com.apple.Safari", processID: 42, role: "AXTextArea",
            precedingText: "Hello ", trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true)
        let excludedDomainFocus = CotypingFocus(
            appName: "Safari", bundleID: "com.apple.Safari",
            capability: .supported, field: excludedDomainField, host: "app.vault.example.com")
        XCTAssertFalse(coordinator.typingCounts(in: excludedDomainFocus))

        let synonymSnapshot = CotypingSelectionSnapshot(
            appName: "Safari", bundleID: "com.apple.Safari", processID: 42, role: "AXTextArea",
            focusIdentityKey: "field-global", selectedText: "fast",
            precedingText: "API_KEY=supersecretvalue123 this is ", trailingText: " token=ghp_abcdefghijklmnopqrstuvwxyz123456",
            selectionRect: .zero, inputFrameRect: .zero, fieldStyle: nil, caretIsExact: true)
        let globalExcludedDomainSelection = CotypingFocus(
            appName: "Safari", bundleID: "com.apple.Safari", capability: .blocked("Text selected."),
            field: nil, focusIdentityKey: "field-global", host: "vault.example.com", selection: synonymSnapshot)
        XCTAssertEqual(
            coordinator.synonymsDisabledReason(for: globalExcludedDomainSelection, settings: settings, forceActivated: true),
            "Disabled on vault.example.com.")

        let globalExcludedAppSelection = CotypingFocus(
            appName: "SecretGlobalApp", bundleID: "com.example.secret", capability: .blocked("Text selected."),
            field: nil, focusIdentityKey: "field-global", host: nil, selection: synonymSnapshot)
        XCTAssertEqual(
            coordinator.synonymsDisabledReason(for: globalExcludedAppSelection, settings: settings, forceActivated: true),
            "Disabled in SecretGlobalApp.")

        let allowedSelection = CotypingFocus(
            appName: "Safari", bundleID: "com.apple.Safari", capability: .blocked("Text selected."),
            field: nil, focusIdentityKey: "field-global", host: "docs.example.com", selection: synonymSnapshot)
        engine.result = .success("rapid\n2. swift")
        coordinator.requestSynonymsNow(for: allowedSelection, forceActivated: true)
        let deadline = ContinuousClock.now + .seconds(2)
        while engine.requests.isEmpty, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10))
        }
        let sent = try XCTUnwrap(engine.requests.first)
        XCTAssertFalse(sent.prompt.contains("supersecretvalue123"))
        XCTAssertFalse(sent.prompt.contains("ghp_abcdefghijklmnopqrstuvwxyz123456"))
        XCTAssertFalse(sent.prefixText.contains("supersecretvalue123"))
        XCTAssertFalse(sent.trailingText.contains("ghp_abcdefghijklmnopqrstuvwxyz123456"))
    }

    func testRevokingRemoteAutocompleteOriginCancelsInFlightWorkAndClearsSuggestion() async {
        defer { CotypingAXHelper.configureAppReadPolicy(CotypingAppReadPolicy()) }
        var original = AppSettings()
        original.cotypingEnabled = true
        original.cotypingBackend = .server
        original.cotypingServerBaseURL = "https://complete.example.invalid/v1"
        original.approvedRemoteAutocompleteOrigins = ["https://complete.example.invalid"]

        var revoked = original
        revoked.approvedRemoteAutocompleteOrigins = []
        var switchedBackend = original
        switchedBackend.cotypingBackend = .onDevice
        var changedURL = original
        changedURL.cotypingServerBaseURL = "https://other.example.invalid/v1"
        var thinkServerA = original
        thinkServerA.cotypingBackend = .thinkServer
        thinkServerA.summarizerBackend = .openAICompatible
        thinkServerA.openAIBaseURL = "https://think-a.example.invalid/v1"
        var thinkServerB = thinkServerA
        thinkServerB.openAIBaseURL = "https://think-b.example.invalid/v1"

        XCTAssertNotEqual(
            CotypingPrivacySettings(settings: original, selfBundleID: "me.dotenv.LokalBot.tests"),
            CotypingPrivacySettings(settings: revoked, selfBundleID: "me.dotenv.LokalBot.tests"))
        XCTAssertNotEqual(
            CotypingPrivacySettings(settings: original, selfBundleID: "me.dotenv.LokalBot.tests"),
            CotypingPrivacySettings(settings: switchedBackend, selfBundleID: "me.dotenv.LokalBot.tests"))
        XCTAssertNotEqual(
            CotypingPrivacySettings(settings: original, selfBundleID: "me.dotenv.LokalBot.tests"),
            CotypingPrivacySettings(settings: changedURL, selfBundleID: "me.dotenv.LokalBot.tests"))
        XCTAssertNotEqual(
            CotypingPrivacySettings(settings: thinkServerA, selfBundleID: "me.dotenv.LokalBot.tests"),
            CotypingPrivacySettings(settings: thinkServerB, selfBundleID: "me.dotenv.LokalBot.tests"))
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: revoked))
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: switchedBackend))
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: original, to: changedURL))
        XCTAssertTrue(AppState.cotypingLifecycleChanged(from: thinkServerA, to: thinkServerB))

        settings = original
        let coordinator = CotypingCoordinator(
            engine: engine,
            settingsProvider: { self.settings },
            learningStore: CotypingLearningStore(storageRoot: tempDir, initialSnapshot: .init()),
            isLowPowerModeProvider: { false },
            selfBundleID: "me.dotenv.LokalBot.tests",
            stats: stats)
        coordinator.appliedPrivacySettings = CotypingPrivacySettings(
            settings: settings,
            selfBundleID: "me.dotenv.LokalBot.tests")
        let pendingGeneration = Task<Void, Never> { _ = try? await Task.sleep(for: .seconds(30)) }
        let pendingSynonyms = Task<Void, Never> { _ = try? await Task.sleep(for: .seconds(30)) }
        coordinator.generationTask = pendingGeneration
        coordinator.synonymDwellTask = pendingSynonyms
        coordinator.session = shownSession(" up", after: "I wanted to follow")
        let previousEpoch = coordinator.contextEpoch
        let previousGeneration = coordinator.generation
        let previousSynonymGeneration = coordinator.synonymGeneration

        settings.approvedRemoteAutocompleteOrigins = []
        coordinator.applySettings()

        XCTAssertTrue(pendingGeneration.isCancelled)
        XCTAssertTrue(pendingSynonyms.isCancelled)
        XCTAssertNil(coordinator.generationTask)
        XCTAssertNil(coordinator.synonymDwellTask)
        XCTAssertNil(coordinator.session)
        XCTAssertNotEqual(coordinator.contextEpoch, previousEpoch)
        XCTAssertNotEqual(coordinator.generation, previousGeneration)
        XCTAssertNotEqual(coordinator.synonymGeneration, previousSynonymGeneration)
        XCTAssertEqual(
            coordinator.appliedPrivacySettings,
            CotypingPrivacySettings(settings: settings, selfBundleID: "me.dotenv.LokalBot.tests"))
    }
}
