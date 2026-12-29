import XCTest

final class ModelsSettingsUITests: XCTestCase {
    private var fixture: SyntheticFixture.Library!
    private var app: XCUIApplication!
    private var suite: String?

    override func setUpWithError() throws {
        continueAfterFailure = false
        try HostedDisplay.prepareForModelLayouts()
        fixture = try SyntheticFixture.plant()
    }

    override func tearDownWithError() throws {
        app?.terminate()
        UITestHarness.cleanUp(defaultsSuiteName: suite)
        fixture?.cleanUp()
    }

    func testParakeetUltraIsOfferedAndCancelKeepsTheCurrentModel() throws {
        try launch(approved: true)
        let change = app.buttons["models.stack.change.transcribe"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        change.click()
        let currentDetails = app.staticTexts["2.52 GB · llama.cpp, 52 languages/dialects + South Slavic, default LokalBot fine-tune"]
        XCTAssertTrue(currentDetails.waitForExistence(timeout: 5), "Qwen remains the initial selection")

        let search = app.textFields["models.picker.search"]
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.click()
        search.typeText("Parakeet Ultra 0.6B")
        let choice = app.staticTexts.matching(
            NSPredicate(format: "label BEGINSWITH %@ OR value BEGINSWITH %@",
                        "Parakeet Ultra 0.6B (multilingual)", "Parakeet Ultra 0.6B (multilingual)")).firstMatch
        XCTAssertTrue(choice.waitForExistence(timeout: 5))
        choice.click()
        let details = app.staticTexts["0.63 GB · 25 European languages, fast multilingual transcription"]
        XCTAssertTrue(details.waitForExistence(timeout: 5))
        let apply = app.buttons["models.picker.apply"]
        XCTAssertTrue(apply.isEnabled)
        XCTAssertEqual(apply.label, "Download and use", "The optional model must be downloaded before activation")
        capture("models-parakeet-ultra-option")

        app.buttons["models.picker.cancel"].click()
        change.click()
        XCTAssertTrue(currentDetails.waitForExistence(timeout: 5), "Cancel must preserve the selected model")
        app.buttons["models.picker.cancel"].click()
    }

    func testWhisperUkrainianSelectionPersistsAfterRelaunch() throws {
        try launch(approved: false, transcriptionModel: "whisper-large-v3-turbo")
        openTranscriptionLanguageOptions()
        UITestHarness.selectSegment("Ukrainian", pickerIdentifier: "settings.transcriptionLanguage", in: app)
        let picker = app.popUpButtons["settings.transcriptionLanguage"]
        XCTAssertTrue(UITestHarness.waitUntil { (picker.value as? String) == "Ukrainian" })
        capture("models-ukrainian-whisper-selected")
        app.buttons["Done"].click()
        app.terminate()
        app = try UITestHarness.relaunch(storageRoot: fixture.root, defaultsSuiteName: XCTUnwrap(suite),
                                        environment: ["LOKALBOT_INITIAL_SECTION": "models", "LOKALBOT_MODELS_DEMO_READY": "1"])
        openTranscriptionLanguageOptions()
        XCTAssertEqual(app.popUpButtons["settings.transcriptionLanguage"].value as? String, "Ukrainian")
    }

    func testUnsupportedModelPreservesUkrainianAndExplainsHowToRecover() throws {
        try launch(approved: false, transcriptionModel: "qwen3-asr-1.7b", transcriptionLanguage: "uk")
        openTranscriptionLanguageOptions()
        let picker = app.popUpButtons["settings.transcriptionLanguage"]
        XCTAssertEqual(picker.value as? String, "Ukrainian", "Changing model must not reset the saved language")
        let explanation = app.staticTexts["models.transcription.languageSupport"]
        XCTAssertTrue(explanation.waitForExistence(timeout: 5))
        let explanationText = explanation.label + " " + (explanation.value as? String ?? "")
        XCTAssertTrue(explanationText.contains("does not support Ukrainian"), explanationText)
        capture("models-ukrainian-unsupported")
        picker.click()
        let ukrainian = app.menuItems["Ukrainian"]
        XCTAssertTrue(ukrainian.waitForExistence(timeout: 3))
        XCTAssertFalse(ukrainian.isEnabled)
        app.menuItems["Auto-detect"].click()
        XCTAssertTrue(UITestHarness.waitUntil { (picker.value as? String) == "Auto-detect" })
    }

    private func openTranscriptionLanguageOptions() {
        let change = app.buttons["models.stack.change.transcribe"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        change.click()
        let advanced = app.buttons["models.picker.advanced"]
        XCTAssertTrue(advanced.waitForExistence(timeout: 5))
        advanced.click()
        let options = app.buttons["Language & vocabulary…"]
        XCTAssertTrue(options.waitForExistence(timeout: 5))
        options.click()
        XCTAssertTrue(app.popUpButtons["settings.transcriptionLanguage"].waitForExistence(timeout: 5))
    }

    func testFunASRFolderClearCanBeCancelledAndPersistsWhenSaved() throws {
        let model = fixture.root.appendingPathComponent("user-model", isDirectory: true)
        try FileManager.default.createDirectory(at: model, withIntermediateDirectories: true)
        let weights = model.appendingPathComponent("keep-weights.onnx")
        try Data([1, 2, 3]).write(to: weights)
        try launch(approved: true, funASRDirectory: model.path)

        let change = app.buttons["models.stack.change.transcribe"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        change.click()
        let clear = app.buttons["models.funasr.clearFolder"]
        XCTAssertTrue(clear.waitForExistence(timeout: 5))
        clear.click()
        let apply = app.buttons["models.picker.apply"]
        XCTAssertTrue(apply.isEnabled, "Clearing a saved path must be saveable even if its files are unavailable")
        XCTAssertEqual(apply.label, "Clear selection")
        app.buttons["models.picker.cancel"].click()
        change.click()
        XCTAssertTrue(clear.waitForExistence(timeout: 5), "Cancel must keep the saved selection")
        clear.click()
        apply.click()
        XCTAssertTrue(app.buttons["models.undo"].waitForExistence(timeout: 5))
        XCTAssertEqual(try Data(contentsOf: weights), Data([1, 2, 3]))
        capture("models-funasr-folder-cleared")

        app.terminate()
        app = try UITestHarness.relaunch(storageRoot: fixture.root, defaultsSuiteName: XCTUnwrap(suite),
                                        environment: ["LOKALBOT_INITIAL_SECTION": "models", "LOKALBOT_MODELS_DEMO_READY": "1"])
        let reopened = app.buttons["models.stack.change.transcribe"]
        XCTAssertTrue(reopened.waitForExistence(timeout: 8))
        reopened.click()
        XCTAssertTrue(app.buttons["models.funasr.chooseFolder"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["models.funasr.clearFolder"].exists)
        XCTAssertFalse(app.staticTexts["models.funasr.folder"].exists, "The empty selection must survive relaunch")
        XCTAssertFalse(app.buttons["models.picker.apply"].isEnabled, "An empty folder cannot activate a model")
        XCTAssertEqual(try Data(contentsOf: weights), Data([1, 2, 3]))
    }

    func testAutocompleteServerIsChosenInTheModelPicker() throws {
        try launch(approved: true)
        let change = app.buttons["models.stack.change.type"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        change.click()

        let catalog = app.descendants(matching: .any)["models.picker.catalog"]
        XCTAssertTrue(catalog.waitForExistence(timeout: 5), "Autocomplete opens on the models for this Mac")
        app.buttons["models.picker.autocomplete.server"].click()

        let url = app.textFields["models.autocompleteServer.url"]
        XCTAssertTrue(url.waitForExistence(timeout: 5))
        XCTAssertTrue(UITestHarness.waitUntil { !catalog.exists }, "The server setup must replace the model list")
        let model = app.textFields["models.autocompleteServer.model"]
        XCTAssertTrue(url.isHittable)
        XCTAssertTrue(model.isHittable)
        XCTAssertTrue(app.secureTextFields["models.autocompleteServer.apiKey"].isHittable)
        let apply = app.buttons["models.picker.apply"]
        XCTAssertFalse(apply.isEnabled, "A server needs a URL and a model")

        url.click()
        url.typeText("http://gpu-box.tail1234.ts.net:8080/v1")
        model.click()
        model.typeText("qwen3-1.7b")
        let consent = app.checkBoxes["models.autocompleteServer.consent"]
        XCTAssertTrue(consent.waitForExistence(timeout: 5))
        XCTAssertTrue(consent.isHittable)
        XCTAssertEqual(consent.value as? Int, 0, "Entering a server must not approve sending it typing")
        XCTAssertFalse(apply.isEnabled, "Typing needs its own approval")
        consent.click()
        XCTAssertTrue(UITestHarness.waitUntil { apply.isEnabled }, "An approved tailnet server can be used")
        capture("models-autocomplete-server")

        apply.click()
        XCTAssertTrue(app.buttons["models.undo"].waitForExistence(timeout: 5))
        UITestHarness.scrollTo(change, in: app, within: app.scrollViews["models.content"])
        change.click()
        XCTAssertTrue(url.waitForExistence(timeout: 5), "The picker reopens on the chosen server")
        XCTAssertEqual(url.value as? String, "http://gpu-box.tail1234.ts.net:8080/v1")
        app.buttons["models.picker.autocomplete.onDevice"].click()
        XCTAssertTrue(catalog.waitForExistence(timeout: 5), "On this Mac brings the model list back")
        app.buttons["models.picker.cancel"].click()
    }

    func testRemoteThinkEditorKeepsConsentExplicit() throws {
        try launch(approved: false)
        let configure = app.buttons["models.stack.change.think"]
        XCTAssertTrue(configure.waitForExistence(timeout: 8))
        configure.click()

        let manage = app.buttons["models.picker.connections"]
        XCTAssertTrue(manage.waitForExistence(timeout: 5))
        XCTAssertEqual(app.textFields["models.picker.modelID"].value as? String, "example/test-model")
        XCTAssertFalse(app.buttons["models.picker.apply"].isEnabled, "An unapproved server must not be selectable")
        manage.click()

        let server = app.textFields["models.serverURL"]
        let model = app.textFields["models.modelID"]
        XCTAssertTrue(server.waitForExistence(timeout: 5))
        XCTAssertEqual(server.value as? String, "https://openrouter.ai/api/v1")
        XCTAssertEqual(model.value as? String, "example/test-model")
        XCTAssertTrue(app.staticTexts["Server URL"].exists)
        XCTAssertTrue(app.staticTexts["Model ID"].exists)
        XCTAssertFalse(app.staticTexts["Main LLM engine"].exists)

        let consent = app.checkBoxes["models.remoteConsent"]
        UITestHarness.scrollTo(consent, in: app, within: app.scrollViews["models.content"])
        XCTAssertEqual(consent.value as? Int, 0, "Opening configuration must not grant consent")
        consent.click()
        XCTAssertTrue(UITestHarness.waitUntil { (consent.value as? Int) == 1 })
        app.buttons["models.back"].click()
        XCTAssertTrue(UITestHarness.waitUntil { !server.exists })
        UITestHarness.scrollTo(app.buttons["models.more.connections"], in: app, within: app.scrollViews["models.content"])
        app.buttons["models.more.connections"].click()
        XCTAssertEqual(model.value as? String, "example/test-model", "Changing pages must preserve the saved model")
        UITestHarness.scrollTo(consent, in: app, within: app.scrollViews["models.content"])
        XCTAssertEqual(consent.value as? Int, 1, "Changing pages must preserve explicit consent")

        UITestHarness.scrollTo(server, in: app, within: app.scrollViews["models.content"])
        server.click()
        server.typeKey("a", modifierFlags: .command)
        server.typeText("https://another.example/v1")
        UITestHarness.scrollTo(consent, in: app, within: app.scrollViews["models.content"])
        XCTAssertEqual(consent.value as? Int, 0, "Consent must remain scoped to the approved origin")
        XCTAssertEqual(model.value as? String, "example/test-model")
        let save = app.buttons["models.connection.save"]
        UITestHarness.scrollTo(save, in: app, within: app.scrollViews["models.content"])
        XCTAssertTrue(save.isEnabled)
        save.click()
        app.buttons["models.back"].click()
        UITestHarness.scrollTo(configure, in: app, within: app.scrollViews["models.content"])
        configure.click()
        XCTAssertTrue(app.buttons["models.picker.apply"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["models.picker.apply"].isEnabled, "A new origin requires its own approval")
        app.buttons["models.picker.connections"].click()
        XCTAssertEqual(server.value as? String, "https://another.example/v1")
        capture("models-remote-consent")
    }

    func testTranscriptionServerSetupReplacesTheModelList() throws {
        try launch(approved: true)
        let change = app.buttons["models.stack.change.transcribe"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        change.click()

        let catalog = app.descendants(matching: .any)["models.picker.catalog"]
        XCTAssertTrue(catalog.waitForExistence(timeout: 5), "Transcribe opens on the models for this Mac")
        app.buttons["models.picker.transcription.server"].click()

        let url = app.textFields["models.remoteTranscription.url"]
        XCTAssertTrue(url.waitForExistence(timeout: 5))
        XCTAssertTrue(UITestHarness.waitUntil { !catalog.exists }, "The server setup must replace the model list")
        XCTAssertTrue(url.isHittable)
        XCTAssertTrue(app.textFields["models.remoteTranscription.model"].isHittable)
        XCTAssertTrue(app.secureTextFields["models.remoteTranscription.apiKey"].isHittable)
        let apply = app.buttons["models.picker.apply"]
        XCTAssertFalse(apply.isEnabled, "A server needs a URL")

        url.click()
        url.typeText("http://gpu-box.tail1234.ts.net:8080/v1")
        let consent = app.checkBoxes["models.remoteTranscription.consent"]
        XCTAssertTrue(consent.waitForExistence(timeout: 5))
        XCTAssertTrue(consent.isHittable)
        XCTAssertEqual(consent.value as? Int, 0, "Entering a server must not approve sending it audio")
        XCTAssertFalse(apply.isEnabled, "Audio needs its own approval")
        consent.click()
        XCTAssertTrue(UITestHarness.waitUntil { apply.isEnabled }, "An approved tailnet server can be used")
        capture("models-transcription-server")

        app.buttons["models.picker.transcription.local"].click()
        XCTAssertTrue(catalog.waitForExistence(timeout: 5), "On this Mac brings the model list back")
        app.buttons["models.picker.cancel"].click()
    }

    func testModelsLayoutAtNarrowAndWideWidths() throws {
        for size in ["1000x700", "1440x900"] {
            for appearance in ["light", "dark"] {
                try launch(approved: true, size: size, appearance: appearance)
                let think = app.buttons["models.stack.change.think"]
                XCTAssertTrue(think.waitForExistence(timeout: 8))
                let transcribe = app.buttons["models.stack.change.transcribe"]
                let autocomplete = app.buttons["models.stack.change.type"]
                for button in [transcribe, think, autocomplete] {
                    XCTAssertTrue(button.isHittable, "All roles should be visible before editing")
                    XCTAssertGreaterThanOrEqual(button.frame.minX, app.windows.firstMatch.frame.minX)
                    XCTAssertLessThanOrEqual(button.frame.maxX, app.windows.firstMatch.frame.maxX)
                }
                XCTAssertFalse(UITestHarness.staticText(containing: "Check passed", in: app).exists,
                               "Configured models must not claim a successful test")
                XCTAssertTrue(UITestHarness.settingsWindow(in: app).exists, "Models is a page of the Settings window")
                XCTAssertFalse(app.descendants(matching: .any)["sidebar.today"].exists,
                               "Launching on Models opens Settings alone, without the main workspace")
                XCTAssertEqual(app.windows.count, 1, "Launching on Models must open one Settings window")
                capture("models-\(size)-\(appearance)-overview")
                think.click()
                XCTAssertTrue(app.textFields["models.picker.modelID"].waitForExistence(timeout: 5))
                XCTAssertTrue(app.buttons["models.picker.cancel"].isHittable)
                capture("models-\(size)-\(appearance)-think")
                app.terminate()
                UITestHarness.cleanUp(defaultsSuiteName: suite)
            }
        }
    }

    func testDeletingDownloadedModelFromModelPickerSheet() throws {
        let modelsDir = fixture.root.appendingPathComponent("models", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        let keepFile = modelsDir.appendingPathComponent("Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        let removableFiles = [
            "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
            "Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf",
            "Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf",
            "mmproj-Qwen4-35B-A3B-Q8_0.gguf",
        ].map { modelsDir.appendingPathComponent($0) }
        try Data("GGUFxxxx".utf8).write(to: keepFile)
        for file in removableFiles {
            try Data("GGUFxxxx".utf8).write(to: file)
        }

        try launch(
            approved: true,
            summarizerBackend: "Built-in (no setup)",
            builtInModelID: "qwen3.5-4b-lokalbot-v4")
        let change = app.buttons["models.stack.change.think"]
        XCTAssertTrue(change.waitForExistence(timeout: 8))
        let downloadedRow = app.buttons["models.more.downloaded"]
        XCTAssertTrue(downloadedRow.waitForExistence(timeout: 5))
        XCTAssertTrue(UITestHarness.waitUntil(timeout: 5) {
            downloadedRow.staticTexts["2"].exists || downloadedRow.label.contains("2")
        })
        capture("models-delete-01-overview")

        change.click()
        let catalog = app.descendants(matching: .any)["models.picker.catalog"]
        XCTAssertTrue(catalog.waitForExistence(timeout: 5))
        capture("models-delete-02-picker-all")

        let downloadedOnly = app.checkBoxes["Downloaded only"]
        XCTAssertTrue(downloadedOnly.waitForExistence(timeout: 5))
        downloadedOnly.click()
        let qwen4Row = app.staticTexts.matching(
            NSPredicate(format: "label BEGINSWITH %@ OR value BEGINSWITH %@",
                        "Qwen4 35B-A3B", "Qwen4 35B-A3B")).firstMatch
        XCTAssertTrue(qwen4Row.waitForExistence(timeout: 5))
        capture("models-delete-03-downloaded-only")

        qwen4Row.click()
        let removeButton = app.buttons["models.picker.removeDownload"]
        XCTAssertTrue(removeButton.waitForExistence(timeout: 5))
        XCTAssertTrue(removeButton.isEnabled)
        capture("models-delete-04-selected-qwen4")

        removeButton.click()
        XCTAssertTrue(UITestHarness.staticText(containing: "Remove downloaded model?", in: app)
            .waitForExistence(timeout: 5))
        capture("models-delete-05-confirm-alert")

        let confirm = app.buttons.matching(
            NSPredicate(format: "label == %@ AND identifier != %@",
                        "Remove download", "models.picker.removeDownload")).firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        confirm.click()

        XCTAssertTrue(UITestHarness.waitUntil(timeout: 8) {
            removableFiles.allSatisfy { !FileManager.default.fileExists(atPath: $0.path) }
        }, "All model shards and unshared vision projector must be removed from disk")
        XCTAssertTrue(FileManager.default.fileExists(atPath: keepFile.path))
        XCTAssertTrue(UITestHarness.waitUntil(timeout: 5) { !qwen4Row.exists })
        capture("models-delete-06-after-delete")

        downloadedOnly.click()
        XCTAssertTrue(qwen4Row.waitForExistence(timeout: 5))
        capture("models-delete-07-not-downloaded")

        app.buttons["models.picker.cancel"].click()
        XCTAssertTrue(UITestHarness.waitUntil(timeout: 5) {
            downloadedRow.staticTexts["1"].exists || downloadedRow.label.contains("1")
        })
        capture("models-delete-08-overview-after")
    }

    private func launch(approved: Bool, size: String = "1180x740", appearance: String = "light", funASRDirectory: String? = nil,
                        transcriptionModel: String? = nil, transcriptionLanguage: String = "auto",
                        summarizerBackend: String = "OpenAI-compatible server",
                        builtInModelID: String? = nil) throws {
        let origins = approved ? "[\"https://openrouter.ai\"]" : "[]"
        let localModel = try funASRDirectory.map {
            "\"transcriptionModel\": \"fun-asr-nano-2512\", \"funASRNanoModelDirectory\": \(String(decoding: try JSONEncoder().encode($0), as: UTF8.self)),"
        } ?? ""
        let transcription = try transcriptionModel.map {
            "\"transcriptionModel\": \(String(decoding: try JSONEncoder().encode($0), as: UTF8.self)),"
        } ?? ""
        let builtIn = try builtInModelID.map {
            "\"builtInModelID\": \(String(decoding: try JSONEncoder().encode($0), as: UTF8.self)),"
        } ?? ""
        let result = try UITestHarness.launch(
            storageRoot: fixture.root,
            suitePrefix: "ModelsSettings",
            settingsJSON: """
            {
              \(localModel)
              \(transcription)
              \(builtIn)
              "transcriptionLanguage": "\(transcriptionLanguage)",
              "menuBarOnly": false, "trackingEnabled": false,
              "screenshotsEnabled": false, "calendarDetectionEnabled": false,
              "semanticSearchEnabled": false, "cotypingEnabled": false,
              "summarizerBackend": "\(summarizerBackend)",
              "openAIBaseURL": "https://openrouter.ai/api/v1",
              "openAIModel": "example/test-model",
              "approvedRemoteInferenceOrigins": \(origins)
            }
            """,
            environment: [
                "LOKALBOT_INITIAL_SECTION": "models",
                "LOKALBOT_MODELS_DEMO_READY": "1",
                "LOKALBOT_CAPTURE_SIZE": size,
                "LOKALBOT_CAPTURE_APPEARANCE": appearance,
            ])
        app = result.app
        suite = result.defaultsSuiteName
        let dimensions = size.split(separator: "x").compactMap { Double($0) }
        XCTAssertTrue(UITestHarness.waitUntil(timeout: 8) {
            let frame = self.app.windows.firstMatch.frame
            return abs(frame.width - dimensions[0]) < 1 && abs(frame.height - dimensions[1]) < 1
        }, "Capture window must reach the requested size")
    }

    private func capture(_ name: String) {
        let attachment = XCTAttachment(screenshot: app.windows.firstMatch.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
