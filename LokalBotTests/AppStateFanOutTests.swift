import AudioToolbox
import CryptoKit
import XCTest
import Combine
@testable import LokalBot

@MainActor
final class AppStateFanOutTests: XCTestCase {
    func testTypingMeetingNotesDoesNotRepublishAppState() {
        let app = AppState()
        var updates = 0
        let observer = app.objectWillChange.sink { updates += 1 }
        let meetingID = UUID()
        var text = ""
        for character in "Send the revised launch plan to Ana" {
            text.append(character)
            app.meetingNoteDrafts[meetingID] = text
        }
        XCTAssertEqual(updates, 0, "A keystroke in meeting notes must not re-render the whole app")
        XCTAssertEqual(app.meetingNoteDrafts[meetingID], text, "A remounted editor must resume the draft")
        withExtendedLifetime(observer) {}
    }

    func testTypingAnAskQueryRepublishesOnlyTheRecallWorkspace() {
        let app = AppState()
        var appUpdates = 0
        var recallUpdates = 0
        let appObserver = app.objectWillChange.sink { appUpdates += 1 }
        let recallObserver = app.recall.objectWillChange.sink { recallUpdates += 1 }
        var query = ""
        for character in "budget review" {
            query.append(character)
            app.recall.query = query
        }
        app.recallState.facet = .screen
        XCTAssertEqual(appUpdates, 0, "A keystroke in Ask must not re-render the whole app")
        XCTAssertEqual(recallUpdates, 14)
        XCTAssertEqual(app.recallQuery, "budget review")
        XCTAssertEqual(app.recall.state.facet, .screen)
        withExtendedLifetime((appObserver, recallObserver)) {}
    }

    func testSwitchingSettingsCategoryRepublishesAppStateOnce() {
        let app = AppState()
        let original = app.settingsTab
        defer { app.settingsTab = original }
        let target: AppState.SettingsTab = original == .privacy ? .general : .privacy
        var updates = 0
        let observer = app.objectWillChange.sink { updates += 1 }
        app.selectSettingsTab(target)
        XCTAssertEqual(updates, 1, "Clearing an already-empty focus must not add a second change")
        app.selectSettingsTab(target)
        XCTAssertEqual(updates, 1, "Choosing the shown category changes nothing")
        XCTAssertEqual(app.settingsTab, target)
        withExtendedLifetime(observer) {}
    }

    func testReloadingUnchangedDreamMemoryDoesNotRepublishAppState() {
        let app = AppState()
        app.refreshDreamMemory()
        var updates = 0
        let observer = app.objectWillChange.sink { updates += 1 }
        app.refreshDreamMemory()
        app.refreshDreamMemory()
        XCTAssertEqual(updates, 0, "Settings visits and evidence changes reload an unchanged memory")
        withExtendedLifetime(observer) {}
    }

    func testAppScenesRefreshOnlyWhenTheirValuesChange() async {
        let app = AppState()
        let scene = AppSceneState(app: app)
        var updates = 0
        let observer = scene.objectWillChange.sink { updates += 1 }
        app.textRecognitionStalled = true
        app.actionSelection = ["action"]
        app.selectedPersonID = "person"
        app.evidenceMeetingID = UUID()
        await drainMainQueue()
        XCTAssertEqual(updates, 0, "The App body, menus and scenes must not rebuild for unrelated changes")

        app.navSection = .agent
        await drainMainQueue()
        XCTAssertEqual(updates, 1)
        XCTAssertTrue(scene.values.agentActive)
        XCTAssertFalse(scene.values.canSearchSelectedMeeting)
        withExtendedLifetime(observer) {}
    }

