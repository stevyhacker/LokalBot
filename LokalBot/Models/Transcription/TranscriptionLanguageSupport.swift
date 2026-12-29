import Foundation

enum UkrainianTranscriptionSupport: Equatable {
    case languageToken
    case scriptHint
    case serverDependent
    case unsupported

    var isAvailable: Bool { self != .unsupported }

    var explanation: String? {
        switch self {
        case .languageToken: nil
        case .scriptHint:
            "Parakeet uses a Cyrillic-script hint, which cannot distinguish Ukrainian from Russian. Choose Whisper to explicitly select Ukrainian."
        case .serverDependent:
            "Ukrainian is sent as the language hint. Support depends on your transcription server's model."
        case .unsupported:
            "This model does not support Ukrainian. Choose Whisper or multilingual Parakeet, or select another language."
        }
    }
}

extension TranscriptionModelChoice {
    static let cohereSupportedLanguageCodes: Set<String> = [
        "ar", "de", "el", "en", "es", "fr", "it",
        "ja", "ko", "nl", "pl", "pt", "vi", "zh",
    ]

    var ukrainianSupport: UkrainianTranscriptionSupport {
        switch self {
        case .whisperLarge, .tinyASR, .appleSpeech: .languageToken
        case .parakeetUltra, .parakeetV3: .scriptHint
        case .remoteServer: .serverDependent
        case .peelListen1, .parakeetV2, .qwenASR17BLokalBotV5, .qwenASR17BLokalBotV3, .qwenASR17B,
             .qwenASR06BLokalBotV1, .qwenASR06B, .graniteSpeech, .graniteSpeech5,
             .funASRNano, .senseVoice, .gigaamRussian, .cohere2Nano, .cohere: .unsupported
        }
    }

    func isLanguageSelectable(_ language: TranscriptionLanguage) -> Bool {
        if self == .peelListen1 { return language == .auto || language == .en }
        if self == .appleSpeech {
            return AppleSpeechLocaleResolver.isLanguageSupported(language)
        }
        if self == .cohere2Nano {
            guard let code = language.code else { return true }
            return Self.cohereSupportedLanguageCodes.contains(code)
        }
        return language != .uk || ukrainianSupport.isAvailable
    }

    func languageSelectionMessage(for language: TranscriptionLanguage) -> String? {
        if self == .peelListen1 {
            if language == .auto { return "Peel Listen 1 always transcribes in English." }
            guard !isLanguageSelectable(language) else { return nil }
            return "\(displayName) does not support \(language.displayName). Choose English or switch models."
        }
        if self == .appleSpeech {
            if language == .auto {
                return "Apple Speech uses your preferred macOS language when supported. Choose a language for recordings in another language."
            }
            guard language == .language(.sr) else { return nil }
            return "Apple Speech does not support Serbian. Choose Whisper or Qwen3-ASR, or select another language."
        }
        if self == .tinyASR {
            if language == .auto {
                return "TinyASR recognizes one language per recording. Auto-detect checks the language packs already downloaded on this Mac."
            }
            return nil
        }
        if self == .cohere2Nano {
            if language == .auto {
                return "Cohere Transcribe 2 Nano detects only its 14 supported languages. Choose Qwen3-ASR or Whisper for other languages."
            }
            guard !isLanguageSelectable(language) else { return nil }
            return "\(displayName) does not support \(language.displayName). Choose Qwen3-ASR or Whisper, or select one of its 14 supported languages."
        }
        guard language == .uk || ukrainianSupport == .unsupported else { return nil }
        return ukrainianSupport.explanation
    }

    func languageDisplayName(for language: TranscriptionLanguage) -> String {
        self == .appleSpeech && language == .auto ? "System language" : language.displayName
    }

    func validateLanguage(_ code: String?) throws {
        if self == .appleSpeech {
            try AppleSpeechLocaleResolver.validateLanguage(code, modelName: displayName)
            return
        }
        let normalized = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if self == .tinyASR {
            guard let normalized, !normalized.isEmpty, normalized != "auto" else { return }
            guard TinyASRCatalog.route(languageCode: normalized) != nil else {
                let languageName = LanguageCode(rawValue: normalized)?.transcriptionDisplayName ?? normalized
                throw UnsupportedTranscriptionLanguage(language: languageName, model: displayName)
            }
            return
        }
        if self == .cohere2Nano || self == .peelListen1 {
            guard let normalized, !normalized.isEmpty, normalized != "auto" else { return }
            let supported = self == .peelListen1 ? normalized == "en" : Self.cohereSupportedLanguageCodes.contains(normalized)
            guard supported else {
                let languageName = LanguageCode(rawValue: normalized)?.transcriptionDisplayName ?? normalized
                throw UnsupportedTranscriptionLanguage(language: languageName, model: displayName)
            }
            return
        }
        guard normalized == "uk", !ukrainianSupport.isAvailable else { return }
        throw UnsupportedTranscriptionLanguage(language: "Ukrainian", model: displayName)
    }
}

struct UnsupportedTranscriptionLanguage: LocalizedError, Equatable {
    let language: String
    let model: String

    var errorDescription: String? {
        "\(model) does not support \(language). Choose Whisper or multilingual Parakeet, or select another language."
    }
}
