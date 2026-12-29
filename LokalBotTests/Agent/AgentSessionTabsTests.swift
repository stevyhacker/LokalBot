import XCTest
@testable import LokalBot

@MainActor
final class AgentSessionTabsTests: XCTestCase {

    private var root: URL!

    func testMetadataOverflowPreservesReadableHistoryAndAllowsRetry() throws {
        let store = AgentTaskStore(directory: root, maximumBytes: 2_048)
        var record = AgentTaskRecord(id: UUID(), title: "Saved task", workspace: root)
        record.draft = "original draft"
        try store.save([record])
        let originalBytes = try Data(contentsOf: store.file)
        record.draft = String(repeating: "😀", count: 1_000)
        XCTAssertThrowsError(try store.save([record]))
        XCTAssertEqual(try Data(contentsOf: store.file), originalBytes)
        XCTAssertEqual(try store.load().first?.draft, "original draft")
        record.draft = "shortened draft"
        try store.save([record])
        XCTAssertEqual(try store.load().first?.draft, record.draft)
    }

    override func setUp() {
        super.setUp()
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("agent-tabs-tests-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
        root = nil
        super.tearDown()
    }

    private func wasUntouched(_ tab: AgentSessionTabs.Tab) -> Bool {
        tab.controller.status(hasSavedConversation: tab.saved != nil) == .notStarted && tab.record.title == nil
            && tab.controller.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && tab.controller.attachments.isEmpty
    }

    private func assertUntouchedIsUnchanged(_ original: AgentSessionTabs.Tab, _ state: String) -> Int {
        let saved = AgentSavedSession(
            id: "s", sessionID: "s", fileURL: root.appendingPathComponent("s.jsonl"), workspace: root,
            title: "Saved", createdAt: .distantPast, modifiedAt: .distantPast, messageCount: 1)
        let draft = original.controller.draft
        let attachments = original.controller.attachments
        var untouched = 0
        for title in [nil, "Renamed"] {
            for savedSession in [nil, saved] {
                for text in ["", " \n", "plan the week"] {
                    for files in [[], [AgentAttachment.file(root.appendingPathComponent("plan.md"))]] {
                        var tab = original
                        tab.record.title = title
                        tab.saved = savedSession
                        tab.controller.draft = text
                        tab.controller.attachments = files
                        XCTAssertEqual(tab.isUntouched, wasUntouched(tab),
                                       "\(state), title \(title ?? "none"), saved \(savedSession != nil), draft \(text.debugDescription), files \(files.count)")
                        if tab.isUntouched { untouched += 1 }
                    }
                }
            }
        }
        original.controller.draft = draft
        original.controller.attachments = attachments
        return untouched
    }

    func testUntouchedMatchesTheTaskStatusInEveryState() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let tab = try XCTUnwrap(sessions.selectedTab)
        let controller = tab.controller
        let transport = factory.transports[0]
        func settle() async throws { try await Task.sleep(for: .milliseconds(80)) }

        XCTAssertEqual(controller.state, .idle)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "idle"), 2)

        factory.holdStart = true
        let starting = Task { await controller.start() }
        try await settle()
        XCTAssertEqual(controller.state, .starting)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "starting"), 0)
        factory.holdStart = false
        await starting.value

        XCTAssertEqual(controller.state, .ready)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "ready, no messages"), 2)

        let send = Task { await controller.send(prompt: "Write a note") }
        try await settle()
        transport.inject(#"{"type":"response","id":"p1","command":"prompt","success":true}"#)
        _ = await send.value
        transport.inject(#"{"type":"agent_start"}"#)
        try await settle()
        XCTAssertEqual(controller.state, .running)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "running"), 0)

        transport.inject(#"{"type":"extension_ui_request","id":"ask","method":"confirm","title":"lokalbot_tool_approval","message":"{\"tool\":\"bash\",\"command\":\"make\",\"workspace\":\"/tmp\",\"content\":\"\",\"truncated\":false}"}"#)
        try await settle()
        XCTAssertEqual(controller.status(), .needsApproval(1))
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "waiting for an answer"), 0)

        let stopping = Task { await controller.abort() }
        try await settle()
        let abort = try XCTUnwrap(transport.sentLines.last { $0.contains(#""type":"abort""#) })
        let request = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(abort.utf8)) as? [String: Any])
        transport.inject(#"{"type":"response","id":"\#(try XCTUnwrap(request["id"] as? String))","command":"abort","success":true}"#)
        transport.inject(#"{"type":"agent_settled"}"#)
        await stopping.value
        try await settle()
        XCTAssertEqual(controller.status(), .stopped)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "stopped"), 0)

        transport.inject(#"{"type":"agent_start"}"#)
        transport.inject(#"{"type":"tool_execution_start","toolCallId":"w1","toolName":"write","args":{"path":"new.md","content":"a"}}"#)
        transport.inject(#"{"type":"tool_execution_end","toolCallId":"w1","result":{"content":[]},"isError":false}"#)
        transport.inject(#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}"#)
        transport.inject(#"{"type":"agent_settled"}"#)
        try await settle()
        XCTAssertEqual(controller.status(), .done(changedFiles: 1))
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "done"), 0)

        transport.inject(#"{"type":"agent_start"}"#)
        transport.inject(#"{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"No answer"}}"#)
        transport.inject(#"{"type":"agent_settled"}"#)
        try await settle()
        XCTAssertNotNil(controller.turnError)
        XCTAssertEqual(assertUntouchedIsUnchanged(tab, "turn error"), 0)

        let failing = sessions.addSession()
        factory.failStart = true
        await failing.controller.start()
        XCTAssertEqual(failing.controller.status(), .needsAttention)
        XCTAssertTrue(failing.controller.items.isEmpty)
        XCTAssertEqual(assertUntouchedIsUnchanged(failing, "failed to start"), 0)
        await sessions.shutdownAll()
    }

    func testAddingTabCreatesIndependentSelectedSession() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let first = try XCTUnwrap(sessions.selectedTab)
        let second = sessions.addSession()

        XCTAssertEqual(sessions.tabs.count, 2)
        XCTAssertEqual(sessions.selectedID, second.id)
        XCTAssertFalse(first.controller === second.controller)
        XCTAssertTrue(second.isUntouched, "an empty new task stays out of the task list")
        second.controller.draft = "plan the week"
        XCTAssertFalse(second.isUntouched)
        second.controller.draft = ""
        second.controller.attachments = [.file(root.appendingPathComponent("plan.md"))]
        XCTAssertFalse(second.isUntouched, "an attached source is work the list must not hide")
        second.controller.attachments = []

        await first.controller.start()
        await second.controller.start()
        XCTAssertEqual(first.controller.state, .ready)
        XCTAssertEqual(second.controller.state, .ready)

        let firstSend = Task { await first.controller.send(prompt: "first tab") }
        let secondSend = Task { await second.controller.send(prompt: "second tab") }
        try await Task.sleep(for: .milliseconds(50))
        factory.transports[0].inject(#"{"type":"response","id":"p1","command":"prompt","success":true}"#)
        factory.transports[1].inject(#"{"type":"response","id":"p1","command":"prompt","success":true}"#)
        await firstSend.value
        await secondSend.value

        XCTAssertTrue(first.controller.items.contains {
            if case .user(_, "first tab") = $0 { return true }
            return false
        })
        XCTAssertFalse(first.controller.items.contains {
            if case .user(_, "second tab") = $0 { return true }
            return false
        })
        XCTAssertTrue(second.controller.items.contains {
            if case .user(_, "second tab") = $0 { return true }
            return false
        })
    }

    func testArchivingTaskPreservesItsHistoryAndStopsOnlyItsRuntime() async {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let first = sessions.tabs[0]
        let second = sessions.addSession()
        await first.controller.start()
        await second.controller.start()

        await sessions.close(first.id)

        XCTAssertEqual(sessions.tabs.map(\.id), [first.id, second.id])
        XCTAssertTrue(sessions.tabs[0].record.isArchived)
        XCTAssertEqual(sessions.selectedID, second.id)
        XCTAssertEqual(first.controller.state, .idle)
        XCTAssertEqual(second.controller.state, .ready)
    }

    func testClosingFinalTabCreatesFreshSession() async {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let original = sessions.tabs[0]

        await sessions.close(original.id)

        XCTAssertEqual(sessions.tabs.count, 2)
        XCTAssertTrue(sessions.tabs[0].record.isArchived)
        XCTAssertNotEqual(sessions.selectedID, original.id)
        XCTAssertEqual(original.controller.state, .idle)
    }

    func testShutdownAllStopsEverySessionWithoutCreatingReplacement() async {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let first = sessions.tabs[0]
        let second = sessions.addSession()
        await first.controller.start()
        await second.controller.start()

        await sessions.shutdownAll()

        XCTAssertTrue(sessions.tabs.isEmpty)
        XCTAssertEqual(first.controller.state, .idle)
        XCTAssertEqual(second.controller.state, .idle)
    }

    func testBrowsingTasksIsIndependentOfLiveProcessLimit() {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        for _ in 0..<(AgentSessionTabs.maximumLiveSessions + 3) {
            _ = sessions.addSession()
        }
        XCTAssertEqual(sessions.tabs.count, AgentSessionTabs.maximumLiveSessions + 4)
        XCTAssertTrue(factory.plans.isEmpty, "adding or browsing tasks must not start Pi")
    }

    func testClearSavedHistoryStopsSessionsRemovesFilesAndCreatesFreshTab() async throws {
        let factory = Factory(root: root)
        try FileManager.default.createDirectory(
            at: factory.sessionsDirectory, withIntermediateDirectories: true)
        try Data("history".utf8).write(
            to: factory.sessionsDirectory.appendingPathComponent("saved.jsonl"))
        let sessions = AgentSessionTabs { factory.makeController() }
        let original = sessions.tabs[0]
        await original.controller.start()

        try await sessions.clearSavedHistory()

        XCTAssertEqual(original.controller.state, .idle)
        XCTAssertEqual(sessions.tabs.count, 1)
        XCTAssertNotEqual(sessions.tabs[0].id, original.id)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(
            at: factory.sessionsDirectory,
            includingPropertiesForKeys: nil).map(\.lastPathComponent), ["tasks.json"])
        XCTAssertTrue(try AgentTaskStore(directory: factory.sessionsDirectory).load().allSatisfy { $0.draft.isEmpty && $0.sessionFile == nil })
    }

    func testLoadsAndOpensExactSavedSessionInBlankTab() async throws {
        let factory = Factory(root: root)
        try FileManager.default.createDirectory(
            at: factory.sessionsDirectory,
            withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: factory.storage.rootURL, withIntermediateDirectories: true)
        let savedFile = factory.sessionsDirectory.appendingPathComponent("saved.jsonl")
        try writeSession(
            id: "saved-session",
            title: "Reopen this conversation",
            workspace: factory.storage.rootURL,
            to: savedFile)
        let sessions = AgentSessionTabs { factory.makeController() }
        let originalTab = try XCTUnwrap(sessions.selectedTab)

        let loaded = try await sessions.loadSavedSessions()
        let saved = try XCTUnwrap(loaded.first)
        try await sessions.openSavedSession(saved)

        XCTAssertEqual(sessions.tabs.count, 1, "a blank selected tab should be reused")
        XCTAssertEqual(sessions.selectedID, originalTab.id)
        XCTAssertEqual(originalTab.controller.activeSessionFile, savedFile)
        XCTAssertEqual(originalTab.controller.sessionTitle, "Reopen this conversation")
        XCTAssertTrue(sessions.isOpen(saved))
        XCTAssertTrue(factory.plans.isEmpty, "opening saved history is read-only")
        XCTAssertEqual(originalTab.controller.state, .idle)
        XCTAssertTrue(originalTab.controller.items.contains { $0.searchableText == "Reopen this conversation" })
        try await sessions.openSavedSession(saved)
        XCTAssertEqual(sessions.selectedID, originalTab.id, "reopening an open task should select it")
        XCTAssertNotNil(originalTab.controller.workspaceAccessNotice)
        let started = await sessions.start(originalTab.id)
        XCTAssertFalse(started, "legacy private-library history must stay readable without reopening its old access")
        XCTAssertTrue(factory.plans.isEmpty)
        XCTAssertEqual(originalTab.controller.activeSessionFile, savedFile)
        XCTAssertTrue(originalTab.controller.items.contains { $0.searchableText == "Reopen this conversation" })
    }

    func testRestoredPrivateWorkspaceMetadataKeepsDraftButCannotLaunch() async throws {
        let factory = Factory(root: root)
        var record = AgentTaskRecord(id: UUID(), workspace: factory.storage.rootURL)
        record.draft = "Preserved unsent prompt"
        try AgentTaskStore(directory: factory.sessionsDirectory).save([record])
        let sessions = AgentSessionTabs { factory.makeController() }
        let restored = try XCTUnwrap(sessions.selectedTab)
        XCTAssertEqual(restored.controller.draft, record.draft)
        XCTAssertNotNil(restored.controller.workspaceAccessNotice)
        let started = await sessions.start(restored.id)
        XCTAssertFalse(started)
        XCTAssertTrue(factory.plans.isEmpty)
        let fresh = sessions.addSession()
        XCTAssertNil(fresh.controller.workspaceAccessNotice)
        XCTAssertNotEqual(fresh.controller.workspace, factory.storage.rootURL)
        await sessions.shutdownAll()
    }

    func testRuntimeLimitRejectsFifthBusyAgentWithoutBlockingTaskCreation() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        for index in 0..<4 {
            let tab = index == 0 ? sessions.tabs[0] : sessions.addSession()
            let started = await sessions.start(tab.id)
            XCTAssertTrue(started)
            factory.transports[index].inject(#"{"type":"agent_start"}"#)
            try await Task.sleep(for: .milliseconds(30))
        }
        let fifth = sessions.addSession()
        let started = await sessions.start(fifth.id)
        XCTAssertFalse(started)
        XCTAssertEqual(fifth.controller.state, .idle)
        XCTAssertEqual(factory.plans.count, 4)
        XCTAssertEqual(sessions.tabs.count, 5)
        await sessions.shutdownAll()
    }

    func testIdleRuntimeIsParkedWhenAnotherTaskStarts() async {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        for index in 0..<4 {
            let tab = index == 0 ? sessions.tabs[0] : sessions.addSession()
            _ = await sessions.start(tab.id)
        }
        let fifth = sessions.addSession()
        let started = await sessions.start(fifth.id)
        XCTAssertTrue(started)
        XCTAssertEqual(sessions.tabs.filter { $0.controller.hasLiveRuntime }.count, 4)
        XCTAssertEqual(sessions.tabs.first?.controller.state, .idle)
        XCTAssertNil(sessions.tabs.first?.controller.modelContext, "a parked task must show the destination for its next connection")
        await sessions.shutdownAll()
    }

    func testDraftTitlePinAndArchiveSurviveRelaunchWithoutSpawning() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let first = try XCTUnwrap(sessions.selectedTab)
        first.controller.draft = "A saved draft"
        first.controller.attachments = [.file(root.appendingPathComponent("notes.md"))]
        sessions.rename(first.id, to: "Project follow-up")
        sessions.togglePin(first.id)
        await sessions.setArchived(first.id, true)
        await sessions.shutdownAll()

        let restored = AgentSessionTabs { factory.makeController() }
        let task = try XCTUnwrap(restored.tabs.first { $0.id == first.id })
        XCTAssertEqual(task.title, "Project follow-up")
        XCTAssertTrue(task.record.isPinned)
        XCTAssertTrue(task.record.isArchived)
        XCTAssertEqual(task.controller.draft, "A saved draft")
        XCTAssertEqual(task.controller.attachments.count, 1)
        XCTAssertTrue(factory.plans.isEmpty)
        await restored.shutdownAll()
    }

    func testConcurrentStartsKeepRuntimeLimitAndArchivedTasksCannotRun() async {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        for _ in 0..<5 { sessions.addSession() }
        let starts = sessions.tabs.map { tab in Task { await sessions.start(tab.id) } }
        for start in starts { _ = await start.value }
        XCTAssertLessThanOrEqual(sessions.tabs.filter { $0.controller.hasLiveRuntime }.count, 4)
        let first = sessions.tabs[0]
        await sessions.setArchived(first.id, true)
        sessions.select(first.id)
        let started = await sessions.start(first.id)
        XCTAssertFalse(started)
        XCTAssertFalse(sessions.ensureSelectedController() === first.controller)
        await sessions.shutdownAll()
    }

    func testHandOffDraftsOneTaskPerActionWithoutChangingSelection() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let selected = sessions.selectedID
        let handoffs = makeHandoffs(count: 2)

        let added = sessions.handOff(handoffs, start: false)

        XCTAssertEqual(added.count, 2)
        XCTAssertEqual(sessions.selectedID, selected)
        let tabs = added.compactMap { id in sessions.tabs.first { $0.id == id } }
        XCTAssertEqual(tabs.map { $0.title }, ["Action 1", "Action 2"])
        XCTAssertEqual(tabs.map { $0.controller.draft }, ["Work on action 1", "Work on action 2"])
        XCTAssertEqual(tabs.map { $0.record.handoff }, handoffs.map(\.source))
        for (tab, handoff) in zip(tabs, handoffs) {
            let folder = tab.controller.workspace.appendingPathComponent(try XCTUnwrap(handoff.folder))
            var isDirectory: ObjCBool = false
            XCTAssertTrue(FileManager.default.fileExists(atPath: folder.path, isDirectory: &isDirectory))
            XCTAssertTrue(isDirectory.boolValue)
        }
        XCTAssertTrue(sessions.handOff(handoffs, start: false).isEmpty, "an action gets one task")
        XCTAssertTrue(factory.plans.isEmpty, "a drafted handoff waits for Send")
        await sessions.shutdownAll()

        let restored = AgentSessionTabs { factory.makeController() }
        XCTAssertEqual(restored.tabs.filter { $0.record.handoff != nil }.map { $0.controller.draft },
                       ["Work on action 1", "Work on action 2"])
        XCTAssertTrue(restored.handOff(handoffs, start: false).isEmpty, "handed-off actions are remembered")
        XCTAssertTrue(factory.plans.isEmpty)

        await restored.setArchived(added[0], true)
        XCTAssertTrue(restored.handOff(handoffs, start: false).isEmpty, "an archived task still counts")
        let again = restored.handOff(handoffs, start: false, againIfArchived: true)
        XCTAssertEqual(again.count, 1, "asked again, only the archived action gets a new task")
        XCTAssertEqual(restored.tabs.first { $0.id == again.first }?.record.handoff, handoffs[0].source)
        await restored.shutdownAll()
    }

    func testStartedHandoffsKeepFourAgentsWorkingAndStartTheNextAsOneStops() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let acknowledged = #"{"type":"response","id":"p1","command":"prompt","success":true}"#

        let added = sessions.handOff(makeHandoffs(count: 5), start: true)

        XCTAssertEqual(added.count, 5)
        for number in 1...4 {
            let transport = factory.transports[number]
            try await waitUntil { transport.sentLines.contains { $0.contains("Work on action \(number)") } }
            transport.inject(acknowledged)
        }
        try await waitUntil { sessions.pendingHandoffStarts == [added[4]] }
        XCTAssertEqual(factory.plans.count, 4)
        XCTAssertEqual(sessions.tabs.filter { $0.controller.hasLiveRuntime }.count, 4)
        let fifth = try XCTUnwrap(sessions.tabs.first { $0.id == added[4] })
        XCTAssertEqual(fifth.controller.draft, "Work on action 5")

        await sessions.tabs.first { $0.id == added[0] }?.controller.shutdown()

        try await waitUntil { factory.transports[5].sentLines.contains { $0.contains("Work on action 5") } }
        factory.transports[5].inject(acknowledged)
        try await waitUntil { sessions.pendingHandoffStarts.isEmpty && fifth.controller.draft.isEmpty }
        XCTAssertEqual(factory.plans.count, 5)
        XCTAssertEqual(sessions.tabs.filter { $0.controller.hasLiveRuntime }.count, 4)
        await sessions.shutdownAll()
    }

    func testStartedHandoffSkipsATaskSentOrClearedByHand() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        for _ in 0..<4 {
            let tab = sessions.addSession()
            _ = await sessions.start(tab.id)
            factory.transports.last?.inject(#"{"type":"agent_start"}"#)
        }
        try await waitUntil { sessions.tabs.filter { $0.controller.state == .running }.count == 4 }

        let added = sessions.handOff(makeHandoffs(count: 2), start: true)

        XCTAssertEqual(sessions.pendingHandoffStarts, added)
        sessions.tabs.first { $0.id == added[0] }?.controller.draft = ""
        try await waitUntil { sessions.pendingHandoffStarts == [added[1]] }
        XCTAssertEqual(factory.plans.count, 4, "no agent is free yet")

        await sessions.tabs.first { $0.controller.state == .running }?.controller.shutdown()

        let transport = try XCTUnwrap(factory.transports.last)
        try await waitUntil { transport.sentLines.contains { $0.contains("Work on action 2") } }
        transport.inject(#"{"type":"response","id":"p1","command":"prompt","success":true}"#)
        try await waitUntil { sessions.pendingHandoffStarts.isEmpty }
        XCTAssertEqual(factory.plans.count, 5, "only the task that still had its prompt starts")
        XCTAssertFalse(factory.transports[factory.transports.count - 2].sentLines.contains { $0.contains("Work on action 1") })
        await sessions.shutdownAll()
    }

    func testAHandoffLeftUnstartedIsSentOnlyWhenStarted() async throws {
        let factory = Factory(root: root)
        let sessions = AgentSessionTabs { factory.makeController() }
        let added = sessions.handOff(makeHandoffs(count: 1), start: false)

        XCTAssertTrue(sessions.pendingHandoffStarts.isEmpty)
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(factory.plans.count, 0, "nothing starts on its own")

        sessions.startHandoffs(added)
        sessions.startHandoffs(added)
        XCTAssertEqual(sessions.pendingHandoffStarts, added, "starting twice queues it once")
        try await waitUntil { factory.transports.last?.sentLines.contains { $0.contains("Work on action 1") } == true }
        factory.transports.last?.inject(#"{"type":"response","id":"p1","command":"prompt","success":true}"#)
        try await waitUntil { sessions.pendingHandoffStarts.isEmpty }
        XCTAssertEqual(factory.plans.count, 1)
        await sessions.shutdownAll()
    }

    private func makeHandoffs(count: Int) -> [AgentHandoff] {
        let meetingID = UUID()
        return (1...count).map { number in
            AgentHandoff(source: AgentHandoffSource(meetingID: meetingID, actionID: "action-\(number)"),
                         title: "Action \(number)", prompt: "Work on action \(number)",
                         attachments: [], folder: "handoffs/2026-10-27-demo/\(number)-action-\(number)")
        }
    }

    private func waitUntil(_ condition: () -> Bool) async throws {
        for _ in 0..<500 {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("condition never became true")
    }


    private func writeSession(
        id: String,
        title: String,
        workspace: URL,
        to file: URL
    ) throws {
        let records: [[String: Any]] = [
            [
                "type": "session",
                "id": id,
                "timestamp": "2026-08-05T20:52:04.304Z",
                "cwd": workspace.path,
            ],
            [
                "type": "message",
                "message": [
                    "role": "user",
                    "content": title,
                    "timestamp": 1_785_963_156_269 as Int64,
                ],
            ],
        ]
        let lines = try records.map {
            String(decoding: try JSONSerialization.data(withJSONObject: $0), as: UTF8.self)
        }
        try Data((lines.joined(separator: "\n") + "\n").utf8).write(to: file)
    }
}

@MainActor
private final class Factory {
    let storage: StorageManager
    let sessionsDirectory: URL
    private(set) var transports: [FakeTransport] = []
    private(set) var plans: [PiLaunchPlan] = []
    var holdStart = false
    var failStart = false

    init(root: URL) {
        storage = StorageManager(rootURL: root.appendingPathComponent("library"))
        sessionsDirectory = root.appendingPathComponent("agent-sessions", isDirectory: true)
    }

    func makeController() -> AgentSessionController {
        let transport = FakeTransport()
        transports.append(transport)
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "http://127.0.0.1:1234/v1"
        settings.openAIModel = "tabs-test"
        return AgentSessionController(
            settings: { settings },
            storage: storage,
            sessionsDirectory: sessionsDirectory,
            makeTransport: { plan in
                self.plans.append(plan)
                while self.holdStart { try await Task.sleep(for: .milliseconds(5)) }
                if self.failStart { throw URLError(.cannotConnectToHost) }
                return transport
            })
    }
}
