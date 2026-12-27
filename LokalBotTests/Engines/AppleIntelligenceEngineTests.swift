import XCTest
@testable import LokalBot

#if canImport(FoundationModels)
import FoundationModels
#endif

final class AppleIntelligenceEngineTests: XCTestCase {
    func testPromptCharacterLimitScalesProportionallyAndClamps() {
        XCTAssertEqual(AppleIntelligenceEngine.promptCharacterLimit(contextSize: 4_096), 12_000)
        XCTAssertEqual(AppleIntelligenceEngine.promptCharacterLimit(contextSize: 8_192), 24_000)
        XCTAssertEqual(AppleIntelligenceEngine.promptCharacterLimit(contextSize: 16_384), 48_000)
        XCTAssertEqual(AppleIntelligenceEngine.promptCharacterLimit(contextSize: 32_768), 96_000)

        XCTAssertEqual(
            AppleIntelligenceEngine.promptCharacterLimit(contextSize: 0),
            AppleIntelligenceEngine.minPromptCharacters
        )
        XCTAssertEqual(
            AppleIntelligenceEngine.promptCharacterLimit(contextSize: -1_024),
            AppleIntelligenceEngine.minPromptCharacters
        )
        XCTAssertEqual(
            AppleIntelligenceEngine.promptCharacterLimit(contextSize: 512),
            AppleIntelligenceEngine.minPromptCharacters
        )
        XCTAssertEqual(
            AppleIntelligenceEngine.promptCharacterLimit(contextSize: 1_000_000),
            AppleIntelligenceEngine.maxDynamicPromptCharacters
        )
        XCTAssertEqual(
            AppleIntelligenceEngine.promptCharacterLimit(contextSize: .max),
            AppleIntelligenceEngine.maxDynamicPromptCharacters
        )
    }

    func testComposePromptRespectsDynamicLimit() {
        let context = String(repeating: "a", count: 18_000)
        let prompt = "FINAL_TASK"

        let defaultComposed = AppleIntelligenceEngine.composePrompt(prompt: prompt, context: [context])
        XCTAssertEqual(defaultComposed.count, AppleIntelligenceEngine.maxPromptCharacters)
        XCTAssertTrue(defaultComposed.hasSuffix(prompt))

        let expandedLimit = AppleIntelligenceEngine.promptCharacterLimit(contextSize: 8_192)
        let expandedComposed = AppleIntelligenceEngine.composePrompt(
            prompt: prompt,
            context: [context],
            limit: expandedLimit
        )
        XCTAssertEqual(expandedComposed.count, context.count + 2 + prompt.count)
        XCTAssertTrue(expandedComposed.hasPrefix("aaa"))
        XCTAssertTrue(expandedComposed.hasSuffix(prompt))

        let narrowComposed = AppleIntelligenceEngine.composePrompt(
            prompt: prompt,
            context: ["ignored", ""],
            limit: 12
        )
        XCTAssertEqual(narrowComposed.count, 12)
        XCTAssertTrue(narrowComposed.hasSuffix(prompt))
    }

    func testGuardrailViolationMessageGuidesUsersToBuiltInModel() {
        let message = AppleIntelligenceEngine.guardrailViolationMessage
        XCTAssertTrue(message.contains("safety filter"))
        XCTAssertTrue(message.contains("non-English"))
        XCTAssertTrue(message.contains("built-in downloaded model"))
        XCTAssertTrue(message.contains("Settings → Models"))

        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            let legacy = LanguageModelSession.GenerationError.guardrailViolation(.init(debugDescription: "test"))
            XCTAssertEqual(AppleIntelligenceEngine.message(for: legacy), message)
            XCTAssertEqual(AppleIntelligenceEngine.errorMessage(for: legacy), message)
        }
        #if compiler(>=6.4)
        if #available(macOS 27.0, *) {
            let modern = LanguageModelError.guardrailViolation(.init(debugDescription: "test"))
            XCTAssertEqual(AppleIntelligenceEngine.message(for: modern), message)
            XCTAssertEqual(AppleIntelligenceEngine.errorMessage(for: modern), message)
        }
        #endif
        #endif
    }

    func testGenerationAndLanguageModelErrorMappings() {
        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            let context = LanguageModelSession.GenerationError.Context(debugDescription: "test")
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.GenerationError.exceededContextWindowSize(context)
                ).contains("too long")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.GenerationError.unsupportedLanguageOrLocale(context)
                ).contains("language or locale")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.GenerationError.rateLimited(context)
                ).contains("busy")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.GenerationError.concurrentRequests(context)
                ).contains("another request")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.GenerationError.decodingFailure(context)
                ).contains("could not be decoded")
            )
        }
        #if compiler(>=6.4)
        if #available(macOS 27.0, *) {
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.contextSizeExceeded(
                        .init(contextSize: 8_192, tokenCount: 9_000, debugDescription: "too long")
                    )
                ).contains("too long")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.unsupportedLanguageOrLocale(
                        .init(languageCode: .init("sr"), debugDescription: "sr")
                    )
                ).contains("language or locale")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.refusal(
                        .init(explanation: "no", debugDescription: "refused")
                    )
                ).contains("declined")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.rateLimited(
                        .init(resetDate: nil, debugDescription: "busy")
                    )
                ).contains("busy")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.timeout(.init(debugDescription: "timeout"))
                ).contains("timed out")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelError.unsupportedGenerationGuide(
                        .init(schemaName: nil, debugDescription: "guide")
                    )
                ).contains("request format")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: LanguageModelSession.Error.concurrentRequests
                ).contains("another request")
            )
            XCTAssertTrue(
                AppleIntelligenceEngine.errorMessage(
                    for: GeneratedContent.ParsingError(rawContent: "{", debugDescription: "parse")
                ).contains("could not be decoded")
            )
        }
        #endif
        #endif
    }

    func testRespondRethrowsCancellationError() {
        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            XCTAssertTrue(AppleIntelligenceEngine.mappedRespondError(CancellationError()) is CancellationError)
            let mapped = AppleIntelligenceEngine.mappedRespondError(URLError(.timedOut))
            guard case TextEngineError.badResponse = mapped else {
                return XCTFail("expected badResponse, got \(mapped)")
            }

            let legacyRateLimited = AppleIntelligenceEngine.mappedRespondError(
                LanguageModelSession.GenerationError.rateLimited(.init(debugDescription: "busy"))
            )
            guard case TextEngineError.httpStatus(429, let detail, nil) = legacyRateLimited else {
                return XCTFail("expected HTTP 429, got \(legacyRateLimited)")
            }
            XCTAssertTrue(detail.contains("busy"))
            XCTAssertEqual((legacyRateLimited as? TextEngineError)?.isRateLimit, true)
            XCTAssertEqual((legacyRateLimited as? TextEngineError)?.isRetryable, true)
        }
        #if compiler(>=6.4)
        if #available(macOS 27.0, *) {
            let modernRateLimited = AppleIntelligenceEngine.mappedRespondError(
                LanguageModelError.rateLimited(.init(resetDate: nil, debugDescription: "busy"))
            )
            guard case TextEngineError.httpStatus(429, let detail, nil) = modernRateLimited else {
                return XCTFail("expected HTTP 429, got \(modernRateLimited)")
            }
            XCTAssertTrue(detail.contains("busy"))
            XCTAssertEqual((modernRateLimited as? TextEngineError)?.isRateLimit, true)
            XCTAssertEqual((modernRateLimited as? TextEngineError)?.isRetryable, true)
        }
        #endif
        #endif
    }
}
