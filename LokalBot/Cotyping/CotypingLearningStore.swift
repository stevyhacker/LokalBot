import Combine
import CryptoKit
import Foundation

struct CotypingLearningExample: Codable, Equatable, Identifiable, Sendable {
    var id: UUID
    var createdAt: Date
    var appName: String
    var bundleID: String?
    var surfaceClass: String
    var contextHint: String?
    var prefixTail: String
    var acceptedText: String
    var scopeKey: String?
}

@MainActor
final class CotypingLearnedExample {
    struct RankingTerms: Equatable {
        let acceptedText: String
        let prefix: Set<String>
        let context: Set<String>
    }

    let example: CotypingLearningExample
    private(set) var hasReadText = false
    private var terms: RankingTerms?

    init(_ example: CotypingLearningExample) {
        self.example = example
    }

    var rankingTerms: RankingTerms? {
        if !hasReadText {
            terms = CotypingLearningRanker.rankingTerms(of: example)
            hasReadText = true
        }
        return terms
    }

    func dropRankingTerms() {
        terms = nil
        hasReadText = false
    }
}

enum CotypingLearningScope {
    static let nativeDocumentApps: Set<String> = [
        "com.apple.textedit", "com.apple.iwork.pages", "com.microsoft.word",
    ]

    static func key(bundleID: String?, documentURLString: String?) -> String? {
        guard let bundle = bundleID?.lowercased(), let raw = documentURLString,
              let url = URL(string: raw) else { return nil }
        let identity: String
        if nativeDocumentApps.contains(bundle), url.isFileURL,
           url.host == nil || url.host == "" || url.host == "localhost" {
            identity = url.standardizedFileURL.path
        } else if CotypingSurfaceClassifier.classify(bundleID: bundle) == .browser,
                  url.scheme == "https", url.host?.lowercased() == "docs.google.com",
                  url.user == nil, url.password == nil, url.port == nil {
            let parts = url.path.split(separator: "/")
            guard parts.count >= 3, parts[0] == "document", parts[1] == "d",
                  !parts[2].isEmpty else { return nil }
            identity = "https://docs.google.com/document/d/" + parts[2]
        } else {
            return nil
        }
        return SHA256.hash(data: Data((bundle + "\u{1f}" + identity).utf8))
            .map { String(format: "%02x", $0) }.joined()
    }
}

struct CotypingLearningSnapshot: Codable, Equatable, Sendable {
    var examples: [CotypingLearningExample] = []
    var personalization: CotypingPersonalizationSnapshot?

    enum CodingKeys: String, CodingKey {
        case examples
        case personalization
    }

    init(
        examples: [CotypingLearningExample] = [],
        personalization: CotypingPersonalizationSnapshot? = nil
    ) {
        self.examples = examples
        self.personalization = personalization
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        examples = try container.decodeIfPresent([CotypingLearningExample].self, forKey: .examples) ?? []
        personalization = try container.decodeIfPresent(CotypingPersonalizationSnapshot.self, forKey: .personalization)
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(examples, forKey: .examples)
        if let personalization, !personalization.isEmpty {
            try container.encode(personalization, forKey: .personalization)
        }
    }
}

struct CotypingAcceptedSuggestionBatch: Equatable, Sendable {
    struct LearningRecord: Equatable, Sendable {
        var field: CotypingField
        var acceptedText: String
    }

    struct Completion: Equatable, Sendable {
        var acceptedChunkCount: Int
        var learningRecord: LearningRecord?
    }

    private(set) var acceptedChunkCount = 0
    private var learningField: CotypingField?
    private var learningText = ""

    var isEmpty: Bool { acceptedChunkCount == 0 }

    mutating func append(
        field: CotypingField,
        acceptedText: String,
        learningEnabled: Bool
    ) {
        guard !acceptedText.isEmpty else { return }
        acceptedChunkCount += 1
        guard learningEnabled else { return }
        if learningField == nil { learningField = field }
        learningText += acceptedText
    }

    mutating func discardLearningRecord() {
        learningField = nil
        learningText = ""
    }

    mutating func complete() -> Completion? {
        guard acceptedChunkCount > 0 else { return nil }
        let learningRecord = learningField.map {
            LearningRecord(field: $0, acceptedText: learningText)
        }
        let completion = Completion(
            acceptedChunkCount: acceptedChunkCount,
            learningRecord: learningRecord)
        self = .init()
        return completion
    }
}

