import XCTest
@testable import LokalBot

@MainActor
final class CotypingEngineSelectorTests: XCTestCase {
    private let modelURL = URL(fileURLWithPath: "/models/gemma.gguf")

    func testLegacyHybridPreferenceDoesNotRebuildTheSameModel() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon)
        let env = try GGUFFixture()
        defer { env.tearDown() }
        var settings = env.settings
        let local = RecordingLocalEngine()
        var builds = 0
        let selector = CotypingEngineSelector(
            http: RecordingHTTPEngine(),
            makeLocal: { path in
                XCTAssertEqual(path, self.modelURL.path)
                builds += 1
                return local
            }, settings: { settings }, storage: env.storage,
            verifyModel: { _, _ in self.modelURL })
        for legacyChoice in [false, true, false] {
            let encoded = try JSONEncoder().encode(settings)
            var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
            legacy["cotypingSelectiveOneWordHybrid"] = legacyChoice
            settings = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: legacy))
            _ = try awaitGenerate(selector, makeMinimalRequestExpectingNoServer())
        }
        XCTAssertEqual(builds, 1)
        XCTAssertEqual(local.unloadCalls, 0)
        awaitUnload(selector)
    }

    func testModelChangeInvalidatesSuspendedModelResolution() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon)
        let env = try GGUFFixture()
        defer { env.tearDown() }
        var settings = env.settings
        let entered = expectation(description: "verification suspended")
        let verifier = SuspendedModelVerifier { entered.fulfill() }
        let http = RecordingHTTPEngine()
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in XCTFail("stale model must not be installed"); return RecordingLocalEngine() },
            settings: { settings }, storage: env.storage,
            verifyModel: { _, _ in await verifier.verify() })
        let finished = expectation(description: "old request cancelled")
        var failure: Error?
        Task { @MainActor in
            do { _ = try await selector.generate(makeMinimalRequestExpectingNoServer()) } catch { failure = error }
            finished.fulfill()
        }
        wait(for: [entered], timeout: 5)
        settings.cotypingBuiltInModelID = ModelCatalog.recommendedCotypingID
        verifier.resumeAll(with: modelURL)
        wait(for: [finished], timeout: 5)
        XCTAssertTrue(failure is CancellationError)
        XCTAssertEqual(http.generateCalls, 0)
    }

    func testUnifiedTakesPrecedenceAndPrewarmsOnlyTheOnDeviceModel() async throws {
        let env = try GGUFFixture()
        defer { env.tearDown() }
        var settings = env.settings
        settings.unifiedInferenceEnabled = true
        var clock = Date(timeIntervalSinceReferenceDate: 1_000)
        var legacy = false
        let http = RecordingHTTPEngine()
        let selector = CotypingEngineSelector(
            http: http, makeLocal: { _ in
                XCTFail("The local server already owns the model")
                return RecordingLocalEngine()
            },
            settings: { settings }, storage: env.storage, now: { clock }, unifiedAvailable: true,
            legacyRuntimeActive: { legacy },
            verifyModel: { _, _ in self.modelURL })
        let request = makeMinimalRequestExpectingNoServer()
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 0)
        await selector.prewarm()
        await selector.prewarm(for: request)
        XCTAssertEqual(http.prewarmCalls, 2)
        XCTAssertEqual(selector.debounceProfile, .unified)
        let result = try await selector.generate(request)
        XCTAssertEqual(result.text, RecordingHTTPEngine.sentinel)
        clock.addTimeInterval(25)
        _ = try await selector.generateStreaming(request) { _ in }
        clock.addTimeInterval(6)
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 2)
        clock.addTimeInterval(25)
        await selector.warmAfterPause()
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 3)
        legacy = true
        XCTAssertEqual(selector.debounceProfile, .modelServer)
        clock.addTimeInterval(31)
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 3)
        legacy = false
        XCTAssertEqual(selector.debounceProfile, .unified)
        settings.cotypingBackend = .server
        await selector.prewarm(for: request)
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 3)
        XCTAssertEqual(selector.debounceProfile, .modelServer)
        settings.cotypingBackend = .onDevice
        await selector.unload()
        await selector.warmAfterPause()
        XCTAssertEqual(http.prewarmCalls, 3)
    }

    func testUsesLocalWhenFlagOnAppleSiliconAndModelResolves() {
        var s = AppSettings(); s.cotypingInProcessRuntime = true
        XCTAssertTrue(CotypingEngineSelector.shouldUseLocal(
            settings: s, modelURL: modelURL, isAppleSilicon: true))
    }

    func testFallsBackWhenFlagOff() {
        var s = AppSettings(); s.cotypingInProcessRuntime = false
        XCTAssertFalse(CotypingEngineSelector.shouldUseLocal(
            settings: s, modelURL: modelURL, isAppleSilicon: true))
    }

    func testFallsBackOnIntel() {
        var s = AppSettings(); s.cotypingInProcessRuntime = true
        XCTAssertFalse(CotypingEngineSelector.shouldUseLocal(
            settings: s, modelURL: modelURL, isAppleSilicon: false))
    }

    func testFallsBackWhenModelMissing() {
        var s = AppSettings(); s.cotypingInProcessRuntime = true
        XCTAssertFalse(CotypingEngineSelector.shouldUseLocal(
            settings: s, modelURL: nil, isAppleSilicon: true))
    }

    func testServerRouteFreesOnDeviceRoutesOnceAndUsesServerTiming() throws {
        var settings = AppSettings()
        settings.cotypingInProcessRuntime = false
        settings.cotypingBackend = .server
        let http = RecordingHTTPEngine()
        let server = RecordingServerEngine()
        var builds = 0
        let selector = CotypingEngineSelector(
            http: http, server: server,
            makeLocal: { _ in builds += 1; return RecordingLocalEngine() },
            settings: { settings },
            storage: StorageManager(rootURL: FileManager.default.temporaryDirectory
                .appendingPathComponent("lokalbot-selector-\(UUID().uuidString)", isDirectory: true)),
            verifyModel: { _, _ in nil })
        let request = makeMinimalRequestExpectingNoServer()

        XCTAssertEqual(selector.debounceProfile, .modelServer)
        XCTAssertEqual(try awaitGenerate(selector, request).text, RecordingServerEngine.sentinel)
        XCTAssertEqual(try awaitGenerate(selector, request).text, RecordingServerEngine.sentinel)
        XCTAssertEqual(server.generateCalls, 2)
        XCTAssertEqual(http.generateCalls, 0)
        XCTAssertEqual(http.unloadCalls, 1, "the autocomplete llama-server stops once per switch, not per keystroke")

        settings.cotypingBackend = .onDevice
        XCTAssertEqual(try awaitGenerate(selector, request).text, RecordingHTTPEngine.sentinel)
        settings.cotypingBackend = .thinkServer
        XCTAssertEqual(try awaitGenerate(selector, request).text, RecordingServerEngine.sentinel)
        XCTAssertEqual(http.unloadCalls, 2, "switching back to a server frees the on-device route again")
        XCTAssertEqual(builds, 0)

        awaitUnload(selector)
        XCTAssertEqual(server.unloadCalls, 1)
    }

    func testRouteAwayDropsCacheAndRebuildOnReenable() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        var flagOn = true
        var events: [String] = []
        let http = RecordingHTTPEngine()
        http.onGenerate = { events.append("http") }
        let counter = BuildCounter()
        var locals: [RecordingLocalEngine] = []
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in
                counter.bump()
                let engine = RecordingLocalEngine()
                engine.delayUnload = true
                engine.onUnload = { events.append("local-unload") }
                locals.append(engine)
                return engine
            },
            settings: {
                var s = env.settings
                s.cotypingInProcessRuntime = flagOn
                return s
            },
            storage: env.storage)

        let r1 = makeMinimalRequestExpectingNoServer()
        _ = try? awaitGenerate(selector, r1)
        XCTAssertEqual(counter.value, 1, "flag ON should build the local engine once")
        XCTAssertEqual(selector.debounceProfile, .inProcess)

        flagOn = false
        events.removeAll()
        let httpBefore = http.generateCalls
        _ = try? awaitGenerate(selector, r1)
        XCTAssertEqual(http.generateCalls, httpBefore + 1, "flag OFF should route to HTTP")
        XCTAssertEqual(counter.value, 1, "flag OFF must not build a new local engine")
        XCTAssertEqual(locals[0].unloadCalls, 1,
                       "routing away must explicitly unload the local model")
        XCTAssertEqual(events, ["local-unload", "http"],
                       "the old local model must finish unloading before HTTP starts")
        XCTAssertEqual(selector.debounceProfile, .modelServer)

        flagOn = true
        _ = try? awaitGenerate(selector, r1)
        XCTAssertEqual(counter.value, 2,
                       "re-enabling after route-away must rebuild a fresh local engine")
        XCTAssertEqual(selector.debounceProfile, .inProcess)
    }

    func testConcurrentRouteAwayCoalescesLocalUnloadBeforeHTTP() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        var flagOn = true
        var events: [String] = []
        let http = RecordingHTTPEngine()
        http.onGenerate = { events.append("http") }
        let local = RecordingLocalEngine()
        local.delayUnload = true
        local.onUnload = { events.append("local-unload") }
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in local },
            settings: {
                var settings = env.settings
                settings.cotypingInProcessRuntime = flagOn
                return settings
            },
            storage: env.storage)
        let request = makeMinimalRequestExpectingNoServer()
        _ = try awaitGenerate(selector, request)

        flagOn = false
        events.removeAll()
        let completions = expectation(description: "route-away completions")
        completions.expectedFulfillmentCount = 2
        Task { @MainActor in
            _ = try? await selector.generate(request)
            completions.fulfill()
        }
        Task { @MainActor in
            _ = try? await selector.generate(request)
            completions.fulfill()
        }
        wait(for: [completions], timeout: 5)

        XCTAssertEqual(local.unloadCalls, 1,
                       "re-entrant route changes must share one local teardown")
        XCTAssertEqual(events, ["local-unload", "http"],
                       "HTTP must not start until the shared local unload finishes")
        XCTAssertEqual(selector.debounceProfile, .modelServer)
    }

    func testModelChangeUnloadsOldLocalBeforeBuildingReplacement() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        let first = ModelCatalog.Entry(
            id: "first", displayName: "First", fileName: "first.gguf",
            url: "", sizeGB: 0, blurb: "", disablesThinking: false)
        let second = ModelCatalog.Entry(
            id: "second", displayName: "Second", fileName: "second.gguf",
            url: "", sizeGB: 0, blurb: "", disablesThinking: false)
        var selectedID = first.id
        var currentSettings: AppSettings {
            var settings = AppSettings()
            settings.cotypingInProcessRuntime = true
            settings.unifiedInferenceEnabled = false
            settings.customBuiltInModels = [first, second]
            settings.cotypingBuiltInModelID = selectedID
            return settings
        }

        var events: [String] = []
        let http = RecordingHTTPEngine()
        http.onUnload = { events.append("http-unload") }
        var locals: [RecordingLocalEngine] = []
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { path in
                let engine = RecordingLocalEngine()
                engine.onGenerate = { events.append("generate:\(path)") }
                engine.onUnload = { events.append("local-unload") }
                locals.append(engine)
                return engine
            },
            settings: { currentSettings },
            storage: env.storage,
            verifyModel: { entry, _ in URL(fileURLWithPath: "/models/\(entry.fileName)") })

        let request = makeMinimalRequestExpectingNoServer()
        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 1)

        events.removeAll()
        selectedID = second.id
        _ = try awaitGenerate(selector, request)

        XCTAssertEqual(locals.count, 2)
        XCTAssertEqual(locals[0].unloadCalls, 1,
                       "the old model must not remain resident after replacement")
        XCTAssertEqual(events, [
            "local-unload",
            "http-unload",
            "generate:/models/second.gguf",
        ])
    }

    func testLocalRuntimeErrorRoutesToHTTPFallback() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        let http = RecordingHTTPEngine()
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in ThrowingLocalEngine(error: .decodeFailed) },
            settings: { env.settings },
            storage: env.storage)

        let result = try awaitGenerate(selector, makeMinimalRequestExpectingNoServer())
        XCTAssertEqual(http.generateCalls, 1,
                       "a thrown LlamaRuntimeError must route the completion to HTTP")
        XCTAssertEqual(result.text, RecordingHTTPEngine.sentinel,
                       "the returned result must be the HTTP engine's output")
        XCTAssertEqual(selector.debounceProfile, .modelServer,
                       "a local failure must immediately restore server debounce")
    }

    func testLocalFailureFreesModelAndCoolsDownBeforeRetry() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        var clock = Date(timeIntervalSinceReferenceDate: 1_000_000)
        var events: [String] = []
        let http = RecordingHTTPEngine()
        http.onGenerate = { events.append("http") }
        var locals: [ThrowingLocalEngine] = []
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in
                let engine = ThrowingLocalEngine(error: .decodeFailed)
                engine.onUnload = { events.append("unload") }
                locals.append(engine)
                return engine
            },
            settings: { env.settings },
            storage: env.storage,
            now: { clock })

        let request = makeMinimalRequestExpectingNoServer()

        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 1)
        XCTAssertEqual(http.generateCalls, 1, "the failed completion must land on HTTP")
        XCTAssertEqual(locals[0].unloadCalls, 1,
                       "a local failure must unload the in-process weights, not keep them resident")
        XCTAssertEqual(events, ["unload", "http"],
                       "the local weights must be freed before the HTTP fallback starts")

        clock += CotypingEngineSelector.localRetryCooldown - 1
        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 1, "no rebuild while the failure cooldown is active")
        XCTAssertEqual(http.generateCalls, 2)

        clock += 2
        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 2, "cooldown expiry must rebuild and retry the local engine")
        XCTAssertEqual(http.generateCalls, 3, "the retried engine failed again, so HTTP serves it")
    }

    func testExplicitUnloadAwaitsLocalEngineAndRebuilds() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        let http = RecordingHTTPEngine()
        var locals: [RecordingLocalEngine] = []
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in
                let engine = RecordingLocalEngine()
                locals.append(engine)
                return engine
            },
            settings: { env.settings },
            storage: env.storage)

        let request = makeMinimalRequestExpectingNoServer()
        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 1, "first eligible completion should build one local engine")

        awaitUnload(selector)
        XCTAssertEqual(locals[0].unloadCalls, 1, "explicit unload must await the local engine unload")
        XCTAssertEqual(http.unloadCalls, 2,
                       "explicit unload must also stop the dedicated HTTP runtime")
        XCTAssertEqual(selector.debounceProfile, .modelServer)

        _ = try awaitGenerate(selector, request)
        XCTAssertEqual(locals.count, 2, "next eligible completion should rebuild after explicit unload")
    }

    func testExplicitUnloadInvalidatesSuspendedLocalResolution() throws {
        try XCTSkipUnless(CotypingEngineSelector.isAppleSilicon,
                          "Selector routes to local only on Apple Silicon.")
        let env = try GGUFFixture()
        defer { env.tearDown() }

        let verificationEntered = expectation(description: "verification suspended")
        verificationEntered.expectedFulfillmentCount = 2
        let verifier = SuspendedModelVerifier {
            verificationEntered.fulfill()
        }
        let http = RecordingHTTPEngine()
        var locals: [RecordingLocalEngine] = []
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in
                let engine = RecordingLocalEngine()
                locals.append(engine)
                return engine
            },
            settings: { env.settings },
            storage: env.storage,
            verifyModel: { _, _ in await verifier.verify() })

        let request = makeMinimalRequestExpectingNoServer()
        let generateFinished = expectation(description: "generate cancelled")
        let prewarmFinished = expectation(description: "prewarm abandoned")
        var generateError: Error?
        Task { @MainActor in
            do {
                _ = try await selector.generate(request)
            } catch {
                generateError = error
            }
            generateFinished.fulfill()
        }
        Task { @MainActor in
            await selector.prewarm()
            prewarmFinished.fulfill()
        }

        wait(for: [verificationEntered], timeout: 5)
        awaitUnload(selector)
        verifier.resumeAll(with: URL(fileURLWithPath: "/models/suspended.gguf"))
        wait(for: [generateFinished, prewarmFinished], timeout: 5)

        XCTAssertTrue(generateError is CancellationError,
                      "the stale generation should terminate instead of falling through to HTTP")
        XCTAssertTrue(locals.isEmpty,
                      "a suspended lookup must not install local after explicit unload")
        XCTAssertEqual(http.generateCalls, 0,
                       "invalidated work must not restart the HTTP runtime after unload either")
        XCTAssertEqual(http.unloadCalls, 1)
        XCTAssertEqual(selector.debounceProfile, .modelServer)
    }

    func testExplicitUnloadStopsHTTPRuntimeWithoutLocalEngine() {
        var settings = AppSettings()
        settings.cotypingInProcessRuntime = false
        let http = RecordingHTTPEngine()
        let selector = CotypingEngineSelector(
            http: http,
            makeLocal: { _ in XCTFail("local engine should not be built"); return RecordingLocalEngine() },
            settings: { settings },
            storage: StorageManager())

        awaitUnload(selector)

        XCTAssertEqual(http.unloadCalls, 1,
                       "disable must stop HTTP even when no local engine was cached")
    }

    func testHTTPEngineUnloadAwaitsRuntimeStopHook() {
        var stopped = false
        let engine = CotypingEngine(
            makeEngine: { throw TextEngineError.unavailable("not used") },
            stopRuntime: {
                try? await Task.sleep(for: .milliseconds(25))
                stopped = true
            })

        awaitUnload(engine)

        XCTAssertTrue(stopped, "HTTP engine unload must await its dedicated server stop")
    }

    func testPlainCompletingEngineDefaultsToModelServerDebounce() {
        XCTAssertEqual(RecordingHTTPEngine().debounceProfile, .modelServer)
    }

    private struct GGUFFixture {
        let storage: StorageManager
        let settings: AppSettings
        private let tempRoot: URL

        init() throws {
            tempRoot = FileManager.default.temporaryDirectory
                .appendingPathComponent("lokalbot-selector-\(UUID().uuidString)", isDirectory: true)
            let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
            try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)

            let fileName = "selector-fixture.gguf"
            let modelFile = modelsDir.appendingPathComponent(fileName)
            try Data("GGUF".utf8).write(to: modelFile)

            storage = StorageManager(rootURL: tempRoot)

            let custom = ModelCatalog.Entry(
                id: "selector-fixture", displayName: "Selector Fixture",
                fileName: fileName, url: "", sizeGB: 0, blurb: "", disablesThinking: false)
            var s = AppSettings()
            s.cotypingInProcessRuntime = true
            s.unifiedInferenceEnabled = false
            s.customBuiltInModels = [custom]
            s.cotypingBuiltInModelID = custom.id
            settings = s
        }

        func tearDown() {
            try? FileManager.default.removeItem(at: tempRoot)
        }
    }

    private func makeMinimalRequestExpectingNoServer() -> CotypingRequest {
        let field = CotypingField(
            appName: "Mail", bundleID: "com.apple.mail", processID: 0, role: "AXTextArea",
            precedingText: "Hi Sarah,\nThanks for sending this over. I wanted to follow",
            trailingText: "", selectionLength: 0, caretRect: .zero, isSecure: false,
            caretIsExact: true, windowTitle: "Re: Q3", fieldPlaceholder: nil)
        return CotypingRequestBuilder.build(
            field: field, config: .standard,
            personalization: .none, generation: 1, learnedExamples: [])!
    }

    private func awaitGenerate(
        _ selector: CotypingEngineSelector, _ request: CotypingRequest
    ) throws -> CotypingNormalizationResult {
        let exp = expectation(description: "generate")
        var captured: Result<CotypingNormalizationResult, Error>!
        Task { @MainActor in
            do { captured = .success(try await selector.generate(request)) } catch { captured = .failure(error) }
            exp.fulfill()
        }
        wait(for: [exp], timeout: 5)
        return try captured.get()
    }

    private func awaitUnload(_ engine: CotypingCompleting) {
        let exp = expectation(description: "unload")
        Task { @MainActor in
            await engine.unload()
            exp.fulfill()
        }
        wait(for: [exp], timeout: 5)
    }
}

