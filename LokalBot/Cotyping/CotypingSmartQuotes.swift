import Foundation

enum CotypingSmartQuotes {
    static let defaultsKey = "NSAutomaticQuoteSubstitutionEnabled"

    static func systemEnabled(globalDomain: [String: Any]?) -> Bool {
        switch globalDomain?[defaultsKey] {
        case let value as NSNumber: return value.boolValue
        case let value as String: return (value as NSString).boolValue
        default: return true
        }
    }

    static func systemEnabled() -> Bool {
        systemEnabled(globalDomain: UserDefaults.standard.persistentDomain(forName: UserDefaults.globalDomain))
    }

    static func shouldUseSmartQuotes(
        surfaceClass: CotypingSurfaceClass,
        precedingText: String,
        trailingText: String,
        systemSmartQuotesEnabled: Bool = systemEnabled()
    ) -> Bool {
        switch surfaceClass {
        case .codeEditor, .terminal:
            return false
        case .email, .chat, .browser, .other:
            break
        }
        if looksLikeCodeOrStructuredContext(precedingText) {
            return false
        }
        let sample = precedingText + trailingText
        let hasCurly = sample.contains { $0 == "\u{201C}" || $0 == "\u{201D}" || $0 == "\u{2018}" || $0 == "\u{2019}" }
        if hasCurly { return true }
        let hasStraight = sample.contains { $0 == "\"" || $0 == "'" }
        if hasStraight { return false }
        return systemSmartQuotesEnabled
    }

    static func apply(to completion: String, precedingText: String) -> String {
        guard completion.contains("\"") || completion.contains("'") else { return completion }
        var openDouble = hasUnclosedOpeningDoubleQuote(in: precedingText)
        var inBackticks = precedingText.filter { $0 == "`" }.count % 2 == 1
        var previous: Character? = precedingText.last
        var result = ""
        result.reserveCapacity(completion.count)
        let characters = Array(completion)
        for index in characters.indices {
            let character = characters[index]
            let next: Character? = index + 1 < characters.count ? characters[index + 1] : nil
            if character == "`" {
                inBackticks.toggle()
                result.append(character)
            } else if inBackticks {
                result.append(character)
            } else if character == "\"" {
                if shouldOpenQuote(previous: previous, next: next, currentlyOpen: openDouble) {
                    result.append("\u{201C}")
                    openDouble = true
                } else {
                    result.append("\u{201D}")
                    openDouble = false
                }
            } else if character == "'" {
                if isOpeningSingleQuote(previous: previous, next: next, characters: characters, index: index) {
                    result.append("\u{2018}")
                } else {
                    result.append("\u{2019}")
                }
            } else {
                result.append(character)
            }
            previous = character
        }
        return result
    }

    private static func hasUnclosedOpeningDoubleQuote(in text: String) -> Bool {
        var open = false
        for character in text {
            if character == "\u{201C}" {
                open = true
            } else if character == "\u{201D}" {
                open = false
            } else if character == "\"" {
                open.toggle()
            }
        }
        return open
    }

    private static func shouldOpenQuote(previous: Character?, next: Character?, currentlyOpen: Bool) -> Bool {
        if let previous, previous.isLetter || previous.isNumber { return false }
        if currentlyOpen {
            if let next, next.isWhitespace || next.isPunctuation { return false }
        }
        guard let previous else { return next.map { !$0.isWhitespace } ?? !currentlyOpen }
        if previous.isWhitespace || "([{\u{2014}\u{2013}-/".contains(previous) {
            return next.map { !$0.isWhitespace } ?? true
        }
        return false
    }

    private static func isOpeningSingleQuote(
        previous: Character?,
        next: Character?,
        characters: [Character],
        index: Int
    ) -> Bool {
        if let previous, previous.isLetter || previous.isNumber { return false }
        guard let next, next.isLetter else { return false }
        if let previous, !previous.isWhitespace && !"([{\"\u{201C}\u{2014}\u{2013}-".contains(previous) {
            return false
        }
        var word = ""
        var cursor = index + 1
        while cursor < characters.count, characters[cursor].isLetter {
            word.append(characters[cursor])
            cursor += 1
        }
        return !leadingElisions.contains(word.lowercased())
    }

    private static let leadingElisions: Set<String> = [
        "tis", "twas", "em", "cause", "til", "round", "n", "bout", "s", "d", "ll", "ve", "re", "m",
    ]

    private static func looksLikeCodeOrStructuredContext(_ text: String) -> Bool {
        if text.filter({ $0 == "`" }).count % 2 == 1 { return true }
        let tail = String(text.suffix(80))
        if tail.contains("://") {
            let lastToken = tail.split(whereSeparator: \.isWhitespace).last ?? ""
            if lastToken.contains("://") { return true }
        }
        return false
    }
}
