import XCTest
@testable import LokalBot

final class DownloadIntegrityTests: XCTestCase {
    func testVerificationRejectsWrongDigestAndMarksValidFile() async throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("asset.bin")
        try Data("abc".utf8).write(to: file)
        let valid = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

        let acceptsWrongDigest = await DownloadIntegrity.verifiedExisting(
            at: file, expectedBytes: 3, expectedSHA256: String(repeating: "0", count: 64))
        XCTAssertFalse(acceptsWrongDigest)
        try await DownloadIntegrity.verifyDownloaded(
            at: file, expectedBytes: 3, expectedSHA256: valid)
        let validAfterMarking = await DownloadIntegrity.verifiedExisting(
            at: file, expectedBytes: 3, expectedSHA256: valid)
        XCTAssertTrue(validAfterMarking)
    }

    func testVerificationRejectsTruncatedFileEvenWithMarker() async throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("asset.bin")
        try Data("abc".utf8).write(to: file)
        let valid = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        try await DownloadIntegrity.verifyDownloaded(
            at: file, expectedBytes: 3, expectedSHA256: valid)
        try Data("a".utf8).write(to: file)

        let acceptsTruncatedFile = await DownloadIntegrity.verifiedExisting(
            at: file, expectedBytes: 3, expectedSHA256: valid)
        XCTAssertFalse(acceptsTruncatedFile)
    }
}

@MainActor
final class ModelDownloadManagerCancellationTests: XCTestCase {
    func testPlaintextDownloadURLIsRefusedBeforeAnyBytesMove() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("plaintext-refusal-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        defer { try? FileManager.default.removeItem(at: root) }
        let manager = ModelDownloadManager(
            stagedDownloader: { _, _, _, _, _ in
                XCTFail("a plaintext download must never start")
                throw URLError(.badURL)
            },
            sha256Digest: { _ in "" })

        manager.download(
            url: "http://mirror.example.com/model.gguf",
            fileName: "model.gguf",
            id: "plaintext",
            storage: storage)

        XCTAssertEqual(manager.errors["plaintext"],
                       "Model downloads must use an https:// URL.")
        XCTAssertNil(manager.progress["plaintext"])
    }

    func testSourceRefusalRequiresPinnedHuggingFaceRevisionAndDigest() {
        let digest = String(repeating: "a", count: 64)
        let revision = String(repeating: "b", count: 40)
        func entry(_ url: String, sha256: String? = nil) -> ModelCatalog.Entry {
            ModelCatalog.Entry(id: "custom", displayName: "Custom", fileName: "model.gguf",
                               url: url, sha256: sha256, sizeGB: 1, blurb: "", disablesThinking: false)
        }
        let branch = "https://huggingface.co/org/repo/resolve/main/model.gguf"
        let pinned = "https://huggingface.co/org/repo/resolve/\(revision)/model.gguf"

        XCTAssertEqual(ModelDownloadManager.sourceRefusal(for: entry(branch, sha256: digest)),
                       ModelDownloadManager.unpinnedHuggingFaceMessage)
        XCTAssertEqual(ModelDownloadManager.sourceRefusal(for: entry(pinned)),
                       ModelDownloadManager.unpinnedHuggingFaceMessage)
        XCTAssertNil(ModelDownloadManager.sourceRefusal(for: entry(pinned, sha256: digest)))
        XCTAssertNil(ModelDownloadManager.sourceRefusal(for: entry(pinned + "#sha256=\(digest)")))
        XCTAssertEqual(ModelDownloadManager.sourceRefusal(for: entry("https://mirror.example.com/model.gguf")),
                       "Model downloads must include a pinned SHA-256 hash.")
        XCTAssertNil(ModelDownloadManager.sourceRefusal(for: entry("https://mirror.example.com/model.gguf", sha256: digest)))
        XCTAssertEqual(ModelDownloadManager.sourceRefusal(for: entry("http://mirror.example.com/model.gguf")),
                       "Model downloads must use an https:// URL.")
        for catalogEntry in ModelCatalog.entries {
            XCTAssertNil(ModelDownloadManager.sourceRefusal(for: catalogEntry), catalogEntry.id)
        }
    }