    func testTheStatusGlyphFollowsWhatNeedsAttention() async throws {
        let app = AppState()
        let scene = AppSceneState(app: app)
        XCTAssertFalse(scene.values.needsAttention)
        XCTAssertFalse(scene.values.dayMemoryPaused)
        var updates = 0
        let observer = scene.objectWillChange.sink { updates += 1 }

        app.lastError = "Could not reach the model server."
        await drainMainQueue()
        XCTAssertTrue(scene.values.needsAttention)
        XCTAssertEqual(updates, 1)
        app.lastError = nil
        await drainMainQueue()
        XCTAssertFalse(scene.values.needsAttention)

        let request = try app.settingsApprovals.submit(
            .secret(.openAICompatible, value: "synthetic"), caller: "test", items: [], changes: [])
        await drainMainQueue()
        XCTAssertTrue(scene.values.needsAttention, "A waiting approval reaches the glyph without AppState")
        app.settingsApprovals.deny(request.id)
        await drainMainQueue()
        XCTAssertFalse(scene.values.needsAttention)
        XCTAssertEqual(updates, 4)
        withExtendedLifetime(observer) {}
    }

    func testDownloadProgressReachesModelViewsButNotAppState() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("fan-out-download-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        defer { try? FileManager.default.removeItem(at: root) }
        let ticks = 40
        let downloads = ModelDownloadManager(
            stagedDownloader: { _, _, _, _, progress in
                for written in 1...ticks {
                    progress.publish(.init(bytesWritten: Int64(written), totalBytes: 100))
                }
                try await Task.sleep(for: .seconds(60))
                throw CancellationError()
            },
            sha256Digest: { _ in "" })
        let roles = ModelRoles(
            settings: { AppSettings() }, storage: storage, downloads: downloads,
            downloadedTranscriptionModels: { _ in [] }, onReadinessChanged: {})
        var modelViewUpdates = 0
        var relayed = 0
        let viewObserver = roles.objectWillChange.sink { modelViewUpdates += 1 }
        let relayObserver = roles.readinessChanges.sink { relayed += 1 }

        downloads.download(url: "https://models.example.test/think.gguf", fileName: "think.gguf",
                           id: "think", expectedSHA256: String(repeating: "a", count: 64), storage: storage)
        let deadline = Date().addingTimeInterval(5)
        while roles.downloadProgress["think"] != Double(ticks) / 100, Date() < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertEqual(roles.downloadProgress["think"], Double(ticks) / 100)
        XCTAssertGreaterThanOrEqual(modelViewUpdates, ticks, "Progress views observe ModelRoles directly")
        XCTAssertEqual(relayed, 1, "Only the start of the download is a readiness change")

        downloads.cancel(id: "think")
        XCTAssertNil(roles.downloadProgress["think"])
        XCTAssertEqual(relayed, 2, "The end of the download is a readiness change")
        withExtendedLifetime((viewObserver, relayObserver)) {}
    }

