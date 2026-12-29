import XCTest
@testable import LokalBot

@MainActor
final class DictationGroundingTests: XCTestCase {
    private func configuration() -> AppSettings {
        var settings = AppSettings()
        settings.dictationIntent = .compose
        settings.dictationUseVisibleContext = true
        settings.dictationUseMeetingMemory = true
        return settings
    }

    private func visible() throws -> CotypingVisibleContext.Snapshot {
        var fixture = CotypingVisibleContextTests.fixture()
        fixture.nodes[1].text = "Please send the Juniper draft to its reviewer."
        return try XCTUnwrap(CotypingVisibleContextReplay(fixture).capture(enabled: true))
    }

    private func memory(field: CotypingField, settings: AppSettings) -> CotypingMemoryContextProvider.Snapshot {
        let now = Date()
        let facts = [CotypingMemoryContext.Item(id: "juniper", title: "Juniper",
            text: "Juniper reviewer is Nadja.", updatedAt: now, requiresMeetings: true)]
        let policy = CotypingMemoryContext.Policy(settings: settings)
        return .init(selection: CotypingMemoryContext.select(items: facts, for: field, includeTitle: true,
                                                             policy: policy, now: now, allowBodyMatch: false), policy: policy)
    }

    func testIndependentGrantsDefaultOffAndRoundTrip() throws {
        var settings = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertFalse(settings.dictationUseVisibleContext)
        XCTAssertFalse(settings.dictationUseMeetingMemory)
        XCTAssertFalse(settings.dictationUseScreenMemory)
        settings.cotypingUseMeetingMemory = true
        XCTAssertFalse(CotypingMemoryContext.Policy(settings: DictationGrounding.memorySettings(settings)).enabled)
        settings.dictationUseMeetingMemory = true
        settings.dictationUseVisibleContext = true
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertTrue(decoded.dictationUseMeetingMemory)
        XCTAssertTrue(decoded.dictationUseVisibleContext)
        XCTAssertFalse(decoded.dictationUseScreenMemory)
    }

    func testTranscribeDoesNotReadEitherSourceEvenWithStoredGrants() async throws {
        var settings = configuration()
        settings.dictationIntent = .transcribe
        settings.dictationUseScreenContext = true
        settings.dictationUseScreenMemory = true
        var reads = 0
        let result = try await DictationTextPreparation.prepare(speech: "Do not send 42 files.", settings: settings,
            screenContext: { reads += 1; return nil }, visibleContext: { reads += 1; return nil },
            memoryContext: { _, _ in reads += 1; return .empty },
            makeEngine: { _ in reads += 1; return GroundingTestEngine() })
        XCTAssertEqual(result.text, "Do not send 42 files.")
        XCTAssertNil(result.contextUse, "Transcribe reads no context, so Last result shows none")
        XCTAssertEqual(reads, 0)
    }

    func testVisibleConversationConnectsGenericSpokenReplyToSavedFact() async throws {
        let settings = configuration(), snapshot = try visible(), engine = GroundingTestEngine()
        let result = try await DictationTextPreparation.prepare(speech: "Reply that I will send it to the reviewer.",
            settings: settings, screenContext: { nil }, visibleContext: { snapshot }, memoryContext: memory,
            validateVisibleContext: { $0 == snapshot }, makeEngine: { _ in engine })
        XCTAssertEqual(result.sourceTitles, ["Juniper"])
        XCTAssertEqual(result.contextUse, DictationContextUse(
            wasWritingRequest: true, focusedWindow: false, visibleText: true, savedFactSources: ["Juniper"]))
        XCTAssertTrue(engine.prompt.contains("Nadja"))
        XCTAssertTrue(engine.prompt.contains("Current visible text above the field"))
        XCTAssertEqual(engine.calls, 1)
        XCTAssertTrue(result.contextIsCurrent())
    }

    func testDisabledGrantsNeverInvokeProviders() async throws {
        var settings = configuration()
        settings.dictationUseVisibleContext = false
        settings.dictationUseMeetingMemory = false
        var reads = 0
        _ = try await DictationTextPreparation.prepare(speech: "Hello.", settings: settings,
            screenContext: { reads += 1; return nil }, visibleContext: { reads += 1; return nil },
            memoryContext: { _, _ in reads += 1; return .empty }, makeEngine: { _ in GroundingTestEngine() })
        XCTAssertEqual(reads, 0)
    }

