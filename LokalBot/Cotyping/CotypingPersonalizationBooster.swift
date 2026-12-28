import Foundation

struct CotypingLogitBoost: Equatable, Sendable {
    let text: String
    let bias: Float
}

struct CotypingPersonalizationEntry: Codable, Equatable, Sendable {
    var surface: String
    var count: Int
    var lastUsed: Date
}

struct CotypingPersonalizationSnapshot: Codable, Equatable, Sendable {
    var unigrams: [String: CotypingPersonalizationEntry] = [:]
    var bigrams: [String: [String: CotypingPersonalizationEntry]] = [:]
    var trigrams: [String: [String: CotypingPersonalizationEntry]] = [:]

    var isEmpty: Bool {
        unigrams.isEmpty && bigrams.isEmpty && trigrams.isEmpty
    }
}

struct CotypingPersonalizationBooster: Equatable, Sendable {
    static let retentionInterval: TimeInterval = 30 * 24 * 60 * 60
    static let minimumObservationCount = 2
    static let maxUnigrams = 1_000
    static let maxBigramContexts = 800
    static let maxTrigramContexts = 600
    static let maxEntriesPerContext = 8
    static let maxBoostCount = 16
    static let maxBias: Float = 1.2
    static let memoryTermBias: Float = 0.65

    private(set) var snapshot: CotypingPersonalizationSnapshot

    init(snapshot: CotypingPersonalizationSnapshot = .init()) {
        self.snapshot = snapshot
    }

    mutating func reset() {
        snapshot = .init()
    }

    @discardableResult
    mutating func prune(now: Date = Date()) -> Bool {
        var removed = false
        let unigramsBefore = snapshot.unigrams.count
        snapshot.unigrams = snapshot.unigrams.filter { isRetained($0.value, now: now) }
        if snapshot.unigrams.count != unigramsBefore { removed = true }
        if pruneContextMap(&snapshot.bigrams, now: now) { removed = true }
        if pruneContextMap(&snapshot.trigrams, now: now) { removed = true }
        return removed
    }

    @discardableResult
    mutating func record(
        precedingText: String,
        acceptedText: String,
        now: Date = Date()
    ) -> Bool {
        let tail = String(precedingText.suffix(120))
        guard !acceptedText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !CotypingPromptLeakGuard.looksLikePromptScaffolding(acceptedText),
              ScreenContextPrivacy.redact(acceptedText).count == 0,
              ScreenContextPrivacy.redact(tail).count == 0 else { return false }

        let contextWords = Self.extractWords(from: tail)
        let acceptedWords = Self.extractWords(from: acceptedText)
        guard !acceptedWords.isEmpty else { return false }

        let joinedLastWord = !(tail.last?.isWhitespace ?? true)
            && !(acceptedText.first?.isWhitespace ?? true)
        var history = Array(contextWords.suffix(2))
        var wordsToLearn = acceptedWords
        if joinedLastWord, let prefixWord = history.popLast(), let firstTail = wordsToLearn.first {
            wordsToLearn[0] = prefixWord + firstTail
        }

        var changed = false
        for word in wordsToLearn {
            guard Self.isLearnableToken(word) else {
                history.append(word)
                if history.count > 2 { history.removeFirst(history.count - 2) }
                continue
            }
            let key = word.lowercased()
            if word.count >= 4, !CotypingMemoryContext.everydayTerms.contains(key) {
                increment(&snapshot.unigrams, key: key, surface: word, now: now)
                changed = true
            }
            if let prev1 = history.last?.lowercased(), !prev1.isEmpty {
                incrementContext(&snapshot.bigrams, contextKey: prev1, wordKey: key, surface: word, now: now)
                changed = true
                if history.count >= 2 {
                    let prev2 = history[history.count - 2].lowercased()
                    if !prev2.isEmpty {
                        incrementContext(
                            &snapshot.trigrams,
                            contextKey: prev2 + "\u{1f}" + prev1,
                            wordKey: key,
                            surface: word,
                            now: now)
                    }
                }
            }
            history.append(word)
            if history.count > 2 { history.removeFirst(history.count - 2) }
        }
        if changed {
            enforceCaps()
        }
        return changed
    }

