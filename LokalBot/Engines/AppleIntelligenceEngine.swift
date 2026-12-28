import Foundation

#if canImport(FoundationModels)
import FoundationModels
#endif

struct AppleIntelligenceEngine: TextEngine {
    var displayName: String { "Apple Intelligence" }

    static let maxPromptCharacters = 12_000
    static let minPromptCharacters = 6_000
    static let maxDynamicPromptCharacters = 96_000
    static let guardrailViolationMessage =
        "Apple Intelligence's safety filter blocked this request. This can trigger falsely on benign non-English text; if it keeps happening, switch to a built-in downloaded model in Settings → Models."

    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        let availability = await FoundationModelAvailability.current()
        guard case .available = availability else {
            throw TextEngineError.unavailable(
                availability.reason ?? FoundationModelAvailability.unsupportedMessage
            )
        }

        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            let limit = Self.promptCharacterLimit(contextSize: FoundationModelAvailability.contextSize())
            let user = Self.composePrompt(prompt: prompt, context: context, limit: limit)
            return try await Self.respond(instructions: system, prompt: user)
        }
        #endif
        throw TextEngineError.unavailable(FoundationModelAvailability.unsupportedMessage)
    }

    nonisolated static func promptCharacterLimit(contextSize: Int) -> Int {
        guard contextSize > 0 else { return minPromptCharacters }
        let baseline = FoundationModelAvailability.defaultContextSize
        let maxTokensForCap = (maxDynamicPromptCharacters * baseline) / maxPromptCharacters
        if contextSize >= maxTokensForCap { return maxDynamicPromptCharacters }
        let scaled = (contextSize * maxPromptCharacters) / baseline
        return min(max(scaled, minPromptCharacters), maxDynamicPromptCharacters)
    }

    nonisolated static func composePrompt(
        prompt: String,
        context: [String],
        limit: Int = maxPromptCharacters
    ) -> String {
        let joined = (context + [prompt])
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: "\n\n")
        return cappedToTail(joined, limit: limit)
    }

    nonisolated static func cappedToTail(_ text: String, limit: Int) -> String {
        guard limit > 0, text.count > limit else { return text }
        let start = text.index(text.endIndex, offsetBy: -limit)
        return String(text[start...])
    }

    #if canImport(FoundationModels)
    @available(macOS 26.0, *)
    private static func respond(instructions: String, prompt: String) async throws -> String {
        let session = LanguageModelSession(instructions: instructions)
        do {
            let response = try await session.respond(to: prompt)
            return response.content.trimmingCharacters(in: .whitespacesAndNewlines)
        } catch {
            throw mappedRespondError(error)
        }
    }

    @available(macOS 26.0, *)
    nonisolated static func mappedRespondError(_ error: Error) -> Error {
        if error is CancellationError {
            return error
        }
        if isRateLimited(error) {
            return TextEngineError.httpStatus(code: 429, detail: errorMessage(for: error), retryAfter: nil)
        }
        return TextEngineError.badResponse(errorMessage(for: error))
    }

    @available(macOS 26.0, *)
    private nonisolated static func isRateLimited(_ error: Error) -> Bool {
        #if compiler(>=6.4)
        if #available(macOS 27.0, *),
           let modelError = error as? LanguageModelError,
           case .rateLimited = modelError {
            return true
        }
        #endif
        if let generationError = error as? LanguageModelSession.GenerationError,
           case .rateLimited = generationError {
            return true
        }
        return false
    }

    @available(macOS 26.0, *)
    nonisolated static func errorMessage(for error: Error) -> String {
        #if compiler(>=6.4)
        if #available(macOS 27.0, *) {
            if let modelError = error as? LanguageModelError {
                return message(for: modelError)
            }
            if let systemError = error as? SystemLanguageModel.Error {
                return message(for: systemError)
            }
            if let sessionError = error as? LanguageModelSession.Error {
                return message(for: sessionError)
            }
            if error is GeneratedContent.ParsingError {
                return "Apple Intelligence returned a response that could not be decoded."
            }
        }
        #endif
        if let generationError = error as? LanguageModelSession.GenerationError {
            return message(for: generationError)
        }
        return error.localizedDescription
    }

    #if compiler(>=6.4)
    @available(macOS 27.0, *)
    nonisolated static func message(for error: LanguageModelError) -> String {
        switch error {
        case .contextSizeExceeded:
            return "The transcript was too long for the on-device model."
        case .guardrailViolation:
            return guardrailViolationMessage
        case .unsupportedGenerationGuide:
            return "Apple Intelligence rejected the request format."
        case .unsupportedLanguageOrLocale:
            return "Apple Intelligence does not support this language or locale."
        case .rateLimited:
            return "Apple Intelligence is busy right now. Try again in a moment."
        case .refusal:
            return "Apple Intelligence declined to answer this prompt."
        case .timeout:
            return "Apple Intelligence timed out before finishing the request."
        case .unsupportedCapability:
            return "Apple Intelligence does not support this request capability."
        case .unsupportedTranscriptContent:
            return "Apple Intelligence rejected part of the request content."
        @unknown default:
            return error.localizedDescription
        }
    }

    @available(macOS 27.0, *)
    private nonisolated static func message(for error: SystemLanguageModel.Error) -> String {
        switch error {
        case .assetsUnavailable:
            return "Apple Intelligence assets are unavailable right now."
        @unknown default:
            return error.localizedDescription
        }
    }

    @available(macOS 27.0, *)
    private nonisolated static func message(for error: LanguageModelSession.Error) -> String {
        switch error {
        case .concurrentRequests:
            return "Apple Intelligence is already handling another request."
        case .transcriptMutationWhileResponding:
            return "Apple Intelligence session changed while generating a response."
        @unknown default:
            return error.localizedDescription
        }
    }
    #endif

    @available(macOS 26.0, *)
    nonisolated static func message(for error: LanguageModelSession.GenerationError) -> String {
        switch error {
        case .exceededContextWindowSize:
            return "The transcript was too long for the on-device model."
        case .assetsUnavailable:
            return "Apple Intelligence assets are unavailable right now."
        case .guardrailViolation:
            return guardrailViolationMessage
        case .unsupportedGuide:
            return "Apple Intelligence rejected the request format."
        case .unsupportedLanguageOrLocale:
            return "Apple Intelligence does not support this language or locale."
        case .decodingFailure:
            return "Apple Intelligence returned a response that could not be decoded."
        case .rateLimited:
            return "Apple Intelligence is busy right now. Try again in a moment."
        case .concurrentRequests:
            return "Apple Intelligence is already handling another request."
        case .refusal:
            return "Apple Intelligence declined to answer this prompt."
        @unknown default:
            return error.localizedDescription
        }
    }
    #endif
}