enum CotypingLearningRanker {
    static let maxAcceptedCharacters = 240
    static let maxPrefixCharacters = 180
    static let maxContextCharacters = 180
    static let minimumRankScore = 5
    static let retentionInterval: TimeInterval = 30 * 24 * 60 * 60

    static func acceptedText(_ text: String) -> String? {
        guard let cleaned = clean(text, maxCharacters: maxAcceptedCharacters),
              cleaned.count >= 3,
              !CotypingPromptLeakGuard.looksLikePromptScaffolding(cleaned) else { return nil }
        return cleaned
    }

    static func prefixTail(_ text: String) -> String? {
        clean(String(text.suffix(maxPrefixCharacters)), maxCharacters: maxPrefixCharacters)
    }

    static func contextHint(for field: CotypingField) -> String? {
        guard let surface = CotypingSurfaceComposer.compose(
            appName: field.appName,
            bundleID: field.bundleID,
            windowTitle: field.windowTitle,
            fieldPlaceholder: field.fieldPlaceholder)
        else { return nil }
        return clean(
            CotypingSurfaceComposer.prefaceLines(for: surface).joined(separator: " "),
            maxCharacters: maxContextCharacters)
    }

    static func canLearn(from field: CotypingField) -> Bool {
        guard !field.isSecure, field.learningScopeKey?.isEmpty == false else { return false }
        switch CotypingSurfaceClassifier.classify(bundleID: field.bundleID) {
        case .codeEditor, .terminal, .email, .chat:
            return false
        case .browser, .other:
            return true
        }
    }

    static func surfaceKey(for bundleID: String?) -> String {
        CotypingSurfaceClassifier.classify(bundleID: bundleID).learningKey
    }

    static func rankingTerms(of example: CotypingLearningExample) -> CotypingLearnedExample.RankingTerms? {
        guard let text = acceptedText(example.acceptedText) else { return nil }
        return .init(
            acceptedText: text,
            prefix: terms(in: example.prefixTail),
            context: example.contextHint.map { terms(in: $0) } ?? [])
    }

    @MainActor
    static func rankedExamples(
        _ examples: [CotypingLearnedExample],
        for field: CotypingField,
        limit: Int,
        now: Date = Date()
    ) -> [String] {
        guard canLearn(from: field), limit > 0 else { return [] }
        let surfaceKey = surfaceKey(for: field.bundleID)
        let prefixTerms = terms(in: field.precedingText)
        let contextTerms = contextHint(for: field).map { terms(in: $0) } ?? []

        let ranked = examples.compactMap { learned -> (score: Int, date: Date, text: String)? in
            let example = learned.example
            guard example.scopeKey == field.learningScopeKey,
                  sameBundle(example.bundleID, field.bundleID),
                  isRetained(example, now: now),
                  let saved = learned.rankingTerms else { return nil }
            let overlap = saved.prefix.count(where: prefixTerms.contains)
            guard overlap >= 2 else { return nil }
            var score = 0
            if sameBundle(example.bundleID, field.bundleID) { score += 8 }
            if example.surfaceClass == surfaceKey { score += 3 }
            score += min(overlap, 5)
            score += min(saved.context.count(where: contextTerms.contains), 4)
            if sameAppName(example.appName, field.appName) { score += 2 }
            guard score >= minimumRankScore else { return nil }
            return (score, example.createdAt, saved.acceptedText)
        }
        .sorted {
            if $0.score != $1.score { return $0.score > $1.score }
            return $0.date > $1.date
        }

        var seen = Set<String>()
        var selected: [String] = []
        for item in ranked {
            let key = item.text.lowercased()
            guard seen.insert(key).inserted else { continue }
            selected.append(item.text)
            if selected.count == limit { break }
        }
        return selected
    }

    static func isRetained(_ example: CotypingLearningExample, now: Date) -> Bool {
        example.scopeKey?.isEmpty == false
            && example.createdAt <= now
            && now.timeIntervalSince(example.createdAt) < retentionInterval
    }