    func testPrepareForTerminationDoesNotInstantiateUnusedServices() async {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("termination-lazy-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))

        XCTAssertTrue(app.instantiatedTerminationServiceNamesForTesting.isEmpty)
        XCTAssertTrue(app.prepareRecordingForTermination())
        XCTAssertTrue(app.instantiatedTerminationServiceNamesForTesting.isEmpty)

        let finished = await app.prepareForTermination()
        XCTAssertTrue(finished)
        XCTAssertEqual(app.instantiatedTerminationServiceNamesForTesting, [])
    }

    func testPrepareForTerminationCancelsTrackedImportTask() async {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("termination-tasks-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))
        let started = expectation(description: "import started")
        let cancelled = expectation(description: "import cancelled")

        app.beginRecordingImport(named: "test.m4a") { _ in
            started.fulfill()
            do {
                try await Task.sleep(for: .seconds(30))
            } catch {
                if Task.isCancelled { cancelled.fulfill() }
            }
        }

        await fulfillment(of: [started], timeout: 2)
        app.beginRecordingImport(named: "queued.m4a") { _ in
            XCTFail("A queued import started during termination")
        }
        let finished = await app.prepareForTermination()
        XCTAssertTrue(finished)
        await fulfillment(of: [cancelled], timeout: 2)
        XCTAssertTrue(app.importingRecordings.isEmpty)
        XCTAssertEqual(app.instantiatedTerminationServiceNamesForTesting, [])
    }

    func testPrepareForTerminationStopsLiveTranscriberAndCancelsFollowThroughSession() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("termination-live-ft-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let app = AppState(storage: StorageManager(rootURL: root))
        let folder = root.appendingPathComponent("meeting-1", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let transcriber = LiveMeetingTranscriber(
            storageRoot: root,
            detectSpeech: { _ in false },
            transcribe: { _, _ in Transcript(segments: [], engine: "local") },
            timing: .init(idlePoll: .milliseconds(5), retryBaseSeconds: 0.005),
            settings: { app.settings })
        app.installLiveTranscriberForTesting(transcriber)
        transcriber.prepare(folder: folder)
        transcriber.activate()
        XCTAssertTrue(transcriber.isRunning)

        let started = expectation(description: "follow-through started")
        let cancelled = expectation(description: "follow-through cancelled")
        let environment = TerminationFollowThroughEnvironment()
        let target = FollowThroughTarget(
            meetingID: UUID(), meetingTitle: "Sync", meetingDate: Date(),
            actionID: "a1", text: "Send draft", owner: "Me", due: nil, evidence: [])
        let session = FollowThroughSession(
            target: target, briefing: "ACTION: Send draft", model: "test",
            environment: environment,
            call: { _, _ in
                started.fulfill()
                do {
                    try await Task.sleep(for: .seconds(30))
                } catch {
                    if Task.isCancelled { cancelled.fulfill() }
                    throw error
                }
                return MuseChatClient.Reply(content: "", toolCalls: [], usage: .init(), finishReason: "stop")
            })
        app.followThroughSession = session
        session.start()
        await fulfillment(of: [started], timeout: 2)

        let finished = await app.prepareForTermination()
        XCTAssertTrue(finished)
        await fulfillment(of: [cancelled], timeout: 2)
        XCTAssertFalse(transcriber.isRunning)
        XCTAssertNil(app.followThroughSession)
        XCTAssertEqual(session.state, .failed("Stopped."))
    }

    func testPersonalLearningWaitsForDeferredChatHistory() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("personal-learning-history-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let key = SymmetricKey(data: Data(repeating: 0x4D, count: 32))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let day = try XCTUnwrap(calendar.date(from: DateComponents(year: 2026, month: 10, day: 12, hour: 10)))
        let chatStore = ChatStore(rootURL: root, encryptionKey: { key })
        let savedConversation = Conversation(messages: [
            ChatMessage(
                role: .user,
                text: "I am relocating to Lisbon next month, what should I prepare?",
                createdAt: day),
        ])
        XCTAssertTrue(chatStore.save(savedConversation))

        let deferredChat = ChatViewModel(
            makeEngine: { throw CancellationError() },
            tools: EmptyTerminationChatRunner(),
            store: chatStore,
            deferHistoryLoading: true)
        let app = AppState(storage: StorageManager(rootURL: root))
        app.installChatForTesting(deferredChat)

        let target = DreamScheduler.target(for: day, calendar: calendar)
        let result = await app.personalLearningTypedLines(for: target)
        XCTAssertEqual(result.lines.map(\.text), ["I am relocating to Lisbon next month, what should I prepare?"])
        XCTAssertEqual(result.lines.first?.source, .ask(conversationID: savedConversation.id))
    }

    func testPrimaryEvidenceDidChangeOnActivityDayAndClearDreamMemoryRetractDerivedMemory() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("retraction-appstate-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let key = SymmetricKey(data: Data(repeating: 0x6A, count: 32))
        let app = AppState(storage: StorageManager(rootURL: root))
        let day = Date(timeIntervalSince1970: 1_790_000_000)
        let dayKey = DreamDay.key(for: day, calendar: .current)
        let revision = try app.dreamStore.evidenceRevision()

        let store = PersonalModelStore(root: root, encryptionKey: { key })
        let personal = PersonalModelController(
            store: store,
            claimEvidenceCheck: { [dreamStore = app.dreamStore] in dreamStore.claimEvidenceCheck() })
        app.installPersonalModelForTesting(personal)

        let codingClaim = PersonalModel.LearningCandidate(
            kind: .preference,
            text: "I prefer small PRs.",
            quote: "I prefer small PRs",
            origin: .typed(source: .codingAgent(name: "Codex"), dayKey: dayKey),
            evidence: DreamEvidenceProvenance(
                sources: [DreamEvidenceSource(kind: .screenDay, id: dayKey, dayKey: dayKey)],
                revision: revision),
            needsReview: true)
        let workMemoryClaim = PersonalModel.LearningCandidate(
            kind: .goal,
            text: "Ship LokalBot 1.0 this year.",
            quote: nil,
            origin: .workMemory(dayKey: dayKey),
            evidence: DreamEvidenceProvenance(
                sources: [DreamEvidenceSource(kind: .meeting, id: UUID().uuidString, dayKey: dayKey)],
                revision: revision,
                dependsOnWorkMemory: true),
            needsReview: true)
        personal.learn([codingClaim, workMemoryClaim])
        XCTAssertEqual(personal.currentClaims().count, 2)

        app.primaryEvidenceDidChange(on: [day])
        XCTAssertEqual(personal.currentClaims().map(\.text), ["Ship LokalBot 1.0 this year."])

        let projectID = try XCTUnwrap(app.projectStore.track(name: "Larkspur"))
        let reviewProfile = ProjectProfile(
            id: "tracked:" + projectID.uuidString, name: "Larkspur", kind: .tracked(projectID),
            otherNames: [], meetings: [], myActions: [], othersActions: [], olderOthersActions: [],
            decisions: [],
            reviewNotes: [.init(name: "Larkspur", status: "Ready for launch", lastActiveDay: dayKey)],
            days: [], windows: [], people: [], lastActive: day)
        await app.projectStore.writeSummary(for: reviewProfile, automatic: false, location: "this Mac") {
            ReviewStubEngine()
        }
        XCTAssertNotNil(app.projectStore.summaries[projectID])

        let unloadedPersonal = PersonalModelController(
            store: store,
            claimEvidenceCheck: { [dreamStore = app.dreamStore] in dreamStore.claimEvidenceCheck() })
        app.installPersonalModelForTesting(unloadedPersonal)

        app.clearDreamMemory()

        XCTAssertNil(app.projectStore.summaries[projectID])
        XCTAssertNil(ProjectStore(directory: app.projectStore.directory).summaries[projectID])
        XCTAssertTrue(unloadedPersonal.currentClaims().isEmpty)
        XCTAssertTrue(PersonalModelController(store: store).currentClaims().isEmpty)
    }

    func testApplyFileSearchSettingDeletesOrphanedIndexWhenDisabled() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("orphan-files-index-\(UUID().uuidString)", isDirectory: true)
        let indexFolder = root.appendingPathComponent(FileSearchService.indexFolderName, isDirectory: true)
        try FileManager.default.createDirectory(at: indexFolder, withIntermediateDirectories: true)
        try Data("orphan".utf8).write(to: indexFolder.appendingPathComponent("stale.db"))
        defer { try? FileManager.default.removeItem(at: root) }

        let app = AppState(storage: StorageManager(rootURL: root))
        app.settings.fileSearchEnabled = false
        let service = FileSearchService(
            indexFolder: indexFolder,
            startEmbedder: { _ in throw CancellationError() })
        app.installFileSearchForTesting(service)
        app.setLibraryReadyForTesting(true)

        app.applyFileSearchSetting()
        await service.waitUntilIdle()

        XCTAssertFalse(FileManager.default.fileExists(atPath: indexFolder.path))
    }

    func testAudioMonitorUpdatesDoNotRepublishAppState() {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("fan-out-audio-monitor-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))
        app.bindStateObserversForTesting()

        var appUpdates = 0
        var monitorUpdates = 0
        let appObserver = app.objectWillChange.sink { appUpdates += 1 }
        let monitorObserver = app.audioMonitor.objectWillChange.sink { monitorUpdates += 1 }

        for index in 0..<25 {
            let process = AudioProcess(
                id: pid_t(1_000 + index),
                name: "Zoom",
                bundleID: "us.zoom.xos",
                objectID: AudioObjectID(2_000 + index),
                isRunningOutput: true)
            app.audioMonitor.apply([process])
            _ = app.audioMonitor.accept()
            app.audioMonitor.apply([])
        }
        let updatesAfterCycle = monitorUpdates
        _ = app.audioMonitor.accept()
        app.audioMonitor.isRecordingActive = true
        app.audioMonitor.isRecordingActive = false

        XCTAssertEqual(appUpdates, 0, "AudioSourceMonitor updates must not fan out through AppState")
        XCTAssertGreaterThanOrEqual(updatesAfterCycle, 50, "Direct observers of AudioSourceMonitor still update")
        XCTAssertEqual(monitorUpdates, updatesAfterCycle, "Clearing an already-nil detectedProcess must not republish")
        withExtendedLifetime((appObserver, monitorObserver)) {}
    }

    func testNavigationHandoffAndDreamingDoNotRepublishAppState() {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("fan-out-subobservables-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))
        app.bindStateObserversForTesting()
        let dreaming = app.dreaming
        defer { dreaming.stop() }

        var appUpdates = 0
        var handoffUpdates = 0
        var dreamUpdates = 0
        let appObserver = app.objectWillChange.sink { appUpdates += 1 }
        let handoffObserver = app.navigationHandoff.$revision.dropFirst().sink { _ in handoffUpdates += 1 }
        let dreamObserver = dreaming.objectWillChange.sink { dreamUpdates += 1 }

        let meetingID = UUID()
        app.navigationHandoff.stageAsk(query: "launch", dayScope: nil, screenSnapshotIDs: nil, submit: false)
        _ = app.navigationHandoff.consumeAsk()
        app.navigationHandoff.stageMeeting(meetingID, seek: 12, intent: .reveal)
        _ = app.navigationHandoff.consumeMeetingEvidence(for: meetingID)
        app.navigationHandoff.stageTimelineDay(Date())
        _ = app.navigationHandoff.consumeTimelineDay()

        dreaming.configure(
            DreamScheduler.Configuration(enabled: false, hour: 3, firstEligibleDayKey: ""),
            hasReport: { _ in false },
            canRun: { false },
            dream: { _ in },
            onError: { _ in })
        dreaming.stop()

        XCTAssertEqual(appUpdates, 0, "NavigationHandoff and DreamScheduler must not fan out through AppState")
        XCTAssertEqual(handoffUpdates, 6)
        XCTAssertGreaterThan(dreamUpdates, 0)
        withExtendedLifetime((appObserver, handoffObserver, dreamObserver)) {}
    }

    func testSettingsDidSetDoesNotReenterOnDreamingNormalizationOrShortcutFallback() {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("settings-reentry-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let app = AppState(storage: StorageManager(rootURL: root))
        var baseline = AppSettings()
        baseline.dreamingEnabled = false
        baseline.dreamingFirstEligibleDayKey = nil
        baseline.quickRecallEnabled = false
        baseline.quickRecallShortcut = DictationShortcut(keyCode: nil, modifiers: [.maskControl, .maskShift])
        app.settings = baseline
        app.setInteractiveForTesting(true)
        defer {
            app.setInteractiveForTesting(false)
            app.dreaming.stop()
            app.quickRecallHotKey.stop()
        }

        var storeWrites = 0
        let storeObserver = app.settingsStore.$current.dropFirst().sink { _ in storeWrites += 1 }

        app.resetSettingsApplyDiagnosticsForTesting()
        app.settings.dreamingEnabled = true
        XCTAssertEqual(
            app.settings.dreamingFirstEligibleDayKey,
            AppState.dreamingFirstEligibleDayKey(enabled: true))
        XCTAssertEqual(app.settingsApplyPassCountForTesting, 1)
        XCTAssertEqual(app.maxSettingsApplyDepthForTesting, 1)
        XCTAssertEqual(storeWrites, 1)
        XCTAssertEqual(app.settingsStore.current, app.settings)

        app.settings.dreamingEnabled = false
        XCTAssertNil(app.settings.dreamingFirstEligibleDayKey)
        XCTAssertEqual(app.settingsApplyPassCountForTesting, 2)
        XCTAssertEqual(app.maxSettingsApplyDepthForTesting, 1)
        XCTAssertEqual(storeWrites, 2)
        XCTAssertEqual(app.settingsStore.current, app.settings)

        storeWrites = 0
        app.resetSettingsApplyDiagnosticsForTesting()
        app.lastError = nil
        app.settings.quickRecallEnabled = true
        XCTAssertFalse(app.settings.quickRecallEnabled)
        XCTAssertNotNil(app.lastError)
        XCTAssertEqual(app.settingsApplyPassCountForTesting, 1)
        XCTAssertEqual(app.maxSettingsApplyDepthForTesting, 1)
        XCTAssertEqual(storeWrites, 0)
        XCTAssertEqual(app.settingsStore.current, app.settings)

        withExtendedLifetime(storeObserver) {}
    }

    func testSetMeetingBoundariesReindexesOffMainThreadViaWorkQueue() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("boundaries-off-main-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let app = AppState(storage: storage)
        app.pipeline.setCaptureActive(true)

        let recorder = ReindexCallRecorder()
        let databaseURL = root.appendingPathComponent("lokalbotv3.sqlite")
        let queue = SearchIndexWorkQueue(databaseURL: databaseURL, rootURL: root) { meetingID in
            recorder.record(meetingID: meetingID, isMainThread: Thread.isMainThread)
        }
        app.installSearchIndexWorkQueueForTesting(queue)

        let meeting = Meeting(
            id: UUID(),
            title: "Boundary Sync",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_000),
            endedAt: Date(timeIntervalSince1970: 1_700_000_020),
            relativePath: "meetings/boundary-sync",
            hasSystemTrack: false,
            recordedDuration: 20)
        let folder = meeting.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try storage.saveMeta(meeting)
        let transcript = Transcript(
            segments: [
                .init(start: 1, end: 5, speaker: "me", text: "alphaopening discussion", confidence: nil),
                .init(start: 11, end: 15, speaker: "me", text: "omegaclosing epilogue", confidence: nil),
            ],
            engine: "test")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))

        app.appendImportedMeetings([meeting])
        app.reindexLibraryInBackground([meeting])
        await app.waitForSearchIndexing()
        XCTAssertEqual(app.searchIndex.search("omegaclosing").map(\.meetingID), [meeting.id])

        recorder.clear()
        try app.setMeetingBoundaries(.init(start: 0, end: 8), for: meeting)
        await app.waitForSearchIndexing()

        let recorded = recorder.snapshot()
        XCTAssertEqual(recorded.map(\.meetingID), [meeting.id])
        XCTAssertEqual(recorded.map(\.isMainThread), [false])
        XCTAssertEqual(app.searchIndex.search("alphaopening").map(\.meetingID), [meeting.id])
        XCTAssertTrue(app.searchIndex.search("omegaclosing").isEmpty)

        await app.pipeline.forget(meetingIDs: [meeting.id])
        await app.finishSearchIndexingForTesting()
    }

    func testRecallSearchWaitsForBackgroundSearchIndexingBeforeQueryingReadOnlyIndex() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("recall-search-reindex-wait-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let app = AppState(storage: storage)
        let releaseReindex = DispatchSemaphore(value: 0)
        let databaseURL = root.appendingPathComponent("lokalbotv3.sqlite")
        let queue = SearchIndexWorkQueue(databaseURL: databaseURL, rootURL: root) { _ in
            _ = releaseReindex.wait(timeout: .now() + 2)
        }
        app.installSearchIndexWorkQueueForTesting(queue)

        let meeting = Meeting(
            id: UUID(),
            title: "Design Review",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_000),
            endedAt: Date(timeIntervalSince1970: 1_700_000_120),
            relativePath: "meetings/design-review",
            hasSystemTrack: false,
            recordedDuration: 120)
        let folder = meeting.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try storage.saveMeta(meeting)
        let transcript = Transcript(
            segments: [
                .init(start: 2, end: 8, speaker: "me", text: "failoverqueueprobe plan ready", confidence: nil),
            ],
            engine: "test")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))

