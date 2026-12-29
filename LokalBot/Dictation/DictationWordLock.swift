import Foundation

enum DictationWordLock: String, Codable, Sendable, CaseIterable {
    case off
    case digitsNamesNegation

    static let production: Self = .digitsNamesNegation

    enum Reason: String, Equatable, Sendable {
        case digits, negation, names, screenTerm
    }

    func kept(
        spoken: String,
        cleaned: String,
        glossary: String? = nil,
        screenTerms: [String] = []
    ) -> (text: String, broken: [Reason]) {
        guard self == .digitsNamesNegation else { return (cleaned, []) }
        let broken = Self.broken(spoken: spoken, cleaned: cleaned, glossary: glossary, screenTerms: screenTerms)
        if broken.isEmpty || broken == [.digits], Self.digitSequence(spoken) != Self.digitSequence(cleaned),
           let restored = Self.restoringDigits(spoken: spoken, cleaned: cleaned),
           Self.broken(spoken: spoken, cleaned: restored, glossary: glossary, screenTerms: screenTerms).isEmpty {
            return (restored, [])
        }
        return broken.isEmpty ? (cleaned, []) : (spoken, broken)
    }

    static let numberWordValues: [String: Int] = [
        "zero": 0, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "seven": 7, "eight": 8, "nine": 9,
        "ten": 10, "eleven": 11, "twelve": 12, "thirteen": 13, "fourteen": 14, "fifteen": 15, "sixteen": 16,
        "seventeen": 17, "eighteen": 18, "nineteen": 19, "twenty": 20, "thirty": 30, "forty": 40, "fifty": 50,
        "sixty": 60, "seventy": 70, "eighty": 80, "ninety": 90,
    ]

    private static let numberTokens: NSRegularExpression? = {
        let tens = "twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety"
        let units = "one|two|three|four|five|six|seven|eight|nine"
        return try? NSRegularExpression(
            pattern: "[0-9]+|\\b(?:\(tens))[- ](?:\(units))\\b|\\p{L}+", options: [.caseInsensitive])
    }()

    private static func tokens(_ text: String) -> [(range: Range<String.Index>, text: String)] {
        guard let expression = numberTokens else { return [] }
        return expression.matches(in: text, range: NSRange(text.startIndex..., in: text)).compactMap { match in
            Range(match.range, in: text).map { ($0, String(text[$0])) }
        }
    }

    private struct SpokenNumbers {
        var runEnds: [Int] = []
        var wordsBeforeRun: [[Int]] = [[]]

        init(_ spoken: String) {
            var digits = 0
            for token in DictationWordLock.tokens(spoken) {
                if token.text.first?.isNumber == true {
                    digits += token.text.count
                    runEnds.append(digits)
                    wordsBeforeRun.append([])
                } else if let value = DictationWordLock.numberValue(token.text) {
                    wordsBeforeRun[wordsBeforeRun.count - 1].append(value)
                }
            }
        }
    }

    static func restoringDigits(spoken: String, cleaned: String) -> String? {
        var remaining = Substring(digitSequence(spoken))
        guard !remaining.isEmpty else { return nil }
        let joined = joinedDigits(spoken)
        let layout = SpokenNumbers(spoken)
        var run = 0
        var spokenWords = layout.wordsBeforeRun[0]
        var consumed = 0
        var result = ""
        var last = cleaned.startIndex
        var changed = false
        var written: [Int: Int] = [:]
        var restored: [Int: Int] = [:]
        func consume(_ count: Int) {
            remaining = remaining.dropFirst(count)
            consumed += count
            while run < layout.runEnds.count, consumed >= layout.runEnds[run] {
                run += 1
                spokenWords = layout.wordsBeforeRun[run]
            }
        }
        for token in tokens(cleaned) {
            if token.text.first?.isNumber == true {
                guard remaining.hasPrefix(token.text) else { return nil }
                consume(token.text.count)
                continue
            }
            guard let value = numberValue(token.text) else { continue }
            written[value, default: 0] += 1
            if let said = spokenWords.firstIndex(of: value) {
                spokenWords.remove(at: said)
                continue
            }
            guard remaining.hasPrefix(String(value)) else { continue }
            let digits = String(value).count
            guard !joined[consumed..<(consumed + digits)].contains(true) else { return nil }
            result += cleaned[last..<token.range.lowerBound] + String(value)
            last = token.range.upperBound
            consume(digits)
            restored[value, default: 0] += 1
            changed = true
        }
        guard changed, remaining.isEmpty else { return nil }
        let said = layout.wordsBeforeRun.joined().reduce(into: [Int: Int]()) { $0[$1, default: 0] += 1 }
        guard restored.allSatisfy({ written[$0.key] == $0.value + (said[$0.key] ?? 0) }) else { return nil }
        return result + cleaned[last...]
    }

