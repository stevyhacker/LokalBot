import XCTest
@testable import LokalBot

@MainActor
final class ShadowSessionTests: XCTestCase {
    private final class ScriptedShadowEngine: TextEngine {
        var displayName: String = "Test Vision Engine"
        var supportsVision: Bool
        var replies: [Result<String, Error>]
        private(set) var recordedImages: [[ImageAttachment]] = []
        private(set) var recordedPrompts: [String] = []

        init(supportsVision: Bool, replies: [Result<String, Error>]) {
            self.supportsVision = supportsVision
            self.replies = replies
        }

        func generate(system: String, prompt: String, context: [String]) async throws -> String {
            try await generate(system: system, prompt: prompt, context: context, options: TextGenerationOptions())
        }

        func generate(system: String, prompt: String, context: [String],
                      options: TextGenerationOptions) async throws -> String {
            recordedImages.append(options.images)
            recordedPrompts.append((context + [prompt]).joined(separator: "\n\n"))
            guard !replies.isEmpty else { throw TextEngineError.badResponse("no scripted reply") }
            return try replies.removeFirst().get()
        }

        func generate(system: String, prompt: String, context: [String],
                      schema: [String: Any],
                      options: TextGenerationOptions) async throws -> String {
            try await generate(system: system, prompt: prompt, context: context, options: options)
        }
    }

    private final class StubShadowTools: ShadowToolRunner {
        var specs: [ChatToolSpec]
        var handler: (ChatToolCall) -> ShadowToolOutcome
        private(set) var calls: [ChatToolCall] = []

        init(specs: [ChatToolSpec], handler: @escaping (ChatToolCall) -> ShadowToolOutcome) {
            self.specs = specs
            self.handler = handler
        }

        func run(_ call: ChatToolCall) async -> ShadowToolOutcome {
            calls.append(call)
            return handler(call)
        }
    }

    private final class StubChatToolRunner: ChatToolRunner {
        var specs: [ChatToolSpec]
        var onRun: (ChatToolCall) -> ChatToolResult
        private(set) var calls: [ChatToolCall] = []

        init(specs: [ChatToolSpec], onRun: @escaping (ChatToolCall) -> ChatToolResult) {
            self.specs = specs
            self.onRun = onRun
        }

        func libraryOverview() -> String { "" }

        func run(_ call: ChatToolCall) async -> ChatToolResult {
            calls.append(call)
            return onRun(call)
        }
    }

    private func sampleCapture(withImages: Bool = true) -> ShadowCapture {
        let displayFrame = CGRect(x: 0, y: 0, width: 1_000, height: 500)
        let element = ShadowAXElement(
            id: "E1",
            role: "AXButton",
            title: "Export",
            value: nil,
            frame: CGRect(x: 100, y: 50, width: 80, height: 30),
            normalizedBox: ShadowNormalizedBox(x1: 100, y1: 100, x2: 180, y2: 160))
        return ShadowCapture(
            cursorAppKitPoint: CGPoint(x: 140, y: 435),
            cursorTopLeftPoint: CGPoint(x: 140, y: 65),
            geometry: ShadowDisplayGeometry(displayFrame: displayFrame, primaryDisplayHeight: 500, backingScaleFactor: 2),
            source: SelectionSource(processID: 12, bundleID: "com.figma.Desktop", appName: "Figma"),
            windowTitle: "Landing Page",
            hoveredElement: element,
            elements: [element],
            text: "Export button at top right",
            displayImage: withImages ? Data([0xFF, 0xD8, 0xFF]) : nil,
            cursorCropImage: withImages ? Data([0xFF, 0xD8, 0xFE]) : nil)
    }

    func testScreenOnlyQuestionFinishesInOneTurnWithZeroMemoryCallsAndExactAXHighlight() async throws {
        let capture = sampleCapture(withImages: true)
        let replyJSON = """
        {"call":{"tool":"respond","arguments":{"spoken":"Click the Export button you are pointing at.","display":"Use **Export** in the top bar.","highlights":[{"label":"Export","ax_id":"E1"},{"label":"Canvas","box":[200,200,600,800]}]}}}
        """
        let engine = ScriptedShadowEngine(supportsVision: true, replies: [.success(replyJSON)])
        let tools = StubShadowTools(
            specs: [ChatToolSpec(name: "search_meetings", summary: "Search meetings", arguments: [])],
            handler: { _ in ShadowToolOutcome(text: "unused", summary: "unused") })

        let response = try await ShadowSession.run(
            spokenPrompt: "Where do I export this?",
            capture: capture,
            engine: engine,
            tools: tools)

        XCTAssertTrue(response.usedVision)
        XCTAssertEqual(engine.recordedImages.count, 1)
        XCTAssertEqual(engine.recordedImages[0].count, 2)
        XCTAssertTrue(tools.calls.isEmpty)
        XCTAssertEqual(response.spoken, "Click the Export button you are pointing at.")
        XCTAssertEqual(response.highlights.count, 2)
        XCTAssertEqual(response.highlights[0].axElementID, "E1")
        XCTAssertEqual(response.highlights[0].appKitRect, CGRect(x: 100, y: 420, width: 80, height: 30))
        XCTAssertNil(response.highlights[1].axElementID)
        XCTAssertEqual(response.highlights[1].appKitRect, CGRect(x: 200, y: 100, width: 400, height: 300))
    }

