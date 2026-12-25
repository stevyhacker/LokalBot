import XCTest
@testable import LokalBot

final class OnnxModelValidationTests: XCTestCase {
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
                "archiveSHA256": model.legacyArchiveSHA256,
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