    private static func joinedDigits(_ spoken: String) -> [Bool] {
        var flags: [Bool] = []
        guard let expression = try? NSRegularExpression(pattern: "[0-9]+(?:[.,:/][0-9]+)*") else { return flags }
        for match in expression.matches(in: spoken, range: NSRange(spoken.startIndex..., in: spoken)) {
            guard let range = Range(match.range, in: spoken) else { continue }
            let token = spoken[range]
            let digits = token.filter(\.isNumber).count
            flags += Array(repeating: digits != token.count, count: digits)
        }
        return flags
    }

    private static func numberValue(_ token: String) -> Int? {
        let parts = token.lowercased().split(whereSeparator: { $0 == " " || $0 == "-" }).map(String.init)
        guard let first = parts.first, let value = numberWordValues[first] else { return nil }
        guard parts.count == 2 else { return value }
        guard value >= 20, value % 10 == 0, let unit = numberWordValues[parts[1]], (1...9).contains(unit) else { return nil }
        return value + unit
    }

    static func broken(
        spoken: String,
        cleaned: String,
        glossary: String? = nil,
        screenTerms: [String] = []
    ) -> [Reason] {
        let corrects = selfCorrects(spoken)
        var reasons: [Reason] = []
        let heard = digitSequence(spoken)
        let written = digitSequence(cleaned)
        if heard != written {
            let added = isSubsequence(heard, of: written) && numberWordsAccount(for: cleaned, spoken: spoken)
            let dropped = isSubsequence(written, of: heard) && corrects
            if !added && !dropped { reasons.append(.digits) }
        }
        if !corrects, !negations(spoken).isEmpty, negations(cleaned).isEmpty { reasons.append(.negation) }
        if !corrects, !missingNames(spoken: spoken, cleaned: cleaned, glossary: glossary, screenTerms: screenTerms).isEmpty {
            reasons.append(.names)
        }
        if !screenTerms.isEmpty,
           !injectedScreenTerms(spoken: spoken, cleaned: cleaned, glossary: glossary, screenTerms: screenTerms).isEmpty {
            reasons.append(.screenTerm)
        }
        return reasons
    }

    static let negationWords: Set<String> = [
        "not", "no", "never", "none", "nothing", "nobody", "nowhere", "neither", "nor", "cannot", "without",
    ]

    static let selfCorrectionPhrases = [
        "i mean", "sorry", "actually", "wait", "rather", "scratch that", "make that", "make it",
    ]

