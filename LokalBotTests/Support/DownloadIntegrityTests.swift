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