private final class BuildCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    func bump() { lock.lock(); count += 1; lock.unlock() }
    var value: Int { lock.lock(); defer { lock.unlock() }; return count }
}

@MainActor
private final class SuspendedModelVerifier {
    private let onSuspend: () -> Void
    private var continuations: [CheckedContinuation<URL?, Never>] = []

    init(onSuspend: @escaping () -> Void) {
        self.onSuspend = onSuspend
    }

    func verify() async -> URL? {
        await withCheckedContinuation { continuation in
            continuations.append(continuation)
            onSuspend()
        }
    }

    func resumeAll(with url: URL?) {
        let suspended = continuations
        continuations.removeAll()
        suspended.forEach { $0.resume(returning: url) }
    }
}

@MainActor
private final class RecordingServerEngine: CotypingCompleting {
    static let sentinel = "SERVER"
    private(set) var generateCalls = 0
    private(set) var unloadCalls = 0
    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        generateCalls += 1
        return CotypingNormalizationResult(text: Self.sentinel, suppression: nil)
    }
    func unload() async { unloadCalls += 1 }
}

@MainActor
private final class RecordingHTTPEngine: CotypingCompleting {
    static let sentinel = "HTTP-FALLBACK"
    private(set) var prewarmCalls = 0
    func prewarm() async throws { prewarmCalls += 1 }
    private(set) var generateCalls = 0
    private(set) var unloadCalls = 0
    var onGenerate: (() -> Void)?
    var onUnload: (() -> Void)?
    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        generateCalls += 1
        onGenerate?()
        return CotypingNormalizationResult(text: Self.sentinel, suppression: nil)
    }
    func unload() async {
        unloadCalls += 1
        onUnload?()
    }
}

@MainActor
private final class RecordingLocalEngine: CotypingCompleting {
    private(set) var generateCalls = 0
    private(set) var unloadCalls = 0
    var delayUnload = false
    var onGenerate: (() -> Void)?
    var onUnload: (() -> Void)?

    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        generateCalls += 1
        onGenerate?()
        return CotypingNormalizationResult(text: "LOCAL", suppression: nil)
    }

    func unload() async {
        if delayUnload {
            try? await Task.sleep(for: .milliseconds(25))
        }
        unloadCalls += 1
        onUnload?()
    }
}

@MainActor
private final class ThrowingLocalEngine: CotypingCompleting {
    let error: LlamaRuntimeError
    private(set) var unloadCalls = 0
    var onUnload: (() -> Void)?
    init(error: LlamaRuntimeError) { self.error = error }
    func generate(_ request: CotypingRequest) async throws -> CotypingNormalizationResult {
        throw error
    }
    func unload() async {
        unloadCalls += 1
        onUnload?()
    }
}