    func testEnsureAvailableReportsUnpinnedSourceAsNotRetryable() async {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("unpinned-source-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        defer { try? FileManager.default.removeItem(at: root) }
        let manager = ModelDownloadManager(
            stagedDownloader: { _, _, _, _, _ in
                XCTFail("an unpinned Hugging Face download must never start")
                throw URLError(.badURL)
            },
            sha256Digest: { _ in "" })
        let entry = ModelCatalog.Entry(
            id: "unpinned", displayName: "Unpinned", fileName: "unpinned.gguf",
            url: "https://huggingface.co/org/repo/resolve/main/unpinned.gguf",
            sizeGB: 1, blurb: "", disablesThinking: false)

        do {
            _ = try await manager.ensureAvailable(entry, storage: storage)
            XCTFail("an unpinned source must not prepare")
        } catch let error as ModelDownloadManager.PreparationError {
            XCTAssertFalse(error.isRetryable)
            XCTAssertEqual(error.errorDescription, ModelDownloadManager.unpinnedHuggingFaceMessage)
        } catch {
            XCTFail("unexpected error: \(error)")
        }
        XCTAssertEqual(manager.errors["unpinned"], ModelDownloadManager.unpinnedHuggingFaceMessage)
        XCTAssertNil(manager.progress["unpinned"])
    }

    func testLegacyCatalogModelIsHashedAndMarkedBeforeReuse() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("legacy-model-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let data = Data("GGUFlegacy-model".utf8)
        let model = models.appendingPathComponent("legacy.gguf")
        try data.write(to: model)
        let digest = try SHA256Verifier.hexDigest(of: model)
        let entry = ModelCatalog.Entry(
            id: "legacy", displayName: "Legacy", fileName: model.lastPathComponent,
            url: "https://example.com/legacy.gguf", sha256: digest,
            sizeBytes: Int64(data.count), sizeGB: Double(data.count) / 1_000_000_000,
            blurb: "", disablesThinking: false)

        let resolved = await ModelDownloadManager().verifiedExistingURL(entry, storage: storage)

        XCTAssertEqual(resolved, model)
        XCTAssertEqual(
            try String(contentsOf: model.appendingPathExtension("sha256"), encoding: .utf8),
            digest)
    }

    func testMismatchedLegacyCatalogModelIsRemoved() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("corrupt-model-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let model = models.appendingPathComponent("corrupt.gguf")
        try Data("GGUFbad!".utf8).write(to: model)
        let expectedFile = root.appendingPathComponent("expected.gguf")
        try Data("GGUFgood".utf8).write(to: expectedFile)
        let expectedDigest = try SHA256Verifier.hexDigest(of: expectedFile)
        let entry = ModelCatalog.Entry(
            id: "corrupt", displayName: "Corrupt", fileName: model.lastPathComponent,
            url: "https://example.com/corrupt.gguf", sha256: expectedDigest,
            sizeBytes: 8, sizeGB: 0.000_000_008,
            blurb: "", disablesThinking: false)

        let resolved = await ModelDownloadManager().verifiedExistingURL(entry, storage: storage)

        XCTAssertNil(resolved)
        XCTAssertFalse(FileManager.default.fileExists(atPath: model.path))
    }

    func testCancellationDuringSHA256VerificationRemovesOnlyCompletedStagedFile() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("model-cancel-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let sourceURL = try XCTUnwrap(URL(string: "https://example.com/model.gguf"))
        let staged = root.appendingPathComponent("completed-whole-file.tmp")
        let stashDirectory = root.appendingPathComponent("models/.partial", isDirectory: true)
        let resumable = ParallelRangeDownloader.stashPartialURL(
            for: sourceURL, in: stashDirectory)
        let resumeManifest = stashDirectory.appendingPathComponent(
            "LokalBot-resume-\(ParallelRangeDownloader.stashName(for: sourceURL)).json")
        let gate = SHA256VerificationGate()
        let expectedDigest = String(repeating: "a", count: 64)
        defer { try? FileManager.default.removeItem(at: root) }

        let manager = ModelDownloadManager(
            stagedDownloader: { _, _, passedStashDirectory, _, _ in
                XCTAssertEqual(passedStashDirectory, stashDirectory)
                try FileManager.default.createDirectory(
                    at: stashDirectory, withIntermediateDirectories: true)
                try Data("whole file".utf8).write(to: staged)
                try Data("resumable bytes".utf8).write(to: resumable)
                try Data("resume manifest".utf8).write(to: resumeManifest)
                return staged
            },
            sha256Digest: { _ in
                await gate.suspendUntilReleased()
                return expectedDigest
            })

        manager.download(
            url: sourceURL.absoluteString,
            fileName: "model.gguf",
            id: "cancel-during-verification",
            expectedSHA256: expectedDigest,
            storage: storage)
        await gate.waitUntilSuspended()
        XCTAssertTrue(FileManager.default.fileExists(atPath: staged.path))

        manager.cancel(id: "cancel-during-verification")
        await gate.release()
        for _ in 0..<100 where FileManager.default.fileExists(atPath: staged.path) {
            try await Task.sleep(for: .milliseconds(10))
        }

        XCTAssertFalse(FileManager.default.fileExists(atPath: staged.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: resumable.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: resumeManifest.path))
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: root.appendingPathComponent("models/model.gguf").path))
    }

    func testMultiShardDownloadVerifiesResumesAndDeletesAllShards() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("multi-shard-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let shard1Data = Data("GGUF-shard-one".utf8)
        let shard2Data = Data("GGUF-shard-two-longer".utf8)
        let src1 = root.appendingPathComponent("src1.gguf")
        let src2 = root.appendingPathComponent("src2.gguf")
        try shard1Data.write(to: src1)
        try shard2Data.write(to: src2)
        let digest1 = try SHA256Verifier.hexDigest(of: src1)
        let digest2 = try SHA256Verifier.hexDigest(of: src2)

        let rev = String(repeating: "c", count: 40)
        let entry = ModelCatalog.Entry(
            id: "multi-shard-test",
            displayName: "Multi Shard",
            fileName: "Multi-00001-of-00002.gguf",
            url: "https://huggingface.co/org/repo/resolve/\(rev)/Multi-00001-of-00002.gguf",
            sha256: digest1,
            sizeBytes: Int64(shard1Data.count + shard2Data.count),
            sizeGB: 0.000_000_035,
            blurb: "",
            disablesThinking: false,
            additionalFiles: [
                ModelCatalog.FileShard(
                    fileName: "Multi-00002-of-00002.gguf",
                    url: "https://huggingface.co/org/repo/resolve/\(rev)/Multi-00002-of-00002.gguf",
                    sha256: digest2,
                    sizeBytes: Int64(shard2Data.count))
            ])

        final class DownloadLog: @unchecked Sendable {
            let lock = NSLock()
            var urls: [String] = []
            func record(_ url: String) {
                lock.lock()
                urls.append(url)
                lock.unlock()
            }
        }
        let log = DownloadLog()
        let manager = ModelDownloadManager(
            stagedDownloader: { url, _, _, _, _ in
                log.record(url.lastPathComponent)
                let staged = root.appendingPathComponent("staged-\(UUID().uuidString).gguf")
                let payload = url.lastPathComponent.contains("00001") ? shard1Data : shard2Data
                try payload.write(to: staged)
                return staged
            })

        let url = try await manager.ensureAvailable(entry, storage: storage)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let dest1 = models.appendingPathComponent("Multi-00001-of-00002.gguf")
        let dest2 = models.appendingPathComponent("Multi-00002-of-00002.gguf")
        XCTAssertEqual(url, dest1)
        XCTAssertEqual(log.urls, ["Multi-00001-of-00002.gguf", "Multi-00002-of-00002.gguf"])
        XCTAssertTrue(FileManager.default.fileExists(atPath: dest1.appendingPathExtension("sha256").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: dest2.appendingPathExtension("sha256").path))

        try Data("GGUF-short".utf8).write(to: dest2)
        let corruptCheck = await manager.verifiedExistingURL(entry, storage: storage)
        XCTAssertNil(corruptCheck)
        XCTAssertFalse(FileManager.default.fileExists(atPath: dest2.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: dest1.path))

        let resumed = try await manager.ensureAvailable(entry, storage: storage)
        XCTAssertEqual(resumed, dest1)
        XCTAssertEqual(log.urls, [
            "Multi-00001-of-00002.gguf",
            "Multi-00002-of-00002.gguf",
            "Multi-00002-of-00002.gguf",
        ])

        manager.delete(entry, storage: storage)
        XCTAssertFalse(FileManager.default.fileExists(atPath: dest1.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: dest2.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: dest1.appendingPathExtension("sha256").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: dest2.appendingPathExtension("sha256").path))
    }

    @MainActor
    func testOptionalDraftFileIsNotRequiredForExistingModelAndDeletedTogether() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("optional-draft-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let mainData = Data("GGUF-main-model".utf8)
        let mtpData = Data("GGUF-mtp-draft".utf8)
        let mainDest = models.appendingPathComponent("Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        let mtpDest = models.appendingPathComponent("mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        try mainData.write(to: mainDest)
        let mainDigest = try SHA256Verifier.hexDigest(of: mainDest)
        try mtpData.write(to: mtpDest)
        let mtpDigest = try SHA256Verifier.hexDigest(of: mtpDest)
        try FileManager.default.removeItem(at: mtpDest)

        let rev = String(repeating: "d", count: 40)
        let entry = ModelCatalog.Entry(
            id: "optional-draft-test",
            displayName: "Optional Draft",
            fileName: mainDest.lastPathComponent,
            url: "https://huggingface.co/org/repo/resolve/\(rev)/\(mainDest.lastPathComponent)",
            sha256: mainDigest,
            sizeBytes: Int64(mainData.count),
            sizeGB: 0.000_000_015,
            blurb: "",
            disablesThinking: true,
            draftFileName: mtpDest.lastPathComponent,
            draftSpecKind: .mtp,
            optionalDraftFile: ModelCatalog.FileShard(
                fileName: mtpDest.lastPathComponent,
                url: "https://huggingface.co/org/repo/resolve/\(rev)/\(mtpDest.lastPathComponent)",
                sha256: mtpDigest,
                sizeBytes: Int64(mtpData.count)))

        let manager = ModelDownloadManager()
        let verified = await manager.verifiedExistingURL(entry, storage: storage)
        XCTAssertEqual(verified, mainDest)

        try mtpData.write(to: mtpDest)
        try mtpDigest.write(to: mtpDest.appendingPathExtension("sha256"), atomically: true, encoding: .utf8)
        XCTAssertTrue(ModelCatalog.hasAnyLocalFiles(for: entry, storage: storage))

        manager.delete(entry, storage: storage)
        XCTAssertFalse(FileManager.default.fileExists(atPath: mainDest.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: mtpDest.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: mtpDest.appendingPathExtension("sha256").path))
    }
}