    private static func clean(_ text: String, maxCharacters: Int) -> String? {
        var scalars = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            if CharacterSet.controlCharacters.contains(scalar) {
                scalars.append(" ")
            } else {
                scalars.append(scalar)
            }
        }
        let collapsed = String(scalars)
            .split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !collapsed.isEmpty else { return nil }
        return String(collapsed.prefix(maxCharacters))
    }

    private static func sameBundle(_ lhs: String?, _ rhs: String?) -> Bool {
        guard let lhs = lhs?.lowercased(), let rhs = rhs?.lowercased(),
              !lhs.isEmpty, !rhs.isEmpty else { return false }
        return lhs == rhs
    }

    private static func sameAppName(_ lhs: String, _ rhs: String) -> Bool {
        lhs.trimmingCharacters(in: .whitespacesAndNewlines)
            .caseInsensitiveCompare(rhs.trimmingCharacters(in: .whitespacesAndNewlines)) == .orderedSame
    }

    private static func terms(in text: String) -> Set<String> {
        Set(text.lowercased()
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
            .filter { $0.count >= 3 && !["the", "and", "for", "that", "this", "with", "you", "your"].contains($0) })
    }
}

protocol CotypingLearningPersisting: Sendable {
    func persist(_ snapshot: CotypingLearningSnapshot) async
    func forget() async throws
}

actor EncryptedCotypingLearningPersistence: CotypingLearningPersisting {
    private let url: URL
    private let key: SymmetricKey?

    init(url: URL, key: SymmetricKey?) {
        self.url = url
        self.key = key
    }

    func forget() throws {
        guard FileManager.default.fileExists(atPath: url.path) else { return }
        try FileManager.default.removeItem(at: url)
    }

    func persist(_ snapshot: CotypingLearningSnapshot) {
        guard let key else { return }
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true)
            let data = try JSONEncoder().encode(snapshot)
            let sealed = try AES.GCM.seal(data, using: key)
            guard let combined = sealed.combined else {
                throw NSError(
                    domain: "LokalBot",
                    code: 22,
                    userInfo: [NSLocalizedDescriptionKey: "Could not seal cotyping learning data."])
            }
            try combined.write(to: url, options: .atomic)
        } catch {
        }
    }
}

@MainActor
final class CotypingLearningStore: ObservableObject {
    private static let keychainAccount = "cotyping-learning-key"
    private static let fileName = "cotyping-learning.enc"
    static let readPruneInterval: TimeInterval = 60 * 60

    @Published private(set) var exampleCount = 0
    @Published private(set) var isForgetting = false

    private let now: () -> Date
    private var forgetTask: Task<Void, Error>?
    private let maxExamples: Int
    private let persistence: any CotypingLearningPersisting
    private var persistenceTask: Task<Void, Never>?
    private var revision = 0
    private var enqueuedRevision = 0
    private var lastPrunedAt: Date?
    private(set) var learned: [CotypingLearnedExample] {
        didSet { exampleCount = learned.count }
    }
    private var booster = CotypingPersonalizationBooster()

    init(
        storageRoot: URL,
        maxExamples: Int = 500,
        persistence: (any CotypingLearningPersisting)? = nil,
        initialSnapshot: CotypingLearningSnapshot? = nil,
        now: @escaping () -> Date = Date.init
    ) {
        let url = storageRoot.appendingPathComponent(Self.fileName)
        self.maxExamples = maxExamples
        self.now = now
        let key: SymmetricKey?
        let snapshot: CotypingLearningSnapshot
        if let initialSnapshot {
            key = nil
            snapshot = initialSnapshot
        } else {
            key = try? KeychainSecrets.symmetricKey(account: Self.keychainAccount)
            snapshot = Self.load(from: url, key: key)
        }
        self.learned = snapshot.examples.map(CotypingLearnedExample.init)
        self.booster = CotypingPersonalizationBooster(snapshot: snapshot.personalization ?? .init())
        self.persistence = persistence
            ?? EncryptedCotypingLearningPersistence(url: url, key: key)
        self.exampleCount = learned.count
        pruneExpiredExamples()
    }

