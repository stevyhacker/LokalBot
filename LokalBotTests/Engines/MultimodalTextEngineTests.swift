import XCTest
@testable import LokalBot

final class MultimodalTextEngineTests: XCTestCase {
    private let sampleImage = ImageAttachment(
        data: Data([0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]),
        mimeType: "image/jpeg",
        label: "Full display screenshot:")

    func testOpenAICompatibleRequestKeepsStringContentWithoutImages() throws {
        let engine = OpenAICompatibleEngine(
            baseURL: URL(string: "https://api.openai.com/v1")!,
            model: "gpt-4o",
            chatDialect: .openAI)
        XCTAssertTrue(engine.supportsVision)

        let request = try engine.makeChatRequest(
            system: "Be concise.",
            prompt: "Hello",
            context: [],
            schema: nil,
            options: TextGenerationOptions(reasoning: .off))
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: request.httpBody ?? Data()) as? [String: Any])
        let messages = try XCTUnwrap(body["messages"] as? [[String: Any]])
        XCTAssertEqual(messages.last?["content"] as? String, "Hello")
    }

    func testOpenAICompatibleRequestEncodesImageAttachments() throws {
        let engine = OpenAICompatibleEngine(
            baseURL: URL(string: "https://api.openai.com/v1")!,
            model: "gpt-4o",
            chatDialect: .openAI)
        let request = try engine.makeChatRequest(
            system: "Be concise.",
            prompt: "What is under my cursor?",
            context: [],
            schema: nil,
            options: TextGenerationOptions(reasoning: .off, images: [sampleImage]))
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: request.httpBody ?? Data()) as? [String: Any])
        let messages = try XCTUnwrap(body["messages"] as? [[String: Any]])
        let parts = try XCTUnwrap(messages.last?["content"] as? [[String: Any]])
        XCTAssertEqual(parts.count, 3)
        XCTAssertEqual(parts[0]["type"] as? String, "text")
        XCTAssertEqual(parts[0]["text"] as? String, "Full display screenshot:")
        XCTAssertEqual(parts[1]["type"] as? String, "image_url")
        let imageURL = try XCTUnwrap(parts[1]["image_url"] as? [String: Any])
        XCTAssertEqual(imageURL["url"] as? String, sampleImage.dataURI)
        XCTAssertEqual(parts[2]["text"] as? String, "What is under my cursor?")
    }

    func testLlamaServerVisionCapabilityRequiresExplicitProjector() {
        let textOnly = OpenAICompatibleEngine(
            baseURL: URL(string: "http://127.0.0.1:8080/v1")!,
            model: "qwen3.5-4b",
            chatDialect: .llamaServer)
        XCTAssertFalse(textOnly.supportsVision)

        let withProjector = OpenAICompatibleEngine(
            baseURL: URL(string: "http://127.0.0.1:8080/v1")!,
            model: "qwen3.5-4b",
            chatDialect: .llamaServer,
            visionSupported: true)
        XCTAssertTrue(withProjector.supportsVision)
    }

    func testAnthropicEngineEncodesBase64ImageBlocks() throws {
        let engine = AnthropicEngine(
            baseURL: URL(string: "https://api.anthropic.com")!,
            model: "claude-sonnet-4-6",
            apiKey: "test-key")
        XCTAssertTrue(engine.supportsVision)

        let request = try engine.makeRequest(
            system: "System",
            prompt: "Explain this chart",
            context: ["Earlier context"],
            schema: nil,
            options: TextGenerationOptions(reasoning: .off, images: [sampleImage]))
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: request.httpBody ?? Data()) as? [String: Any])
        let messages = try XCTUnwrap(body["messages"] as? [[String: Any]])
        let blocks = try XCTUnwrap(messages.first?["content"] as? [[String: Any]])
        XCTAssertEqual(blocks.count, 4)
        XCTAssertEqual(blocks[2]["type"] as? String, "image")
        let source = try XCTUnwrap(blocks[2]["source"] as? [String: Any])
        XCTAssertEqual(source["type"] as? String, "base64")
        XCTAssertEqual(source["media_type"] as? String, "image/jpeg")
        XCTAssertEqual(source["data"] as? String, sampleImage.data.base64EncodedString())
    }

    func testOllamaEngineEncodesImagesAndDetectsKnownVisionModels() throws {
        XCTAssertTrue(OllamaEngine.knownSupportsVision("qwen3.5:4b"))
        XCTAssertTrue(OllamaEngine.knownSupportsVision("gemma4:12b"))
        XCTAssertFalse(OllamaEngine.knownSupportsVision("llama3.1:8b"))

        let body = OllamaEngine.chatBody(
            model: "qwen3.5:4b",
            system: "System",
            user: "Describe",
            schema: nil,
            options: TextGenerationOptions(images: [sampleImage]))
        let messages = try XCTUnwrap(body["messages"] as? [[String: Any]])
        let user = try XCTUnwrap(messages.last)
        XCTAssertEqual(user["images"] as? [String], [sampleImage.data.base64EncodedString()])
        XCTAssertTrue((user["content"] as? String ?? "").contains("Full display screenshot:"))
    }

    func testChatGPTPlanEngineEncodesInputImageBlocks() throws {
        let engine = ChatGPTPlanEngine(model: "gpt-5")
        XCTAssertTrue(engine.supportsVision)
        let request = try engine.makeRequest(
            system: "System",
            prompt: "What is highlighted?",
            context: [],
            schema: nil,
            options: TextGenerationOptions(reasoning: .off, images: [sampleImage]),
            accessToken: "token")
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: request.httpBody ?? Data()) as? [String: Any])
        let input = try XCTUnwrap(body["input"] as? [[String: Any]])
        let content = try XCTUnwrap(input.first?["content"] as? [[String: Any]])
        XCTAssertEqual(content.count, 3)
        XCTAssertEqual(content[1]["type"] as? String, "input_image")
        XCTAssertEqual(content[1]["image_url"] as? String, sampleImage.dataURI)
    }

    func testClaudePlanEngineUsesStreamJSONForImageAttachments() throws {
        let engine = ClaudePlanEngine(model: "sonnet")
        XCTAssertTrue(engine.supportsVision)
        let options = TextGenerationOptions(reasoning: .off, images: [sampleImage])
        let arguments = engine.arguments(structured: false, options: options, streaming: false)
        XCTAssertTrue(arguments.contains("--input-format"))
        XCTAssertTrue(arguments.contains("stream-json"))

        let payload = try ClaudePlanEngine.streamInput(
            prompt: "What is this icon?",
            context: [],
            schema: nil,
            images: [sampleImage])
        let lines = String(decoding: payload, as: UTF8.self).split(separator: "\n")
        XCTAssertEqual(lines.count, 1)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(lines[0].utf8)) as? [String: Any])
        let message = try XCTUnwrap(json["message"] as? [String: Any])
        let blocks = try XCTUnwrap(message["content"] as? [[String: Any]])
        XCTAssertEqual(blocks[1]["type"] as? String, "image")
    }

    func testPinnedVisionProjectorsHaveValidDigestsAndUniqueFilenames() {
        let allModelFiles = Set(ModelCatalog.entries.map(\.fileName))
        let projectors = ModelCatalog.entries.compactMap(\.visionProjector)
        XCTAssertFalse(projectors.isEmpty)
        var byID: [String: ModelCatalog.VisionProjector] = [:]
        var fileByID: [String: String] = [:]
        for projector in projectors {
            XCTAssertEqual(projector.sha256.count, 64)
            XCTAssertTrue(projector.sha256.allSatisfy(\.isHexDigit))
            XCTAssertGreaterThan(projector.sizeBytes, 0)
            XCTAssertTrue(projector.url.contains("/resolve/"))
            XCTAssertFalse(allModelFiles.contains(projector.fileName))
            if let existing = byID[projector.id] {
                XCTAssertEqual(existing, projector)
            } else {
                byID[projector.id] = projector
                XCTAssertFalse(fileByID.values.contains(projector.fileName))
                fileByID[projector.id] = projector.fileName
            }
        }
    }
}