private actor SHA256VerificationGate {
    private var suspended = false
    private var suspensionWaiter: CheckedContinuation<Void, Never>?
    private var releaseWaiter: CheckedContinuation<Void, Never>?

    func suspendUntilReleased() async {
        suspended = true
        suspensionWaiter?.resume()
        suspensionWaiter = nil
        await withCheckedContinuation { releaseWaiter = $0 }
    }

    func waitUntilSuspended() async {
        guard !suspended else { return }
        await withCheckedContinuation { suspensionWaiter = $0 }
    }

    func release() {
        releaseWaiter?.resume()
        releaseWaiter = nil
    }
}

final class DownloadRedirectGuardTests: XCTestCase {
    override func tearDown() {
        RedirectGuardURLProtocolStub.reset()
        super.tearDown()
    }

    func testAllDownloadPathsUseTheGuardedSessionFactory() {
        let sessions: [(String, URLSession)] = [
            ("DownloadURLSession.shared", DownloadURLSession.shared),
            ("ModelDownloadManager", ModelDownloadManager.makeSession()),
            ("EmbeddingIndex", EmbeddingIndex.downloadSession),
            ("FileSearchModels", FileSearchModels.downloadSession),
            ("NemotronDiarizationModels", NemotronDiarizationModels.downloadSession),
            ("HuggingFaceAPIClient", HuggingFaceAPIClient.defaultSession()),
            ("PinnedModelSnapshot", PinnedModelSnapshot.downloadSession),
            ("QwenLlamaASR", QwenLlamaASR.downloadSession),
            ("GraniteSpeechEngine", GraniteSpeechEngine.downloadSession),
            ("KokoroSpeechEngine", KokoroSpeechEngine.downloadSession),
            ("OnnxTranscriptionEngine", OnnxTranscriptionEngine.downloadSession),
            ("ModelScopeListings", ModelScopeListings.defaultSession),
        ]
        for (name, session) in sessions {
            XCTAssertTrue(
                session.delegate is DownloadURLSession.HTTPSRedirectGuard,
                "\(name) must use DownloadURLSession's redirect guard")
            XCTAssertFalse(
                session.configuration.httpShouldSetCookies,
                "\(name) must disable cookies")
        }
    }