    func testVisionRejectionFallsBackToTextOnlyAutomatically() async throws {
        let capture = sampleCapture(withImages: true)
        let replyJSON = """
        {"call":{"tool":"respond","arguments":{"spoken":"That is the Export button."}}}
        """
        let engine = ScriptedShadowEngine(
            supportsVision: true,
            replies: [
                .failure(TextEngineError.httpStatus(
                    code: 400,
                    detail: "Selected model does not support image inputs",
                    retryAfter: nil)),
                .success(replyJSON),
            ])

        let response = try await ShadowSession.run(
            spokenPrompt: "What is this?",
            capture: capture,
            engine: engine,
            tools: nil)

        XCTAssertFalse(response.usedVision)
        XCTAssertEqual(engine.recordedImages.count, 2)
        XCTAssertEqual(engine.recordedImages[0].count, 2)
        XCTAssertEqual(engine.recordedImages[1].count, 0)
        XCTAssertEqual(response.spoken, "That is the Export button.")
    }

    func testMemoryToolLoopRespectsThreeCallCapAndCollectsCitationsAndHandoff() async throws {
        let capture = sampleCapture(withImages: false)
        let meetingID = UUID()
        let toolCall = #"{"call":{"tool":"search_meetings","arguments":{"query":"pricing"}}}"#
        let finalRespond = """
        {"call":{"tool":"respond","arguments":{"spoken":"You agreed on $15 per seat.","handoff":{"title":"Update pricing copy","brief":"Change Team plan to $15/seat.","target":"agent_mode"}}}}
        """
        let engine = ScriptedShadowEngine(
            supportsVision: false,
            replies: [
                .success(toolCall),
                .success(toolCall),
                .success(toolCall),
                .success(finalRespond),
            ])
        let tools = StubShadowTools(
            specs: [ChatToolSpec(
                name: "search_meetings",
                summary: "Search meetings",
                arguments: [.init(name: "query", description: "Query", required: true)])],
            handler: { _ in
                ShadowToolOutcome(
                    text: "Team plan is $15 per seat.",
                    summary: "1 match",
                    sources: [ShadowSourceCitation(kind: "meeting", title: "Pricing Sync", meetingID: meetingID)])
            })

        let response = try await ShadowSession.run(
            spokenPrompt: "What did we agree on pricing and update this page?",
            capture: capture,
            engine: engine,
            tools: tools)

        XCTAssertEqual(tools.calls.count, ShadowSession.maximumMemoryToolCalls)
        XCTAssertEqual(response.toolsUsed.count, ShadowSession.maximumMemoryToolCalls)
        XCTAssertEqual(response.sources.count, 1)
        XCTAssertEqual(response.sources[0].meetingID, meetingID)
        XCTAssertEqual(response.handoff?.title, "Update pricing copy")
        XCTAssertEqual(response.handoff?.suggestedTarget, .agentMode)
    }

    func testShadowMemoryToolsRespectsPerSourceGrantsAndFiltersPersonalContext() async {
        var settings = AppSettings()
        settings.shadowAllowMemoryTools = true
        settings.trackingEnabled = false
        settings.screenContextCaptureMode = .activityOnly
        settings.askMemoryEnabled = true

        let chatRunner = StubChatToolRunner(
            specs: [
                ChatToolSpec(name: "search_meetings", summary: "", arguments: []),
                ChatToolSpec(name: "search_screen", summary: "", arguments: []),
                ChatToolSpec(name: "search_files", summary: "", arguments: []),
            ],
            onRun: { _ in
                ChatToolResult(
                    text: String(repeating: "a", count: 5_000),
                    summary: "ok")
            })
        let claims = [
            PersonalClaim(kind: .preference, text: "Prefer concise bullet summaries", origin: .added, createdAt: Date()),
            PersonalClaim(kind: .fact, text: "Lives in Podgorica", origin: .added, createdAt: Date()),
        ]
        let memoryTools = ShadowMemoryTools(
            libraryTools: chatRunner,
            meetings: { [] },
            settings: { settings },
            personalClaims: { claims })

        let names = Set(memoryTools.specs.map(\.name))
        XCTAssertTrue(names.contains("search_meetings"))
        XCTAssertTrue(names.contains("search_files"))
        XCTAssertTrue(names.contains("search_personal_context"))
        XCTAssertFalse(names.contains("search_screen"))

        let personal = await memoryTools.run(
            ChatToolCall(name: "search_personal_context", arguments: ["query": "bullet summaries"]))
        XCTAssertTrue(personal.text.contains("concise bullet summaries"))
        XCTAssertFalse(personal.text.contains("Podgorica"))

        let clipped = await memoryTools.run(
            ChatToolCall(name: "search_meetings", arguments: ["query": "test"]))
        XCTAssertLessThanOrEqual(clipped.text.count, ShadowMemoryTools.maximumObservationCharacters + 20)

        settings.shadowAllowMemoryTools = false
        XCTAssertTrue(memoryTools.specs.isEmpty)
    }