    func logitBoosts(
        for precedingText: String,
        memoryVocabulary: [String] = [],
        now: Date = Date()
    ) -> [CotypingLogitBoost] {
        let endsWithWhitespace = precedingText.last.map(\.isWhitespace) ?? false
        let words = Self.extractWords(from: String(precedingText.suffix(160)))
        let partialWord: String
        let finishedWords: [String]
        if !endsWithWhitespace, let last = words.last {
            partialWord = last.lowercased()
            finishedWords = Array(words.dropLast())
        } else {
            partialWord = ""
            finishedWords = words
        }

        var scores: [String: (surface: String, bias: Float)] = [:]
        func addCandidate(surface: String, bias: Float) {
            let clamped = min(Self.maxBias, max(0, bias))
            guard clamped > 0.05 else { return }
            let formatted = endsWithWhitespace ? surface : (partialWord.isEmpty ? " " + surface : surface)
            if let existing = scores[formatted] {
                if clamped > existing.bias {
                    scores[formatted] = (formatted, clamped)
                }
            } else {
                scores[formatted] = (formatted, clamped)
            }
        }

        if finishedWords.count >= 2 {
            let key = finishedWords[finishedWords.count - 2].lowercased()
                + "\u{1f}" + finishedWords[finishedWords.count - 1].lowercased()
            if let entries = snapshot.trigrams[key] {
                for (wordKey, entry) in entries where isEligible(entry, now: now) {
                    if !partialWord.isEmpty, !wordKey.hasPrefix(partialWord) { continue }
                    let bias = scaledBias(count: entry.count, weight: 0.48)
                    addCandidate(surface: entry.surface, bias: bias)
                }
            }
        }

        if let prev = finishedWords.last?.lowercased(), let entries = snapshot.bigrams[prev] {
            for (wordKey, entry) in entries where isEligible(entry, now: now) {
                if !partialWord.isEmpty, !wordKey.hasPrefix(partialWord) { continue }
                let bias = scaledBias(count: entry.count, weight: 0.34)
                addCandidate(surface: entry.surface, bias: bias)
            }
        }

        if partialWord.count >= 2 {
            for (wordKey, entry) in snapshot.unigrams where isEligible(entry, now: now) {
                guard wordKey.hasPrefix(partialWord), wordKey != partialWord else { continue }
                let bias = scaledBias(count: entry.count, weight: 0.28)
                addCandidate(surface: entry.surface, bias: bias)
            }
        }

        for rawTerm in memoryVocabulary {
            let term = rawTerm.trimmingCharacters(in: .whitespacesAndNewlines)
            guard term.count >= 3, Self.isLearnableToken(term) else { continue }
            let lower = term.lowercased()
            if !partialWord.isEmpty, !lower.hasPrefix(partialWord) { continue }
            addCandidate(surface: term, bias: Self.memoryTermBias)
        }

        return scores.values
            .sorted { lhs, rhs in
                if lhs.bias != rhs.bias { return lhs.bias > rhs.bias }
                return lhs.surface < rhs.surface
            }
            .prefix(Self.maxBoostCount)
            .map { CotypingLogitBoost(text: $0.surface, bias: $0.bias) }
    }

    static func memoryVocabulary(from memoryText: String?) -> [String] {
        guard let memoryText, !memoryText.isEmpty else { return [] }
        var seen = Set<String>()
        var terms: [String] = []
        for word in extractWords(from: memoryText) {
            guard word.count >= 3, isLearnableToken(word) else { continue }
            let lower = word.lowercased()
            guard !CotypingMemoryContext.everydayTerms.contains(lower) else { continue }
            let isDistinctive = word.first?.isUppercase == true || word.count >= 6
            guard isDistinctive, seen.insert(lower).inserted else { continue }
            terms.append(word)
            if terms.count >= 12 { break }
        }
        return terms
    }

    private func isRetained(_ entry: CotypingPersonalizationEntry, now: Date) -> Bool {
        entry.lastUsed <= now && now.timeIntervalSince(entry.lastUsed) < Self.retentionInterval
    }

    private func isEligible(_ entry: CotypingPersonalizationEntry, now: Date) -> Bool {
        entry.count >= Self.minimumObservationCount && isRetained(entry, now: now)
    }

    private func scaledBias(count: Int, weight: Float) -> Float {
        min(Self.maxBias, weight * Float(log2(Double(count) + 1.0)))
    }