    func testAllowsRedirectRefusesLoopbackPrivatePlaintextAndCredentials() {
        let disallowed = [
            "http://127.0.0.1/model.gguf",
            "https://127.0.0.1/model.gguf",
            "https://127.0.0.1./model.gguf",
            "https://127.1/model.gguf",
            "https://0x7f000001/model.gguf",
            "https://2130706433/model.gguf",
            "https://0177.0.0.1/model.gguf",
            "https://0127.0.0.1/model.gguf",
            "https://10.1/model.gguf",
            "https://0x0a000001/model.gguf",
            "https://localhost/model.gguf",
            "https://localhost./model.gguf",
            "https://sub.localhost/model.gguf",
            "https://[::1]/model.gguf",
            "https://[0::1]/model.gguf",
            "https://[::0]/model.gguf",
            "https://[::ffff:127.0.0.1]/model.gguf",
            "https://[0:0:0:0:0:ffff:127.0.0.1]/model.gguf",
            "https://[0::ffff:7f00:1]/model.gguf",
            "https://[::127.0.0.1]/model.gguf",
            "https://[fe80::1%25en0]/model.gguf",
            "https://0.0.0.0/model.gguf",
            "https://[::]/model.gguf",
            "https://10.0.0.1/model.gguf",
            "https://172.16.0.1/model.gguf",
            "https://192.168.1.5/model.gguf",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/model.gguf",
            "https://printer.local/model.gguf",
            "https://box.ts.net/model.gguf",
            "https://router.home.arpa/model.gguf",
            "http://cdn.huggingface.co/model.gguf",
            "https://user:pass@cdn.huggingface.co/model.gguf",
        ]
        for raw in disallowed {
            XCTAssertFalse(DownloadURLSession.allowsRedirect(to: URL(string: raw)), raw)
        }
        XCTAssertTrue(DownloadURLSession.allowsRedirect(to: URL(string: "https://cdn-lfs.hf.co/model.gguf")))
        XCTAssertTrue(DownloadURLSession.allowsRedirect(to: URL(string: "https://1.1.1.1/model.gguf")))
    }

