import Foundation

nonisolated enum CotypingDecodeStopPolicy {
    enum StopReason: String, Equatable {
        case sentenceBoundary = "sentence_boundary"
        case scaffoldingMarker = "scaffolding_marker"
        case currentWordComplete = "current_word_complete"
    }

    static func verdict(
        accumulated: String,
        tokensGenerated: Int,
        minimumTokens: Int = 2,
        currentWordOnly: Bool = false
    ) -> StopReason? {
        if containsScaffoldingStopMarker(accumulated) {
            return .scaffoldingMarker
        }
        if currentWordOnly, hasCompletedCurrentWord(accumulated) {
            return .currentWordComplete
        }
        guard tokensGenerated >= minimumTokens else { return nil }
        return CotypingSentenceBoundary.endsSentence(accumulated) ? .sentenceBoundary : nil
    }

    private static func hasCompletedCurrentWord(_ text: String) -> Bool {
        var sawWordChar = false
        for character in text {
            if character.isWhitespace || character.isNewline {
                return true
            }
            if character.isLetter || character.isNumber || character == "'" || character == "\u{2019}" || character == "-" {
                sawWordChar = true
            } else if sawWordChar {
                return true
            }
        }
        return false
    }

    private static func containsScaffoldingStopMarker(_ text: String) -> Bool {
        guard text.contains("<") else { return false }
        return CotypingControlTokens.stopMarkers.contains { text.contains($0) }
    }
}

nonisolated enum CotypingSentenceBoundary {
    private static let abbreviations: Set<String> = [
        "mr", "mrs", "ms", "dr", "st", "vs", "eg", "ie", "etc", "no", "fig", "approx", "inc", "ltd"
    ]

    static func endsSentence(_ text: String) -> Bool {
        var index = text.endIndex
        while index > text.startIndex {
            let previous = text.index(before: index)
            guard text[previous].isWhitespace else { break }
            index = previous
        }
        while index > text.startIndex {
            let previous = text.index(before: index)
            guard text[previous].isSentenceClosingPunctuation else { break }
            index = previous
        }
        guard index > text.startIndex else { return false }
        let lastIndex = text.index(before: index)
        switch text[lastIndex] {
        case "!", "?":
            return true
        case let character where character.isCJKSentenceTerminator:
            return true
        case ".":
            return isTerminalPeriod(in: text, at: lastIndex)
        default:
            return false
        }
    }

    static func isTerminalPeriod(in text: String, at periodIndex: String.Index) -> Bool {
        guard periodIndex > text.startIndex else { return true }
        let beforeIndex = text.index(before: periodIndex)
        let beforeChar = text[beforeIndex]

        if beforeChar.isNumber { return false }

        if beforeChar.isLetter {
            let priorIsLetter = beforeIndex > text.startIndex
                && text[text.index(before: beforeIndex)].isLetter
            if !priorIsLetter { return false }
            if abbreviations.contains(trailingLetters(in: text, endingBefore: periodIndex).lowercased()) {
                return false
            }
        }
        return true
    }

    private static func trailingLetters(in text: String, endingBefore index: String.Index) -> String {
        var letters: [Character] = []
        var cursor = index
        while cursor > text.startIndex {
            let previous = text.index(before: cursor)
            guard text[previous].isLetter else { break }
            letters.append(text[previous])
            cursor = previous
        }
        return String(letters.reversed())
    }
}

private extension Character {
    var isSentenceClosingPunctuation: Bool {
        self == "\"" || self == "'" || self == ")" || self == "]" || self == "}"
            || self == "\u{201D}" || self == "\u{2019}" || isCJKClosingPunctuation
    }

    var isCJKSentenceTerminator: Bool {
        self == "\u{3002}" || self == "\u{FF01}" || self == "\u{FF1F}"
            || self == "\u{FF61}" || self == "\u{0964}" || self == "\u{0965}"
    }

    var isCJKClosingPunctuation: Bool {
        self == "\u{300D}" || self == "\u{300F}" || self == "\u{3011}"
            || self == "\u{3015}" || self == "\u{3017}" || self == "\u{3019}"
            || self == "\u{301B}" || self == "\u{FF09}" || self == "\u{FF3D}"
            || self == "\u{FF5D}" || self == "\u{FF60}" || self == "\u{3001}"
            || self == "\u{FF0C}"
    }
}
