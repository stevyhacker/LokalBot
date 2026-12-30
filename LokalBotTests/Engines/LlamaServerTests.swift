import XCTest
@testable import LokalBot

final class LlamaServerTests: XCTestCase {

    func testBundledUnifiedAutocompletePrewarmsAndStreamsWithTheLocalModel() async throws {
        guard let path = ProcessInfo.processInfo.environment["LOKALBOT_COTYPING_TEST_MODEL"] else {
            throw XCTSkip("Set LOKALBOT_COTYPING_TEST_MODEL to a local autocomplete model for the bundled runtime replay.")
        }
        let model = URL(fileURLWithPath: path)
        let port = try XCTUnwrap((52_000...58_000).first { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
        let server = LlamaServer(port: port, contextTokens: 4_096, extraArgs: ["--parallel", "1"],
                                 role: .cotyping, unifiedSettingLoader: { AppSettings().unifiedInferenceEnabled })
        defer { Task { await server.stop() } }
        let broker = InferenceBroker(hooks: [.cotypingServer: .init(
            ensure: { try await server.ensureRunning(modelAt: $0) },
            stop: { await server.stop() })])
        let engine = LeasedTextEngine(
            base: OpenAICompatibleEngine(baseURL: server.baseURL, model: model.lastPathComponent,
                                         apiKeyProvider: { await server.authenticationToken() },
                                         chatDialect: .llamaServer, localServer: server),
            broker: broker, role: .cotypingServer, modelURL: model, priority: .interactive, purpose: "cotyping")
        let request = CompletionRequest(
            prompt: "Hi Mira,\nThank you for sending me the notes from our meeting. I will send the checklist on",
            maxTokens: 8, temperature: 0, topP: 1, topK: 20, minP: 0, repeatPenalty: 1, seed: 7,
            stop: ["\n", "."], requiredPrefix: " Thu")
        try await engine.prewarmAutocomplete(request)
        let launchedUnified = await server.usesUnifiedRuntime
        XCTAssertTrue(launchedUnified)
        let warmed = await server.warmAutocomplete()
        XCTAssertTrue(warmed)
        let text = try await engine.completeStreaming(request) { _ in }
        XCTAssertTrue(text.hasPrefix(" Thu"), text)
        try await engine.prewarmAutocomplete(nil)
        let repeated = try await engine.complete(request)
        XCTAssertEqual(text, repeated)
        var boundary = request
        boundary.requiredPrefix = " "
        boundary.prompt = "Monday, Tuesday, Wednesday,"
        boundary.checkFirstWord = true
        let nextWord = try await engine.completeStreaming(boundary) { _ in }
        XCTAssertTrue(nextWord.lowercased().hasPrefix(" thursday"), nextWord)
        let stillUnified = await server.usesUnifiedRuntime
        XCTAssertTrue(stillUnified)
        await server.stop()
    }

    func testOutputTailSaysWhyAStartFailed() {
        let tail = LlamaServerOutputTail()
        tail.append(Data("0.00.077.101 I llama_model_loader: loaded meta data\n0.00.077.284 E gguf_init_from_reader: failed ".utf8))
        tail.append(Data("to read header\n0.00.077.456 E llama_model_load_from_file_impl: failed to load model\n".utf8))
        tail.append(Data("0.00.077.732 E srv  llama_server: exiting due to model loading error".utf8))
        tail.finish()

        XCTAssertTrue(tail.isFinished)
        XCTAssertEqual(tail.lines.count, 4)
        XCTAssertEqual(tail.lines.last, "srv  llama_server: exiting due to model loading error")
        XCTAssertEqual(tail.reason, "gguf_init_from_reader: failed to read header")
    }

    func testOutputTailKeepsOnlyCrashLinesOnceServing() {
        let tail = LlamaServerOutputTail()
        tail.serverIsReady()
        tail.append(Data("""
            srv  log_server_r: request: POST /v1/chat/completions 127.0.0.1 200
            srv  send_error: error: [json.exception.parse_error.101] parse error; last read: '"Notes from the board meeting abort
            ggml_metal_graph_compute: command buffer 0 failed with status 5
            error: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory)

            """.utf8))

        XCTAssertEqual(tail.lines, [
            "ggml_metal_graph_compute: command buffer 0 failed with status 5",
            "error: Insufficient Memory (00000008:kIOGPUCommandBufferCallbackErrorOutOfMemory)",
        ])
    }

    func testOutputTailIsBounded() {
        let tail = LlamaServerOutputTail()
        tail.append(Data((1...20).map { "line \($0)\n" }.joined().utf8))
        tail.append(Data((String(repeating: "x", count: 1_000) + "\n").utf8))

        XCTAssertEqual(tail.lines.count, LlamaServerOutputTail.maximumLines)
        XCTAssertEqual(tail.lines.first, "line 10")
        XCTAssertEqual(tail.lines.last?.count, LlamaServerOutputTail.maximumLineCharacters)
    }

    func testSharedServersAreLoopbackOnlyAndOnDistinctPorts() {
        let servers: [(LlamaServer, LlamaServerRole)] = [
            (.shared, .main), (.embedder, .embedder), (.cotyping, .cotyping),
        ]
        for (server, role) in servers {
            XCTAssertEqual(server.role, role)
            XCTAssertEqual(server.port, role.port)
            XCTAssertEqual(server.baseURL.host, "127.0.0.1")
            XCTAssertEqual(server.baseURL.port, role.port)
        }
        XCTAssertEqual(Set(servers.map(\.0.port)).count, 3, "roles must not share a port")
    }

    func testServedModelNamesParsesBothLlamaServerShapes() throws {
        let payload = Data("""
        {"models":[{"name":"qwen.gguf","model":"/models/qwen.gguf"}],
         "data":[{"id":"lfm.gguf"},{"id":""}]}
        """.utf8)

        let names = LlamaServer.servedModelNames(from: payload)

        XCTAssertEqual(names, ["qwen.gguf", "/models/qwen.gguf", "lfm.gguf"])
    }

    func testServedModelNamesIsEmptyForMalformedPayload() {
        XCTAssertEqual(LlamaServer.servedModelNames(from: Data("not json".utf8)), [])
        XCTAssertEqual(LlamaServer.servedModelNames(from: Data("{}".utf8)), [])
    }

    func testModelMatchKeyUsesFileName() {
        let url = URL(fileURLWithPath: "/tmp/models/qwen3.5-4b-q4.gguf")
        XCTAssertEqual(LlamaServer.modelMatchKey(for: url), "qwen3.5-4b-q4.gguf")
    }

    func testServingModelAcceptsFullPathAndFilenameButRejectsAnotherFile() throws {
        let model = URL(fileURLWithPath: "/models/granite.gguf")
        let payload = Data("""
        {"models":[{"name":"/models/granite.gguf","model":"/models/granite.gguf"}],
         "data":[{"id":"/models/granite.gguf"}]}
        """.utf8)
        XCTAssertTrue(LlamaServer.servesModel(at: model, names: LlamaServer.servedModelNames(from: payload)))
        XCTAssertTrue(LlamaServer.servesModel(at: model, names: ["granite.gguf"]))
        XCTAssertFalse(LlamaServer.servesModel(at: model, names: ["/other/granite.gguf"]))
        XCTAssertFalse(LlamaServer.servesModel(at: model, names: ["qwen.gguf"]))
        XCTAssertFalse(LlamaServer.servesModel(at: model, names: []))
    }

    func testServingModelAcceptsCatalogModelIDReportedByUnifiedDaemon() {
        let model = URL(fileURLWithPath: "/models/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        let payload = Data("""
        {"object":"list","data":[{"id":"qwen3.5-4b-lokalbot-v4","object":"model","n_ctx":32768}]}
        """.utf8)
        let names = LlamaServer.servedModelNames(from: payload)
        XCTAssertTrue(LlamaServer.servesModel(at: model, names: names))
        XCTAssertFalse(LlamaServer.servesModel(at: model, names: ["qwen3.5-4b"]))
    }

    func testAuthenticationTokenIsStableAndHighEntropy() async {
        let port = 59_871
        let tokenFile = AppDirectories.localServerSupport
            .appendingPathComponent("llama-server-\(port).auth-token")
        try? FileManager.default.removeItem(at: tokenFile)
        defer { try? FileManager.default.removeItem(at: tokenFile) }
        let server = LlamaServer(port: port, contextTokens: 512, extraArgs: [])

        let first = await server.authenticationToken()
        let second = await server.authenticationToken()

        XCTAssertEqual(first, second, "token must be stable across reads")
        XCTAssertGreaterThanOrEqual(first.count, 32)
        XCTAssertFalse(first.contains("-"))
    }

    func testLocalGraniteRegionReplayKeepsOneProcess() async throws {
        struct Manifest: Decodable {
            struct Window: Decodable { var start: Double; var end: Double }
            var model: String
            var projector: String
            var audio: String
            var output: String
            var port: Int
            var windows: [Window]
        }
        guard let path = ProcessInfo.processInfo.environment["LOKALBOT_GRANITE_REPLAY_MANIFEST"] else {
            throw XCTSkip("Set LOKALBOT_GRANITE_REPLAY_MANIFEST for a private local runtime replay.")
        }
        let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: URL(fileURLWithPath: path)))
        guard (49_152...65_535).contains(manifest.port), LlamaServer.listeningPIDs(onPort: manifest.port).isEmpty,
              LocalLlamaServerAuthentication.readMarker(port: manifest.port) == nil else {
            throw XCTSkip("Replay needs an unused private port without a PID marker.")
        }
        let model = URL(fileURLWithPath: manifest.model)
        let folder = URL(fileURLWithPath: manifest.output, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let server = LlamaServer(port: manifest.port, contextTokens: 4_096,
            extraArgs: ["--mmproj", manifest.projector, "--parallel", "1", "--cache-ram", "256"])
        addTeardownBlock {
            await server.stop()
            try? FileManager.default.removeItem(at: AppDirectories.applicationSupport
                .appendingPathComponent("llama-server-\(manifest.port).auth-token"))
        }
        let started = ProcessInfo.processInfo.systemUptime
        try await server.ensureRunning(modelAt: model)
        let startupSeconds = ProcessInfo.processInfo.systemUptime - started
        let initialPID = try XCTUnwrap(LocalLlamaServerAuthentication.readMarker(port: manifest.port)?.pid)
        let token = await server.authenticationToken()
        let reader = try SpanAudioReader(url: URL(fileURLWithPath: manifest.audio))
        var rows: [[String: Any]] = []
        for (index, window) in manifest.windows.prefix(20).enumerated() {
            let wav = folder.appendingPathComponent("region-\(index).wav")
            try OnnxTranscriptionEngine.writeWav(reader.samples(from: window.start, to: window.end), to: wav)
            let checking = ProcessInfo.processInfo.systemUptime
            try await server.ensureRunning(modelAt: model)
            let reuseSeconds = ProcessInfo.processInfo.systemUptime - checking
            XCTAssertEqual(LocalLlamaServerAuthentication.readMarker(port: manifest.port)?.pid, initialPID)
            let spans = try await SpeechActivity.shared.spans(in: wav, maxSegmentSeconds: 30)
            let decoding = ProcessInfo.processInfo.systemUptime
            let segments = try await SpanTranscription.segments(in: wav, spans: spans) { samples, part in
                let input = folder.appendingPathComponent("input-\(index)-\(part).wav")
                try OnnxTranscriptionEngine.writeWav(samples, to: input)
                let request = try GraniteSpeechEngine.makeTranscriptionRequest(serverBaseURL: server.baseURL,
                    authenticationToken: token, boundary: UUID().uuidString, wav: input, language: "en",
                    modelFileName: model.lastPathComponent)
                let (data, response) = try await URLSession.shared.data(for: request)
                XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
                let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
                return try XCTUnwrap(payload["text"] as? String)
            }
            rows.append(["index": index, "start": window.start, "end": window.end, "pid": initialPID,
                         "reuseSeconds": reuseSeconds, "decodeSeconds": ProcessInfo.processInfo.systemUptime - decoding,
                         "speechSpans": spans.count, "text": segments.map(\.text).joined(separator: " ")])
        }
        XCTAssertFalse(rows.isEmpty)
        let changedContext = LlamaServer(port: manifest.port, contextTokens: 8_192,
            extraArgs: ["--mmproj", manifest.projector, "--parallel", "1", "--cache-ram", "256"])
        addTeardownBlock { await changedContext.stop() }
        try await changedContext.ensureRunning(modelAt: model)
        let changedPID = try XCTUnwrap(LocalLlamaServerAuthentication.readMarker(port: manifest.port)?.pid)
        XCTAssertNotEqual(changedPID, initialPID, "configuration changes must still replace the runtime")
        let report: [String: Any] = ["startupSeconds": startupSeconds, "regions": rows,
                                     "changedContextPID": changedPID]
        try JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys])
            .write(to: folder.appendingPathComponent("replay.json"), options: .atomic)
    }

    func testMainRuntimeConfigurationScalesDownForLowRAM() {
        let gib: UInt64 = 1_073_741_824
        let low = LlamaServer.mainRuntimeConfiguration(physicalMemoryBytes: 8 * gib)
        let standard = LlamaServer.mainRuntimeConfiguration(physicalMemoryBytes: 16 * gib)
        XCTAssertEqual(low.contextTokens, 16_384)
        XCTAssertTrue(low.extraArgs.contains("512"))
        XCTAssertTrue(low.extraArgs.contains("--cache-type-k"))
        XCTAssertTrue(low.extraArgs.contains("--cache-type-v"))
        XCTAssertTrue(low.extraArgs.contains("--flash-attn"))
        XCTAssertLessThan(low.runtimeAllowanceBytes, standard.runtimeAllowanceBytes)
        XCTAssertEqual(standard.contextTokens, MainLLMRuntimePolicy.contextTokens)
    }

    func testModelExtraArgumentsEnableSpeculationAndMoECacheSelectively() {
        let gib: UInt64 = 1_073_741_824
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen3.5-4b-lokalbot-v4",
                physicalMemoryBytes: 16 * gib),
            [])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen3.5-4b",
                physicalMemoryBytes: 32 * gib),
            [])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "gemma4-12b",
                physicalMemoryBytes: 24 * gib),
            [])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen4-35b-a3b",
                physicalMemoryBytes: 32 * gib),
            ["--spec-type", "ngram-mod"])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen4-35b-a3b",
                physicalMemoryBytes: 24 * gib),
            ["--spec-type", "ngram-mod", "--cpu-moe", "--moe-cache-mib", "12800"])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen4-35b-a3b",
                physicalMemoryBytes: 16 * gib),
            ["--spec-type", "ngram-mod", "--cpu-moe", "--moe-cache-mib", "7168"])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "inkling-2-mini",
                physicalMemoryBytes: 32 * gib),
            ["--spec-type", "ngram-mod"])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "inkling-2-mini",
                physicalMemoryBytes: 16 * gib),
            ["--spec-type", "ngram-mod", "--cpu-moe", "--moe-cache-mib", "7680"])
        let qwen4URL = URL(fileURLWithPath: "/models/Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf")
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelURL: qwen4URL,
                physicalMemoryBytes: 24 * gib),
            ["--spec-type", "ngram-mod", "--cpu-moe", "--moe-cache-mib", "12800"])

        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen3.5-2b-lokalbot-v4",
                physicalMemoryBytes: 16 * gib),
            [])

        let dflashDraft = URL(fileURLWithPath: "/models/dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        let glimmerURL = URL(fileURLWithPath: "/models/Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "muse-glimmer-1.5-30b",
                draftModelURL: dflashDraft,
                physicalMemoryBytes: 32 * gib),
            [
                "--model-draft", dflashDraft.path,
                "--spec-type", "draft-dflash2",
                "--spec-draft-n-max", "15",
                "-ngld", "999",
            ])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelURL: glimmerURL,
                draftModelURL: dflashDraft,
                physicalMemoryBytes: 32 * gib),
            [
                "--model-draft", dflashDraft.path,
                "--spec-type", "draft-dflash2",
                "--spec-draft-n-max", "15",
                "-ngld", "999",
            ])

        let mtpDraft = URL(fileURLWithPath: "/models/mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        let qwen35V4URL = URL(fileURLWithPath: "/models/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelID: "qwen3.5-4b-lokalbot-v4",
                draftModelURL: mtpDraft,
                physicalMemoryBytes: 16 * gib),
            [
                "--model-draft", mtpDraft.path,
                "--spec-type", "draft-mtp",
                "--spec-draft-n-max", "3",
                "-ngld", "999",
            ])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelURL: qwen35V4URL,
                draftModelURL: mtpDraft,
                physicalMemoryBytes: 16 * gib),
            [
                "--model-draft", mtpDraft.path,
                "--spec-type", "draft-mtp",
                "--spec-draft-n-max", "3",
                "-ngld", "999",
            ])
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(
                forModelURL: qwen35V4URL,
                draftModelURL: nil,
                physicalMemoryBytes: 16 * gib),
            [])
    }

    func testServerArgumentsPassAPIKeyFileAndKeepSecretOffArgv() {
        let modelURL = URL(fileURLWithPath: "/models/qwen.gguf")
        let tokenFile = URL(fileURLWithPath: "/tmp/llama-server-17872.auth-token")
        let args = LlamaServer.serverArguments(
            modelURL: modelURL,
            port: 17_872,
            contextTokens: 32_768,
            apiKeyFileURL: tokenFile,
            extraArgs: ["--parallel", "2"])

        XCTAssertFalse(args.contains("--api-key"))
        guard let flagIndex = args.firstIndex(of: "--api-key-file") else {
            return XCTFail("expected --api-key-file in server arguments")
        }
        XCTAssertEqual(args[flagIndex + 1], tokenFile.path)
    }

    func testRestartKeepsTheSessionTokenUsesAPerLaunchKeyFileAndReadsUnifiedSettingOncePerLaunch() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("llama-server-lifecycle-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let port = try (52_000...58_000).first(where: { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
            ?? { throw XCTSkip("No free loopback port available") }()
        let logFile = tempDir.appendingPathComponent("launches.jsonl")
        let modelURL = tempDir.appendingPathComponent("fake.gguf")
        try Data("gguf".utf8).write(to: modelURL)
        let scriptURL = tempDir.appendingPathComponent("llama-server")
        let script = """
        #!/usr/bin/env python3
        import http.server, json, os, signal, sys

        signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
        args = sys.argv[1:]
        port = int(args[args.index("--port") + 1])
        model = args[args.index("-m") + 1]
        key_file = args[args.index("--api-key-file") + 1]
        mode = os.stat(key_file).st_mode & 0o777
        with open(key_file, "r", encoding="utf-8") as fh:
            token = fh.read().strip()
        with open(\(String(reflecting: logFile.path)), "a", encoding="utf-8") as out:
            out.write(json.dumps({"argv": args, "mode": mode, "token": token}) + "\\n")

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format, *args):
                pass
            def _authorized(self):
                return self.headers.get("Authorization") == f"Bearer {token}"
            def do_GET(self):
                if not self._authorized():
                    self.send_response(401)
                    self.end_headers()
                    return
                if self.path == "/health":
                    body = b'{"status":"ok"}'
                elif self.path == "/v1/models":
                    body = json.dumps({"data": [{"id": model}]}).encode("utf-8")
                else:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            def do_POST(self):
                if not self._authorized():
                    self.send_response(401)
                    self.end_headers()
                    return
                length = int(self.headers.get("Content-Length", "0"))
                _ = self.rfile.read(length)
                body = json.dumps({"choices": [{"message": {"content": token}}]}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        class Server(http.server.ThreadingHTTPServer):
            allow_reuse_address = True

        Server(("127.0.0.1", port), Handler).serve_forever()
        """
        try Data(script.utf8).write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let supportDirectory = AppDirectories.localServerSupport
        let markerFile = LocalLlamaServerAuthentication.markerURL(port: port)
        let lockFile = markerFile.appendingPathExtension("owner-lock")
        let staleToken = String(repeating: "f", count: 64)
        let legacyTokenFile = supportDirectory.appendingPathComponent("llama-server-\(port).auth-token")
        let exited = Process()
        exited.executableURL = URL(fileURLWithPath: "/usr/bin/true")
        try exited.run()
        exited.waitUntilExit()
        let deadOwnerTokenFile = supportDirectory.appendingPathComponent(
            LlamaServer.authenticationTokenFileName(
                port: port, ownerPID: exited.processIdentifier, launchID: UUID()))
        for leftover in [legacyTokenFile, deadOwnerTokenFile] {
            try PrivateFileWriter.writeAtomically(Data((staleToken + "\n").utf8), to: leftover)
        }
        func tokenFiles() throws -> [String] {
            try FileManager.default.contentsOfDirectory(atPath: supportDirectory.path).filter {
                LlamaServer.authenticationTokenFileOwner(fileName: $0, port: port) != nil
                    || $0 == legacyTokenFile.lastPathComponent
            }
        }
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: supportDirectory.path)

        final class Counter: @unchecked Sendable {
            private let lock = NSLock()
            private var value = 0
            func increment() -> Int {
                lock.lock()
                defer { lock.unlock() }
                value += 1
                return value
            }
            var count: Int {
                lock.lock()
                defer { lock.unlock() }
                return value
            }
        }
        let settingReads = Counter()
        let server = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            unifiedSettingLoader: {
                _ = settingReads.increment()
                return false
            },
            binaryProvider: { scriptURL },
            processPathResolver: { _ in scriptURL.path })
        defer {
            Task { await server.stop() }
            try? FileManager.default.removeItem(at: legacyTokenFile)
            try? FileManager.default.removeItem(at: deadOwnerTokenFile)
            try? FileManager.default.removeItem(at: markerFile)
            try? FileManager.default.removeItem(at: lockFile)
        }

        let engine = OpenAICompatibleEngine(
            baseURL: server.baseURL,
            model: "fake",
            apiKey: nil,
            apiKeyProvider: { await server.authenticationToken() },
            chatDialect: .llamaServer)

        try await server.ensureRunning(modelAt: modelURL)
        let firstToken = await server.authenticationToken()
        XCTAssertNotEqual(firstToken, staleToken)
        XCTAssertEqual(try tokenFiles(), [])
        let markerAttrs = try FileManager.default.attributesOfItem(atPath: markerFile.path)
        XCTAssertEqual((markerAttrs[.posixPermissions] as? NSNumber)?.intValue ?? 0, 0o600)
        let directoryAttrs = try FileManager.default.attributesOfItem(atPath: supportDirectory.path)
        XCTAssertEqual((directoryAttrs[.posixPermissions] as? NSNumber)?.intValue ?? 0, 0o700)

        let sessionCapturedEngine = OpenAICompatibleEngine(
            baseURL: server.baseURL,
            model: "fake",
            apiKey: firstToken,
            chatDialect: .llamaServer)

        for _ in 0..<3 {
            try await server.ensureRunning(modelAt: modelURL)
        }
        XCTAssertEqual(settingReads.count, 1)

        let firstReply = try await engine.generate(system: "s", prompt: "p", context: [])
        XCTAssertEqual(firstReply, firstToken)

        await server.stop()
        try await server.ensureRunning(modelAt: modelURL)
        let secondToken = await server.authenticationToken()
        XCTAssertEqual(secondToken, firstToken)
        XCTAssertEqual(settingReads.count, 2)
        XCTAssertEqual(try tokenFiles(), [])

        let secondReply = try await engine.generate(system: "s", prompt: "p", context: [])
        XCTAssertEqual(secondReply, firstToken)
        let replyAfterIdleRestart = try await sessionCapturedEngine.generate(
            system: "s", prompt: "p", context: [])
        XCTAssertEqual(replyAfterIdleRestart, firstToken)

        await server.stop()

        let nextProcessServer = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            unifiedSettingLoader: { false },
            binaryProvider: { scriptURL },
            processPathResolver: { _ in scriptURL.path })
        let nextProcessToken = await nextProcessServer.authenticationToken()
        XCTAssertNotEqual(nextProcessToken, firstToken)

        let lines = try String(contentsOf: logFile, encoding: .utf8)
            .split(separator: "\n")
            .map { try XCTUnwrap(JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any]) }
        XCTAssertEqual(lines.count, 2)
        var keyFiles: [String] = []
        for entry in lines {
            let argv = try XCTUnwrap(entry["argv"] as? [String])
            XCTAssertFalse(argv.contains("--api-key"))
            XCTAssertFalse(argv.contains(firstToken))
            let flagIndex = try XCTUnwrap(argv.firstIndex(of: "--api-key-file"))
            let keyFile = URL(fileURLWithPath: argv[flagIndex + 1])
            XCTAssertEqual(
                LlamaServer.authenticationTokenFileOwner(fileName: keyFile.lastPathComponent, port: port),
                getpid())
            keyFiles.append(keyFile.lastPathComponent)
            XCTAssertEqual(entry["mode"] as? Int, 0o600)
            XCTAssertEqual(entry["token"] as? String, firstToken)
        }
        XCTAssertEqual(Set(keyFiles).count, 2)

        let failedHelper = tempDir.appendingPathComponent("lokalbot-inferd")
        let attempts = tempDir.appendingPathComponent("attempts")
        try Data("#!/bin/sh\necho attempt >> \"$(dirname \"$0\")/attempts\"\nexit 1\n".utf8).write(to: failedHelper)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: failedHelper.path)
        try Data().write(to: tempDir.appendingPathComponent("libllama.dylib"))
        let fallback = LlamaServer(
            port: port, contextTokens: 512, extraArgs: [], role: .cotyping,
            environment: ["LOKALBOT_INFERD_PATH": failedHelper.path, "LOKALBOT_INFER_LEGACY": "0"],
            unifiedSettingLoader: { AppSettings().unifiedInferenceEnabled },
            binaryProvider: { scriptURL },
            processPathResolver: { _ in scriptURL.path })
        defer { Task { await fallback.stop() } }
        let originalToken = await fallback.authenticationToken()
        for _ in 0..<3 {
            try await fallback.ensureRunning(modelAt: modelURL)
        }
        let activeUnified = await fallback.usesUnifiedRuntime
        let fallbackToken = await fallback.authenticationToken()
        XCTAssertFalse(activeUnified)
        let legacy = fallback.usesLegacyTextRuntime
        XCTAssertTrue(legacy)
        XCTAssertEqual(try String(contentsOf: attempts, encoding: .utf8), "attempt\n")
        XCTAssertEqual(originalToken, fallbackToken)
        XCTAssertEqual(try tokenFiles(), [])
        await fallback.stop()
        try await fallback.ensureRunning(modelAt: modelURL)
        XCTAssertEqual(try String(contentsOf: attempts, encoding: .utf8), "attempt\n")
        await fallback.stop()
        let other = tempDir.appendingPathComponent("other.gguf")
        try Data("gguf".utf8).write(to: other)
        try await fallback.ensureRunning(modelAt: other)
        XCTAssertEqual(try String(contentsOf: attempts, encoding: .utf8), "attempt\nattempt\n")
        await fallback.resetRuntimePreference()
        XCTAssertFalse(fallback.usesLegacyTextRuntime)
        try await fallback.ensureRunning(modelAt: other)
        XCTAssertEqual(try String(contentsOf: attempts, encoding: .utf8), "attempt\nattempt\nattempt\n")
        await fallback.stop()
    }

    func testToolCallingSwitchesFromUnifiedToLlamaServerWithoutPenalizingCooldown() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("llama-server-toolcall-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let port = try (52_000...58_000).first(where: { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
            ?? { throw XCTSkip("No free loopback port available") }()
        let logFile = tempDir.appendingPathComponent("starts.log")
        let modelURL = tempDir.appendingPathComponent("fake.gguf")
        try Data("GGUFxxxx".utf8).write(to: modelURL)

        let makeFakeServer = { (label: String, tokenFlag: String) -> String in
            """
            #!/usr/bin/env python3
            import http.server, json, os, signal, sys

            signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
            args = sys.argv[1:]
            port = int(args[args.index("--http-port" if "--http-port" in args else "--port") + 1])
            model = args[args.index("--model" if "--model" in args else "-m") + 1]
            key_file = args[args.index(\(String(reflecting: tokenFlag))) + 1]
            with open(key_file, "r", encoding="utf-8") as fh:
                token = fh.read().strip()
            with open(\(String(reflecting: logFile.path)), "a", encoding="utf-8") as out:
                out.write(\(String(reflecting: label)) + "\\n")

            class Handler(http.server.BaseHTTPRequestHandler):
                def log_message(self, format, *args):
                    pass
                def do_GET(self):
                    if self.headers.get("Authorization") != f"Bearer {token}":
                        self.send_response(401)
                        self.end_headers()
                        return
                    if self.path == "/health":
                        body = b'{"status":"ok"}'
                    elif self.path == "/v1/models":
                        body = json.dumps({"data": [{"id": model}]}).encode("utf-8")
                    else:
                        self.send_response(404)
                        self.end_headers()
                        return
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

            class Server(http.server.ThreadingHTTPServer):
                allow_reuse_address = True

            Server(("127.0.0.1", port), Handler).serve_forever()
            """
        }

        let llamaScript = tempDir.appendingPathComponent("llama-server")
        let inferdScript = tempDir.appendingPathComponent("lokalbot-inferd")
        try Data(makeFakeServer("llama-server", "--api-key-file").utf8).write(to: llamaScript)
        try Data(makeFakeServer("lokalbot-inferd", "--token-file").utf8).write(to: inferdScript)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: llamaScript.path)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: inferdScript.path)
        try Data().write(to: tempDir.appendingPathComponent("libllama.dylib"))

        let markerFile = LocalLlamaServerAuthentication.markerURL(port: port)
        let lockFile = markerFile.appendingPathExtension("owner-lock")
        let server = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            role: .main,
            environment: ["LOKALBOT_INFERD_PATH": inferdScript.path, "LOKALBOT_INFER_LEGACY": "0"],
            unifiedSettingLoader: { true },
            binaryProvider: { llamaScript },
            processPathResolver: { _ in
                LocalLlamaServerAuthentication.readMarker(port: port)?.binaryPath
            })
        defer {
            Task { await server.stop() }
            try? FileManager.default.removeItem(at: markerFile)
            try? FileManager.default.removeItem(at: lockFile)
        }

        try await server.ensureRunning(modelAt: modelURL)
        let initiallyUnified = await server.usesUnifiedRuntime
        XCTAssertTrue(initiallyUnified)

        try await server.ensureRunning(modelAt: modelURL, projectorAt: nil, requiresToolCalling: true)
        let afterToolSwitch = await server.usesUnifiedRuntime
        XCTAssertFalse(afterToolSwitch)
        XCTAssertTrue(server.usesLegacyTextRuntime)

        try await LlamaServer.$requiresToolCallingContext.withValue(true) {
            try await server.ensureRunning(modelAt: modelURL)
        }
        let stillLegacy = await server.usesUnifiedRuntime
        XCTAssertFalse(stillLegacy)

        await server.stop()
        try await server.ensureRunning(modelAt: modelURL)
        let backToUnified = await server.usesUnifiedRuntime
        XCTAssertTrue(backToUnified, "switching for Agent Mode must not trigger unified failure cooldown")
        await server.stop()

        let starts = try String(contentsOf: logFile, encoding: .utf8).split(separator: "\n").map(String.init)
        XCTAssertEqual(starts, ["lokalbot-inferd", "llama-server", "lokalbot-inferd"])
    }

    func testOptionalDraftVerificationChecksMagicSizeAndSHA256WithSidecar() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("optional-draft-verify-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let draftURL = dir.appendingPathComponent("mtp-test.gguf")
        let validBytes = Data("GGUF-valid-mtp".utf8)
        try validBytes.write(to: draftURL)
        let digest = try SHA256Verifier.hexDigest(of: draftURL)
        let sidecar = draftURL.appendingPathExtension("sha256")

        XCTAssertFalse(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count + 1), expectedSHA256: digest))
        XCTAssertFalse(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count), expectedSHA256: String(repeating: "0", count: 64)))
        XCTAssertFalse(FileManager.default.fileExists(atPath: sidecar.path))

        XCTAssertTrue(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count), expectedSHA256: digest))
        XCTAssertEqual(try String(contentsOf: sidecar, encoding: .utf8), digest)

        try String(repeating: "0", count: 64).write(to: sidecar, atomically: true, encoding: .utf8)
        XCTAssertFalse(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count), expectedSHA256: digest))

        let badMagic = Data("NOPE-valid-mtp".utf8)
        try badMagic.write(to: draftURL)
        let badDigest = try SHA256Verifier.hexDigest(of: draftURL)
        try badDigest.write(to: sidecar, atomically: true, encoding: .utf8)
        XCTAssertFalse(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(badMagic.count), expectedSHA256: badDigest))
    }

    func testOptionalDraftRejectsSameSizePostHeaderCorruptionWithStaleSidecar() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("optional-draft-stale-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let draftURL = dir.appendingPathComponent("mtp-stale.gguf")
        let validBytes = Data("GGUF-original-body".utf8)
        try validBytes.write(to: draftURL)
        let digest = try SHA256Verifier.hexDigest(of: draftURL)
        let sidecar = draftURL.appendingPathExtension("sha256")
        XCTAssertTrue(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count), expectedSHA256: digest))
        XCTAssertTrue(FileManager.default.fileExists(atPath: sidecar.path))

        let older = Date(timeIntervalSinceNow: -60)
        try FileManager.default.setAttributes([.modificationDate: older], ofItemAtPath: sidecar.path)
        let corruptedBytes = Data("GGUF-corrupted-bdy".utf8)
        XCTAssertEqual(corruptedBytes.count, validBytes.count)
        try corruptedBytes.write(to: draftURL)

        XCTAssertFalse(MainLLMRuntimePolicy.verifyOptionalDraft(
            at: draftURL, expectedBytes: Int64(validBytes.count), expectedSHA256: digest))
        XCTAssertFalse(FileManager.default.fileExists(atPath: sidecar.path))
    }

    func testOptionalDraftStartupFailureFallsBackWithoutDraftAndRemembers() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("llama-server-draft-fallback-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let port = try (52_000...58_000).first(where: { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
            ?? { throw XCTSkip("No free loopback port available") }()
        let logFile = tempDir.appendingPathComponent("starts.log")
        let modelURL = tempDir.appendingPathComponent("fake.gguf")
        let draftURL = tempDir.appendingPathComponent("mtp-fake.gguf")
        try Data("GGUFxxxx".utf8).write(to: modelURL)
        try Data("GGUFdrft".utf8).write(to: draftURL)

        let scriptBody = """
            #!/usr/bin/env python3
            import http.server, json, os, signal, sys

            signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
            args = sys.argv[1:]
            has_draft = "--model-draft" in args
            with open(\(String(reflecting: logFile.path)), "a", encoding="utf-8") as out:
                out.write(("with-draft" if has_draft else "without-draft") + "\\n")
            if has_draft:
                sys.stderr.write("failed to load draft model\\n")
                sys.exit(1)
            port = int(args[args.index("--port") + 1])
            model = args[args.index("-m") + 1]
            key_file = args[args.index("--api-key-file") + 1]
            with open(key_file, "r", encoding="utf-8") as fh:
                token = fh.read().strip()

            class Handler(http.server.BaseHTTPRequestHandler):
                def log_message(self, format, *args):
                    pass
                def do_GET(self):
                    if self.headers.get("Authorization") != f"Bearer {token}":
                        self.send_response(401)
                        self.end_headers()
                        return
                    if self.path == "/health":
                        body = b'{"status":"ok"}'
                    elif self.path == "/v1/models":
                        body = json.dumps({"data": [{"id": model}]}).encode("utf-8")
                    else:
                        self.send_response(404)
                        self.end_headers()
                        return
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

            class Server(http.server.ThreadingHTTPServer):
                allow_reuse_address = True

            Server(("127.0.0.1", port), Handler).serve_forever()
            """
        let llamaScript = tempDir.appendingPathComponent("llama-server")
        try Data(scriptBody.utf8).write(to: llamaScript)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: llamaScript.path)

        let markerFile = LocalLlamaServerAuthentication.markerURL(port: port)
        let lockFile = markerFile.appendingPathExtension("owner-lock")
        let server = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            role: .main,
            unifiedSettingLoader: { false },
            binaryProvider: { llamaScript },
            processPathResolver: { _ in
                LocalLlamaServerAuthentication.readMarker(port: port)?.binaryPath
            },
            draftResolver: { _ in (draftURL, true) })
        defer {
            Task { await server.stop() }
            try? FileManager.default.removeItem(at: markerFile)
            try? FileManager.default.removeItem(at: lockFile)
        }

        try await server.ensureRunning(modelAt: modelURL)
        let disabledAfterFallback = await server.isOptionalDraftDisabled(at: draftURL)
        XCTAssertTrue(disabledAfterFallback)

        try await server.ensureRunning(modelAt: modelURL)
        let starts = try String(contentsOf: logFile, encoding: .utf8).split(separator: "\n").map(String.init)
        XCTAssertEqual(starts, ["with-draft", "without-draft"])

        await server.resetRuntimePreference()
        let disabledAfterReset = await server.isOptionalDraftDisabled(at: draftURL)
        XCTAssertFalse(disabledAfterReset)
    }

    func testMoECacheGuardsTinyMemoryBudgets() {
        let gib: UInt64 = 1_073_741_824
        XCTAssertNil(MainLLMRuntimePolicy.moeCacheMiB(forModelID: "qwen4-35b-a3b", physicalMemoryBytes: 4 * gib))
        XCTAssertNil(MainLLMRuntimePolicy.moeCacheMiB(forModelID: "qwen3.6-35b-a3b", physicalMemoryBytes: 4 * gib))
        XCTAssertEqual(MainLLMRuntimePolicy.moeCacheMiB(forModelID: "qwen4-35b-a3b", physicalMemoryBytes: 8 * gib), 1_536)
    }

    func testMainRuntimeAllowanceRightSizesFor16GBMacCoResidency() {
        let gib: UInt64 = 1_073_741_824
        let mib: Int64 = 1_048_576
        XCTAssertEqual(
            LlamaServer.mainRuntimeAllowanceBytes(forModelBytes: 2_741_241_952, physicalMemoryBytes: 16 * gib),
            1_536 * mib)
        XCTAssertEqual(
            LlamaServer.mainRuntimeAllowanceBytes(forModelBytes: 7_121_860_000, physicalMemoryBytes: 16 * gib),
            2_304 * mib)
        XCTAssertEqual(
            LlamaServer.mainRuntimeAllowanceBytes(forModelBytes: 16_817_244_384, physicalMemoryBytes: 16 * gib),
            3 * Int64(gib))
        XCTAssertEqual(
            LlamaServer.mainRuntimeAllowanceBytes(forModelBytes: 16_817_244_384, physicalMemoryBytes: 8 * gib),
            1_536 * mib)

        let configSmall = LlamaServer.mainRuntimeConfiguration(
            physicalMemoryBytes: 16 * gib,
            modelBytes: 2_741_241_952)
        XCTAssertEqual(configSmall.runtimeAllowanceBytes, 1_536 * mib)
    }

    func testConcurrentStopAndEnsureRunningDoNotRacePortOrClobberOwnershipLock() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("llama-server-stop-race-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let port = try (52_000...58_000).first(where: { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
            ?? { throw XCTSkip("No free loopback port available") }()
        let modelURL = tempDir.appendingPathComponent("fake.gguf")
        try Data("GGUFxxxx".utf8).write(to: modelURL)
        let scriptURL = tempDir.appendingPathComponent("llama-server")
        let script = """
        #!/usr/bin/env python3
        import http.server, json, os, signal, sys, time

        def slow_exit(*_):
            time.sleep(0.35)
            os._exit(0)

        signal.signal(signal.SIGTERM, slow_exit)
        args = sys.argv[1:]
        port = int(args[args.index("--port") + 1])
        model = args[args.index("-m") + 1]
        key_file = args[args.index("--api-key-file") + 1]
        with open(key_file, "r", encoding="utf-8") as fh:
            token = fh.read().strip()

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format, *args):
                pass
            def do_GET(self):
                if self.headers.get("Authorization") != f"Bearer {token}":
                    self.send_response(401)
                    self.end_headers()
                    return
                if self.path == "/health":
                    body = b'{"status":"ok"}'
                elif self.path == "/v1/models":
                    body = json.dumps({"data": [{"id": model}]}).encode("utf-8")
                else:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        class Server(http.server.ThreadingHTTPServer):
            allow_reuse_address = True

        Server(("127.0.0.1", port), Handler).serve_forever()
        """
        try Data(script.utf8).write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let markerFile = LocalLlamaServerAuthentication.markerURL(port: port)
        let lockFile = markerFile.appendingPathExtension("owner-lock")
        let server = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            unifiedSettingLoader: { false },
            binaryProvider: { scriptURL },
            processPathResolver: { _ in scriptURL.path })
        defer {
            Task { await server.stop() }
            try? FileManager.default.removeItem(at: markerFile)
            try? FileManager.default.removeItem(at: lockFile)
        }

        try await server.ensureRunning(modelAt: modelURL)
        let firstPID = try XCTUnwrap(LocalLlamaServerAuthentication.readMarker(port: port)?.pid)
        XCTAssertThrowsError(try LocalRuntimeOwnershipLock.acquire(at: lockFile))

        let stopTask = Task { await server.stop() }
        try await Task.sleep(for: .milliseconds(60))
        try await server.ensureRunning(modelAt: modelURL)
        await stopTask.value

        let secondPID = try XCTUnwrap(LocalLlamaServerAuthentication.readMarker(port: port)?.pid)
        XCTAssertNotEqual(secondPID, firstPID)
        XCTAssertThrowsError(
            try LocalRuntimeOwnershipLock.acquire(at: lockFile),
            "Earlier stop must not clobber the replacement server's ownership lock")

        let token = await server.authenticationToken()
        var healthRequest = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/health")!)
        LocalLlamaServerAuthentication.apply(to: &healthRequest, token: token)
        let (_, response) = try await InferenceURLSession.loopbackHealth.data(for: healthRequest)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)

        let concurrentStopA = Task { await server.stop() }
        try await Task.sleep(for: .milliseconds(40))
        let concurrentStopB = Task { await server.stop() }
        await concurrentStopB.value
        XCTAssertTrue(
            LlamaServer.listeningPIDs(onPort: port).isEmpty,
            "Concurrent stop must wait until the exiting process releases the port")
        await concurrentStopA.value
        let acquiredAfterStop = try LocalRuntimeOwnershipLock.acquire(at: lockFile)
        acquiredAfterStop.release()
    }

    func testStopDuringStartupAbortsCleanlyWithoutLeavingProcessOrLock() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("llama-server-stop-during-start-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let port = try (52_000...58_000).first(where: { LlamaServer.listeningPIDs(onPort: $0).isEmpty })
            ?? { throw XCTSkip("No free loopback port available") }()
        let modelURL = tempDir.appendingPathComponent("fake.gguf")
        try Data("GGUFxxxx".utf8).write(to: modelURL)
        let scriptURL = tempDir.appendingPathComponent("llama-server")
        let script = """
        #!/usr/bin/env python3
        import http.server, os, signal, sys

        signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
        args = sys.argv[1:]
        port = int(args[args.index("--port") + 1])

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, format, *args):
                pass
            def do_GET(self):
                self.send_response(503)
                self.end_headers()

        class Server(http.server.ThreadingHTTPServer):
            allow_reuse_address = True

        Server(("127.0.0.1", port), Handler).serve_forever()
        """
        try Data(script.utf8).write(to: scriptURL)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let markerFile = LocalLlamaServerAuthentication.markerURL(port: port)
        let lockFile = markerFile.appendingPathExtension("owner-lock")
        let server = LlamaServer(
            port: port,
            contextTokens: 512,
            extraArgs: [],
            unifiedSettingLoader: { false },
            binaryProvider: { scriptURL },
            processPathResolver: { _ in scriptURL.path })
        defer {
            Task { await server.stop() }
            try? FileManager.default.removeItem(at: markerFile)
            try? FileManager.default.removeItem(at: lockFile)
        }

        let startTask = Task { try await server.ensureRunning(modelAt: modelURL) }
        let deadline = Date().addingTimeInterval(5)
        while LlamaServer.listeningPIDs(onPort: port).isEmpty, Date() < deadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertFalse(LlamaServer.listeningPIDs(onPort: port).isEmpty)

        await server.stop()
        do {
            try await startTask.value
            XCTFail("Expected startup to abort when stopped")
        } catch {}

        XCTAssertTrue(LlamaServer.listeningPIDs(onPort: port).isEmpty)
        let acquired = try LocalRuntimeOwnershipLock.acquire(at: lockFile)
        acquired.release()
    }
}