        app.appendImportedMeetings([meeting])
        app.reindexLibraryInBackground([meeting])
        DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(120)) {
            releaseReindex.signal()
        }

        var state = RecallWorkspaceState()
        state.sources = [.meetings]
        let result = await RecallSearch.search("failoverqueueprobe", state: state, dateScope: nil, app: app)

        XCTAssertEqual(result.meetings.map(\.id), [meeting.id])
        let readOnly = SearchIndex(databaseURL: databaseURL, readOnly: true)
        XCTAssertEqual(readOnly.search("failoverqueueprobe").map(\.meetingID), [meeting.id])
        await app.finishSearchIndexingForTesting()
    }

    func testSearchIndexDrainNotifiesWithoutRepublishingAppState() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("search-drain-fanout-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let app = AppState(storage: storage)
        let meeting = Meeting(
            id: UUID(),
            title: "Drain Signal",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_000),
            endedAt: Date(timeIntervalSince1970: 1_700_000_060),
            relativePath: "meetings/drain-signal",
            hasSystemTrack: false,
            recordedDuration: 60)
        let folder = meeting.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try storage.saveMeta(meeting)
        let transcript = Transcript(
            segments: [.init(start: 1, end: 4, speaker: "me", text: "drainsignalprobe", confidence: nil)],
            engine: "test")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))

        var appUpdates = 0
        var searchUpdates = 0
        let drained = expectation(description: "search index update published")
        let appObserver = app.objectWillChange.sink { appUpdates += 1 }
        let searchObserver = app.searchIndexDidUpdate.sink {
            searchUpdates += 1
            drained.fulfill()
        }

        app.reindexLibraryInBackground([meeting])
        await app.waitForSearchIndexing()
        await fulfillment(of: [drained], timeout: 2)

        XCTAssertEqual(appUpdates, 0)
        XCTAssertEqual(searchUpdates, 1)
        let databaseURL = root.appendingPathComponent("lokalbotv3.sqlite")
        let readOnly = SearchIndex(databaseURL: databaseURL, readOnly: true)
        XCTAssertEqual(readOnly.search("drainsignalprobe").map(\.meetingID), [meeting.id])
        withExtendedLifetime((appObserver, searchObserver)) {}
        await app.finishSearchIndexingForTesting()
    }

    func testWaitForSearchIndexingDrainsReindexEnqueuedDuringWaitUntilIdle() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("wait-search-enqueued-mid-drain-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let app = AppState(storage: storage)
        let first = Meeting(
            id: UUID(),
            title: "First Sync",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_000),
            endedAt: Date(timeIntervalSince1970: 1_700_000_060),
            relativePath: "meetings/first-sync",
            hasSystemTrack: false,
            recordedDuration: 60)
        let second = Meeting(
            id: UUID(),
            title: "Second Sync",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_100),
            endedAt: Date(timeIntervalSince1970: 1_700_000_160),
            relativePath: "meetings/second-sync",
            hasSystemTrack: false,
            recordedDuration: 60)
        for (meeting, token) in [(first, "firstdrainprobe"), (second, "seconddrainprobe")] {
            let folder = meeting.folderURL(in: storage)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try storage.saveMeta(meeting)
            let transcript = Transcript(
                segments: [.init(start: 1, end: 4, speaker: "me", text: token, confidence: nil)],
                engine: "test")
            try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))
        }

        let firstEntered = expectation(description: "first reindex started")
        let releaseFirst = DispatchSemaphore(value: 0)
        let databaseURL = root.appendingPathComponent("lokalbotv3.sqlite")
        let queue = SearchIndexWorkQueue(databaseURL: databaseURL, rootURL: root) { meetingID in
            if meetingID == first.id {
                firstEntered.fulfill()
                _ = releaseFirst.wait(timeout: .now() + 2)
            }
        }
        app.installSearchIndexWorkQueueForTesting(queue)

        app.reindexLibraryInBackground([first])
        let waiter = Task { @MainActor in
            await app.waitForSearchIndexing()
        }
        await fulfillment(of: [firstEntered], timeout: 2)
        app.reindexLibraryInBackground([second])
        releaseFirst.signal()
        await waiter.value

        let readOnly = SearchIndex(databaseURL: databaseURL, readOnly: true)
        XCTAssertEqual(readOnly.search("firstdrainprobe").map(\.meetingID), [first.id])
        XCTAssertEqual(readOnly.search("seconddrainprobe").map(\.meetingID), [second.id])
        await app.finishSearchIndexingForTesting()
    }

    func testHeadlessWaitForPipelineDrainsSearchIndexingBeforeExit() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("headless-pipeline-search-drain-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let app = AppState(storage: storage)
        let releaseReindex = DispatchSemaphore(value: 0)
        let databaseURL = root.appendingPathComponent("lokalbotv3.sqlite")
        let queue = SearchIndexWorkQueue(databaseURL: databaseURL, rootURL: root) { _ in
            _ = releaseReindex.wait(timeout: .now() + 3)
        }
        app.installSearchIndexWorkQueueForTesting(queue)

        let meeting = Meeting(
            id: UUID(),
            title: "Headless Drain",
            appName: "Tests",
            startedAt: Date(timeIntervalSince1970: 1_700_000_000),
            endedAt: Date(timeIntervalSince1970: 1_700_000_060),
            relativePath: "meetings/headless-drain",
            hasSystemTrack: false,
            recordedDuration: 60)
        let folder = meeting.folderURL(in: storage)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try storage.saveMeta(meeting)
        let transcript = Transcript(
            segments: [.init(start: 1, end: 4, speaker: "me", text: "headlessdrainprobe verified", confidence: nil)],
            engine: "test")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))

        var exitCode: Int32?
        var hitsAtExit: [Meeting.ID] = []
        let exited = expectation(description: "headless runner exited")
        let previousOnExit = HeadlessCommandRunner.onExit
        HeadlessCommandRunner.onExit = { code in
            exitCode = code
            hitsAtExit = SearchIndex(databaseURL: databaseURL, readOnly: true)
                .search("headlessdrainprobe")
                .map(\.meetingID)
            exited.fulfill()
        }
        defer { HeadlessCommandRunner.onExit = previousOnExit }

        app.reindexLibraryInBackground([meeting])
        DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(750)) {
            releaseReindex.signal()
        }
        HeadlessCommandRunner(app: app).run(.process(folder: folder, transcribe: false, summarize: false))

        await fulfillment(of: [exited], timeout: 5)
        XCTAssertEqual(exitCode, 0)
        XCTAssertEqual(hitsAtExit, [meeting.id])
        await app.pipeline.forget(meetingIDs: [meeting.id])
        await app.finishSearchIndexingForTesting()
    }

    private func drainMainQueue() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }
}