    func testGuardedDownloadSessionRefusesRedirectsToLoopbackAndLANButFollowsPublicHTTPS() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RedirectGuardURLProtocolStub.self]
        let session = DownloadURLSession.make(configuration: configuration)
        defer { session.invalidateAndCancel() }

        RedirectGuardURLProtocolStub.configure { request in
            switch request.url?.absoluteString {
            case "https://models.example/to-http-loopback":
                return (302, ["Location": "http://127.0.0.1:18080/secret"], Data())
            case "https://models.example/to-https-loopback":
                return (302, ["Location": "https://127.0.0.1:18080/secret"], Data())
            case "https://models.example/to-lan":
                return (302, ["Location": "https://192.168.1.5/secret"], Data())
            case "https://models.example/to-public":
                return (302, ["Location": "https://cdn.example/payload"], Data())
            case "https://cdn.example/payload":
                return (200, ["Content-Length": "2"], Data("ok".utf8))
            default:
                return (200, [:], Data("leaked".utf8))
            }
        }

        for blocked in [
            "https://models.example/to-http-loopback",
            "https://models.example/to-https-loopback",
            "https://models.example/to-lan",
        ] {
            let (_, response) = try await session.data(from: URL(string: blocked)!)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 302, blocked)
        }
        let hosts = RedirectGuardURLProtocolStub.requestedHosts()
        XCTAssertFalse(hosts.contains("127.0.0.1"))
        XCTAssertFalse(hosts.contains("192.168.1.5"))

        let (data, publicResponse) = try await session.data(
            from: URL(string: "https://models.example/to-public")!)
        XCTAssertEqual((publicResponse as? HTTPURLResponse)?.statusCode, 200)
        XCTAssertEqual(data, Data("ok".utf8))
    }

    func testParallelRangeDownloaderWholeFallbackRefusesLoopbackRedirectAndRemovesTempFileOnNon2xx() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RedirectGuardURLProtocolStub.self]
        let session = DownloadURLSession.make(configuration: configuration)
        defer { session.invalidateAndCancel() }

        RedirectGuardURLProtocolStub.configure { request in
            if request.httpMethod == "HEAD" {
                return (405, [:], Data())
            }
            if request.url?.path == "/redirect" {
                return (302, ["Location": "http://127.0.0.1:18080/secret"], Data())
            }
            if request.url?.path == "/error" {
                return (500, ["Content-Length": "65536"], Data(repeating: 0x41, count: 65_536))
            }
            return (200, [:], Data("leaked".utf8))
        }

        do {
            _ = try await ParallelRangeDownloader.download(
                from: URL(string: "https://models.example/redirect")!,
                session: session,
                progress: { _ in })
            XCTFail("loopback redirect must fail")
        } catch ParallelRangeDownloader.DownloadError.httpStatus(let status) {
            XCTAssertEqual(status, 302)
        }
        XCTAssertFalse(RedirectGuardURLProtocolStub.requestedHosts().contains("127.0.0.1"))

        let tempRoot = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true)
        let before = Set(
            (try? FileManager.default.contentsOfDirectory(atPath: tempRoot.path))?
                .filter { $0.hasPrefix("CFNetworkDownload_") } ?? [])

        do {
            _ = try await ParallelRangeDownloader.download(
                from: URL(string: "https://models.example/error")!,
                session: session,
                progress: { _ in })
            XCTFail("500 response must fail")
        } catch ParallelRangeDownloader.DownloadError.httpStatus(let status) {
            XCTAssertEqual(status, 500)
        }

        let after = Set(
            (try? FileManager.default.contentsOfDirectory(atPath: tempRoot.path))?
                .filter { $0.hasPrefix("CFNetworkDownload_") } ?? [])
        XCTAssertTrue(after.subtracting(before).isEmpty, "non-2xx download leaked temp file: \(after.subtracting(before))")
    }

    func testHuggingFaceClientAndModelScopeListingsRefuseLoopbackRedirect() async {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RedirectGuardURLProtocolStub.self]
        let session = DownloadURLSession.make(configuration: configuration)
        defer { session.invalidateAndCancel() }

        RedirectGuardURLProtocolStub.configure { _ in
            (302, ["Location": "https://127.0.0.1:18080/secret"], Data())
        }

        let client = HuggingFaceAPIClient(session: session)
        do {
            _ = try await client.files(modelID: "owner/repo")
            XCTFail("loopback redirect must fail")
        } catch HuggingFaceAPIClient.APIError.http(let status) {
            XCTAssertEqual(status, 302)
        } catch {
            XCTFail("unexpected error: \(error)")
        }

        let listing = await ModelScopeListings().files(in: "owner/repo", session: session)
        XCTAssertNil(listing)
        XCTAssertFalse(RedirectGuardURLProtocolStub.requestedHosts().contains("127.0.0.1"))
    }

    func testKokoroInstallRejectsNon2xxRedirectAndStagesAtomically() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("kokoro-install-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let modelsRoot = root.appendingPathComponent("sherpa-models", isDirectory: true)
        let dir = modelsRoot.appendingPathComponent("kokoro-multi-lang-v1_0", isDirectory: true)

        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RedirectGuardURLProtocolStub.self]
        let session = DownloadURLSession.make(configuration: configuration)
        defer { session.invalidateAndCancel() }

        RedirectGuardURLProtocolStub.configure { request in
            switch request.url?.path {
            case "/error.tar.bz2":
                return (503, [:], Data("unavailable".utf8))
            case "/redirect.tar.bz2":
                return (302, ["Location": "http://127.0.0.1:18080/secret.tar.bz2"], Data())
            default:
                return (404, [:], Data())
            }
        }

        do {
            try await KokoroSpeechEngine.installModel(
                from: URL(string: "https://models.example/error.tar.bz2")!,
                into: dir,
                modelsRoot: modelsRoot,
                expectedBytes: 11,
                expectedSHA256: String(repeating: "a", count: 64),
                session: session)
            XCTFail("non-2xx must fail")
        } catch KokoroSpeechEngine.SpeechError.modelUnavailable {}
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: modelsRoot.path), [])

        do {
            try await KokoroSpeechEngine.installModel(
                from: URL(string: "https://models.example/redirect.tar.bz2")!,
                into: dir,
                modelsRoot: modelsRoot,
                expectedBytes: 11,
                expectedSHA256: String(repeating: "a", count: 64),
                session: session)
            XCTFail("loopback redirect must fail")
        } catch KokoroSpeechEngine.SpeechError.modelUnavailable {}
        XCTAssertFalse(RedirectGuardURLProtocolStub.requestedHosts().contains("127.0.0.1"))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: modelsRoot.path), [])

        let incompleteArchive = try makeBzip2Archive(
            in: root,
            folderName: "kokoro-multi-lang-v1_0",
            files: ["model.onnx": Data("partial".utf8)])
        let incompleteData = try Data(contentsOf: incompleteArchive)
        let incompleteDigest = try SHA256Verifier.hexDigest(of: incompleteArchive)

        let completeArchive = try makeBzip2Archive(
            in: root,
            folderName: "kokoro-multi-lang-v1_0",
            files: [
                "model.onnx": Data("model".utf8),
                "voices.bin": Data("voices".utf8),
                "tokens.txt": Data("tokens".utf8),
                "espeak-ng-data/phontab": Data("espeak".utf8),
                "lexicon-us-en.txt": Data("en".utf8),
                "lexicon-zh.txt": Data("zh".utf8),
            ])
        let completeData = try Data(contentsOf: completeArchive)
        let completeDigest = try SHA256Verifier.hexDigest(of: completeArchive)

        RedirectGuardURLProtocolStub.configure { request in
            switch request.url?.path {
            case "/incomplete.tar.bz2":
                return (200, ["Content-Length": "\(incompleteData.count)"], incompleteData)
            case "/complete.tar.bz2":
                return (200, ["Content-Length": "\(completeData.count)"], completeData)
            default:
                return (404, [:], Data())
            }
        }

        do {
            try await KokoroSpeechEngine.installModel(
                from: URL(string: "https://models.example/incomplete.tar.bz2")!,
                into: dir,
                modelsRoot: modelsRoot,
                expectedBytes: Int64(incompleteData.count),
                expectedSHA256: incompleteDigest,
                session: session)
            XCTFail("incomplete archive must fail before publishing")
        } catch KokoroSpeechEngine.SpeechError.modelUnavailable {}
        XCTAssertFalse(FileManager.default.fileExists(atPath: dir.path))
        let afterIncomplete = try FileManager.default.contentsOfDirectory(atPath: modelsRoot.path)
        XCTAssertTrue(afterIncomplete.allSatisfy { !$0.hasPrefix(".install-") && !$0.hasSuffix(".tar.bz2") })

        try await KokoroSpeechEngine.installModel(
            from: URL(string: "https://models.example/complete.tar.bz2")!,
            into: dir,
            modelsRoot: modelsRoot,
            expectedBytes: Int64(completeData.count),
            expectedSHA256: completeDigest,
            session: session)
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.appendingPathComponent("model.onnx").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.appendingPathComponent("espeak-ng-data/phontab").path))
        let afterComplete = try FileManager.default.contentsOfDirectory(atPath: modelsRoot.path)
        XCTAssertFalse(afterComplete.contains { $0.hasPrefix(".install-") || $0.hasSuffix(".tar.bz2") })
    }

    func testNemotronPrepareRefusesDownloadInUnitTests() async throws {
        guard UITestRuntime.isUnitTesting else {
            throw XCTSkip("requires hosted unit-test environment")
        }
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("nemotron-refuse-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        do {
            _ = try await NemotronDiarizationModels.prepare(appSupport: root)
            XCTFail("unit tests must never download diarization models")
        } catch is UITestRuntime.RefusedUnitTestDownload {}
        XCTAssertEqual(UITestRuntime.takeRefusedUnitTestDownloads(), ["the speaker diarization model"])
    }

    private func makeBzip2Archive(in root: URL, folderName: String, files: [String: Data]) throws -> URL {
        let staging = root.appendingPathComponent("src-\(UUID().uuidString)", isDirectory: true)
        let folder = staging.appendingPathComponent(folderName, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for (relative, data) in files {
            let destination = folder.appendingPathComponent(relative)
            try FileManager.default.createDirectory(
                at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: destination)
        }
        let archive = root.appendingPathComponent("archive-\(UUID().uuidString).tar.bz2")
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        process.arguments = ["-cjf", archive.path, "-C", staging.path, folderName]
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        return archive
    }
}

