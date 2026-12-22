import XCTest
@testable import LokalBot

@MainActor
final class ModelSettingsTests: XCTestCase {
    private enum PreparationFailure: LocalizedError {
        case expected
        var errorDescription: String? { "Expected download failure" }
    }

    private actor Gate {
        private var released = false
        private var waiter: CheckedContinuation<Void, Never>?
        func wait() async {
            if released { return }
            await withCheckedContinuation { waiter = $0 }
        }
        func release() {
            released = true
            waiter?.resume()
            waiter = nil
        }
    }

    func testSwitchWaitsForPreparationAndPreservesConcurrentPreferenceEdits() async {
        var settings = AppSettings()
        let original = settings.builtInModelID
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
        }
        controller.apply(.init(backend: .builtIn, assistantModelID: "replacement"), title: "Replacement")

        XCTAssertEqual(settings.builtInModelID, original)
        XCTAssertNotNil(controller.pending)
        settings.summaryLanguage = .en
        settings.approvedRemoteInferenceOrigins = ["https://approved.example"]
        let concurrent = settings
        await gate.release()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.builtInModelID, "replacement")
        XCTAssertEqual(settings.summaryLanguage, concurrent.summaryLanguage)
        XCTAssertEqual(settings.approvedRemoteInferenceOrigins, concurrent.approvedRemoteInferenceOrigins)
        XCTAssertNil(controller.failure)
    }

    func testFailedDownloadLeavesCurrentSetupUntouched() async {
        var settings = AppSettings()
        let original = settings
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            throw PreparationFailure.expected
        }
        controller.apply(.init(autocompleteModelID: "replacement"), title: "Replacement")
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings, original)
        XCTAssertEqual(controller.failure, "Expected download failure")
        XCTAssertNotNil(controller.failedChange)
        XCTAssertNil(controller.completed)
    }

    func testNewerSelectionWinsWhenDownloadCompletes() async {
        var settings = AppSettings()
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
        }
        controller.apply(.init(autocompleteModelID: "downloaded-choice"), title: "Downloaded choice")
        settings.cotypingBuiltInModelID = "newer-choice"
        await gate.release()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.cotypingBuiltInModelID, "newer-choice")
        XCTAssertTrue(controller.failure?.contains("newer selection was kept") == true)
    }

    func testCancelledSwitchCannotApplyALateDownload() async {
        var settings = AppSettings()
        let original = settings
        let gate = Gate()
        var prepared = false
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
            prepared = true
        }
        controller.apply(.init(autocompleteModelID: "replacement"), title: "Replacement")
        await Task.yield()
        controller.cancelSwitch()
        await gate.release()
        await waitUntil { prepared }
        await Task.yield()

        XCTAssertEqual(settings, original)
        XCTAssertNil(controller.pending)
        XCTAssertNil(controller.completed)
        XCTAssertNil(controller.failure)
    }

    func testChangedServerCannotActivateAPendingRemoteSwitch() async {
        var settings = AppSettings()
        settings.summarizerBackend = .builtIn
        settings.openAIBaseURL = "https://first.example/v1"
        settings.approvedRemoteInferenceOrigins = ["https://first.example", "https://second.example"]
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
        }
        controller.apply(.init(backend: .openAICompatible, remoteModel: "replacement"), title: "Remote replacement")
        settings.openAIBaseURL = "https://second.example/v1"
        await gate.release()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.summarizerBackend, .builtIn)
        XCTAssertEqual(settings.openAIBaseURL, "https://second.example/v1")
        XCTAssertTrue(controller.failure?.contains("connection changed") == true)
    }

    func testRevokedApprovalCannotActivateAPendingRemoteSwitch() async {
        var settings = AppSettings()
        settings.summarizerBackend = .builtIn
        settings.openAIBaseURL = "https://models.example/v1"
        settings.approvedRemoteInferenceOrigins = ["https://models.example"]
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
        }
        controller.apply(.init(backend: .openAICompatible, remoteModel: "replacement"), title: "Remote replacement")
        settings.approvedRemoteInferenceOrigins = []
        await gate.release()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.summarizerBackend, .builtIn)
        XCTAssertTrue(settings.approvedRemoteInferenceOrigins.isEmpty)
        XCTAssertNotNil(controller.failure)
    }

    func testChangedCustomModelFilesCannotActivateAPreparedID() async {
        var settings = AppSettings()
        let originalID = settings.cotypingBuiltInModelID
        settings.customBuiltInModels = [customEntry(file: "first.gguf")]
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            await gate.wait()
        }
        controller.apply(.init(autocompleteModelID: "custom-test"), title: "Custom replacement")
        settings.customBuiltInModels = [customEntry(file: "second.gguf")]
        await gate.release()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.cotypingBuiltInModelID, originalID)
        XCTAssertEqual(settings.customBuiltInModels.first?.fileName, "second.gguf")
        XCTAssertTrue(controller.failure?.contains("model files or connection changed") == true)
    }

    func testUndoRestoresOnlyTheChangedAssignments() async {
        var settings = AppSettings()
        let originalID = settings.cotypingBuiltInModelID
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in }
        controller.apply(.init(autocompleteModelID: "replacement"), title: "Replacement")
        await waitUntil { controller.pending == nil }
        settings.openAIBaseURL = "https://new.example/v1"
        settings.approvedRemoteInferenceOrigins = ["https://new.example"]
        settings.speechSpeed = 1.5

        controller.undo()
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(settings.cotypingBuiltInModelID, originalID)
        XCTAssertEqual(settings.openAIBaseURL, "https://new.example/v1")
        XCTAssertEqual(settings.approvedRemoteInferenceOrigins, ["https://new.example"])
        XCTAssertEqual(settings.speechSpeed, 1.5)
    }

    func testPreparingAlreadySelectedMissingModelStillRunsPreparation() async {
        var settings = AppSettings()
        var didPrepare = false
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in didPrepare = true }
        controller.apply(.init(autocompleteModelID: settings.cotypingBuiltInModelID), title: "Current model")
        await waitUntil { controller.pending == nil }
        XCTAssertTrue(didPrepare)
    }

    func testClearingFunASRSelectionPersistsWithoutLoadingAndUndoValidatesRestoration() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("clear-funasr-\(UUID())")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let weights = root.appendingPathComponent("user-weights")
        try Data([1, 2, 3]).write(to: weights)
        var settings = AppSettings()
        settings.transcriptionModel = .funASRNano
        settings.funASRNanoModelDirectory = root.path
        let original = settings
        var preparations: [String] = []
        let gate = Gate()
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { patch, current in
            if let choice = patch.transcriptionToPrepare {
                XCTAssertEqual(choice, .funASRNano)
                preparations.append(patch.applying(to: current).funASRNanoModelDirectory)
                await gate.wait()
            }
        }
        controller.apply(.init(funASRNanoDirectory: ""), title: "Clear selection")
        await waitUntil { controller.pending == nil }
        XCTAssertEqual(settings.funASRNanoModelDirectory, "")
        XCTAssertEqual(settings.transcriptionModel, original.transcriptionModel)
        XCTAssertTrue(preparations.isEmpty, "Clearing must not try to load an empty folder")
        let reloaded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(reloaded.funASRNanoModelDirectory, "")
        XCTAssertEqual(try Data(contentsOf: weights), Data([1, 2, 3]))

        controller.undo()
        await waitUntil { !preparations.isEmpty }
        XCTAssertEqual(settings.funASRNanoModelDirectory, "", "Undo must wait until the old model is validated")
        await gate.release()
        await waitUntil { controller.pending == nil }
        XCTAssertEqual(settings, original)
        XCTAssertEqual(preparations, [root.path])
    }

    func testFailedUndoOfClearedFunASRDoesNotRestoreAnUnavailableFolder() async {
        var settings = AppSettings()
        settings.transcriptionModel = .funASRNano
        settings.funASRNanoModelDirectory = "/models/no-longer-available"
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { patch, _ in
            if patch.transcriptionToPrepare != nil { throw PreparationFailure.expected }
        }
        controller.apply(.init(funASRNanoDirectory: ""), title: "Clear selection")
        await waitUntil { controller.pending == nil }
        controller.undo()
        await waitUntil { controller.pending == nil }
        XCTAssertEqual(settings.funASRNanoModelDirectory, "")
        XCTAssertEqual(controller.failure, "Expected download failure")
    }

    func testUnusableSourceFailureOffersNoRetry() async {
        var settings = AppSettings()
        let original = settings
        var preparations = 0
        let controller = ModelSetupController(settings: { settings }, update: { settings = $0 }) { _, _ in
            preparations += 1
            throw ModelDownloadManager.PreparationError.unusableSource("Source refused")
        }
        controller.apply(.init(autocompleteModelID: "unpinned"), title: "Unpinned")
        await waitUntil { controller.pending == nil }

        XCTAssertEqual(controller.failure, "Source refused")
        XCTAssertNil(controller.failedChange)
        controller.retry()
        XCTAssertNil(controller.pending)
        XCTAssertEqual(preparations, 1)
        XCTAssertEqual(settings, original)
    }

    func testOnlyMissingModelsWithRefusedSourcesAreBlocked() {
        let unpinned = ModelCatalog.Entry(
            id: "unpinned", displayName: "Unpinned", fileName: "unpinned.gguf",
            url: "https://huggingface.co/org/repo/resolve/main/unpinned.gguf",
            sizeGB: 1, blurb: "", disablesThinking: false)
        let recommended = ModelCatalog.entry(id: ModelCatalog.recommendedCotypingID)!

        XCTAssertEqual(ModelSettingsPresentation.downloadBlocker(for: unpinned, downloaded: false),
                       ModelDownloadManager.unpinnedHuggingFaceMessage)
        XCTAssertNil(ModelSettingsPresentation.downloadBlocker(for: unpinned, downloaded: true))
        XCTAssertNil(ModelSettingsPresentation.downloadBlocker(for: recommended, downloaded: false))
    }

    func testCustomModelRemovalNeverOrphansAssignmentsOrFiles() {
        let custom = ModelCatalog.Entry(
            id: "hf:org/repo/model.gguf", displayName: "Custom", fileName: "hf-model.gguf",
            url: "https://huggingface.co/org/repo/resolve/main/model.gguf",
            sizeGB: 1, blurb: "", disablesThinking: false)
        var settings = AppSettings()
        settings.customBuiltInModels = [custom]

        XCTAssertEqual(ModelSettingsPresentation.customModelRemoval(custom, in: settings, downloaded: false),
                       .allowed)
        XCTAssertEqual(ModelSettingsPresentation.customModelRemoval(custom, in: settings, downloaded: true),
                       .downloaded)
        settings.summarizerBackend = .openAICompatible
        settings.builtInModelID = custom.id
        settings.dictationCompositionBuiltInModelID = custom.id
        XCTAssertEqual(ModelSettingsPresentation.customModelRemoval(custom, in: settings, downloaded: false),
                       .assigned(["Think", "Dictation composition"]))
        let catalogEntry = ModelCatalog.entry(id: ModelCatalog.recommendedCotypingID)!
        XCTAssertNil(ModelSettingsPresentation.customModelRemoval(catalogEntry, in: settings, downloaded: false))
    }

    func testPresetMatchingDoesNotDescribeACustomRemoteSetupAsLocal() {
        var settings = ModelStackPreset.recommended.patch.applying(to: AppSettings())
        XCTAssertEqual(ModelStackPreset.matching(settings), .recommended)
        settings.summarizerBackend = .openAICompatible
        XCTAssertNil(ModelStackPreset.matching(settings))
        settings = ModelStackPreset.recommended.patch.applying(to: settings)
        settings.cotypingBuiltInModelID = "different"
        XCTAssertNil(ModelStackPreset.matching(settings))
    }

    func testPresetPreservesIndependentDictationModelAndConnectionApprovals() {
        var settings = AppSettings()
        settings.dictationCompositionBuiltInModelID = "qwen3.5-2b"
        settings.approvedRemoteInferenceOrigins = ["https://approved.example"]
        settings.openAIModel = "keep-this-model"
        let result = ModelStackPreset.lightweight.patch.applying(to: settings)

        XCTAssertEqual(result.dictationCompositionBuiltInModelID, "qwen3.5-2b")
        XCTAssertEqual(result.approvedRemoteInferenceOrigins, ["https://approved.example"])
        XCTAssertEqual(result.openAIModel, "keep-this-model")
    }

    func testSharedModelDownloadsAreDeduplicated() {
        let patch = ModelSelectionPatch(backend: .builtIn, assistantModelID: "same",
                                        autocompleteModelID: "same", dictationModelID: "same")
        XCTAssertEqual(patch.localModelIDs(in: AppSettings()), ["same"])
    }

    func testDictationInheritanceShowsTheEffectiveRemoteDestination() {
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://openrouter.ai/api/v1"
        settings.openAIModel = "z-ai/glm-5.3-flash"
        settings.approvedRemoteInferenceOrigins = ["https://openrouter.ai"]
        settings.dictationCompositionBuiltInModelID = ""
        XCTAssertEqual(ModelSettingsPresentation.dictationLabel(settings), "Uses Think · OpenRouter")

        settings.dictationCompositionBuiltInModelID = "qwen3.5-2b"
        XCTAssertTrue(ModelSettingsPresentation.dictationLabel(settings).contains("On this Mac"))
        settings.dictationCompositionBuiltInModelID = "removed-custom-model"
        XCTAssertEqual(ModelSettingsPresentation.dictationLabel(settings), "Uses Think · OpenRouter")
    }

    func testModelUsageIncludesInheritedDictation() {
        var settings = AppSettings()
        settings.summarizerBackend = .builtIn
        settings.builtInModelID = "shared"
        settings.cotypingBuiltInModelID = "shared"
        settings.dictationCompositionBuiltInModelID = ""
        XCTAssertEqual(ModelSettingsPresentation.uses(of: "shared", in: settings),
                       ["Think", "Autocomplete", "Dictation composition"])
    }

    func testCheckIdentityIgnoresUnrelatedPreferencesButTracksRelevantChanges() {
        var settings = AppSettings()
        settings.transcriptionModel = .graniteSpeech
        let original = ModelCheckIdentity(role: .transcribe, settings: settings)
        for _ in 0..<10 { XCTAssertEqual(original, ModelCheckIdentity(role: .transcribe, settings: settings)) }
        settings.speechSpeed = 1.5
        settings.cotypingBuiltInModelID = "another"
        XCTAssertEqual(original, ModelCheckIdentity(role: .transcribe, settings: settings))
        settings.transcriptionLanguage = .en
        XCTAssertNotEqual(original, ModelCheckIdentity(role: .transcribe, settings: settings))
    }

    func testRemoteCheckIdentityTracksCredentialAndApprovalChangesWithoutStoringTheKey() {
        var settings = AppSettings()
        settings.summarizerBackend = .openAICompatible
        settings.openAIBaseURL = "https://models.example/v1"
        settings.openAIModel = "example"
        settings.approvedRemoteInferenceOrigins = ["https://models.example"]
        let first = ModelCheckIdentity(role: .think, settings: settings, apiKey: "synthetic-first-key")
        let second = ModelCheckIdentity(role: .think, settings: settings, apiKey: "synthetic-second-key")
        XCTAssertNotEqual(first, second)
        XCTAssertFalse(first.parts.joined().contains("synthetic-first-key"))
        settings.approvedRemoteInferenceOrigins = []
        XCTAssertNotEqual(first, ModelCheckIdentity(role: .think, settings: settings, apiKey: "synthetic-first-key"))
    }

    func testUnifiedInferenceToggleInvalidatesLocalThinkAndAutocompleteCheckIdentity() {
        var legacy = AppSettings()
        legacy.summarizerBackend = .builtIn
        legacy.unifiedInferenceEnabled = false
        var unified = legacy
        unified.unifiedInferenceEnabled = true

        XCTAssertNotEqual(
            ModelCheckIdentity(role: .think, settings: legacy, environment: [:]),
            ModelCheckIdentity(role: .think, settings: unified, environment: [:])
        )
        XCTAssertNotEqual(
            ModelCheckIdentity(role: .autocomplete, settings: legacy, environment: [:]),
            ModelCheckIdentity(role: .autocomplete, settings: unified, environment: [:])
        )
        XCTAssertEqual(
            ModelCheckIdentity(role: .transcribe, settings: legacy, environment: [:]),
            ModelCheckIdentity(role: .transcribe, settings: unified, environment: [:])
        )
        XCTAssertEqual(
            ModelCheckIdentity(role: .think, settings: legacy, environment: ["LOKALBOT_INFER_LEGACY": "1"]),
            ModelCheckIdentity(role: .think, settings: unified, environment: ["LOKALBOT_INFER_LEGACY": "1"])
        )
        XCTAssertEqual(
            ModelCheckIdentity(role: .think, settings: legacy, environment: ["LOKALBOT_INFER_UNIFIED": "1"]),
            ModelCheckIdentity(role: .think, settings: unified, environment: ["LOKALBOT_INFER_UNIFIED": "1"])
        )
    }

    func testDefaultModelUpgradeOfferTargetsOnlyLegacyDefaultsAndRespectsDismissal() throws {
        let fresh = AppSettings()
        XCTAssertNil(DefaultModelUpgradeOffer.current(settings: fresh, availability: .init()))

        var legacy = AppSettings()
        legacy.builtInModelID = ModelCatalog.previousDefaultSummarizationID
        legacy.cotypingBuiltInModelID = ModelCatalog.previousQualityCotypingID
        legacy.cotypingEnabled = false
        let thinkOnly = try XCTUnwrap(DefaultModelUpgradeOffer.current(settings: legacy, availability: .init()))
        XCTAssertEqual(thinkOnly.items.map(\.role), [.think])
        XCTAssertTrue(thinkOnly.losesShadowImageSupport)
        XCTAssertEqual(thinkOnly.patch.assistantModelID, ModelCatalog.defaultSummarizationID)
        XCTAssertNil(thinkOnly.patch.autocompleteModelID)
        XCTAssertNil(thinkOnly.patch.transcription)

        let withStockAutoOnDisk = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: legacy,
            availability: .init(hasLegacyAutocompleteModel: true)))
        XCTAssertEqual(withStockAutoOnDisk.items.map(\.role), [.think, .autocomplete])
        XCTAssertEqual(withStockAutoOnDisk.patch.autocompleteModelID, ModelCatalog.qualityCotypingID)

        legacy.transcriptionModel = .qwenASR17B
        legacy.cotypingEnabled = true
        let allThree = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: legacy,
            availability: .init(
                qwenASRUpgradeMissingBytes: [.qwenASR17BLokalBotV5: 2_520_744_608])))
        XCTAssertEqual(allThree.items.map(\.role), [.transcribe, .think, .autocomplete])
        XCTAssertEqual(allThree.patch.transcription, .qwenASR17BLokalBotV5)
        XCTAssertGreaterThan(allThree.totalDownloadBytes, 8_000_000_000)

        let alreadyDownloaded = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: legacy,
            availability: .init(
                hasDefaultThinkModel: true,
                hasDefaultAutocompleteModel: true,
                qwenASRUpgradeMissingBytes: [.qwenASR17BLokalBotV5: 0])))
        XCTAssertEqual(alreadyDownloaded.totalDownloadBytes, 0)

        var v3Legacy = AppSettings()
        v3Legacy.transcriptionModel = .qwenASR17BLokalBotV3
        let v3Offer = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: v3Legacy,
            availability: .init(qwenASRUpgradeMissingBytes: [.qwenASR17BLokalBotV5: QwenLlamaASR.accuracyLokalBotV5.totalBytes])))
        XCTAssertEqual(v3Offer.items.map(\.role), [.transcribe])
        XCTAssertEqual(v3Offer.patch.transcription, .qwenASR17BLokalBotV5)
        XCTAssertEqual(v3Offer.totalDownloadBytes, QwenLlamaASR.accuracyLokalBotV5.totalBytes)

        var compactLegacy = AppSettings()
        compactLegacy.transcriptionModel = .qwenASR06B
        let compactOffer = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: compactLegacy,
            availability: .init(qwenASRUpgradeMissingBytes: [.qwenASR06BLokalBotV1: QwenLlamaASR.compactLokalBotV1.model.bytes])))
        XCTAssertEqual(compactOffer.items.map(\.role), [.transcribe])
        XCTAssertFalse(compactOffer.losesShadowImageSupport)
        XCTAssertEqual(compactOffer.patch.transcription, .qwenASR06BLokalBotV1)
        XCTAssertEqual(compactOffer.totalDownloadBytes, QwenLlamaASR.compactLokalBotV1.model.bytes)

        legacy.transcriptionModel = .qwenASR17BLokalBotV5
        legacy.dismissedDefaultModelUpgradeKey = DefaultModelUpgradeOffer.mergedDismissalKey(
            existing: "", dismissing: thinkOnly)
        let afterPartialDismiss = try XCTUnwrap(DefaultModelUpgradeOffer.current(settings: legacy, availability: .init()))
        XCTAssertEqual(afterPartialDismiss.items.map(\.role), [.autocomplete])

        legacy.dismissedDefaultModelUpgradeKey = DefaultModelUpgradeOffer.mergedDismissalKey(
            existing: legacy.dismissedDefaultModelUpgradeKey, dismissing: afterPartialDismiss)
        XCTAssertNil(DefaultModelUpgradeOffer.current(settings: legacy, availability: .init()))

        var compactThinkLegacy = AppSettings()
        compactThinkLegacy.builtInModelID = ModelCatalog.previousCompactFallbackID
        let compactThinkOffer = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: compactThinkLegacy, availability: .init()))
        XCTAssertEqual(compactThinkOffer.items.map(\.role), [.think])
        XCTAssertTrue(compactThinkOffer.losesShadowImageSupport)
        XCTAssertEqual(compactThinkOffer.patch.assistantModelID, ModelCatalog.compactFallbackID)
        XCTAssertEqual(compactThinkOffer.totalDownloadBytes, ModelCatalog.entry(id: ModelCatalog.compactFallbackID)?.sizeBytes)

        let compactThinkDownloaded = try XCTUnwrap(DefaultModelUpgradeOffer.current(
            settings: compactThinkLegacy, availability: .init(hasCompactThinkModel: true)))
        XCTAssertEqual(compactThinkDownloaded.totalDownloadBytes, 0)
        XCTAssertTrue(compactThinkDownloaded.losesShadowImageSupport)

        var custom = AppSettings()
        custom.builtInModelID = ModelCatalog.recommendedSummarizationID
        custom.cotypingBuiltInModelID = ModelCatalog.lightweightCotypingID
        custom.cotypingEnabled = true
        XCTAssertNil(DefaultModelUpgradeOffer.current(settings: custom, availability: .init()))
    }

    private func waitUntil(_ condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(2)
        while !condition(), Date() < deadline { try? await Task.sleep(for: .milliseconds(5)) }
        XCTAssertTrue(condition(), "Timed out waiting for model setup")
    }

    private func customEntry(file: String) -> ModelCatalog.Entry {
        .init(id: "custom-test", displayName: "Custom test", fileName: file,
              url: "https://models.example/\(file)", sizeGB: 1, blurb: "Test fixture", disablesThinking: false)
    }
}