    static func selfCorrects(_ text: String) -> Bool {
        let lowered = text.lowercased()
        if lowered.range(of: #"\bno,"#, options: .regularExpression) != nil { return true }
        let spaced = " " + words(lowered).joined(separator: " ") + " "
        return selfCorrectionPhrases.contains { spaced.contains(" " + $0 + " ") }
    }

    static let fillerWords: Set<String> = ["uh", "um", "er", "erm", "ah", "oh", "hmm", "well", "so", "okay", "ok", "yeah", "like"]

    static func negations(_ text: String) -> Set<String> {
        var result = Set<String>()
        let normalized = text.lowercased().replacingOccurrences(of: "’", with: "'")
        for sentence in normalized.split(whereSeparator: { ".!?\n".contains($0) }) {
            var opening = true
            for word in words(String(sentence)) {
                if opening, fillerWords.contains(word) { continue }
                if word.hasSuffix("n't") || word == "cannot" {
                    result.insert("not")
                } else if negationWords.contains(word), !(opening && word == "no") {
                    result.insert(word)
                }
                opening = false
            }
        }
        return result
    }

    static func missingNames(
        spoken: String,
        cleaned: String,
        glossary: String?,
        screenTerms: [String] = []
    ) -> [String] {
        let cleanedLower = words(cleaned).map { $0.lowercased() }
        let written = Set(cleanedLower)
        let combinedGlossary = [glossary ?? "", screenTerms.joined(separator: " ")].joined(separator: " ")
        let respellingSet = Set(words(combinedGlossary).map { folded($0.lowercased()) })
        var availableRespellings = cleanedLower.map(folded).filter { respellingSet.contains($0) }
        let spokenWords = words(spoken).map(folded)
        let spokenNames = names(spoken)
        var unmatchedNames: [String] = []
        for name in spokenNames {
            let key = name.lowercased()
            if written.contains(key) {
                if let index = availableRespellings.firstIndex(of: folded(key)) {
                    availableRespellings.remove(at: index)
                }
            } else {
                unmatchedNames.append(name)
            }
        }
        guard !unmatchedNames.isEmpty, !availableRespellings.isEmpty else { return unmatchedNames }
        func candidates(for name: String) -> [Int] {
            let key = folded(name)
            return availableRespellings.indices.filter { index in
                let term = availableRespellings[index]
                if distance(term, key) <= 2 { return true }
                guard term.count > key.count, term.contains(key) else { return false }
                return spokenWords.indices.contains { i in
                    guard spokenWords[i] == key else { return false }
                    func matches(_ joined: String) -> Bool {
                        term.contains(joined) || distance(term, joined) <= 2
                    }
                    return (i > 0 && matches(spokenWords[i - 1] + key))
                        || (i + 1 < spokenWords.count && matches(key + spokenWords[i + 1]))
                }
            }
        }
        let edges = unmatchedNames.map(candidates)
        let missing = unmatched(edges, slots: availableRespellings.count)
        if missing.isEmpty { return [] }
        let parts = unmatchedNames.map(folded)
        var groups: [[Int]] = []
        var i = 0
        while i < parts.count {
            var next = i + 1
            var group = edges[i]
            var joined = parts[i]
            for end in (i + 1)..<parts.count {
                joined += parts[end]
                guard availableRespellings.contains(where: { $0.hasPrefix(joined) }) else { break }
                let options = availableRespellings.indices.filter { availableRespellings[$0] == joined }
                if !options.isEmpty, spokenWords.indices.contains(where: { spokenWords[$0...].starts(with: parts[i...end]) }) {
                    group = options
                    next = end + 1
                }
            }
            groups.append(group)
            i = next
        }
        if groups.count < edges.count, unmatched(groups, slots: availableRespellings.count).isEmpty { return [] }
        return missing.map { unmatchedNames[$0] }
    }

    private static func unmatched(_ choices: [[Int]], slots: Int) -> [Int] {
        var owners = [Int?](repeating: nil, count: slots)
        var visited = Array(repeating: -1, count: slots)
        func assign(_ name: Int, search: Int) -> Bool {
            for index in choices[name] where visited[index] != search {
                visited[index] = search
                if let previous = owners[index], !assign(previous, search: search) { continue }
                owners[index] = name
                return true
            }
            return false
        }
        return choices.indices.filter { !assign($0, search: $0) }
    }

    private static let spokenLetterNames: [String: String] = [
        "ay": "a", "bee": "b", "see": "c", "sea": "c", "dee": "d", "ee": "e", "ef": "f",
        "gee": "g", "aitch": "h", "eye": "i", "jay": "j", "kay": "k", "el": "l", "em": "m",
        "en": "n", "oh": "o", "pee": "p", "cue": "q", "queue": "q", "ar": "r", "are": "r",
        "ess": "s", "tee": "t", "tea": "t", "you": "u", "vee": "v", "double": "w", "ex": "x",
        "why": "y", "zee": "z", "zed": "z",
    ]

    private static func screenTermMatchesSpoken(_ candidate: String, _ spoken: String) -> Bool {
        guard !candidate.isEmpty, !spoken.isEmpty else { return false }
        let limit = min(candidate.count, spoken.count) <= 3 ? 1 : 2
        if distance(candidate, spoken) <= limit { return true }
        return candidate.count >= 4 && spoken.count >= 4
            && min(candidate.count, spoken.count) * 2 >= max(candidate.count, spoken.count)
            && (candidate.contains(spoken) || spoken.contains(candidate))
    }

    private static func droppedSpokenWords(spokenFolded: [String], cleanedFolded: [String]) -> [String] {
        var remaining: [String: Int] = [:]
        for word in cleanedFolded { remaining[word, default: 0] += 1 }
        var retained = Array(repeating: false, count: spokenFolded.count)
        let rows = spokenFolded.count
        let cols = cleanedFolded.count
        if rows > 0, cols > 0, rows * cols <= 40_000 {
            var table = Array(repeating: Array(repeating: 0, count: cols + 1), count: rows + 1)
            for r in stride(from: rows - 1, through: 0, by: -1) {
                for c in stride(from: cols - 1, through: 0, by: -1) {
                    if spokenFolded[r] == cleanedFolded[c] {
                        table[r][c] = table[r + 1][c + 1] + 1
                    } else {
                        table[r][c] = max(table[r + 1][c], table[r][c + 1])
                    }
                }
            }
            var r = 0
            var c = 0
            while r < rows && c < cols {
                if spokenFolded[r] == cleanedFolded[c] {
                    retained[r] = true
                    remaining[spokenFolded[r], default: 0] -= 1
                    r += 1
                    c += 1
                } else if table[r + 1][c] >= table[r][c + 1] {
                    r += 1
                } else {
                    c += 1
                }
            }
        }
        for index in spokenFolded.indices where !retained[index] {
            let word = spokenFolded[index]
            if let count = remaining[word], count > 0 {
                remaining[word] = count - 1
                retained[index] = true
            }
        }
        return spokenFolded.indices.compactMap { index in
            let word = spokenFolded[index]
            return (!retained[index] && !fillerWords.contains(word)) ? word : nil
        }
    }

    private static func consumeCompoundSplit(
        _ addedOrdered: [String],
        at index: Int,
        droppedSpoken: [String],
        used: inout [Bool]
    ) -> Int? {
        let maxEnd = min(addedOrdered.count, index + 4)
        guard maxEnd >= index + 2 else { return nil }
        let first = addedOrdered[index]
        for end in stride(from: maxEnd, through: index + 2, by: -1) {
            let joined = addedOrdered[index..<end].joined()
            for droppedIndex in droppedSpoken.indices where !used[droppedIndex] {
                let spoken = droppedSpoken[droppedIndex]
                let limit = min(joined.count, spoken.count) <= 3 ? 1 : 2
                let joinedDistance = distance(joined, spoken)
                if joinedDistance <= limit && joinedDistance < distance(first, spoken) {
                    used[droppedIndex] = true
                    return end
                }
            }
        }
        return nil
    }

    private static func consumeDroppedSpokenSpan(
        _ added: String,
        droppedSpoken: [String],
        used: inout [Bool]
    ) -> Bool {
        for start in droppedSpoken.indices where !used[start] {
            var literal = ""
            var phonetic = ""
            let upper = min(droppedSpoken.count, start + 4)
            for end in start..<upper {
                if used[end] { break }
                let piece = droppedSpoken[end]
                literal += piece
                phonetic += spokenLetterNames[piece] ?? piece
                if screenTermMatchesSpoken(added, literal)
                    || (phonetic != literal && screenTermMatchesSpoken(added, phonetic)) {
                    for slot in start...end { used[slot] = true }
                    return true
                }
            }
        }
        return false
    }

    static func injectedScreenTerms(
        spoken: String,
        cleaned: String,
        glossary: String?,
        screenTerms: [String]
    ) -> [String] {
        guard !screenTerms.isEmpty else { return [] }
        let spokenFolded = words(spoken).map { folded($0.lowercased()) }
        let cleanedFolded = words(cleaned).map { folded($0.lowercased()) }
        let spokenSet = Set(spokenFolded)
        let glossarySet = Set(words(glossary ?? "").map { folded($0.lowercased()) })
        let screenWordSet = Set(screenTerms.flatMap { words($0).map { folded($0.lowercased()) } })

        var addedOrdered: [String] = []
        for key in cleanedFolded where screenWordSet.contains(key)
            && !spokenSet.contains(key)
            && !glossarySet.contains(key) {
            addedOrdered.append(key)
        }
        guard !addedOrdered.isEmpty else { return [] }

        let droppedSpoken = droppedSpokenWords(
            spokenFolded: spokenFolded, cleanedFolded: cleanedFolded)
        if addedOrdered.count > 1, addedOrdered.count <= droppedSpoken.count {
            let options = addedOrdered.map { term in
                droppedSpoken.indices.filter { screenTermMatchesSpoken(term, droppedSpoken[$0]) }
            }
            if unmatched(options, slots: droppedSpoken.count).isEmpty { return [] }
        }
        var used = Array(repeating: false, count: droppedSpoken.count)
        var injected: [String] = []
        var index = 0
        while index < addedOrdered.count {
            if let nextIndex = consumeCompoundSplit(
                addedOrdered, at: index, droppedSpoken: droppedSpoken, used: &used) {
                index = nextIndex
                continue
            }
            let added = addedOrdered[index]
            if !consumeDroppedSpokenSpan(added, droppedSpoken: droppedSpoken, used: &used) {
                injected.append(added)
            }
            index += 1
        }
        return injected
    }

    private static func folded(_ value: String) -> String {
        value.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US_POSIX"))
    }

    static let numberWords: Set<String> = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
        "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen", "twenty", "thirty", "forty",
        "fifty", "sixty", "seventy", "eighty", "ninety", "hundred", "thousand", "million", "billion", "half", "quarter",
    ]

