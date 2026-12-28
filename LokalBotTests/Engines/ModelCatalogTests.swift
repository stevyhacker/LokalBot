import XCTest
@testable import LokalBot

final class ModelCatalogTests: XCTestCase {
    func testCatalogIDsAreUnique() {
        let ids = ModelCatalog.entries.map(\.id)
        XCTAssertEqual(ids.count, Set(ids).count)
    }

    func testCatalogFileNamesAreUnique() {
        let names = ModelCatalog.entries.flatMap(\.allManagedFiles).map(\.fileName)
        XCTAssertEqual(names.count, Set(names).count)
    }

    func testCompactFallbackModelExistsInCatalog() {
        XCTAssertNotNil(ModelCatalog.entry(id: ModelCatalog.compactFallbackID))
    }

    func testRecommendedCotypingModelExistsInCatalog() {
        XCTAssertNotNil(ModelCatalog.entry(id: ModelCatalog.recommendedCotypingID))
    }

    func testQualityCotypingModelIsPinnedAndOnlyOfferedForAutocomplete() throws {
        let entry = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.qualityCotypingID))
        XCTAssertEqual(entry.id, "gemma4-e2b-lokalbot-v4-q5")
        XCTAssertEqual(entry.fileName, "Gemma-4-E2B-LokalBot-v4-i1-Q5_K_M-pleQ4K.gguf")
        XCTAssertEqual(entry.sizeBytes, 3_021_725_952)
        XCTAssertEqual(entry.sha256, "fac8a71506ef985292edb5c1ef190ea07288a6cca2aba0428b07d0f5feefbdf4")
        XCTAssertTrue(entry.url.contains("/resolve/58300b1a9d5545fe8225e73e6dc72db3cb5090c4/"))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: []).contains(entry))
        XCTAssertFalse(ModelCatalog.mainLLMEntries(custom: []).contains(entry))
        let previousV4 = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.previousV4QualityCotypingID))
        XCTAssertEqual(previousV4.id, "gemma4-e2b-lokalbot-v4")
        XCTAssertEqual(previousV4.fileName, "Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf")
        XCTAssertEqual(previousV4.sizeBytes, 3_845_323_008)
        XCTAssertEqual(previousV4.sha256, "ea8c01dd28abaae0a6664eb9c1324f6bf6cd0ffef99dace496510f7cceb40581")
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).contains(previousV4))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: [previousV4.id]).contains(previousV4))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], keeping: previousV4.id).contains(previousV4))
        XCTAssertFalse(ModelCatalog.mainLLMEntries(custom: []).contains(previousV4))
        let stock = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.previousQualityCotypingID))
        XCTAssertEqual(stock.fileName, "gemma-4-E2B.i1-Q6_K.gguf")
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).contains(stock))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: [stock.id]).contains(stock))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], keeping: stock.id).contains(stock))
        XCTAssertFalse(ModelCatalog.mainLLMEntries(custom: []).contains(stock))
        XCTAssertEqual(AppSettings().cotypingBuiltInModelID, entry.id)
        XCTAssertEqual(ModelCatalog.recommendedCotypingID, entry.id)
        XCTAssertEqual(ModelCatalog.recommendedCotypingLicenseURL.absoluteString,
                       "https://ai.google.dev/gemma/apache_2")
    }

    func testLightweightCotypingModelKeepsBenchmarkedLFMQuant() throws {
        let entry = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.lightweightCotypingID))
        XCTAssertEqual(entry.id, "lfm2.5-1.2b-instruct")
        XCTAssertEqual(entry.fileName, "LFM2.5-1.2B-Instruct-Q4_K_M.gguf")
        XCTAssertTrue(entry.url.contains("LFM2.5-1.2B-Instruct-Q4_K_M.gguf"))
        XCTAssertEqual(entry.sizeBytes, 730_895_584)
        XCTAssertEqual(entry.sizeGB, 0.73)
    }

    func testRecommendedSummarizationAndMaximumQualityModelsExist() {
        XCTAssertNotNil(ModelCatalog.entry(id: ModelCatalog.recommendedSummarizationID))
        XCTAssertNotNil(ModelCatalog.entry(id: ModelCatalog.defaultSummarizationID))
        XCTAssertNotNil(ModelCatalog.entry(id: "qwen3.6-27b"))
        XCTAssertNotNil(ModelCatalog.entry(id: "gemma4-12b"))
        XCTAssertNotNil(ModelCatalog.entry(id: "qwen3.5-4b"))
        XCTAssertNotNil(ModelCatalog.entry(id: "lfm2.5-2.6b"))
        XCTAssertNotNil(ModelCatalog.entry(id: "lfm2.5-1.2b-instruct"))
        XCTAssertNotNil(ModelCatalog.entry(id: "granite-4.1-3b"))
        XCTAssertNotNil(ModelCatalog.entry(id: "ministral-3-3b-instruct-2512"))
    }

    func testInklingIsAnIntegrityPinnedOptInThatNoTierDefaultsTo() throws {
        let entry = try XCTUnwrap(ModelCatalog.entry(id: "inkling-2-mini"))
        XCTAssertEqual(entry.fileName, "Inkling-2-Mini-IQ4_NL.gguf")
        XCTAssertTrue(entry.url.hasPrefix("https://huggingface.co/ggml-org/Inkling-2-Mini-GGUF/resolve/"),
                      "Unsloth's files use a pre-merge layout mainline llama.cpp refuses")
        XCTAssertTrue(entry.url.contains("/e8a2cecf0e78914f07cc27b9be711a9b2c7561d9/"))
        XCTAssertEqual(entry.expectedSHA256, "cbdf3fa9dc50a4124977980f37da4f1fa764b0cfe800d275cd43d26ce2a81af4")
        XCTAssertEqual(entry.sizeBytes, 17_627_940_768)
        XCTAssertNotEqual(ModelCatalog.defaultSummarizationID, entry.id)
        XCTAssertNotEqual(ModelCatalog.recommendedSummarizationID, entry.id)
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).map(\.id).contains(entry.id))
    }

    func testMuseGlimmer15IsIntegrityPinnedWithDFlash2DraftAndOptInOnly() throws {
        let entry = try XCTUnwrap(ModelCatalog.entry(id: "muse-glimmer-1.5-30b"))
        XCTAssertEqual(entry.displayName, "Muse Glimmer 1.5 30B")
        XCTAssertEqual(entry.fileName, "Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        XCTAssertEqual(entry.draftFileName, "dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        XCTAssertEqual(entry.draftSpecKind, .dflash2)
        XCTAssertEqual(entry.files.count, 2)
        XCTAssertEqual(entry.sizeBytes, 17_570_253_632)
        XCTAssertEqual(entry.primaryFileSizeBytes, 15_686_273_440)
        XCTAssertEqual(entry.files.compactMap(\.sizeBytes).reduce(0, +), 17_570_253_632)
        XCTAssertEqual(entry.expectedSHA256, "ded20b3bb3e98b9872a53e6e4c59b4b2e4c77d793c9559ac5c534d415addeb91")
        XCTAssertEqual(entry.additionalFiles.first?.sha256, "f60ab6dee1087d830cea161e8b9aa0190fe4e1dd857a78caa892aa2664f461d2")
        XCTAssertEqual(entry.visionProjector?.fileName, "mmproj-Muse-Glimmer-1.5-30B-INT4.gguf")
        XCTAssertEqual(entry.residentSizeGB, 19.0)
        XCTAssertNotEqual(ModelCatalog.defaultSummarizationID, entry.id)
        XCTAssertNotEqual(ModelCatalog.recommendedSummarizationID, entry.id)
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).map(\.id).contains(entry.id))

        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("glimmer-draft-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let modelURL = dir.appendingPathComponent(entry.fileName)
        let draftURL = dir.appendingPathComponent(try XCTUnwrap(entry.draftFileName))
        try Data("gguf".utf8).write(to: modelURL)
        XCTAssertNil(MainLLMRuntimePolicy.draftModelURL(forModelURL: modelURL))
        try Data("draft".utf8).write(to: draftURL)
        XCTAssertEqual(MainLLMRuntimePolicy.draftModelURL(forModelURL: modelURL), draftURL)
    }

    func testExperimentalLFM26BArtifactIsIntegrityPinned() throws {
        let entry = try XCTUnwrap(ModelCatalog.entry(id: "lfm2.5-2.6b"))
        XCTAssertEqual(entry.fileName, "LFM2.5-2.6B-Q4_K_M.gguf")
        XCTAssertEqual(entry.sizeBytes, 1_674_454_848)
        XCTAssertEqual(
            entry.sha256,
            "79fdf00351b46cf26f020aead28d01889886be87c55fa0eb907e6f9b00bfee14")
        XCTAssertTrue(entry.url.contains("/resolve/b22e29ebf6249a8c9fcdda36914743e9980595c4/"))
    }

    func testExperimentalLFM26BUsesVendorSamplingProfile() throws {
        let overrides = MainLLMRuntimePolicy.requestOverrides(for: "lfm2.5-2.6b")
        XCTAssertEqual(overrides["temperature"] as? Double, 0.1)
        XCTAssertEqual(overrides["top_k"] as? Int, 50)
        XCTAssertEqual(overrides["repeat_penalty"] as? Double, 1.1)
        XCTAssertTrue(MainLLMRuntimePolicy.requestOverrides(for: "qwen3.5-4b").isEmpty)
    }

    func testExperimentalSmallMainLLMArtifactsAreIntegrityPinned() throws {
        let granite = try XCTUnwrap(ModelCatalog.entry(id: "granite-4.1-3b"))
        XCTAssertEqual(granite.fileName, "granite-4.1-3b-Q4_K_M.gguf")
        XCTAssertEqual(granite.sizeBytes, 2_099_501_664)
        XCTAssertEqual(
            granite.sha256,
            "662b0626cd58f443baea23559b469df6576a81d349649c59413b36a9fb32eb29")
        XCTAssertTrue(granite.url.contains("/resolve/ab4701481089b58a082ef63cc1cee738887293ff/"))

        let ministral = try XCTUnwrap(
            ModelCatalog.entry(id: "ministral-3-3b-instruct-2512"))
        XCTAssertEqual(
            ministral.fileName,
            "Ministral-3-3B-Instruct-2512-Q4_K_M.gguf")
        XCTAssertEqual(ministral.sizeBytes, 2_147_023_008)
        XCTAssertEqual(
            ministral.sha256,
            "9ed150d4367e68df0ac8e1540f6ddc65b42d0ee26378329d1ecbca60f93fc5f8")
        XCTAssertTrue(ministral.url.contains("/resolve/eb599d408350ea2bb60452cb86be7c7b2fc28227/"))
    }

    func testMinistralUsesVendorLowTemperatureProfile() {
        let overrides = MainLLMRuntimePolicy.requestOverrides(
            for: "ministral-3-3b-instruct-2512")
        XCTAssertEqual(overrides["temperature"] as? Double, 0.05)
        XCTAssertEqual(overrides.count, 1)
    }

    func testFreshSettingsDefaultToQwen35FourBOnEveryMac() throws {
        XCTAssertEqual(ModelCatalog.defaultSummarizationID, "qwen3.5-4b-lokalbot-v4")
        XCTAssertEqual(AppSettings().builtInModelID, ModelCatalog.defaultSummarizationID)
        let entry = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.defaultSummarizationID))
        XCTAssertEqual(entry.fileName, "Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        XCTAssertEqual(entry.sizeBytes, 2_741_241_952)
        XCTAssertEqual(entry.sha256, "678f3d49c92ece8cd9425bad9e30cd626d35149b00f5dc2b661cb78ad9346ab0")
        XCTAssertTrue(entry.url.contains("/resolve/b7c9e3308abcf996350e35c9dc97d9590bf6a00a/"))
        XCTAssertTrue(ModelCatalog.mainLLMEntries(custom: []).contains(entry))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).contains(entry))
        XCTAssertEqual(entry.files.count, 1)
        XCTAssertEqual(entry.allManagedFiles.count, 2)
        XCTAssertEqual(entry.draftFileName, "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        XCTAssertEqual(entry.draftSpecKind, .mtp)
        let optionalDraft = try XCTUnwrap(entry.optionalDraftFile)
        XCTAssertEqual(optionalDraft.fileName, "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        XCTAssertEqual(optionalDraft.sizeBytes, 607_067_488)
        XCTAssertEqual(
            optionalDraft.sha256,
            "8aaa0659add1fbcf8f58cda5c237e03058b04b80270dba8ceb781bd5155dfd63")
        XCTAssertTrue(
            optionalDraft.url.contains("/resolve/785b4d5d8f97943c28411eb706a49321d5b9dd9a/"))

        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("qwen35-mtp-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let modelURL = models.appendingPathComponent(entry.fileName)
        let mtpURL = models.appendingPathComponent(optionalDraft.fileName)
        try Data("GGUFxxxx".utf8).write(to: modelURL)
        XCTAssertEqual(ModelCatalog.localURL(for: entry, storage: storage), modelURL)
        XCTAssertNil(MainLLMRuntimePolicy.draftModelURL(forModelURL: modelURL))

        try Data("GGUF-mtp".utf8).write(to: mtpURL)
        XCTAssertEqual(ModelCatalog.localURL(for: entry, storage: storage), modelURL)
        XCTAssertNil(MainLLMRuntimePolicy.draftModelURL(forModelURL: modelURL))
    }

    func testLightweightPresetUsesQwen35TwoBLokalBotV4() throws {
        XCTAssertEqual(ModelCatalog.compactFallbackID, "qwen3.5-2b-lokalbot-v4")
        XCTAssertEqual(ModelCatalog.previousCompactFallbackID, "qwen3.5-0.8b")
        XCTAssertEqual(ModelStackPreset.lightweight.mainModelID, ModelCatalog.compactFallbackID)
        let entry = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.compactFallbackID))
        XCTAssertEqual(entry.displayName, "Qwen3.5 2B (LokalBot v4)")
        XCTAssertEqual(entry.fileName, "Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf")
        XCTAssertEqual(entry.sizeBytes, 1_285_208_032)
        XCTAssertEqual(entry.sha256, "034cc622fa591ed3244a32443c0f7800e938c3d3c46b82a49e968d3e188157e2")
        XCTAssertTrue(entry.url.contains("/resolve/4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959/"))
        XCTAssertFalse(entry.isLegacy)
        XCTAssertTrue(ModelCatalog.mainLLMEntries(custom: []).contains(entry))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: []).contains(entry))
        let legacy = try XCTUnwrap(ModelCatalog.entry(id: ModelCatalog.previousCompactFallbackID))
        XCTAssertTrue(legacy.isLegacy)
    }

    func testQwenASRModelsAreRunnableChoices() {
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.qwenASR17BLokalBotV5))
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.qwenASR17BLokalBotV3))
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.qwenASR17B))
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.qwenASR06BLokalBotV1))
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.qwenASR06B))
        XCTAssertEqual(TranscriptionModelChoice.recommended, .qwenASR17BLokalBotV5)
        XCTAssertEqual(AppSettings().transcriptionModel, .qwenASR17BLokalBotV5)
        XCTAssertEqual(ModelStackPreset.recommended.transcription, .qwenASR17BLokalBotV5)
        XCTAssertEqual(ModelStackPreset.recommended.patch.transcription, .qwenASR17BLokalBotV5)
        XCTAssertEqual(ModelStackPreset.lightweight.transcription, .qwenASR06BLokalBotV1)
        XCTAssertEqual(TranscriptionModelChoice.qwenASR17BLokalBotV5.displayName, "Qwen3-ASR 1.7B (LokalBot v5)")
        XCTAssertEqual(TranscriptionModelChoice.qwenASR17BLokalBotV3.displayName, "Qwen3-ASR 1.7B (LokalBot v3)")
        XCTAssertEqual(TranscriptionModelChoice.qwenASR17B.displayName, "Qwen3-ASR 1.7B")
        XCTAssertEqual(TranscriptionModelChoice.qwenASR06BLokalBotV1.displayName, "Qwen3-ASR 0.6B (LokalBot v1)")
        XCTAssertEqual(TranscriptionModelChoice.qwenASR06B.displayName, "Qwen3-ASR 0.6B")
    }

    func testParakeetUltraIsSelectableAndPersistsWithoutReplacingExistingChoices() throws {
        let choice = TranscriptionModelChoice.parakeetUltra
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(choice))
        XCTAssertFalse(choice.isLegacy)
        XCTAssertTrue((choice.engine as? ParakeetEngine) === ParakeetEngine.ultra)
        XCTAssertEqual(choice.engine.displayName, "Parakeet Ultra 0.6B")
        XCTAssertFalse(choice.acceptsVocabularyPrompt)
        XCTAssertFalse(choice.engine.supportsStreaming)
        XCTAssertEqual(choice.engine.speakerAttribution, .regions)

        let decoder = JSONDecoder()
        for (rawValue, expected) in [("parakeet-ultra", choice), ("parakeet-v3", .parakeetV3), ("parakeet-v2", .parakeetV2)] {
            let decoded = try decoder.decode(TranscriptionModelChoice.self, from: JSONEncoder().encode(rawValue))
            XCTAssertEqual(decoded, expected)
        }
        var settings = AppSettings()
        settings.transcriptionModel = choice
        let restored = try decoder.decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(restored.transcriptionModel, choice)
    }

    func testPresetModelSummaryNamesEveryRoleModel() {
        XCTAssertEqual(ModelStackPreset.recommended.modelSummary,
                       "Transcribe: Qwen3-ASR 1.7B (LokalBot v5), Think: Qwen3.5 4B (LokalBot v4), Autocomplete: Gemma 4 E2B (LokalBot v4)")
        XCTAssertEqual(ModelStackPreset.lightweight.modelSummary,
                       "Transcribe: Qwen3-ASR 0.6B (LokalBot v1), Think: Qwen3.5 2B (LokalBot v4), Autocomplete: LFM2.5 1.2B Instruct")
    }

    func testGraniteSpeechModelIsRunnableChoice() {
        XCTAssertTrue(TranscriptionModelChoice.allCases.contains(.graniteSpeech))
        XCTAssertEqual(TranscriptionModelChoice.graniteSpeech.engine.displayName, "Granite Speech 4.1 2B")
    }

    func testGraniteSpeechFilesUseDedicatedSupportFolder() {
        let root = URL(fileURLWithPath: "/tmp/lokalbot", isDirectory: true)
        XCTAssertEqual(
            GraniteSpeechEngine.modelURL(appSupport: root).path,
            "/tmp/lokalbot/granite-speech/4.1-2b/granite-speech-4.1-2b-Q4_K_M.gguf")
        XCTAssertEqual(
            GraniteSpeechEngine.projectorURL(appSupport: root).path,
            "/tmp/lokalbot/granite-speech/4.1-2b/mmproj-model-f16.gguf")
    }

    func testGraniteSpeechRequestAuthenticatesToPrivateServer() throws {
        let wav = FileManager.default.temporaryDirectory
            .appendingPathComponent("granite-auth-\(UUID().uuidString).wav")
        try Data([0x52, 0x49, 0x46, 0x46]).write(to: wav)
        defer { try? FileManager.default.removeItem(at: wav) }

        let request = try GraniteSpeechEngine.makeTranscriptionRequest(
            serverBaseURL: URL(string: "http://127.0.0.1:17875/v1")!,
            authenticationToken: "granite-secret",
            boundary: "granite-test-boundary",
            wav: wav,
            language: "en")

        XCTAssertEqual(request.url?.absoluteString,
                       "http://127.0.0.1:17875/v1/audio/transcriptions")
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"),
                       "Bearer granite-secret")
        let body = String(decoding: try XCTUnwrap(request.httpBody), as: UTF8.self)
        XCTAssertTrue(body.contains("name=\"language\"\r\n\r\nen\r\n"), body)
    }

    func testGraniteSpeechRequestOmitsLanguageHintInAutoMode() throws {
        let wav = FileManager.default.temporaryDirectory
            .appendingPathComponent("granite-auto-\(UUID().uuidString).wav")
        try Data([0x52, 0x49, 0x46, 0x46]).write(to: wav)
        defer { try? FileManager.default.removeItem(at: wav) }

        let request = try GraniteSpeechEngine.makeTranscriptionRequest(
            serverBaseURL: URL(string: "http://127.0.0.1:17875/v1")!,
            authenticationToken: "granite-secret",
            boundary: "granite-test-boundary",
            wav: wav,
            language: nil)

        let body = String(decoding: try XCTUnwrap(request.httpBody), as: UTF8.self)
        XCTAssertFalse(body.contains("name=\"language\""), body)
    }

    func testLlamaServerParsesServedModelNames() {
        let payload = """
        {
          "models": [{"name":"gemma-4-E4B-UD-Q5_K_XL.gguf","model":"gemma-4-E4B-UD-Q5_K_XL.gguf"}],
          "data": [{"id":"gemma-4-E4B-UD-Q5_K_XL.gguf"}]
        }
        """

        let names = LlamaServer.servedModelNames(from: Data(payload.utf8))

        XCTAssertTrue(names.contains("gemma-4-E4B-UD-Q5_K_XL.gguf"))
    }

    func testCotypingServerContextFitsWindowTextAndDraft() {
        XCTAssertEqual(LlamaServer.cotyping.contextTokens, 4_096)
    }

    func testDownloadURLsAreValid() {
        for entry in ModelCatalog.entries {
            XCTAssertNotNil(URL(string: entry.url), "\(entry.id) has an invalid URL")
        }
    }

    func testCatalogDownloadsAreImmutableAndIntegrityPinned() throws {
        for entry in ModelCatalog.entries {
            for file in entry.allManagedFiles {
                XCTAssertFalse(file.url.contains("/resolve/main/"),
                               "\(entry.id)/\(file.fileName) must pin an immutable Hugging Face revision")
                let digest = try XCTUnwrap(file.sha256, "\(entry.id)/\(file.fileName) needs a SHA-256 digest")
                XCTAssertNotNil(digest.range(of: #"^[0-9a-f]{64}$"#,
                                             options: .regularExpression),
                                "\(entry.id)/\(file.fileName) has an invalid SHA-256 digest")
            }
            if let projector = entry.visionProjector {
                XCTAssertFalse(projector.url.contains("/resolve/main/"),
                               "\(entry.id) projector must pin an immutable revision")
                XCTAssertNotNil(projector.sha256.range(of: #"^[0-9a-f]{64}$"#,
                                                       options: .regularExpression),
                                "\(entry.id) projector has an invalid SHA-256 digest")
            }
        }
    }

    func testKeystrokeScaleEntriesOmitHeavyAndLegacyModels() {
        let ids = ModelCatalog.keystrokeScaleEntries(custom: []).map(\.id)
        XCTAssertEqual(ids, [
            ModelCatalog.recommendedCotypingID,
            ModelCatalog.lightweightCotypingID,
        ])
        XCTAssertFalse(ids.contains("qwen4-35b-a3b"))
        XCTAssertFalse(ids.contains("qwen3.6-35b-a3b"), "17 GB models are not keystroke-scale")
        XCTAssertFalse(ids.contains("qwen3.6-27b"))
        XCTAssertFalse(ids.contains("gemma4-12b"))
        XCTAssertFalse(ids.contains("gemma4-e4b"), "the legacy Gemma quant is superseded")
        XCTAssertFalse(ids.contains("lfm2.5-2.6b"), "always-reasoning models are not for cotyping")
        XCTAssertFalse(ids.contains("granite-4.1-3b"), "Main LLM experiments are not for cotyping")
        XCTAssertFalse(ids.contains("ministral-3-3b-instruct-2512"),
                       "Main LLM experiments are not for cotyping")
        XCTAssertFalse(ids.contains("qwen3.5-2b"), "legacy models stay hidden until downloaded or selected")
        XCTAssertFalse(ids.contains("qwen3.5-2b-lokalbot-v4"))
        XCTAssertFalse(ids.contains("qwen3.5-0.8b"))
        XCTAssertFalse(ids.contains("qwen3.5-4b"))
        XCTAssertFalse(ids.contains("lfm2.5-8b-a1b"))
    }

    func testSuggestedListsPreserveCuratedOrderAndRevealDownloadedLegacyByRole() {
        XCTAssertEqual(ModelCatalog.mainLLMEntries(custom: []).map(\.id), [
            "qwen3.5-4b-lokalbot-v4",
            "qwen3.5-2b-lokalbot-v4",
            "gemma4-12b",
            "qwen4-35b-a3b",
            "muse-glimmer-1.5-30b",
            "inkling-2-mini",
        ])
        XCTAssertEqual(ModelCatalog.keystrokeScaleEntries(custom: []).map(\.id), [
            "gemma4-e2b-lokalbot-v4-q5",
            "lfm2.5-1.2b-instruct",
        ])

        XCTAssertTrue(ModelCatalog.mainLLMEntries(custom: [], downloadedIDs: ["qwen3.6-35b-a3b"])
            .map(\.id).contains("qwen3.6-35b-a3b"))
        XCTAssertTrue(ModelCatalog.mainLLMEntries(custom: [], keeping: ["qwen3.6-27b"])
            .map(\.id).contains("qwen3.6-27b"))
        XCTAssertFalse(ModelCatalog.mainLLMEntries(custom: [], downloadedIDs: ["gemma4-e4b-q5-xl", "lfm2.5-1.2b-instruct"])
            .map(\.id).contains("gemma4-e4b-q5-xl"))
        XCTAssertFalse(ModelCatalog.mainLLMEntries(custom: [], downloadedIDs: ["lfm2.5-1.2b-instruct"])
            .map(\.id).contains("lfm2.5-1.2b-instruct"))

        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["gemma4-e4b-q5-xl"])
            .map(\.id).contains("gemma4-e4b-q5-xl"))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["qwen3.5-4b", "qwen3.5-0.8b", "lfm2.5-8b-a1b"])
            .map(\.id).contains("qwen3.5-4b"))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["qwen3.5-0.8b"])
            .map(\.id).contains("qwen3.5-0.8b"))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["qwen3.5-2b-lokalbot-v4"])
            .map(\.id).contains("qwen3.5-2b-lokalbot-v4"))
        XCTAssertFalse(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["lfm2.5-8b-a1b"])
            .map(\.id).contains("lfm2.5-8b-a1b"))

        XCTAssertTrue(ModelCatalog.mainLLMEntries(custom: [], downloadedIDs: ["qwen3.5-2b"])
            .map(\.id).contains("qwen3.5-2b"))
        XCTAssertTrue(ModelCatalog.keystrokeScaleEntries(custom: [], downloadedIDs: ["qwen3.5-2b"])
            .map(\.id).contains("qwen3.5-2b"))
    }

    func testQwen4IsRecommendedMultiShardModelWithLazyPLEResidency() throws {
        XCTAssertEqual(ModelCatalog.recommendedSummarizationID, "qwen4-35b-a3b")
        let entry = try XCTUnwrap(ModelCatalog.entry(id: "qwen4-35b-a3b"))
        XCTAssertEqual(entry.displayName, "Qwen4 35B-A3B")
        XCTAssertEqual(entry.files.count, 3)
        XCTAssertEqual(entry.sizeBytes, 32_897_838_496)
        XCTAssertEqual(entry.primaryFileSizeBytes, 10_948_032)
        XCTAssertEqual(entry.files.compactMap(\.sizeBytes).reduce(0, +), 32_897_838_496)
        XCTAssertEqual(entry.residentSizeGB, 18.0)
        XCTAssertEqual(entry.memorySizeGB, 18.0)
        XCTAssertFalse(entry.isLegacy)

        let projector = try XCTUnwrap(entry.visionProjector)
        XCTAssertEqual(projector.fileName, "mmproj-Qwen4-35B-A3B-Q8_0.gguf")
        XCTAssertEqual(projector.sizeBytes, 614_194_208)

        let overrides = MainLLMRuntimePolicy.requestOverrides(for: entry.id)
        XCTAssertEqual(overrides["min_p"] as? Double, 0.0)
        XCTAssertEqual(overrides["top_k"] as? Int, 20)

        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("qwen4-shards-\(UUID().uuidString)", isDirectory: true)
        let storage = StorageManager(rootURL: root)
        let models = root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: models, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        XCTAssertNil(ModelCatalog.localURL(for: entry, storage: storage))
        for file in entry.files.prefix(2) {
            try Data("GGUFxxxx".utf8).write(to: models.appendingPathComponent(file.fileName))
        }
        XCTAssertNil(ModelCatalog.localURL(for: entry, storage: storage))
        try Data("GGUFxxxx".utf8).write(to: models.appendingPathComponent(entry.files[2].fileName))
        XCTAssertEqual(ModelCatalog.localURL(for: entry, storage: storage)?.lastPathComponent, entry.fileName)
    }

    func testSuggestedTranscriptionChoicesKeepLegacyModelsHiddenByDefault() {
        let suggested = TranscriptionModelChoice.allCases.filter { !$0.isLegacy && !$0.isRemote }
        XCTAssertEqual(suggested, [
            .qwenASR17BLokalBotV5,
            .qwenASR06BLokalBotV1,
            .parakeetUltra,
            .cohere2Nano,
            .peelListen1,
            .whisperLarge,
            .tinyASR,
            .appleSpeech,
        ])
        for legacy: TranscriptionModelChoice in [
            .qwenASR17BLokalBotV3, .qwenASR17B, .qwenASR06B, .parakeetV3, .parakeetV2,
            .graniteSpeech5, .graniteSpeech, .senseVoice, .gigaamRussian,
            .funASRNano, .cohere,
        ] {
            XCTAssertTrue(legacy.isLegacy, legacy.rawValue)
        }
    }

    func testCustomEntryDecodesLegacyJSONWithoutOptionalFields() throws {
        let payload = """
        {
          "id": "hf:org/repo/model.gguf",
          "displayName": "Custom Model",
          "fileName": "model.gguf",
          "url": "https://huggingface.co/org/repo/resolve/0123456789abcdef0123456789abcdef01234567/model.gguf",
          "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "sizeBytes": 12345,
          "sizeGB": 1.23,
          "blurb": "Custom",
          "disablesThinking": false
        }
        """
        let decoded = try JSONDecoder().decode(ModelCatalog.Entry.self, from: Data(payload.utf8))
        XCTAssertTrue(decoded.additionalFiles.isEmpty)
        XCTAssertNil(decoded.draftFileName)
        XCTAssertNil(decoded.draftSpecKind)
        XCTAssertNil(decoded.optionalDraftFile)
        XCTAssertFalse(decoded.isLegacy)
        XCTAssertNil(decoded.residentSizeGB)
        XCTAssertEqual(decoded.memorySizeGB, 1.23)
    }

    func testKeystrokeScaleEntriesKeepTheActiveSelection() {
        let ids = ModelCatalog.keystrokeScaleEntries(
            custom: [], keeping: "qwen3.6-27b").map(\.id)
        XCTAssertTrue(ids.contains("qwen3.6-27b"),
                      "an existing selection must stay pickable, filter or not")
    }

    func testKeystrokeScaleEntriesAlwaysIncludeCustomModels() {
        let custom = ModelCatalog.Entry(
            id: "my-local-model", displayName: "My local model",
            fileName: "my-local-model.gguf", url: "https://example.invalid/x.gguf",
            sha256: "", sizeBytes: nil, sizeGB: 42, blurb: "",
            disablesThinking: false)
        let ids = ModelCatalog.keystrokeScaleEntries(custom: [custom]).map(\.id)
        XCTAssertTrue(ids.contains("my-local-model"),
                      "user-added models are never filtered, whatever their size")
    }

    func testCatalogDisplayNamesAreUnique() {
        let names = ModelCatalog.entries.map(\.displayName)
        XCTAssertEqual(Set(names).count, names.count,
                       "two catalog entries render identically in pickers: \(names)")
    }
}