    private func pruneContextMap(
        _ map: inout [String: [String: CotypingPersonalizationEntry]],
        now: Date
    ) -> Bool {
        var removed = false
        var keysToRemove: [String] = []
        for key in map.keys {
            guard let entries = map[key] else { continue }
            let beforeCount = entries.count
            let kept = entries.filter { isRetained($0.value, now: now) }
            if kept.count != beforeCount {
                removed = true
                if kept.isEmpty {
                    keysToRemove.append(key)
                } else {
                    map[key] = kept
                }
            }
        }
        for key in keysToRemove {
            map.removeValue(forKey: key)
        }
        return removed
    }

    private func increment(
        _ map: inout [String: CotypingPersonalizationEntry],
        key: String,
        surface: String,
        now: Date
    ) {
        if var existing = map[key] {
            existing.count = min(existing.count + 1, 10_000)
            existing.surface = surface
            existing.lastUsed = now
            map[key] = existing
        } else {
            map[key] = CotypingPersonalizationEntry(surface: surface, count: 1, lastUsed: now)
        }
    }

    private func incrementContext(
        _ map: inout [String: [String: CotypingPersonalizationEntry]],
        contextKey: String,
        wordKey: String,
        surface: String,
        now: Date
    ) {
        var inner = map[contextKey] ?? [:]
        increment(&inner, key: wordKey, surface: surface, now: now)
        if inner.count > Self.maxEntriesPerContext {
            let trimmed = inner
                .sorted { lhs, rhs in
                    if lhs.value.count != rhs.value.count { return lhs.value.count > rhs.value.count }
                    return lhs.value.lastUsed > rhs.value.lastUsed
                }
                .prefix(Self.maxEntriesPerContext)
            inner = Dictionary(uniqueKeysWithValues: trimmed.map { ($0.key, $0.value) })
        }
        map[contextKey] = inner
    }

    private mutating func enforceCaps() {
        if snapshot.unigrams.count > Self.maxUnigrams {
            let kept = snapshot.unigrams
                .sorted { lhs, rhs in
                    if lhs.value.count != rhs.value.count { return lhs.value.count > rhs.value.count }
                    return lhs.value.lastUsed > rhs.value.lastUsed
                }
                .prefix(Self.maxUnigrams)
            snapshot.unigrams = Dictionary(uniqueKeysWithValues: kept.map { ($0.key, $0.value) })
        }
        if snapshot.bigrams.count > Self.maxBigramContexts {
            snapshot.bigrams = trimContextMap(snapshot.bigrams, limit: Self.maxBigramContexts)
        }
        if snapshot.trigrams.count > Self.maxTrigramContexts {
            snapshot.trigrams = trimContextMap(snapshot.trigrams, limit: Self.maxTrigramContexts)
        }
    }

    private func trimContextMap(
        _ map: [String: [String: CotypingPersonalizationEntry]],
        limit: Int
    ) -> [String: [String: CotypingPersonalizationEntry]] {
        let kept = map
            .sorted { lhs, rhs in
                let lhsLatest = lhs.value.values.map(\.lastUsed).max() ?? .distantPast
                let rhsLatest = rhs.value.values.map(\.lastUsed).max() ?? .distantPast
                return lhsLatest > rhsLatest
            }
            .prefix(limit)
        return Dictionary(uniqueKeysWithValues: kept.map { ($0.key, $0.value) })
    }

    private static func extractWords(from text: String) -> [String] {
        var words: [String] = []
        var current = ""
        for character in text {
            if character.isLetter || character.isNumber || character == "'" || character == "\u{2019}" || character == "-" {
                current.append(character)
            } else if !current.isEmpty {
                let cleaned = current.trimmingCharacters(in: CharacterSet(charactersIn: "'\u{2019}-"))
                if !cleaned.isEmpty { words.append(cleaned) }
                current = ""
            }
        }
        if !current.isEmpty {
            let cleaned = current.trimmingCharacters(in: CharacterSet(charactersIn: "'\u{2019}-"))
            if !cleaned.isEmpty { words.append(cleaned) }
        }
        return words
    }

    private static func isLearnableToken(_ token: String) -> Bool {
        guard token.count >= 2, token.count <= 32 else { return false }
        return token.contains(where: \.isLetter)
    }
}