    static func saysNumberWords(_ text: String) -> Bool {
        words(text.lowercased()).contains { numberWords.contains($0) }
    }

    static let magnitudeWords: Set<String> = ["hundred", "thousand", "million", "billion", "half", "quarter"]

    static func numberWordsAccount(for written: String, spoken: String) -> Bool {
        guard saysNumberWords(spoken) else { return false }
        if words(spoken.lowercased()).contains(where: magnitudeWords.contains) { return true }
        var keptAsWords = tokens(written).compactMap { numberValue($0.text) }
        let sayable = tokens(spoken).map { token -> String in
            if token.text.first?.isNumber == true { return token.text }
            guard let value = numberValue(token.text) else { return "" }
            if let kept = keptAsWords.firstIndex(of: value) {
                keptAsWords.remove(at: kept)
                return ""
            }
            return String(value)
        }.joined()
        return isSubsequence(digitSequence(written), of: sayable)
    }

    static func names(_ text: String) -> [String] {
        var result: [String] = []
        var startsSentence = true
        var word = ""
        func finish() {
            guard !word.isEmpty else { return }
            if !startsSentence, word != "I", !word.hasPrefix("I'"), !word.hasPrefix("I’"),
               let first = word.first, first.isUppercase, word.dropFirst().contains(where: \.isLowercase) {
                result.append(word)
            }
            startsSentence = false
            word = ""
        }
        for character in text {
            if character.isLetter || character.isNumber || character == "'" || character == "’" {
                word.append(character)
            } else {
                finish()
                if ".!?\n".contains(character) { startsSentence = true }
            }
        }
        finish()
        return result
    }

    static func words(_ text: String) -> [String] {
        text.split { !($0.isLetter || $0.isNumber || $0 == "'" || $0 == "’") }.map(String.init)
    }

    static func digitSequence(_ text: String) -> String {
        String(text.filter { $0.isASCII && $0.isNumber })
    }

    private static func isSubsequence(_ short: String, of long: String) -> Bool {
        var remaining = short[...]
        for character in long where remaining.first == character { remaining = remaining.dropFirst() }
        return remaining.isEmpty
    }

    private static func distance(_ lhs: String, _ rhs: String) -> Int {
        let a = Array(lhs), b = Array(rhs)
        guard !a.isEmpty else { return b.count }
        guard !b.isEmpty else { return a.count }
        var previous = Array(0...b.count)
        for (i, x) in a.enumerated() {
            var current = [i + 1]
            for (j, y) in b.enumerated() {
                current.append(min(previous[j + 1] + 1, current[j] + 1, previous[j] + (x == y ? 0 : 1)))
            }
            previous = current
        }
        return previous[b.count]
    }
}
