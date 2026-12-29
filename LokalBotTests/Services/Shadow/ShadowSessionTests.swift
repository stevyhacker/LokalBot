import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class ShadowSessionTests: XCTestCase {
    private final class ScriptedShadowEngine: TextEngine {
        var displayName: String = "Test Vision Engine"
        var supportsVision: Bool
        var replies: [Result<String, Error>]
        private(set) var recordedImages: [[ImageAttachment]] = []
        private(set) var recordedSystems: [String] = []
        private(set) var recordedPrompts: [String] = []
        private(set) var recordedRawPrompts: [String] = []
        private(set) var recordedSchemas: [[String: Any]] = []
        private(set) var recordedPrefixes: [LocalPromptPrefix?] = []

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
            recordedSystems.append(system)
            recordedRawPrompts.append(prompt)
            recordedPrefixes.append(options.localPrefix)
            recordedPrompts.append((context + [prompt]).joined(separator: "\n\n"))
            guard !replies.isEmpty else { throw TextEngineError.badResponse("no scripted reply") }
            return try replies.removeFirst().get()
        }

        func generate(system: String, prompt: String, context: [String],
                      schema: [String: Any],
                      options: TextGenerationOptions) async throws -> String {
            recordedSchemas.append(schema)
            return try await generate(system: system, prompt: prompt, context: context, options: options)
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
        XCTAssertEqual(response.highlights[0].step, 1)
        XCTAssertEqual(response.highlights[0].appKitRect, CGRect(x: 100, y: 420, width: 80, height: 30))
        XCTAssertNil(response.highlights[1].axElementID)
        XCTAssertEqual(response.highlights[1].step, 2)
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

        XCTAssertEqual(engine.recordedSystems.count, ShadowSession.maximumMemoryToolCalls + 1)
        XCTAssertTrue(engine.recordedSystems.allSatisfy { $0 == engine.recordedSystems[0] })
        XCTAssertEqual(engine.recordedRawPrompts.last, "No more memory tool calls are available; call respond now.")
        let finalVariants = try XCTUnwrap(
            ((engine.recordedSchemas.last?["properties"] as? [String: Any])?["call"] as? [String: Any])?["anyOf"] as? [[String: Any]])
        XCTAssertEqual(finalVariants.count, 1)
        let prefixes = try engine.recordedPrefixes.map { try XCTUnwrap($0) }
        XCTAssertTrue(prefixes.allSatisfy { $0.id == prefixes[0].id })
        for (previous, current) in zip(prefixes, prefixes.dropFirst()) {
            XCTAssertGreaterThan(current.userBytes, previous.userBytes)
        }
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

    func testMultiTurnFollowUpCarriesBoundedHistoryAndResetsOnDismiss() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var settings = AppSettings()
        settings.shadowSpeakReplies = false
        let settingsStore = SettingsStore(initialSettings: settings)

        let replies: [Result<String, Error>] = (1...6).map { idx in
            .success("""
            {"call":{"tool":"respond","arguments":{"spoken":"Reply \(idx)."}}}
            """)
        }
        let engine = ScriptedShadowEngine(supportsVision: false, replies: replies)
        let capture = sampleCapture(withImages: false)
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in capture },
                makeEngine: { _ in engine },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        for turn in 1...6 {
            await coordinator.submitPrompt("Question \(turn)", capture: capture)
        }

        XCTAssertEqual(coordinator.conversationTurns.count, ShadowSession.maximumHistoryTurns)
        XCTAssertEqual(coordinator.conversationTurns.map(\.prompt), ["Question 3", "Question 4", "Question 5", "Question 6"])
        XCTAssertFalse(engine.recordedPrompts[0].contains("CONVERSATION SO FAR"))
        XCTAssertTrue(engine.recordedPrompts[1].contains("Question 1"))
        XCTAssertTrue(engine.recordedPrompts[1].contains("Reply 1."))
        XCTAssertTrue(engine.recordedPrompts[5].contains("Question 5"))
        XCTAssertFalse(engine.recordedPrompts[5].contains("Question 1"))

        coordinator.resetConversation()
        XCTAssertTrue(coordinator.conversationTurns.isEmpty)
        XCTAssertEqual(coordinator.phase, .idle)
    }

    func testSpeechChunkerSplitsSentencesMergesShortFragmentsAndBreaksLongText() {
        let multi = ShadowSpeechChunker.sentences(
            from: "Merge is blocked because this PR is a draft. Click Ready for review first! Then run checks.")
        XCTAssertEqual(multi, [
            "Merge is blocked because this PR is a draft.",
            "Click Ready for review first!",
            "Then run checks.",
        ])

        let shortLead = ShadowSpeechChunker.sentences(from: "Yes. Click the export button in the top bar.")
        XCTAssertEqual(shortLead, ["Yes. Click the export button in the top bar."])

        let runOn = Array(repeating: "word", count: 90).joined(separator: " ")
        let splitRunOn = ShadowSpeechChunker.sentences(from: runOn)
        XCTAssertGreaterThan(splitRunOn.count, 1)
        XCTAssertTrue(splitRunOn.allSatisfy { $0.count <= ShadowSpeechChunker.maximumChunkCharacters })
    }

    func testStreamingSpeechPlaysFirstSentenceWhilePrefetchingSecondAndCleansUpTempFiles() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var settings = AppSettings()
        settings.shadowSpeakReplies = true
        let settingsStore = SettingsStore(initialSettings: settings)

        let engine = ScriptedShadowEngine(
            supportsVision: false,
            replies: [
                .success("""
                {"call":{"tool":"respond","arguments":{"spoken":"First sentence explains the status. Second sentence explains what to click."}}}
                """),
            ])

        var events: [String] = []
        var createdFiles: [URL] = []
        var secondSynthStarted = false
        let playCompleteExpectation = expectation(description: "streaming speech finishes")

        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in engine },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { text, _ in
                    let isSecond = text.contains("Second")
                    if isSecond {
                        secondSynthStarted = true
                        events.append("synth-2-start")
                        try await Task.sleep(for: .milliseconds(40))
                    } else {
                        events.append("synth-1-start")
                    }
                    let url = root.appendingPathComponent("chunk-\(UUID().uuidString).wav")
                    try Data([0x52, 0x49, 0x46, 0x46]).write(to: url)
                    createdFiles.append(url)
                    events.append(isSecond ? "synth-2-done" : "synth-1-done")
                    return url
                },
                playSpeechFile: { url in
                    let idx = createdFiles.firstIndex(of: url).map { $0 + 1 } ?? 0
                    events.append("play-\(idx)-start")
                    try await Task.sleep(for: .milliseconds(80))
                    events.append("play-\(idx)-done")
                    if idx == 2 {
                        playCompleteExpectation.fulfill()
                    }
                },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        await coordinator.submitPrompt("Explain this screen")
        await fulfillment(of: [playCompleteExpectation], timeout: 3.0)
        try await Task.sleep(for: .milliseconds(50))

        XCTAssertTrue(secondSynthStarted)
        let play1Start = try XCTUnwrap(events.firstIndex(of: "play-1-start"))
        let synth2Done = try XCTUnwrap(events.firstIndex(of: "synth-2-done"))
        let play1Done = try XCTUnwrap(events.firstIndex(of: "play-1-done"))
        XCTAssertLessThan(play1Start, synth2Done)
        XCTAssertLessThan(synth2Done, play1Done)
        XCTAssertFalse(coordinator.isSpeaking)
        for file in createdFiles {
            XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        }
    }

    func testOverlayPointerAnchorAndMultiStepAutoHideDuration() {
        let canvas = CGSize(width: 1_440, height: 900)
        let normalAnchor = ShadowOverlayGeometry.pointerAnchor(
            for: CGRect(x: 200, y: 120, width: 120, height: 40),
            in: canvas)
        XCTAssertEqual(normalAnchor, CGPoint(x: 306, y: 150))

        let edgeAnchor = ShadowOverlayGeometry.pointerAnchor(
            for: CGRect(x: 1_410, y: 880, width: 40, height: 30),
            in: canvas)
        XCTAssertLessThanOrEqual(edgeAnchor.x, canvas.width - 28)
        XCTAssertLessThanOrEqual(edgeAnchor.y, canvas.height - 32)

        XCTAssertEqual(ShadowOverlayGeometry.highlightAutoHideDuration(for: 1), 8)
        XCTAssertEqual(ShadowOverlayGeometry.highlightAutoHideDuration(for: 3), 12)
    }

    func testScratchAudioURLOpensInMicRecorderAcrossMacInputSampleRates() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let settingsStore = SettingsStore(initialSettings: AppSettings())
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in ScriptedShadowEngine(supportsVision: false, replies: []) },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        for (rate, channels) in [(16_000.0, AVAudioChannelCount(1)), (48_000.0, 1), (48_000.0, 2)] {
            let url = try coordinator.nextScratchAudioURL()
            defer { try? FileManager.default.removeItem(at: url) }
            XCTAssertEqual(url.pathExtension, "caf")
            let format = try XCTUnwrap(AVAudioFormat(
                commonFormat: .pcmFormatFloat32,
                sampleRate: rate,
                channels: channels,
                interleaved: false))
            XCTAssertNoThrow(
                try MicRecorder.makeRecordingFile(at: url, recordingFormat: format),
                "Shadow Mode scratch file \(url.lastPathComponent) must open cleanly at \(Int(rate)) Hz / \(channels)ch")
        }
    }

    func testStartFromShortcutRetriesTransientMicrophoneErrorAndRecordsAudio() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var settings = AppSettings()
        settings.shadowSpeakReplies = false
        let settingsStore = SettingsStore(initialSettings: settings)
        let inputs = ScriptedShadowMicInputs(failFirstCount: 1)
        let engine = ScriptedShadowEngine(
            supportsVision: false,
            replies: [.success(#"{"call":{"tool":"respond","arguments":{"spoken":"Done."}}}"#)])
        var transcribedURLs: [URL] = []

        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in engine },
                tools: { nil },
                transcribe: { url, _ in
                    transcribedURLs.append(url)
                    return "What is this?"
                },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                requestMicPermission: { true },
                makeMicInput: { try inputs.make() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        coordinator.startFromShortcut()
        try await waitUntil(timeout: 2.0) { inputs.attempts == 2 }
        inputs.current?.emitSilenceBuffer()
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertTrue(coordinator.phase.isListening)

        coordinator.finishRecording()
        try await waitUntil(timeout: 2.0) {
            if case .answered = coordinator.phase { return true }
            return false
        }
        XCTAssertEqual(transcribedURLs.count, 1)
        XCTAssertEqual(transcribedURLs.first?.pathExtension, "caf")
    }

    func testFastKeyReleasePreservesMicrophoneStartupFailure() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let settingsStore = SettingsStore(initialSettings: AppSettings())
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in ScriptedShadowEngine(supportsVision: false, replies: []) },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                requestMicPermission: {
                    try? await Task.sleep(for: .milliseconds(40))
                    return true
                },
                makeMicInput: { throw MicRecorder.RecorderError.inputUnavailable },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        coordinator.startFromShortcut()
        coordinator.finishRecording()
        try await waitUntil(timeout: 2.0) {
            if case .failed = coordinator.phase { return true }
            return false
        }
        guard case .failed(let message) = coordinator.phase else {
            return XCTFail("Expected failed phase, got \(coordinator.phase)")
        }
        XCTAssertTrue(message.contains("Could not start the microphone"), "Unexpected message: \(message)")
    }

    func testAsyncMicrophoneDropTriggersRecoveryDuringShadowListening() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let settingsStore = SettingsStore(initialSettings: AppSettings())
        let inputs = ScriptedShadowMicInputs()
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in ScriptedShadowEngine(supportsVision: false, replies: []) },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                requestMicPermission: { true },
                makeMicInput: { try inputs.make() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))
        defer { coordinator.cancel() }

        coordinator.startFromShortcut()
        try await waitUntil(timeout: 2.0) { inputs.attempts == 1 && inputs.current?.running == true }
        inputs.current?.running = false

        try await waitUntil(timeout: 4.0) { inputs.attempts >= 2 && inputs.current?.running == true }
        XCTAssertTrue(coordinator.phase.isListening)
    }

    func testReplacingSessionDuringSlowTranscriptionDoesNotDeleteNewRecording() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var settings = AppSettings()
        settings.shadowSpeakReplies = false
        let settingsStore = SettingsStore(initialSettings: settings)
        let inputs = ScriptedShadowMicInputs()
        let engine = ScriptedShadowEngine(
            supportsVision: false,
            replies: [.success(#"{"call":{"tool":"respond","arguments":{"spoken":"Second turn."}}}"#)])

        var transcribeCall = 0
        var releaseFirstTranscribe: CheckedContinuation<Void, Never>?
        var firstTranscribeEntered = false

        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in engine },
                tools: { nil },
                transcribe: { url, _ in
                    transcribeCall += 1
                    if transcribeCall == 1 {
                        firstTranscribeEntered = true
                        await withCheckedContinuation { continuation in
                            releaseFirstTranscribe = continuation
                        }
                        throw CancellationError()
                    }
                    XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))
                    return "Second question"
                },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                requestMicPermission: { true },
                makeMicInput: { try inputs.make() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        coordinator.startFromShortcut()
        try await waitUntil(timeout: 2.0) { inputs.attempts == 1 }
        inputs.current?.emitSilenceBuffer()
        coordinator.finishRecording()
        try await waitUntil(timeout: 2.0) { firstTranscribeEntered }

        coordinator.startFromShortcut()
        try await waitUntil(timeout: 2.0) { inputs.attempts == 2 }
        inputs.current?.emitSilenceBuffer()
        releaseFirstTranscribe?.resume()
        try await Task.sleep(for: .milliseconds(50))

        coordinator.finishRecording()
        try await waitUntil(timeout: 2.0) {
            if case .answered = coordinator.phase { return true }
            return false
        }
        guard case .answered(let response) = coordinator.phase else {
            return XCTFail("Expected second turn to succeed, got \(coordinator.phase)")
        }
        XCTAssertEqual(response.spoken, "Second turn.")
    }

    func testDisablingShadowCancelsActiveListeningSession() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var settings = AppSettings()
        settings.shadowEnabled = true
        let settingsStore = SettingsStore(initialSettings: settings)
        let inputs = ScriptedShadowMicInputs()
        let coordinator = ShadowCoordinator(
            storageRoot: root,
            settingsStore: settingsStore,
            dependencies: .init(
                settings: { settingsStore.current },
                canStart: { true },
                capture: { _, _ in self.sampleCapture(withImages: false) },
                makeEngine: { _ in ScriptedShadowEngine(supportsVision: false, replies: []) },
                tools: { nil },
                transcribe: { _, _ in "" },
                synthesizeSpeech: { _, _ in throw CancellationError() },
                requestMicPermission: { true },
                makeMicInput: { try inputs.make() },
                writeHandoffPackage: { cap, brief in
                    try WindowHandoffPackage.write(cap, brief: brief, library: root)
                },
                deliverHandoff: { _, _ in nil },
                openMeeting: { _ in },
                onError: { _ in }))

        coordinator.startFromShortcut()
        try await waitUntil(timeout: 2.0) { inputs.attempts == 1 && inputs.current?.running == true }
        XCTAssertTrue(coordinator.phase.isListening)

        settingsStore.current.shadowEnabled = false
        coordinator.applySettings()
        XCTAssertEqual(coordinator.phase, .idle)
        XCTAssertEqual(inputs.current?.running, false)
    }

    func testUserPromptRedactsWindowTitleAndSourceURLCredentials() {
        var capture = sampleCapture(withImages: false)
        capture.windowTitle = "Token sk-proj-abcdefghijklmnopqrstuvwxyz123456"
        capture.sourceURL = "https://alice:secretpass123@example.com/path?api_key=supersecretvalue123"
        let prompt = ShadowSession.userPrompt(
            spokenPrompt: "What is on this screen?",
            capture: capture,
            usingVision: false)
        XCTAssertFalse(prompt.contains("abcdefghijklmnopqrstuvwxyz123456"))
        XCTAssertFalse(prompt.contains("secretpass123"))
        XCTAssertFalse(prompt.contains("supersecretvalue123"))
        XCTAssertTrue(prompt.contains("[REDACTED"))
    }

    private func waitUntil(
        timeout: TimeInterval,
        condition: @escaping @MainActor () -> Bool
    ) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() {
            if Date() >= deadline {
                XCTFail("Timed out after \(timeout)s")
                return
            }
            try await Task.sleep(for: .milliseconds(25))
        }
    }
}