@MainActor
private final class TerminationFollowThroughEnvironment: FollowThroughEnvironment {
    let readToolSpecs: [ChatToolSpec] = []
    let codingAgents: [ActionAgentHandoff] = []
    func runReadTool(_ call: ChatToolCall) async -> ChatToolResult { .init(text: "", summary: "") }
    func perform(_ proposal: FollowThroughProposal, for target: FollowThroughTarget) async throws -> String { "" }
}

private final class EmptyTerminationChatRunner: ChatToolRunner {
    let specs: [ChatToolSpec] = []
    func libraryOverview() -> String { "" }
    func run(_ call: ChatToolCall) async -> ChatToolResult { .init(text: "", summary: "") }
}

private struct ReviewStubEngine: TextEngine {
    var displayName: String { "Stub" }
    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        #"{"overview": "Review backed.", "points": [{"text": "Ready.", "source": "review"}], "open_questions": []}"#
    }
}

private final class ReindexCallRecorder: @unchecked Sendable {
    struct Entry: Equatable {
        let meetingID: Meeting.ID
        let isMainThread: Bool
    }

    private let lock = NSLock()
    private var entries: [Entry] = []

    func record(meetingID: Meeting.ID, isMainThread: Bool) {
        lock.withLock { entries.append(.init(meetingID: meetingID, isMainThread: isMainThread)) }
    }

    func clear() {
        lock.withLock { entries.removeAll() }
    }

    func snapshot() -> [Entry] {
        lock.withLock { entries }
    }
}