    func recordCompletedSuggestion(field: CotypingField, acceptedText rawText: String) {
        pruneExpiredExamples()
        guard !isForgetting, !field.isSecure else { return }
        let surface = CotypingSurfaceClassifier.classify(
            bundleID: field.bundleID,
            isIntegratedTerminal: field.isIntegratedTerminal)
        var changed = false
        if surface != .terminal,
           let cleanedAccepted = CotypingLearningRanker.acceptedText(rawText),
           booster.record(precedingText: field.precedingText, acceptedText: cleanedAccepted, now: now()) {
            changed = true
        }
        if CotypingLearningRanker.canLearn(from: field),
           let acceptedText = CotypingLearningRanker.acceptedText(rawText) {
            let contextHint = CotypingLearningRanker.contextHint(for: field)
            let prefixTail = CotypingLearningRanker.prefixTail(field.precedingText) ?? ""
            if ScreenContextPrivacy.redact(acceptedText).count == 0,
               ScreenContextPrivacy.redact(prefixTail).count == 0,
               contextHint.map({ ScreenContextPrivacy.redact($0).count == 0 }) ?? true {
                let example = CotypingLearningExample(
                    id: UUID(),
                    createdAt: now(),
                    appName: field.appName,
                    bundleID: field.bundleID,
                    surfaceClass: CotypingLearningRanker.surfaceKey(for: field.bundleID),
                    contextHint: contextHint,
                    prefixTail: prefixTail,
                    acceptedText: acceptedText,
                    scopeKey: field.learningScopeKey)
                learned.append(CotypingLearnedExample(example))
                if learned.count > maxExamples {
                    learned.removeFirst(learned.count - maxExamples)
                }
                changed = true
            }
        }
        guard changed else { return }
        revision &+= 1
        enqueuePersistence()
    }

    func examples(for field: CotypingField, limit: Int) -> [String] {
        pruneExpiredExamplesIfDue()
        return CotypingLearningRanker.rankedExamples(learned, for: field, limit: limit, now: now())
    }

    func logitBoosts(for precedingText: String, memoryText: String? = nil) -> [CotypingLogitBoost] {
        pruneExpiredExamplesIfDue()
        let memoryVocab = CotypingPersonalizationBooster.memoryVocabulary(from: memoryText)
        return booster.logitBoosts(for: precedingText, memoryVocabulary: memoryVocab, now: now())
    }

    func dropRankingTerms() {
        learned.forEach { $0.dropRankingTerms() }
    }

    func forgetAll() async throws {
        if let forgetTask { return try await forgetTask.value }
        isForgetting = true
        learned = []
        booster.reset()
        lastPrunedAt = nil
        revision &+= 1
        enqueuedRevision = revision
        let previous = persistenceTask
        let persistence = persistence
        let deletion = Task.detached(priority: .utility) {
            await previous?.value
            try await persistence.forget()
        }
        forgetTask = deletion
        persistenceTask = Task.detached { _ = try? await deletion.value }
        defer { forgetTask = nil; isForgetting = false }
        try await deletion.value
    }

    private func pruneExpiredExamplesIfDue() {
        let current = now()
        if let lastPrunedAt,
           current >= lastPrunedAt,
           current.timeIntervalSince(lastPrunedAt) < Self.readPruneInterval {
            return
        }
        pruneExpiredExamples(at: current)
    }

    private func pruneExpiredExamples(at current: Date? = nil) {
        let current = current ?? now()
        lastPrunedAt = current
        let retained = learned.filter { CotypingLearningRanker.isRetained($0.example, now: current) }
        let examplesChanged = retained.count != learned.count
        let boosterChanged = booster.prune(now: current)
        guard examplesChanged || boosterChanged else { return }
        learned = retained
        revision &+= 1
        enqueuePersistence()
    }

    func flushPersistence() async {
        if revision != enqueuedRevision { enqueuePersistence() }
        let pending = persistenceTask
        await pending?.value
    }

    func waitForPendingPersistence() async {
        let pending = persistenceTask
        await pending?.value
    }

    private func enqueuePersistence() {
        let persistedSnapshot = CotypingLearningSnapshot(
            examples: learned.map(\.example),
            personalization: booster.snapshot.isEmpty ? nil : booster.snapshot)
        enqueuedRevision = revision
        let previous = persistenceTask
        let persistence = persistence
        persistenceTask = Task.detached(priority: .utility) {
            if let previous { await previous.value }
            await persistence.persist(persistedSnapshot)
        }
    }

    private static func load(from url: URL, key: SymmetricKey?) -> CotypingLearningSnapshot {
        guard let encrypted = try? Data(contentsOf: url),
              let key,
              let sealed = try? AES.GCM.SealedBox(combined: encrypted),
              let data = try? AES.GCM.open(sealed, using: key),
              let snapshot = try? JSONDecoder().decode(CotypingLearningSnapshot.self, from: data)
        else { return .init() }
        return snapshot
    }
}

private extension CotypingSurfaceClass {
    var learningKey: String {
        switch self {
        case .codeEditor: "codeEditor"
        case .terminal: "terminal"
        case .email: "email"
        case .chat: "chat"
        case .browser: "browser"
        case .other: "other"
        }
    }
}
