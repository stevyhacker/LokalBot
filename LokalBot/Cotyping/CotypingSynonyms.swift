import Foundation

enum CotypingSynonyms {
    static let minimumLength = 2
    static let maximumLength = 48
    static let maximumWords = 4
    static let defaultLimit = 5
    static let minimumDelayMs = 200
    static let maximumDelayMs = 2_000
    static let defaultDelayMs = 600

    static func eligibleSelection(_ raw: String) -> String? {
        guard !raw.contains(where: \.isNewline) else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count >= minimumLength, trimmed.count <= maximumLength else { return nil }
        let words = trimmed.split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty, words.count <= maximumWords else { return nil }
        guard trimmed.contains(where: \.isLetter) else { return nil }
        let lowered = trimmed.lowercased()
        if lowered.contains("://") || lowered.contains("www.") || lowered.contains("@") { return nil }
        let forbidden: Set<Character> = ["/", "\\", "_", "{", "}", "[", "]", "=", ";", "<", ">", "`", "$", "|"]
        if trimmed.contains(where: { forbidden.contains($0) }) { return nil }
        guard ScreenContextPrivacy.redact(trimmed).count == 0 else { return nil }
        return trimmed
    }

    static func prompt(
        before: String,
        selected: String,
        after: String,
        limit: Int = defaultLimit
    ) -> String {
        let cleanBefore = compactContextTail(ScreenContextPrivacy.redact(before).text, limit: 160)
        let cleanSelected = ScreenContextPrivacy.redact(selected).text
        let cleanAfter = compactContextHead(ScreenContextPrivacy.redact(after).text, limit: 160)
        let count = max(1, min(9, limit))
        return """
        Sentence: \(cleanBefore)[\(cleanSelected)]\(cleanAfter)
        \(count) natural synonyms that fit [\(cleanSelected)] in this sentence, one per line:
        1.
        """
    }

    static func parseCandidates(
        from raw: String,
        original: String,
        limit: Int = defaultLimit
    ) -> [String] {
        let normalizedOriginal = original.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let scrubbed = stripThinkingBlocks(
            CotypingControlTokens.sanitize(raw.replacingOccurrences(of: "\r", with: "")))
        var results: [String] = []
        var seen = Set<String>([normalizedOriginal])
        for rawLine in scrubbed.split(whereSeparator: \.isNewline) {
            guard let cleaned = cleanCandidateLine(String(rawLine)) else { continue }
            let key = cleaned.lowercased()
            guard !key.isEmpty, seen.insert(key).inserted else { continue }
            guard !CotypingPromptLeakGuard.looksLikePromptScaffolding(cleaned),
                  CotypingInsertionSafety.isSafeToInsert(cleaned),
                  ScreenContextPrivacy.redact(cleaned).count == 0 else { continue }
            let cased = transferCase(of: original, to: cleaned)
            results.append(cased)
            if results.count >= limit { break }
        }
        return results
    }

    static func transferCase(of source: String, to candidate: String) -> String {
        let letters = source.filter(\.isLetter)
        guard !letters.isEmpty else { return candidate }
        if letters.count > 1, letters.allSatisfy(\.isUppercase) {
            return candidate.uppercased()
        }
        if let first = source.first, first.isUppercase {
            return candidate.prefix(1).uppercased() + candidate.dropFirst()
        }
        if let first = source.first, first.isLowercase,
           let candidateFirst = candidate.first, candidateFirst.isUppercase,
           !candidate.dropFirst().contains(where: \.isUppercase) {
            return candidate.prefix(1).lowercased() + candidate.dropFirst()
        }
        return candidate
    }

    private static func stripThinkingBlocks(_ text: String) -> String {
        guard text.contains("<think>") else { return text }
        var result = text
        while let complete = result.range(of: #"<think>[\s\S]*?</think>"#, options: .regularExpression) {
            result.removeSubrange(complete)
        }
        if let dangling = result.range(of: #"<think>[\s\S]*"#, options: .regularExpression) {
            result.removeSubrange(dangling)
        }
        return result
    }

    private static func cleanCandidateLine(_ line: String) -> String? {
        var text = line.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        if let range = text.range(of: #"^(?:\d+[.)]\s*|[-*•]\s*)"#, options: .regularExpression) {
            text.removeSubrange(range)
        }
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if let paren = text.range(of: " (") {
            text = String(text[..<paren.lowerBound])
        }
        if let dash = text.range(of: " - ") {
            text = String(text[..<dash.lowerBound])
        }
        if let emDash = text.range(of: " — ") {
            text = String(text[..<emDash.lowerBound])
        }
        text = text
            .trimmingCharacters(in: CharacterSet(charactersIn: "\"'“”‘’[]"))
            .trimmingCharacters(in: CharacterSet(charactersIn: ".,;:!?"))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard text.count >= minimumLength, text.count <= maximumLength else { return nil }
        let words = text.split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty, words.count <= maximumWords + 1 else { return nil }
        guard text.contains(where: \.isLetter) else { return nil }
        return text
    }

    private static func compactContextTail(_ text: String, limit: Int) -> String {
        let line = text.split(separator: "\n", omittingEmptySubsequences: false).last.map(String.init) ?? ""
        return String(line.suffix(limit))
    }

    private static func compactContextHead(_ text: String, limit: Int) -> String {
        let line = text.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? ""
        return String(line.prefix(limit))
    }
}
