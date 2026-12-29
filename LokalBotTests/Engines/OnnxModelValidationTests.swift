import XCTest
@testable import LokalBot

final class OnnxModelValidationTests: XCTestCase {
    func testPeelUsesTheEnglishInt8Transducer() throws {
        let choice = TranscriptionModelChoice.peelListen1
        XCTAssertEqual(try JSONDecoder().decode(TranscriptionModelChoice.self, from: JSONEncoder().encode(choice)), choice)
        XCTAssertEqual(choice.rawValue, "peel-listen-1")
        XCTAssertFalse(choice.isLegacy)
        XCTAssertFalse(choice.isRemote)
        XCTAssertFalse(choice.acceptsVocabularyPrompt)
        XCTAssertEqual(choice.sizeLabel, "71 MB")
        for language in TranscriptionLanguage.allCases {
            let supported = language == .auto || language == .en
            XCTAssertEqual(choice.isLanguageSelectable(language), supported)
            if supported {
                XCTAssertNoThrow(try choice.validateLanguage(language.code))
            } else {
                XCTAssertThrowsError(try choice.validateLanguage(language.code))
            }
        }
        let model = OnnxTranscriptionEngine.Model.peelListen1
        let folder = URL(fileURLWithPath: "/tmp/Peel Listen")
        let arguments = OnnxTranscriptionEngine.peelArguments(in: folder)
        XCTAssertTrue(arguments.contains("--model-type=transducer"))
        XCTAssertTrue(arguments.contains("--decoding-method=modified_beam_search"))
        XCTAssertTrue(arguments.contains("--max-active-paths=4"))
        for file in model.pinnedFiles {
            XCTAssertEqual(model.downloadURL(for: file).absoluteString,
                           "https://huggingface.co/BananaPeelLabs/peel-listen-1/resolve/\(model.revision)/\(file.name)")
            XCTAssertTrue(arguments.contains { $0.hasSuffix("=\(folder.appendingPathComponent(file.name).path)") })
        }
    }

    func testPeelRestoresCaseAndPunctuation() {
        XCTAssertEqual(OnnxTranscriptionEngine.peelText("hello<cap><,> does the api <upp> work<?> yes <cap> <.>"),
                       "Hello, does the API work? Yes.")
        XCTAssertEqual(OnnxTranscriptionEngine.peelText("<cap> <unk><.>"), "")
        XCTAssertEqual(OnnxTranscriptionEngine.peelText("i'm<cap> ready<.>"), "I'm ready.")
    }

    func testInterruptedOrCorruptModelNeverCountsAsPrepared() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("onnx-install-\(UUID())")
        defer { try? FileManager.default.removeItem(at: directory) }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let weights = directory.appendingPathComponent("model.int8.onnx")
        try Data().write(to: weights)
        XCTAssertFalse(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: .senseVoice))
        try Data("weights".utf8).write(to: weights)
        XCTAssertThrowsError(try OnnxTranscriptionEngine.markInstalled(in: directory, model: .senseVoice))
        try Data("tokens".utf8).write(to: directory.appendingPathComponent("tokens.txt"))
        try OnnxTranscriptionEngine.markInstalled(in: directory, model: .senseVoice)
        XCTAssertTrue(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: .senseVoice))
        XCTAssertFalse(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: .gigaamRussian))
        try Data("corrupt".utf8).write(to: weights)
        XCTAssertFalse(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: .senseVoice))
    }

    func testLegacyArchiveReceiptRemainsInstalled() throws {
        for model in [OnnxTranscriptionEngine.Model.senseVoice, .gigaamRussian] {
            let directory = FileManager.default.temporaryDirectory
                .appendingPathComponent("onnx-legacy-\(UUID())")
            defer { try? FileManager.default.removeItem(at: directory) }
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let weights = directory.appendingPathComponent("model.int8.onnx")
            let tokens = directory.appendingPathComponent("tokens.txt")
            try Data("weights".utf8).write(to: weights)
            try Data("tokens".utf8).write(to: tokens)
            let legacyReceipt: [String: Any] = [
                "archiveSHA256": try XCTUnwrap(model.legacyArchiveSHA256),
                "files": [
                    "model.int8.onnx": [
                        "sha256": try NativeRuntimeInstaller.sha256(weights),
                        "bytes": 7,
                    ],
                    "tokens.txt": [
                        "sha256": try NativeRuntimeInstaller.sha256(tokens),
                        "bytes": 6,
                    ],
                ],
            ]
            let data = try JSONSerialization.data(withJSONObject: legacyReceipt)
            try data.write(to: directory.appendingPathComponent(".lokalbot-model.json"))
            XCTAssertTrue(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: model))
            let other: OnnxTranscriptionEngine.Model = model == .senseVoice ? .gigaamRussian : .senseVoice
            XCTAssertFalse(OnnxTranscriptionEngine.isModelInstalled(in: directory, model: other))
        }
    }
}