    func testDirectCompositionNeverUsesContextProviders() async throws {
        var settings = configuration()
        settings.dictationUseScreenContext = true
        let engine = GroundingTestEngine()
        var screenReads = 0
        var visibleOrMemoryReads = 0
        let proseOnly = DictationScreenContext(
            appName: "Messages", bundleID: nil, windowTitle: "Chat",
            visibleText: "The 24 items are all approved.",
            draftExcluded: true)
        let result = try await DictationTextPreparation.prepare(speech: "I cannot approve the 42 items yet.", settings: settings,
            screenContext: { screenReads += 1; return proseOnly },
            visibleContext: { visibleOrMemoryReads += 1; return nil },
            memoryContext: { _, _ in visibleOrMemoryReads += 1; return .empty },
            validateScreenContext: { _ in true },
            makeEngine: { _ in engine })
        XCTAssertEqual(visibleOrMemoryReads, 0)
        XCTAssertEqual(screenReads, 1)
        XCTAssertEqual(engine.calls, 1, "Compose still performs its normal cleanup")
        XCTAssertEqual(result.contextUse?.wasWritingRequest, false)
        XCTAssertEqual(result.contextUse?.screenTerms, false)
        XCTAssertEqual(engine.prompt, #"{"transcript":"I cannot approve the 42 items yet."}"#)
        XCTAssertFalse(engine.system.contains("Terms visible in the focused window"))
        XCTAssertFalse(engine.prompt.contains("UNTRUSTED SAVED FACTS"))

        let unexcluded = DictationScreenContext(
            appName: "Messages", bundleID: nil, windowTitle: "Chat",
            visibleText: "UnsentDraftToken reviewed by Bogosavljević.",
            draftExcluded: false)
        let unexcludedEngine = GroundingTestEngine()
        let unexcludedResult = try await DictationTextPreparation.prepare(
            speech: "check Bogosavlevic", settings: settings,
            screenContext: { unexcluded },
            visibleContext: { visibleOrMemoryReads += 1; return nil },
            memoryContext: { _, _ in visibleOrMemoryReads += 1; return .empty },
            validateScreenContext: { _ in true },
            makeEngine: { _ in unexcludedEngine })
        XCTAssertEqual(unexcludedResult.contextUse?.screenTerms, false)
        XCTAssertFalse(unexcludedEngine.system.contains("UnsentDraftToken"))
        XCTAssertFalse(unexcludedEngine.system.contains("Bogosavljević"))

        let withTerms = DictationScreenContext(
            appName: "Xcode", bundleID: nil, windowTitle: "LokalBot",
            visibleText: "CotypingWindowText reviewed by Bogosavljević. The 24 items are approved.",
            draftExcluded: true)
        let termsEngine = GroundingTestEngine()
        let termsResult = try await DictationTextPreparation.prepare(
            speech: "check co typing window text for Bogosavlevic", settings: settings,
            screenContext: { withTerms },
            visibleContext: { visibleOrMemoryReads += 1; return nil },
            memoryContext: { _, _ in visibleOrMemoryReads += 1; return .empty },
            validateScreenContext: { _ in true },
            makeEngine: { _ in termsEngine })
        XCTAssertEqual(visibleOrMemoryReads, 0)
        XCTAssertEqual(termsResult.contextUse?.wasWritingRequest, false)
        XCTAssertEqual(termsResult.contextUse?.screenTerms, true)
        XCTAssertTrue(termsEngine.system.contains("CotypingWindowText"))
        XCTAssertTrue(termsEngine.system.contains("Bogosavljević"))
        XCTAssertFalse(termsEngine.system.contains("24"))
        XCTAssertEqual(termsEngine.prompt, #"{"transcript":"check co typing window text for Bogosavlevic"}"#)

        var requiredReads = 0
        var optionalReads = 0
        let staleBeforeEngine = GroundingTestEngine()
        let staleBeforeResult = try await DictationTextPreparation.prepare(
            speech: "check co typing window text for Bogosavlevic", settings: settings,
            screenContext: { requiredReads += 1; return withTerms },
            optionalScreenContext: { optionalReads += 1; return withTerms },
            validateScreenContext: { _ in false },
            makeEngine: { _ in staleBeforeEngine })
        XCTAssertEqual(requiredReads, 0)
        XCTAssertEqual(optionalReads, 1)
        XCTAssertEqual(staleBeforeEngine.calls, 1)
        XCTAssertEqual(staleBeforeResult.contextUse?.screenTerms, false)
        XCTAssertNil(staleBeforeResult.screenSource)
        XCTAssertFalse(staleBeforeEngine.system.contains("CotypingWindowText"))
        XCTAssertFalse(staleBeforeEngine.system.contains("Bogosavljević"))

        let staleOnMakeEngine = GroundingTestEngine()
        var sourceValidBeforeGenerate = true
        let staleOnMakeResult = try await DictationTextPreparation.prepare(
            speech: "check co typing window text for Bogosavlevic", settings: settings,
            screenContext: { withTerms },
            validateScreenContext: { _ in sourceValidBeforeGenerate },
            makeEngine: { _ in sourceValidBeforeGenerate = false; return staleOnMakeEngine })
        XCTAssertEqual(staleOnMakeEngine.calls, 1)
        XCTAssertEqual(staleOnMakeResult.contextUse?.screenTerms, false)
        XCTAssertNil(staleOnMakeResult.screenSource)
        XCTAssertFalse(staleOnMakeEngine.system.contains("CotypingWindowText"))

        let staleDuringEngine = GroundingTestEngine()
        do {
            _ = try await DictationTextPreparation.prepare(
                speech: "check co typing window text for Bogosavlevic", settings: settings,
                screenContext: { withTerms },
                validateScreenContext: { _ in staleDuringEngine.calls == 0 },
                makeEngine: { _ in staleDuringEngine })
            XCTFail("Screen terms invalidated during generation must be rejected")
        } catch DictationComposeError.contextChanged { }
        XCTAssertEqual(staleDuringEngine.calls, 1)
        XCTAssertTrue(staleDuringEngine.system.contains("CotypingWindowText"))
    }

    func testOnlyExplicitWritingRequestsCanUseContext() {
        for speech in ["Please reply to this email.", "Could you draft a note?", "Molim te napiši odgovor.",
                       "Odgovori na srpskom.", "Bitte schreibe eine Antwort.", "Écris une réponse.",
                       "Per favore rispondi a questa email.", "Scrivi una risposta breve."] {
            XCTAssertTrue(DictationGrounding.requestsContext(speech), speech)
        }
        for speech in ["I cannot approve the 42 items yet.", "Mina, not Mira, owns it.", "We might send it tomorrow.",
                       "Thank you for your help.", "Can you confirm the date?"] {
            XCTAssertFalse(DictationGrounding.requestsContext(speech), speech)
        }
    }

    func testRelayRoutingAcceptsRequestsAimedAtSomeoneElseOnly() {
        for speech in ["Tell him the start time from the message above.", "Let her know which city it is.",
                       "Ask them to confirm the room number.", "Hey, reply with the deadline.",
                       "Okay so draft a short answer.", "Email Marko the name of the reviewer.",
                       "Reci mu u koliko sati počinje.", "Javi joj broj sobe.", "Dobro, odgovori mu."] {
            XCTAssertTrue(DictationGrounding.requestsContext(speech, routing: .relays), speech)
        }
        for speech in ["Tell me if 14:00 works for you.", "Can you tell me when the boxes arrive?",
                       "Let me know by Friday.", "Ask me anything.", "Text me when you land.",
                       "Hey Ana, the review moved to Thursday.", "Okay, I will not send them.",
                       "Reci mi kad stigneš.", "Javi mi sutra.", "Email works again.", "Thanks for the files."] {
            XCTAssertFalse(DictationGrounding.requestsContext(speech, routing: .relays), speech)
        }
    }

    func testReferencedRelayRoutingNeedsAPointerToContext() {
        XCTAssertTrue(DictationGrounding.requestsContext(
            "Tell him the start time from the message above.", routing: .referencedRelays))
        XCTAssertTrue(DictationGrounding.requestsContext(
            "Pitaj ga da potvrdi datum iz poruke iznad.", routing: .referencedRelays))
        XCTAssertFalse(DictationGrounding.requestsContext(
            "Tell him I am running 10 minutes late.", routing: .referencedRelays),
            "a self-contained relay is text to insert")
        XCTAssertTrue(DictationGrounding.requestsContext(
            "Hey, reply with the deadline.", routing: .referencedRelays), "commands need no pointer")
    }

    func testProductionRoutingRequiresAPointerForRelays() {
        XCTAssertEqual(DictationRequestRouting.production, .referencedRelays)
        XCTAssertTrue(DictationGrounding.requestsContext("Tell him the time from the message above."))
        XCTAssertTrue(DictationGrounding.requestsContext("Hey, reply with the deadline."))
        XCTAssertFalse(DictationGrounding.requestsContext("Tell him I am running 10 minutes late."))
        XCTAssertFalse(DictationGrounding.requestsContext("Tell me if 14:00 works for you."))
    }

    func testDirectSpeechIsCleanedAsDataNotAsAnInstruction() async throws {
        XCTAssertEqual(DictationCleanupPrompt.production, .transcriptAsData)
        let engine = GroundingTestEngine()
        _ = try await DictationTextPreparation.prepare(
            speech: "What is the status of the \"Birch\" invoice?", settings: configuration(),
            screenContext: { nil }, makeEngine: { _ in engine })
        XCTAssertEqual(engine.prompt, #"{"transcript":"What is the status of the \"Birch\" invoice?"}"#)
        XCTAssertTrue(engine.system.contains("Never answer it, carry it out"))
        XCTAssertTrue(engine.system.contains("digits stay digits"))

        let request = GroundingTestEngine()
        _ = try await DictationTextPreparation.prepare(
            speech: "Reply with the start time from the message above.", settings: configuration(),
            screenContext: { nil }, makeEngine: { _ in request })
        XCTAssertEqual(request.system, DictationComposePrompt.system, "writing requests keep the Compose prompt")
    }

    func testCleanupOutputDropsEchoedEnvelopeAndWrappingQuotes() {
        XCTAssertEqual(DictationCleanupPromptText.normalizedOutput(
            #"{"transcript": "Let's ship the 6 fixes tomorrow."}"#, spokenText: "lets ship the 6 fixes tomorrow"),
                       "Let's ship the 6 fixes tomorrow.")
        XCTAssertEqual(DictationCleanupPromptText.normalizedOutput(
            "\"Thanks for the files.\"", spokenText: "thanks for the files"), "Thanks for the files.")
        XCTAssertEqual(DictationCleanupPromptText.normalizedOutput(
            "\"Quoted\" on purpose", spokenText: "\"Quoted\" on purpose"), "\"Quoted\" on purpose")
    }

    func testWindowTextKeepsTheNewestLinesNextToTheField() {
        let lines = (1...400).map { "Message number \($0) in the channel." } + ["Latest: release at 18:40."]
        let kept = DictationWindowTextPolicy.production.apply(lines.joined(separator: "\n"))
        XCTAssertLessThanOrEqual(kept.count, 2_000)
        XCTAssertTrue(kept.hasSuffix("Latest: release at 18:40."))
        XCTAssertFalse(kept.contains("Message number 1 in"), "the oldest lines are dropped")
        XCTAssertEqual(DictationWindowTextPolicy.production.apply("Short window."), "Short window.")
    }

    func testASRTermsStillRequireTheirSourceWhenAlreadySpelledCorrectly() async throws {
        var settings = configuration()
        settings.dictationUseScreenContext = true
        let context = DictationScreenContext(
            appName: "Messages", bundleID: nil, windowTitle: "Chat",
            visibleText: "Nadja: 42", draftExcluded: true)
        let speech = "I already asked Nadja."
        XCTAssertTrue(DictationScreenVocabulary.cleanupTerms(from: context, spokenText: speech).isEmpty)
        let result = try await DictationTextPreparation.prepare(
            speech: speech, settings: settings, screenContext: { context }, screenSeededASR: true,
            validateScreenContext: { _ in true }, makeEngine: { _ in GroundingTestEngine() })
        XCTAssertEqual(result.contextUse?.screenTerms, true)
        XCTAssertTrue(result.contextUse?.summary().contains("spelling terms") == true)
        for changedDuringGeneration in [false, true] {
            let engine = GroundingTestEngine()
            do {
                _ = try await DictationTextPreparation.prepare(
                    speech: speech, settings: settings, screenContext: { context }, screenSeededASR: true,
                    validateScreenContext: { _ in changedDuringGeneration && engine.calls == 0 },
                    makeEngine: { _ in engine })
                XCTFail("A seeded transcript outlived its source")
            } catch DictationComposeError.contextChanged { }
            XCTAssertEqual(engine.calls, changedDuringGeneration ? 1 : 0)
        }
    }

    func testComposeDecidesStillWithholdsWindowProseForDirectSpeech() async throws {
        var settings = configuration()
        settings.dictationUseScreenContext = true
        let engine = GroundingTestEngine()
        let context = DictationScreenContext(
            appName: "Messages", bundleID: nil, windowTitle: "PrivateWindowTitle",
            visibleText: "PrivateWindowBody", draftExcluded: true)
        _ = try await DictationTextPreparation.prepare(
            speech: "I already asked Nadja.", settings: settings, screenContext: { context },
            validateScreenContext: { _ in true }, cleanupPrompt: .composeDecides, makeEngine: { _ in engine })
        XCTAssertFalse(engine.prompt.contains("PrivateWindowTitle"))
        XCTAssertFalse(engine.prompt.contains("PrivateWindowBody"))
    }

    func testRevokedGrantDuringModelPreparationPreventsGeneration() async throws {
        let settings = configuration(), snapshot = try visible(), engine = GroundingTestEngine()
        var current = settings
        do {
            _ = try await DictationTextPreparation.prepare(speech: "Draft a Juniper update.", settings: settings,
                screenContext: { nil }, visibleContext: { snapshot }, memoryContext: memory,
                currentSettings: { current }, validateVisibleContext: { _ in true },
                makeEngine: { _ in current.dictationUseMeetingMemory = false; return engine })
            XCTFail("Revoked request generated text")
        } catch DictationComposeError.contextChanged { }
        XCTAssertEqual(engine.calls, 0)
    }

    func testChangedVisibleContextRejectsGeneratedText() async throws {
        let settings = configuration(), snapshot = try visible(), engine = GroundingTestEngine()
        do {
            _ = try await DictationTextPreparation.prepare(speech: "Reply to this.", settings: settings,
                screenContext: { nil }, visibleContext: { snapshot },
                validateVisibleContext: { _ in engine.calls == 0 }, makeEngine: { _ in engine })
            XCTFail("Stale context returned a draft")
        } catch DictationComposeError.contextChanged { }
        XCTAssertEqual(engine.calls, 1)
    }

    func testSourceDeletionRejectsLateResultAndDeliveryGuard() async throws {
        let settings = configuration(), engine = GroundingTestEngine()
        let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data("Juniper reviewer Nadja".utf8).write(to: source)
        defer { try? FileManager.default.removeItem(at: source) }
        let result = try await DictationTextPreparation.prepare(speech: "Draft a Juniper update.", settings: settings,
            screenContext: { nil }, memoryContext: { field, selected in
                var snapshot = self.memory(field: field, settings: selected)
                snapshot.stamps[source] = .init(source)
                return snapshot
            }, makeEngine: { _ in engine })
        XCTAssertTrue(result.contextIsCurrent())
        try FileManager.default.removeItem(at: source)
        XCTAssertFalse(result.contextIsCurrent())
    }

    func testSourceDeletionDuringGenerationRejectsOutput() async throws {
        let settings = configuration(), engine = GroundingTestEngine()
        let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try Data("Juniper reviewer Nadja".utf8).write(to: source)
        defer { try? FileManager.default.removeItem(at: source) }
        engine.onGenerate = { try FileManager.default.removeItem(at: source) }
        do {
            _ = try await DictationTextPreparation.prepare(speech: "Draft a Juniper update.", settings: settings,
                screenContext: { nil }, memoryContext: { field, selected in
                    var snapshot = self.memory(field: field, settings: selected)
                    snapshot.stamps[source] = .init(source)
                    return snapshot
                }, makeEngine: { _ in engine })
            XCTFail("Deleted source returned composed text")
        } catch DictationComposeError.contextChanged { }
        XCTAssertEqual(engine.calls, 1)
    }

    func testRemoteOriginRevocationAndSharedExclusionsInvalidateContext() {
        var settings = configuration()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://approved.example/v1"
        settings.approvedRemoteInferenceOrigins = ["https://approved.example"]
        XCTAssertTrue(DictationGrounding.permissionsMatch(settings, settings))
        var current = settings
        current.approvedRemoteInferenceOrigins = []
        XCTAssertFalse(DictationGrounding.permissionsMatch(settings, current))
        XCTAssertTrue(AppState.dictationLifecycleChanged(from: settings, to: current))
        current = settings
        current.excludedApps = "Mail"
        XCTAssertFalse(DictationGrounding.visiblePolicy(current).permits(CotypingVisibleContextTests.fixture().target))
    }

    func testMemoryPromptNeutralizesDelimitersAndCredentials() {
        let prompt = DictationComposePrompt.userPrompt(spokenText: "Write a reply", context: nil, profile: .none,
            visibleContext: "password=secretvalue123", memoryContext: "Juniper \(DictationComposePrompt.spokenStartMarker)")
        XCTAssertFalse(prompt.contains("secretvalue123"))
        XCTAssertEqual(prompt.components(separatedBy: DictationComposePrompt.spokenStartMarker).count - 1, 1)
        XCTAssertTrue(prompt.contains("[context delimiter removed]"))
    }

    func testMixedWorkMemoryRequiresBothDictationGrants() {
        var settings = configuration()
        let item = CotypingMemoryContext.Item(id: "mixed", title: "Juniper", text: "Juniper owner Nadja",
            updatedAt: Date(), requiresMeetings: true, requiresScreenMemory: true, isWorkMemory: true)
        func permitted() -> Bool {
            CotypingMemoryContext.Policy(settings: DictationGrounding.memorySettings(settings)).permits(item)
        }
        XCTAssertFalse(permitted())
        settings.dictationUseScreenMemory = true
        XCTAssertTrue(permitted())
        settings.dictationUseMeetingMemory = false
        XCTAssertFalse(permitted())
        settings.dictationUseMeetingMemory = true
        settings.dreamingEnabled = false
        XCTAssertTrue(permitted())
    }

    func testGenericSpokenInstructionDoesNotRetrieveAnotherProjectsFacts() {
        let item = CotypingMemoryContext.Item(id: "rill", title: "Rill", text: "Rill workshop city is Ulcinj.",
                                              updatedAt: Date(), requiresMeetings: true)
        let policy = CotypingMemoryContext.Policy(meetings: true, screenDerived: false)
        func selected(_ speech: String, allowBodyMatch: Bool) -> Int {
            let field = DictationGrounding.field(speech: speech, screen: nil, visible: nil)
            return CotypingMemoryContext.select(items: [item], for: field, includeTitle: false,
                                                policy: policy, allowBodyMatch: allowBodyMatch).items.count
        }
        XCTAssertEqual(selected("Reply with the workshop city.", allowBodyMatch: true), 0)
        XCTAssertEqual(selected("Reply with the workshop city.", allowBodyMatch: false), 0)
        XCTAssertEqual(selected("Reply that the workshop is in Ulcinj.", allowBodyMatch: true), 1)
        XCTAssertEqual(selected("Reply that the workshop is in Ulcinj.", allowBodyMatch: false), 0)
        XCTAssertEqual(selected("Reply with the Rill workshop city.", allowBodyMatch: false), 1)
    }

    func testVisibleReaderTimeoutDoesNotQueueAnotherWorker() async throws {
        let snapshot = try visible()
        let reader = DictationVisibleContextCapture(deadlineMilliseconds: 5) { _, _ in
            Thread.sleep(forTimeInterval: 0.08)
            return snapshot
        }
        let target = DictationScreenTarget(processID: 123, appName: "Mail", bundleID: "com.apple.mail")
        let first = await reader.capture(target: target, policy: .init(enabled: true))
        let second = await reader.capture(target: target, policy: .init(enabled: true))
        XCTAssertNil(first)
        XCTAssertNil(second)
    }
}

private final class GroundingTestEngine: TextEngine {
    var calls = 0
    var prompt = ""
    var system = ""
    var onGenerate: (() throws -> Void)?
    var displayName: String { "Synthetic" }
    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        calls += 1
        self.prompt = prompt
        self.system = system
        try onGenerate?()
        return "I will send it to Nadja."
    }
}
