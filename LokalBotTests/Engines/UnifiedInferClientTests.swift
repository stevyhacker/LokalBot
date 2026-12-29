import Darwin
import Foundation
import XCTest
@testable import LokalBot

final class UnifiedInferClientTests: XCTestCase {
    func testLegacySwitchAlwaysOverridesUnifiedOptIn() {
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(environment: [:], settingEnabled: false))
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(environment: ["LOKALBOT_INFER_UNIFIED": "0"], settingEnabled: false))
        XCTAssertTrue(UnifiedInferMode.isUnifiedEnabled(environment: ["LOKALBOT_INFER_UNIFIED": "1"], settingEnabled: false))
        XCTAssertTrue(UnifiedInferMode.isUnifiedEnabled(environment: ["LOKALBOT_INFER_UNIFIED": "true"], settingEnabled: false))
        XCTAssertTrue(UnifiedInferMode.isUnifiedEnabled(environment: [:], settingEnabled: true))
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(environment: [
            "LOKALBOT_INFER_LEGACY": "1",
        ], settingEnabled: true))
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(environment: [
            "LOKALBOT_INFER_LEGACY": "1",
            "LOKALBOT_INFER_UNIFIED": "1",
        ], settingEnabled: false))
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(environment: [
            "LOKALBOT_INFER_LEGACY": "true",
            "LOKALBOT_INFER_UNIFIED": "on",
        ], settingEnabled: true))
    }

    func testAppSettingsPersistsUnifiedInferenceToggleAndDefaultsOn() throws {
        XCTAssertTrue(AppSettings().unifiedInferenceEnabled)
        var settings = AppSettings()
        settings.unifiedInferenceEnabled = false
        let encoded = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(AppSettings.self, from: encoded)
        XCTAssertFalse(decoded.unifiedInferenceEnabled)
        let legacyDecoded = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertTrue(legacyDecoded.unifiedInferenceEnabled)
    }

    func testLaunchPlanHonorsPreferenceRoleAndExecutables() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("unified-plan-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let llamaBin = dir.appendingPathComponent("llama-server")
        let libllama = dir.appendingPathComponent("libllama.dylib")
        let inferdBin = dir.appendingPathComponent("lokalbot-inferd")
        let modelURL = dir.appendingPathComponent("Qwen3.5-4B-Q4_K_M.gguf")
        for file in [llamaBin, libllama, inferdBin, modelURL] {
            try Data("#!/bin/sh\n".utf8).write(to: file)
        }
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: inferdBin.path)

        let tokenFile = dir.appendingPathComponent("llama-server-17872.auth-token")

        XCTAssertNil(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            environment: ["LOKALBOT_INFERD_PATH": inferdBin.path],
            settingEnabled: false,
            bundleHelpersURL: nil,
            supportDirectory: dir))

        let settingPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            environment: ["LOKALBOT_INFERD_PATH": inferdBin.path],
            settingEnabled: true,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertEqual(settingPlan.executableURL, inferdBin)

        let env = [
            "LOKALBOT_INFER_UNIFIED": "1",
            "LOKALBOT_INFERD_PATH": inferdBin.path,
        ]

        XCTAssertNil(UnifiedInferMode.launchPlan(
            role: .mediaEmbedder,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_875,
            contextTokens: 2_048,
            authenticationTokenFileURL: tokenFile,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))

        XCTAssertNil(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: modelURL,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))

        let plan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 48 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertEqual(plan.executableURL, inferdBin)
        XCTAssertEqual(plan.tokenFileURL, tokenFile)
        XCTAssertTrue(plan.arguments.contains("--http-port"))
        XCTAssertTrue(plan.arguments.contains("17872"))
        XCTAssertTrue(plan.arguments.contains("--model"))
        XCTAssertTrue(plan.arguments.contains(modelURL.path))
        XCTAssertTrue(plan.arguments.contains("--model-id"))
        XCTAssertTrue(plan.arguments.contains("qwen3.5-4b"))
        XCTAssertFalse(plan.arguments.contains("Qwen3.5-4B-Q4_K_M.gguf"))
        XCTAssertTrue(plan.arguments.contains("--role"))
        XCTAssertTrue(plan.arguments.contains("think"))
        XCTAssertTrue(plan.arguments.contains("--ram-mib"))
        XCTAssertTrue(plan.arguments.contains("49152"))
        XCTAssertTrue(plan.arguments.contains("--token-file"))
        XCTAssertTrue(plan.arguments.contains(tokenFile.path))
        XCTAssertFalse(plan.arguments.contains("--token"))
        let buildFlagIdx = try XCTUnwrap(plan.arguments.firstIndex(of: "--llama-build"))
        XCTAssertEqual(plan.arguments[buildFlagIdx + 1], UnifiedInferMode.expectedLlamaBuild)
        XCTAssertEqual(plan.environmentAdditions["DYLD_LIBRARY_PATH"], dir.path)

        let customModel = dir.appendingPathComponent("custom-local-model.gguf")
        try Data("#!/bin/sh\n".utf8).write(to: customModel)
        let customPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: customModel,
            projectorURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertTrue(customPlan.arguments.contains("custom-local-model.gguf"))

        let autoPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .cotyping,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_874,
            contextTokens: 4_096,
            authenticationTokenFileURL: tokenFile,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertTrue(autoPlan.arguments.contains("autocomplete"))
        #if arch(arm64)
        XCTAssertEqual(autoPlan.environmentAdditions["LLAMA_KV_ROWS_DISABLE"], "1")
        #else
        XCTAssertNil(autoPlan.environmentAdditions["LLAMA_KV_ROWS_DISABLE"])
        #endif
        XCTAssertEqual(autoPlan.environmentAdditions["DYLD_LIBRARY_PATH"], dir.path)
        XCTAssertNil(plan.environmentAdditions["LLAMA_KV_ROWS_DISABLE"])

        let embPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .embedder,
            llamaServerBinary: llamaBin,
            modelURL: modelURL,
            projectorURL: nil,
            port: 17_873,
            contextTokens: 2_048,
            authenticationTokenFileURL: tokenFile,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertTrue(embPlan.arguments.contains("embedder"))
        XCTAssertNil(embPlan.environmentAdditions["LLAMA_KV_ROWS_DISABLE"])

        let qwen4Shard = dir.appendingPathComponent("Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf")
        try Data("#!/bin/sh\n".utf8).write(to: qwen4Shard)
        let qwen4Plan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: qwen4Shard,
            projectorURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 24 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertTrue(qwen4Plan.arguments.contains("qwen4-35b-a3b"))
        XCTAssertFalse(qwen4Plan.arguments.contains("Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf"))

        let draftURL = dir.appendingPathComponent("dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        let dflashPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: customModel,
            modelID: "muse-glimmer-1.5-30b",
            projectorURL: nil,
            draftModelURL: draftURL,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 48 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        let draftFlagIdx = try XCTUnwrap(dflashPlan.arguments.firstIndex(of: "--draft-model"))
        XCTAssertEqual(dflashPlan.arguments[draftFlagIdx + 1], draftURL.path)
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(forModelURL: customModel, draftModelURL: draftURL),
            [
                "--model-draft", draftURL.path,
                "--spec-type", "draft-dflash2",
                "--spec-draft-n-max", "15",
                "-ngld", "999",
            ])

        let qwen35V4 = dir.appendingPathComponent("Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        let mtpDraft = dir.appendingPathComponent("mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        try Data("#!/bin/sh\n".utf8).write(to: qwen35V4)
        let qwen35UnifiedPlan = try XCTUnwrap(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: qwen35V4,
            modelID: "qwen3.5-4b-lokalbot-v4",
            projectorURL: nil,
            draftModelURL: nil,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 16 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertFalse(qwen35UnifiedPlan.arguments.contains("--draft-model"))
        XCTAssertNil(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: qwen35V4,
            modelID: "qwen3.5-4b-lokalbot-v4",
            projectorURL: nil,
            draftModelURL: mtpDraft,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 16 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertNil(UnifiedInferMode.launchPlan(
            role: .main,
            llamaServerBinary: llamaBin,
            modelURL: customModel,
            projectorURL: nil,
            draftModelURL: mtpDraft,
            port: 17_872,
            contextTokens: 32_768,
            authenticationTokenFileURL: tokenFile,
            physicalMemoryBytes: 16 * 1_073_741_824,
            environment: env,
            bundleHelpersURL: nil,
            supportDirectory: dir))
        XCTAssertEqual(
            MainLLMRuntimePolicy.modelExtraArguments(forModelURL: qwen35V4, draftModelURL: mtpDraft),
            [
                "--model-draft", mtpDraft.path,
                "--spec-type", "draft-mtp",
                "--spec-draft-n-max", "3",
                "-ngld", "999",
            ])
    }

    func testIsUnifiedEnabledSkipsSettingEvaluationWhenEnvironmentDecides() {
        var reads = 0
        func readSetting() -> Bool {
            reads += 1
            return false
        }
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(
            environment: ["LOKALBOT_INFER_LEGACY": "1"],
            settingEnabled: readSetting()))
        XCTAssertTrue(UnifiedInferMode.isUnifiedEnabled(
            environment: ["LOKALBOT_INFER_UNIFIED": "1"],
            settingEnabled: readSetting()))
        XCTAssertEqual(reads, 0)
        XCTAssertFalse(UnifiedInferMode.isUnifiedEnabled(
            environment: [:],
            settingEnabled: readSetting()))
        XCTAssertEqual(reads, 1)
    }

    func testDaemonMarkerDecodesCamelCaseJSONAndBuildsLoopbackURL() throws {
        let json = """
        {
          "pid": 4242,
          "ownerPid": 1001,
          "abiVersion": 1,
          "backendId": "lokalbot-infer-ggml",
          "socketPath": "/tmp/lokalbot-inferd.sock",
          "httpPort": 17872,
          "authenticationToken": "secret-token"
        }
        """
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("unified-marker-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let markerURL = tempDir.appendingPathComponent("lokalbot-inferd.pid.json")
        try Data(json.utf8).write(to: markerURL)

        let marker = try UnifiedDaemonMarker.load(from: markerURL)
        XCTAssertEqual(marker.pid, 4242)
        XCTAssertEqual(marker.ownerPid, 1001)
        XCTAssertEqual(marker.abiVersion, 1)
        XCTAssertEqual(marker.backendId, "lokalbot-infer-ggml")
        XCTAssertEqual(marker.httpBaseURL?.absoluteString, "http://127.0.0.1:17872/v1")
    }

    func testFFIRejectsMissingSocketAndStreamsOverUnixDomainSocket() throws {
        let missingPath = "/tmp/lokalbot-missing-\(UUID().uuidString).sock"
        XCTAssertThrowsError(try UnifiedInferClient(socketPath: missingPath, bearerToken: "tok")) { error in
            XCTAssertEqual(error as? UnifiedInferError, .connectionFailed(missingPath))
        }

        let socketPath = "/tmp/lb-ffi-\(UUID().uuidString.prefix(8)).sock"
        defer { Darwin.unlink(socketPath) }

        let serverFD = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(serverFD, 0)
        defer { Darwin.close(serverFD) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = Array(socketPath.utf8CString)
        withUnsafeMutableBytes(of: &addr.sun_path) { rawBuf in
            for (idx, byte) in pathBytes.enumerated() where idx < rawBuf.count {
                rawBuf[idx] = UInt8(bitPattern: byte)
            }
        }
        let bindResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.bind(serverFD, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(bindResult, 0)
        XCTAssertEqual(Darwin.listen(serverFD, 4), 0)

        final class MockServerState: @unchecked Sendable {
            private let lock = NSLock()
            private var _requestID: UInt64 = 0
            private var _fulfilled = false
            private var _stopped = false

            var requestID: UInt64 {
                lock.lock()
                defer { lock.unlock() }
                return _requestID
            }

            var isStopped: Bool {
                lock.lock()
                defer { lock.unlock() }
                return _stopped
            }

            func setRequestID(_ id: UInt64) {
                lock.lock()
                _requestID = id
                lock.unlock()
            }

            func markFulfilled() -> Bool {
                lock.lock()
                defer { lock.unlock() }
                if _fulfilled { return false }
                _fulfilled = true
                return true
            }

            func stop() {
                lock.lock()
                _stopped = true
                lock.unlock()
            }
        }

        let expectedToken = "test-bearer-token-64"
        let serverState = MockServerState()
        let serverDone = expectation(description: "mock unix ipc server finished")
        let serverGroup = DispatchGroup()
        let acceptQueue = DispatchQueue.global(qos: .userInitiated)
        serverGroup.enter()
        acceptQueue.async {
            defer { serverGroup.leave() }
            while !serverState.isStopped {
                var pfd = pollfd(fd: serverFD, events: Int16(POLLIN), revents: 0)
                let ready = Darwin.poll(&pfd, 1, 50)
                if ready <= 0 { continue }
                let clientFD = Darwin.accept(serverFD, nil, nil)
                if clientFD < 0 { break }
                serverGroup.enter()
                acceptQueue.async {
                    defer {
                        Darwin.close(clientFD)
                        serverGroup.leave()
                    }
                    guard let hello = Self.readFrame(fd: clientFD),
                          hello["op"] as? String == "hello",
                          hello["bearer_token"] as? String == expectedToken else { return }
                    Self.writeFrame(fd: clientFD, object: [
                        "op": "ready",
                        "abi_version": 1,
                        "daemon_pid": 9999,
                        "backend_id": "lokalbot-infer-ggml",
                    ])

                    while let frame = Self.readFrame(fd: clientFD) {
                        let op = frame["op"] as? String ?? ""
                        if op == "submit" {
                            let reqID = (frame["request_id"] as? NSNumber)?.uint64Value ?? 0
                            serverState.setRequestID(reqID)
                            Self.writeFrame(fd: clientFD, object: [
                                "op": "event",
                                "request_id": reqID,
                                "kind": "thinking_delta",
                                "text": "check",
                            ])
                            Self.writeFrame(fd: clientFD, object: [
                                "op": "event",
                                "request_id": reqID,
                                "kind": "answer_delta",
                                "text": "{\"ok\":true}",
                            ])
                            Self.writeFrame(fd: clientFD, object: [
                                "op": "event",
                                "request_id": reqID,
                                "kind": "done",
                                "stats": [
                                    "first_word_confidence": 0.94,
                                    "prompt_tokens": 42,
                                    "cached_tokens": 30,
                                    "generated_tokens": 5,
                                    "draft_accepted": 2,
                                    "draft_proposed": 2,
                                    "ttft_ms": 18.5,
                                    "decode_tps": 95.0,
                                ],
                            ])
                        } else if op == "residency_query" {
                            Self.writeFrame(fd: clientFD, object: [
                                "op": "residency",
                                "total_budget_bytes": 16_000_000_000,
                                "used_bytes": 4_000_000_000,
                                "borrowed_media_bytes": 0,
                                "active_slots": 1,
                                "residents": [],
                            ])
                            if serverState.markFulfilled() {
                                serverDone.fulfill()
                            }
                            break
                        }
                    }
                }
            }
        }

        var client: UnifiedInferClient? = try UnifiedInferClient(
            socketPath: socketPath,
            bearerToken: expectedToken
        )
        defer {
            client = nil
            serverState.stop()
            _ = serverGroup.wait(timeout: .now() + 2.0)
        }
        var seenKinds: [UnifiedInferEventKind] = []
        let completion = try XCTUnwrap(client).submit(
            UnifiedInferRequest(
                role: .think,
                priority: .interactive,
                modelPath: "/models/qwen4-35b-a3b.gguf",
                prompt: "Return JSON",
                sharedPrefixKey: "meeting-1",
                sharedPrefixBytes: 11,
                grammar: .jsonSchema("{\"type\":\"object\"}"),
                maxAnswerTokens: 64,
                maxThinkingTokens: 0
            )
        ) { event in
            seenKinds.append(event.kind)
            return true
        }

        XCTAssertNotEqual(completion.requestID, 0)
        XCTAssertEqual(completion.requestID, serverState.requestID)
        XCTAssertEqual(completion.thinking, "check")
        XCTAssertEqual(completion.answer, "{\"ok\":true}")
        XCTAssertEqual(completion.stats.cachedTokens, 30)
        XCTAssertEqual(completion.stats.promptTokens, 42)
        XCTAssertEqual(completion.stats.firstWordConfidence, 0.94, accuracy: 0.001)
        XCTAssertEqual(seenKinds, [.thinkingDelta, .answerDelta, .done])

        let snapshot = try XCTUnwrap(client).residencySnapshotJSON()
        XCTAssertTrue(snapshot.contains("16000000000"))

        wait(for: [serverDone], timeout: 5.0)
    }

    private static func readExact(fd: Int32, count: Int) -> Data? {
        var buffer = Data(count: count)
        var offset = 0
        while offset < count {
            let received = buffer.withUnsafeMutableBytes { raw in
                Darwin.read(fd, raw.baseAddress!.advanced(by: offset), count - offset)
            }
            if received <= 0 { return nil }
            offset += received
        }
        return buffer
    }

    private static func readFrame(fd: Int32) -> [String: Any]? {
        guard let header = readExact(fd: fd, count: 4) else { return nil }
        let len = header.withUnsafeBytes { $0.load(as: UInt32.self).littleEndian }
        guard len > 0, let payload = readExact(fd: fd, count: Int(len)) else { return nil }
        return (try? JSONSerialization.jsonObject(with: payload)) as? [String: Any]
    }

    private static func writeFrame(fd: Int32, object: [String: Any]) {
        guard let payload = try? JSONSerialization.data(withJSONObject: object) else { return }
        var len = UInt32(payload.count).littleEndian
        var framed = Data(bytes: &len, count: 4)
        framed.append(payload)
        var offset = 0
        while offset < framed.count {
            let written = framed.withUnsafeBytes { raw in
                Darwin.write(fd, raw.baseAddress!.advanced(by: offset), framed.count - offset)
            }
            if written <= 0 { return }
            offset += written
        }
    }
}