private final class RedirectGuardURLProtocolStub: URLProtocol {
    typealias Handler = @Sendable (URLRequest) -> (status: Int, headers: [String: String], body: Data)

    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: Handler = { _ in (404, [:], Data()) }
    nonisolated(unsafe) private static var hosts: [String] = []

    static func configure(_ handler: @escaping Handler) {
        lock.lock()
        self.handler = handler
        hosts = []
        lock.unlock()
    }

    static func requestedHosts() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return hosts
    }

    static func reset() {
        lock.lock()
        handler = { _ in (404, [:], Data()) }
        hosts = []
        lock.unlock()
    }

    override static func canInit(with request: URLRequest) -> Bool { true }
    override static func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let currentHandler: Handler = Self.lock.withLock {
            if let host = request.url?.host?.lowercased() {
                Self.hosts.append(host)
            }
            return Self.handler
        }
        let (status, headers, body) = currentHandler(request)
        guard let url = request.url,
              let response = HTTPURLResponse(
                  url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        if (300..<400).contains(status),
           let location = headers["Location"],
           let target = URL(string: location, relativeTo: url)?.absoluteURL {
            var redirected = URLRequest(url: target)
            redirected.httpMethod = request.httpMethod
            client?.urlProtocol(self, wasRedirectedTo: redirected, redirectResponse: response)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        if !body.isEmpty {
            client?.urlProtocol(self, didLoad: body)
        }
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