private final class ScriptedShadowMicInputs: @unchecked Sendable {
    private let lock = NSLock()
    private let failFirstCount: Int
    private var _attempts = 0
    private var _current: ScriptedShadowMicInput?

    init(failFirstCount: Int = 0) {
        self.failFirstCount = failFirstCount
    }

    var attempts: Int { lock.withLock { _attempts } }
    var current: ScriptedShadowMicInput? { lock.withLock { _current } }

    func make() throws -> MicrophoneInput {
        lock.lock()
        _attempts += 1
        let attempt = _attempts
        if attempt <= failFirstCount {
            lock.unlock()
            throw MicRecorder.RecorderError.inputUnavailable
        }
        let input = ScriptedShadowMicInput()
        _current = input
        lock.unlock()
        return input
    }
}

private final class ScriptedShadowMicInput: MicrophoneInput {
    let inputFormat = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
    private let lock = NSLock()
    private var _running = false
    private var block: AVAudioNodeTapBlock?

    var running: Bool {
        get { lock.withLock { _running } }
        set { lock.withLock { _running = newValue } }
    }

    var isRunning: Bool { running }

    func installTap(bufferSize: AVAudioFrameCount, block: @escaping AVAudioNodeTapBlock) {
        lock.withLock { self.block = block }
    }

    func removeTap() {
        lock.withLock { block = nil }
    }

    func start() throws {
        running = true
    }

    func stop() {
        running = false
    }

    func emitSilenceBuffer() {
        guard let block = lock.withLock({ self.block }),
              let buffer = AVAudioPCMBuffer(pcmFormat: inputFormat, frameCapacity: 1_024) else { return }
        buffer.frameLength = 1_024
        if let channel = buffer.floatChannelData?[0] {
            for index in 0..<1_024 {
                channel[index] = 0.01
            }
        }
        block(buffer, AVAudioTime(hostTime: mach_absolute_time()))
    }
}
