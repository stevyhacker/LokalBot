import Foundation

#if canImport(FoundationModels)
import FoundationModels
#endif

enum FoundationModelAvailability {
    enum State: Equatable, Sendable {
        case available
        case unavailable(reason: String)

        var isAvailable: Bool {
            if case .available = self { return true }
            return false
        }

        var reason: String? {
            if case .unavailable(let reason) = self { return reason }
            return nil
        }
    }

    static let unsupportedMessage = "Requires macOS 26 and Apple Intelligence"
    static let defaultContextSize = 4_096
    static let knownSupportedLanguageCodes: Set<String> = [
        "da", "de", "en", "es", "fr", "it", "ja", "ko", "nb", "nl", "pt", "sv", "tr", "vi", "zh",
    ]

    private static let englishLocale = Locale(identifier: "en_US_POSIX")

    @MainActor
    static func current() -> State {
        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            return mapped(SystemLanguageModel.default.availability)
        }
        #endif
        return .unavailable(reason: unsupportedMessage)
    }

    nonisolated static func contextSize() -> Int {
        #if canImport(FoundationModels) && compiler(>=6.3)
        if #available(macOS 27.0, *) {
            let size = SystemLanguageModel.default.contextSize
            return size > 0 ? size : defaultContextSize
        }
        #endif
        return defaultContextSize
    }

    nonisolated static func supportedLanguageCodes() -> Set<String> {
        #if canImport(FoundationModels)
        if #available(macOS 26.0, *) {
            return normalizedLanguageCodes(
                SystemLanguageModel.default.supportedLanguages.map {
                    $0.languageCode?.identifier ?? $0.minimalIdentifier
                }
            )
        }
        #endif
        return []
    }

    nonisolated static func normalizedLanguageCode(_ identifier: String) -> String? {
        let trimmed = identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized = trimmed.replacingOccurrences(of: "_", with: "-").lowercased()
        guard let base = normalized.split(separator: "-", omittingEmptySubsequences: true).first.map(String.init),
              !base.isEmpty else { return nil }
        return base == "no" ? "nb" : base
    }

    nonisolated static func languageWarning(
        for settings: AppSettings,
        supportedCodes: Set<String>? = nil,
        locale: Locale = .current
    ) -> String? {
        languageWarning(
            transcriptionLanguage: settings.transcriptionLanguage,
            summaryLanguage: settings.summaryLanguage,
            appLanguage: settings.appLanguage,
            supportedCodes: supportedCodes,
            locale: locale
        )
    }

    nonisolated static func languageWarning(
        transcriptionLanguage: TranscriptionLanguage,
        summaryLanguage: SummaryLanguage,
        appLanguage: AppLanguage,
        supportedCodes: Set<String>? = nil,
        locale: Locale = .current
    ) -> String? {
        let supported = normalizedLanguageCodes(supportedCodes ?? supportedLanguageCodes())
        guard !supported.isEmpty else { return nil }

        var unsupportedKeys: Set<String> = []
        var unsupportedNames: [String] = []

        func recordUnsupported(key: String, name: String) {
            if unsupportedKeys.insert(key).inserted {
                unsupportedNames.append(name)
            }
        }

        if case .language(let code) = transcriptionLanguage,
           let normalized = normalizedLanguageCode(code.rawValue),
           !supported.contains(normalized) {
            recordUnsupported(key: normalized, name: code.transcriptionDisplayName)
        }

        switch summaryLanguage {
        case .matchTranscript:
            break
        case .language(let code):
            if let normalized = normalizedLanguageCode(code.rawValue),
               !supported.contains(normalized) {
                recordUnsupported(key: normalized, name: code.summaryDisplayName)
            }
        case .custom(let raw):
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty, !isCustomLanguageSupported(trimmed, in: supported) {
                let key = normalizedLanguageTag(trimmed) ?? trimmed.lowercased()
                recordUnsupported(key: key, name: trimmed)
            }
        }

        if appLanguage != .system,
           let normalized = normalizedLanguageCode(appLanguage.rawValue),
           !supported.contains(normalized) {
            recordUnsupported(key: normalized, name: appLanguage.englishName)
        }

        if transcriptionLanguage == .auto || appLanguage == .system,
           let localeCode = locale.language.languageCode?.identifier,
           let normalized = normalizedLanguageCode(localeCode),
           !supported.contains(normalized) {
            let name = englishLocale.localizedString(forLanguageCode: normalized) ?? normalized
            recordUnsupported(key: normalized, name: name)
        }

        guard !unsupportedNames.isEmpty else { return nil }
        let list = formattedLanguageList(unsupportedNames)
        return "Apple Intelligence only supports its built-in macOS language list, which does not include \(list). "
            + "Other languages may be translated, degraded, or blocked by Apple's safety filter. "
            + "Use a built-in downloaded model instead."
    }

    private nonisolated static func normalizedLanguageCodes<S: Sequence>(_ codes: S) -> Set<String> where S.Element == String {
        Set(codes.compactMap(normalizedLanguageCode))
    }

    private nonisolated static func normalizedLanguageTag(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              trimmed.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }) else {
            return nil
        }
        let parts = trimmed.replacingOccurrences(of: "_", with: "-")
            .lowercased()
            .split(separator: "-", omittingEmptySubsequences: true)
            .map(String.init)
        guard let base = parts.first, (2...3).contains(base.count),
              base.allSatisfy({ $0.isASCII && $0.isLetter }) else {
            return nil
        }
        return base == "no" ? "nb" : base
    }

    private nonisolated static func isCustomLanguageSupported(_ custom: String, in supported: Set<String>) -> Bool {
        if let tag = normalizedLanguageTag(custom), supported.contains(tag) {
            return true
        }
        let lowered = custom.lowercased()
        for code in supported {
            if let name = englishLocale.localizedString(forLanguageCode: code)?.lowercased(),
               name == lowered {
                return true
            }
        }
        for code in LanguageCode.allCases {
            guard let normalized = normalizedLanguageCode(code.rawValue),
                  supported.contains(normalized) else { continue }
            if code.summaryDisplayName.lowercased() == lowered
                || code.transcriptionDisplayName.lowercased() == lowered {
                return true
            }
        }
        return false
    }

    private nonisolated static func formattedLanguageList(_ names: [String]) -> String {
        switch names.count {
        case 0: return ""
        case 1: return names[0]
        case 2: return "\(names[0]) or \(names[1])"
        default: return names.dropLast().joined(separator: ", ") + ", or " + names[names.count - 1]
        }
    }

    #if canImport(FoundationModels)
    @available(macOS 26.0, *)
    private static func mapped(_ availability: SystemLanguageModel.Availability) -> State {
        switch availability {
        case .available:
            return .available
        case .unavailable(.deviceNotEligible):
            return .unavailable(reason: "This Mac isn't eligible for Apple Intelligence.")
        case .unavailable(.appleIntelligenceNotEnabled):
            return .unavailable(reason: "Turn on Apple Intelligence in System Settings to use this model.")
        case .unavailable(.modelNotReady):
            return .unavailable(reason: "The Apple on-device model is still downloading or preparing.")
        @unknown default:
            return .unavailable(reason: "Apple Intelligence is unavailable on this device.")
        }
    }
    #endif
}