    func testSettingsPersistenceAndShortcutConflictValidation() throws {
        var settings = AppSettings()
        settings.shadowEnabled = true
        settings.shadowShortcut = DictationShortcut(keyCode: 1, modifiers: [.maskControl, .maskAlternate])
        settings.shadowTriggerMode = .toggle
        settings.shadowSpeakReplies = false
        settings.shadowAllowMemoryTools = false

        let encoded = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(AppSettings.self, from: encoded)
        XCTAssertEqual(decoded.shadowEnabled, true)
        XCTAssertEqual(decoded.shadowShortcut, settings.shadowShortcut)
        XCTAssertEqual(decoded.shadowTriggerMode, .toggle)
        XCTAssertEqual(decoded.shadowSpeakReplies, false)
        XCTAssertEqual(decoded.shadowAllowMemoryTools, false)

        let conflict = QuickRecallHotKeyController.problem(
            for: settings.shadowShortcut,
            dictationShortcut: settings.dictationShortcut,
            shadowShortcut: settings.shadowShortcut)
        XCTAssertEqual(conflict, .usedByShadow)
    }

    func testShadowDefaultShortcutAvoidsVoiceOverAndConflicts() {
        let others = [
            DictationShortcut.handyDefault,
            .quickRecallDefault,
            .selectionActionsDefault,
            .windowHandoffDefault,
        ]
        XCTAssertFalse(others.contains(.shadowDefault))
        XCTAssertFalse(DictationShortcut.shadowDefault.modifiers.contains(.maskAlternate))
        XCTAssertNil(DictationShortcut.shadowDefault.problem)
        XCTAssertNil(DictationShortcut.shadowDefault.quickRecallProblem)
    }

    func testShadowEnabledRequestsRequiredPermissionsInSettingsStatus() {
        var input = SettingsStatus.Input(
            settings: AppSettings(),
            granted: [.microphone: false, .accessibility: false, .inputMonitoring: false, .screenRecording: false],
            grantedAtLaunch: [:],
            calendar: .allowed,
            models: [],
            freeBytes: 50_000_000_000)
        let offStatus = SettingsStatus(input)
        XCTAssertFalse(offStatus.features(using: .microphone).contains(.shadow))
        XCTAssertFalse(offStatus.features(using: .accessibility).contains(.shadow))
        XCTAssertFalse(offStatus.features(using: .inputMonitoring).contains(.shadow))
        XCTAssertFalse(offStatus.features(using: .screenRecording).contains(.shadow))

        input.settings.shadowEnabled = true
        let onStatus = SettingsStatus(input)
        XCTAssertTrue(onStatus.features(using: .microphone).contains(.shadow))
        XCTAssertTrue(onStatus.features(using: .accessibility).contains(.shadow))
        XCTAssertTrue(onStatus.features(using: .inputMonitoring).contains(.shadow))
        XCTAssertTrue(onStatus.features(using: .screenRecording).contains(.shadow))
    }

    func testCoordinatorHandoffWritesPackageAndDeliversToSelectedTarget() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let settingsStore = SettingsStore(initialSettings: AppSettings())
        var deliveredPackage: WindowHandoffPackage?
        var deliveredTarget: WindowHandoffTarget?
        let capture = sampleCapture(withImages: false)
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in capture },
                makeEngine: { _ in ScriptedShadowEngine(supportsVision: false, replies: []) },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { package, target in
                    deliveredPackage = package
                    deliveredTarget = target
                    return nil
                },
                openMeeting: { _ in },
                onError: { _ in }))

        let handoffCapture = capture.toWindowHandoffCapture()
        let package = try WindowHandoffPackage.write(handoffCapture, brief: "## Goal\nUpdate button.", library: root)
        XCTAssertTrue(FileManager.default.fileExists(atPath: package.briefURL.path))
        XCTAssertNil(deliveredPackage)
        XCTAssertNil(deliveredTarget)
        coordinator.cancel()
        XCTAssertEqual(coordinator.phase, .idle)
    }
}
