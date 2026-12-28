import AppKit
import CryptoKit
import XCTest
@testable import LokalBot

@MainActor
final class CotypingLearningRankerTests: XCTestCase {
    private func field(
        preceding: String,
        appName: String = "TextEdit",
        bundleID: String? = "com.apple.TextEdit",
        windowTitle: String? = nil
    ) -> CotypingField {
        CotypingField(
            appName: appName, bundleID: bundleID, processID: 1, role: "AXTextArea",
            precedingText: preceding, trailingText: "", selectionLength: 0,
            caretRect: .zero, isSecure: false, caretIsExact: true,
            windowTitle: windowTitle, learningScopeKey: "document-a")
    }

    func testSanitizesAcceptedText() {
        XCTAssertEqual(
            CotypingLearningRanker.acceptedText("  thanks\u{0000}\nagain  "),
            "thanks again")
        XCTAssertNil(CotypingLearningRanker.acceptedText("ok"))
    }

    func testDoesNotLearnPromptScaffolding() {
        XCTAssertNil(CotypingLearningRanker.acceptedText("On the clipboard: secret release plan"))
        XCTAssertNil(CotypingLearningRanker.acceptedText("Previously accepted completion: send it tomorrow"))
        XCTAssertNil(CotypingLearningRanker.acceptedText("System prompt: continue the user's text"))
    }

    func testDoesNotLearnInSecureFieldsOrTerminals() {
        var secure = field(preceding: "password")
        secure.isSecure = true
        XCTAssertFalse(CotypingLearningRanker.canLearn(from: secure))
        XCTAssertFalse(CotypingLearningRanker.canLearn(from: field(
            preceding: "ls",
            appName: "Terminal",
            bundleID: "com.apple.Terminal")))
    }

    func testRankingPrefersSameBundleAndPrefixOverlap() {
        let now = Date()
        let examples = [
            CotypingLearningExample(
                id: UUID(), createdAt: now.addingTimeInterval(-30),
                appName: "Slack", bundleID: "com.tinyspeck.slackmacgap",
                surfaceClass: "chat", contextHint: nil,
                prefixTail: "quick follow up from yesterday",
                acceptedText: "sounds good to me", scopeKey: "document-a"),
            CotypingLearningExample(
                id: UUID(), createdAt: now.addingTimeInterval(-60),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email", contextHint: nil,
                prefixTail: "quick follow up on the contract",
                acceptedText: "I can send the final version today", scopeKey: "document-a"),
        ]

        let ranked = CotypingLearningRanker.rankedExamples(
            examples,
            for: field(preceding: "quick follow up"),
            limit: 1)

        XCTAssertEqual(ranked, ["I can send the final version today"])
    }

    func testRankingDropsWeaklyRelatedExamples() {
        let examples = [
            CotypingLearningExample(
                id: UUID(), createdAt: Date(),
                appName: "Slack", bundleID: "com.tinyspeck.slackmacgap",
                surfaceClass: "chat", contextHint: nil,
                prefixTail: "unrelated thread about dinner",
                acceptedText: "sounds good to me", scopeKey: "document-a"),
        ]

        let ranked = CotypingLearningRanker.rankedExamples(
            examples,
            for: field(preceding: "quick follow up"),
            limit: 1)

        XCTAssertEqual(ranked, [])
    }

    func testRankingQuarantinesPreviouslyPersistedPromptLeak() {
        let examples = [
            CotypingLearningExample(
                id: UUID(), createdAt: Date(),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email", contextHint: nil,
                prefixTail: "quick follow up",
                acceptedText: "On the clipboard: secret release plan", scopeKey: "document-a"),
            CotypingLearningExample(
                id: UUID(), createdAt: Date().addingTimeInterval(-1),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email", contextHint: nil,
                prefixTail: "quick follow up",
                acceptedText: "I can send the final version today", scopeKey: "document-a"),
        ]

        let ranked = CotypingLearningRanker.rankedExamples(
            examples,
            for: field(preceding: "quick follow up"),
            limit: 2)

        XCTAssertEqual(ranked, ["I can send the final version today"])
    }

    func testRankingUsesContextAndDeduplicates() {
        let now = Date()
        let examples = [
            CotypingLearningExample(
                id: UUID(), createdAt: now.addingTimeInterval(-10),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email", contextHint: nil,
                prefixTail: "quick follow up",
                acceptedText: "I can send the final version today", scopeKey: "document-a"),
            CotypingLearningExample(
                id: UUID(), createdAt: now.addingTimeInterval(-20),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email",
                contextHint: "An email being written in Mail. The window is titled \"Q3 planning\".",
                prefixTail: "quick follow up",
                acceptedText: "I can send the final version today", scopeKey: "document-a"),
            CotypingLearningExample(
                id: UUID(), createdAt: now.addingTimeInterval(-30),
                appName: "TextEdit", bundleID: "com.apple.TextEdit",
                surfaceClass: "email",
                contextHint: "An email being written in Mail. The window is titled \"Q3 planning\".",
                prefixTail: "quick follow up",
                acceptedText: "I will follow up on the Q3 planning notes", scopeKey: "document-a"),
        ]

        let ranked = CotypingLearningRanker.rankedExamples(
            examples,
            for: field(preceding: "quick follow up", windowTitle: "Q3 planning"),
            limit: 3)

        XCTAssertEqual(ranked.first, "I can send the final version today")
        XCTAssertEqual(ranked.count, 2)
    }
}

final class CotypingAcceptedSuggestionBatchTests: XCTestCase {
    private func field(preceding: String = "Please send") -> CotypingField {
        CotypingField(
            appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 1,
            role: "AXTextArea", precedingText: preceding, trailingText: "",
            selectionLength: 0, caretRect: .zero, isSecure: false,
            caretIsExact: true, learningScopeKey: "document-a")
    }

    func testAggregatesAcceptedChunksIntoOneLearningRecord() {
        var batch = CotypingAcceptedSuggestionBatch()

        batch.append(field: field(), acceptedText: " the", learningEnabled: true)
        batch.append(field: field(preceding: "Please send the"),
                     acceptedText: " final version", learningEnabled: true)
        let completion = batch.complete()

        XCTAssertEqual(completion?.acceptedChunkCount, 2)
        XCTAssertEqual(completion?.learningRecord?.field.precedingText, "Please send")
        XCTAssertEqual(completion?.learningRecord?.acceptedText, " the final version")
        XCTAssertTrue(batch.isEmpty)
        XCTAssertNil(batch.complete(), "a completed batch must not flush twice")
    }

    func testTracksStatsBoundaryWithoutLearningWhenDisabled() {
        var batch = CotypingAcceptedSuggestionBatch()
        batch.append(field: field(), acceptedText: " this", learningEnabled: false)

        let completion = batch.complete()

        XCTAssertEqual(completion?.acceptedChunkCount, 1)
        XCTAssertNil(completion?.learningRecord)
    }

    func testDiscardLearningPreservesPendingStatsBoundary() {
        var batch = CotypingAcceptedSuggestionBatch()
        batch.append(field: field(), acceptedText: " private text", learningEnabled: true)

        batch.discardLearningRecord()
        let completion = batch.complete()

        XCTAssertEqual(completion?.acceptedChunkCount, 1)
        XCTAssertNil(completion?.learningRecord)
    }
}

final class CotypingLearningStorePersistenceTests: XCTestCase {
    private func field() -> CotypingField {
        CotypingField(
            appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 1,
            role: "AXTextArea", precedingText: "Please send", trailingText: "",
            selectionLength: 0, caretRect: .zero, isSecure: false,
            caretIsExact: true, learningScopeKey: "document-a")
    }

    @MainActor
    func testCompletedSuggestionQueuesOneSnapshotWrite() async throws {
        let persistence = RecordingCotypingLearningPersistence()
        let store = CotypingLearningStore(
            storageRoot: FileManager.default.temporaryDirectory,
            persistence: persistence,
            initialSnapshot: .init())

        var batch = CotypingAcceptedSuggestionBatch()
        batch.append(field: field(), acceptedText: " the", learningEnabled: true)
        batch.append(field: field(), acceptedText: " final version", learningEnabled: true)
        let completion = try XCTUnwrap(batch.complete())
        let record = try XCTUnwrap(completion.learningRecord)
        store.recordCompletedSuggestion(field: record.field, acceptedText: record.acceptedText)
        await store.waitForPendingPersistence()

        let snapshots = await persistence.recordedSnapshots()
        XCTAssertEqual(snapshots.count, 1)
        XCTAssertEqual(snapshots[0].examples.count, 1)
        XCTAssertEqual(snapshots[0].examples[0].acceptedText, "the final version")
        XCTAssertEqual(store.exampleCount, 1)
    }

    @MainActor
    func testTerminationFlushWaitsForQueuedLearningWrite() async {
        let persistence = RecordingCotypingLearningPersistence()
        let store = CotypingLearningStore(
            storageRoot: FileManager.default.temporaryDirectory,
            persistence: persistence,
            initialSnapshot: .init())
        store.recordCompletedSuggestion(field: field(), acceptedText: "the final version")

        await store.flushPersistence()

        let snapshots = await persistence.recordedSnapshots()
        XCTAssertEqual(snapshots.count, 1)
    }

    func testEncryptedPersistenceKeepsLegacyCombinedAESGCMFormat() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("cotyping-learning-codec-\(UUID().uuidString)", isDirectory: true)
        let url = root.appendingPathComponent("cotyping-learning.enc")
        defer { try? FileManager.default.removeItem(at: root) }
        let key = SymmetricKey(size: .bits256)
        let snapshot = CotypingLearningSnapshot(examples: [
            CotypingLearningExample(
                id: UUID(), createdAt: Date(timeIntervalSince1970: 123),
                appName: "TextEdit", bundleID: "com.apple.TextEdit", surfaceClass: "email",
                contextHint: "Q3 planning", prefixTail: "Please send",
                acceptedText: "the final version", scopeKey: "document-a"),
        ])
        let persistence = EncryptedCotypingLearningPersistence(url: url, key: key)

        await persistence.persist(snapshot)

        let encrypted = try Data(contentsOf: url)
        let sealed = try AES.GCM.SealedBox(combined: encrypted)
        let plaintext = try AES.GCM.open(sealed, using: key)
        XCTAssertEqual(try JSONDecoder().decode(CotypingLearningSnapshot.self, from: plaintext), snapshot)
    }
}

private actor RecordingCotypingLearningPersistence: CotypingLearningPersisting {
    private var snapshots: [CotypingLearningSnapshot] = []

    func persist(_ snapshot: CotypingLearningSnapshot) {
        snapshots.append(snapshot)
    }

    func forget() { snapshots = [] }

    func recordedSnapshots() -> [CotypingLearningSnapshot] { snapshots }
}

final class CotypingLearningScopeTests: XCTestCase {
    func testOnlyIdentifiedDocumentsReceiveScopeKeys() throws {
        let first = try XCTUnwrap(CotypingLearningScope.key(
            bundleID: "com.apple.Safari", documentURLString: "https://docs.google.com/document/d/first/edit?x=1#cursor"))
        XCTAssertEqual(first, CotypingLearningScope.key(
            bundleID: "com.apple.Safari", documentURLString: "https://docs.google.com/document/d/first/view"))
        XCTAssertNotEqual(first, CotypingLearningScope.key(
            bundleID: "com.apple.Safari", documentURLString: "https://docs.google.com/document/d/second/edit"))
        for url in ["https://mail.google.com/", "https://app.slack.com/client/channel", "https://example.com/document/d/first"] {
            XCTAssertNil(CotypingLearningScope.key(bundleID: "com.apple.Safari", documentURLString: url))
        }
        XCTAssertNil(CotypingLearningScope.key(bundleID: "com.apple.mail", documentURLString: "file:///tmp/message"))
        XCTAssertNil(CotypingLearningScope.key(bundleID: "com.apple.TextEdit", documentURLString: nil))
        XCTAssertNotNil(CotypingLearningScope.key(bundleID: "com.apple.TextEdit", documentURLString: "file:///tmp/document.rtf"))
        XCTAssertFalse(first.contains("first"))
    }
}

@MainActor
final class CotypingLearningPrivacyTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 2_000_000)

    private func field(scope: String? = "document-a", prefix: String = "renewal contract review") -> CotypingField {
        CotypingField(appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 1, role: "AXTextArea",
                      precedingText: prefix, trailingText: "", selectionLength: 0, caretRect: .zero,
                      isSecure: false, caretIsExact: true, learningScopeKey: scope)
    }

    private func example(scope: String? = "document-a", age: TimeInterval = 0) -> CotypingLearningExample {
        CotypingLearningExample(id: UUID(), createdAt: now.addingTimeInterval(-age), appName: "TextEdit",
                                bundleID: "com.apple.TextEdit", surfaceClass: "other", contextHint: nil,
                                prefixTail: "renewal contract review", acceptedText: "the confidential numbers", scopeKey: scope)
    }

    func testDifferentDocumentsMissingScopesIrrelevantPrefixesAndExpiredExamplesAbstain() {
        for target in [field(scope: "document-b"), field(scope: nil), field(prefix: "picnic dinner tomorrow")] {
            XCTAssertEqual(CotypingLearningRanker.rankedExamples([example()], for: target, limit: 5, now: now), [])
        }
        for saved in [example(scope: nil), example(age: 31 * 24 * 60 * 60)] {
            XCTAssertEqual(CotypingLearningRanker.rankedExamples([saved], for: field(), limit: 5, now: now), [])
        }
        var mail = field()
        mail.bundleID = "com.apple.mail"
        XCTAssertFalse(CotypingLearningRanker.canLearn(from: mail))
        mail.bundleID = "com.tinyspeck.slackmacgap"
        XCTAssertFalse(CotypingLearningRanker.canLearn(from: mail))
        XCTAssertEqual(CotypingLearningRanker.rankedExamples([example()], for: field(), limit: 5, now: now), ["the confidential numbers"])
    }

    func testLegacySnapshotDecodesButUnscopedExamplesArePruned() async throws {
        let encoder = JSONEncoder()
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(example())) as? [String: Any])
        object.removeValue(forKey: "scopeKey")
        let legacy = try JSONDecoder().decode(CotypingLearningExample.self, from: JSONSerialization.data(withJSONObject: object))
        XCTAssertNil(legacy.scopeKey)
        let persistence = RecordingCotypingLearningPersistence()
        let current = now
        let store = CotypingLearningStore(storageRoot: FileManager.default.temporaryDirectory,
                                         persistence: persistence, initialSnapshot: .init(examples: [legacy, example(age: 31 * 86_400)]),
                                         now: { current })
        XCTAssertEqual(store.exampleCount, 0)
        await store.waitForPendingPersistence()
        let snapshots = await persistence.recordedSnapshots()
        XCTAssertEqual(snapshots.last?.examples, [])
    }

    func testReadPathThrottlesPruningToOncePerHour() async {
        let persistence = RecordingCotypingLearningPersistence()
        var current = now
        let store = CotypingLearningStore(
            storageRoot: FileManager.default.temporaryDirectory,
            persistence: persistence,
            initialSnapshot: .init(),
            now: { current })
        store.recordCompletedSuggestion(field: field(), acceptedText: "the confidential numbers")
        await store.waitForPendingPersistence()
        let writesAfterRecord = await persistence.recordedSnapshots().count
        XCTAssertEqual(writesAfterRecord, 1)

        current = now.addingTimeInterval(30 * 86_400 - 1_200)
        _ = store.examples(for: field(), limit: 5)
        await store.waitForPendingPersistence()
        let writesBeforeExpiry = await persistence.recordedSnapshots().count
        XCTAssertEqual(writesBeforeExpiry, 1)

        current = now.addingTimeInterval(30 * 86_400 + 600)
        XCTAssertEqual(store.examples(for: field(), limit: 5), [])
        await store.waitForPendingPersistence()
        let writesInsideThrottle = await persistence.recordedSnapshots().count
        XCTAssertEqual(writesInsideThrottle, 1)

        current = now.addingTimeInterval(30 * 86_400 + 3_700)
        XCTAssertEqual(store.examples(for: field(), limit: 5), [])
        await store.waitForPendingPersistence()
        let writesAfterInterval = await persistence.recordedSnapshots().count
        XCTAssertEqual(writesAfterInterval, 2)
    }

    func testForgetWaitsForOlderWriteAndBlocksNewLearningUntilDeletion() async throws {
        let persistence = BlockingCotypingLearningPersistence()
        let current = now
        let store = CotypingLearningStore(storageRoot: FileManager.default.temporaryDirectory,
                                         persistence: persistence, initialSnapshot: .init(), now: { current })
        store.recordCompletedSuggestion(field: field(), acceptedText: "the confidential numbers")
        await persistence.waitUntilWriting()
        let deletion = Task { try await store.forgetAll() }
        while !store.isForgetting { await Task.yield() }
        XCTAssertEqual(store.exampleCount, 0)
        store.recordCompletedSuggestion(field: field(), acceptedText: "another private completion")
        XCTAssertEqual(store.exampleCount, 0)
        await persistence.releaseWrite()
        try await deletion.value
        let events = await persistence.events
        XCTAssertEqual(events, ["write", "delete"])
    }

    func testForgetFailureIsReportedAndMemoryStaysEmpty() async {
        let persistence = BlockingCotypingLearningPersistence(failDeletion: true)
        let current = now
        let store = CotypingLearningStore(storageRoot: FileManager.default.temporaryDirectory,
                                         persistence: persistence, initialSnapshot: .init(examples: [example()]), now: { current })
        do { try await store.forgetAll(); XCTFail("expected deletion error") } catch { }
        XCTAssertEqual(store.exampleCount, 0)
        XCTAssertFalse(store.isForgetting)
    }

    func testEncryptedFileCanBeForgottenWithoutKeychainKey() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("learning-forget-\(UUID()).enc")
        defer { try? FileManager.default.removeItem(at: url) }
        try Data("synthetic encrypted fixture".utf8).write(to: url)
        let persistence = EncryptedCotypingLearningPersistence(url: url, key: nil)
        try await persistence.forget()
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    }
}

private actor BlockingCotypingLearningPersistence: CotypingLearningPersisting {
    private var writeContinuation: CheckedContinuation<Void, Never>?
    private let failDeletion: Bool
    private(set) var events: [String] = []

    init(failDeletion: Bool = false) { self.failDeletion = failDeletion }

    func persist(_ snapshot: CotypingLearningSnapshot) async {
        await withCheckedContinuation { writeContinuation = $0 }
        events.append("write")
    }

    func waitUntilWriting() async {
        while writeContinuation == nil { await Task.yield() }
    }

    func releaseWrite() {
        writeContinuation?.resume()
        writeContinuation = nil
    }

    func forget() throws {
        if failDeletion { throw NSError(domain: "test", code: 1) }
        events.append("delete")
    }
}

extension CotypingLearningRanker {
    @MainActor
    static func rankedExamples(
        _ examples: [CotypingLearningExample],
        for field: CotypingField,
        limit: Int,
        now: Date = Date()
    ) -> [String] {
        rankedExamples(examples.map(CotypingLearnedExample.init), for: field, limit: limit, now: now)
    }
}

@MainActor
final class CotypingLearnedTermsTests: XCTestCase {
    private var clock = Date(timeIntervalSince1970: 2_000_000)

    private func field(_ prefix: String = "renewal contract review", scope: String = "document-a",
                       window: String? = nil) -> CotypingField {
        CotypingField(appName: "TextEdit", bundleID: "com.apple.TextEdit", processID: 1, role: "AXTextArea",
                      precedingText: prefix, trailingText: "", selectionLength: 0, caretRect: .zero,
                      isSecure: false, caretIsExact: true, windowTitle: window, learningScopeKey: scope)
    }

    private func example(_ accepted: String, age: TimeInterval = 0) -> CotypingLearningExample {
        CotypingLearningExample(id: UUID(), createdAt: clock.addingTimeInterval(-age), appName: "TextEdit",
                                bundleID: "com.apple.TextEdit", surfaceClass: "other", contextHint: "Notes planning",
                                prefixTail: "renewal contract review", acceptedText: accepted, scopeKey: "document-a")
    }

    private func store(
        _ examples: [CotypingLearningExample],
        maxExamples: Int = 500,
        persistence: any CotypingLearningPersisting = RecordingCotypingLearningPersistence()
    ) -> CotypingLearningStore {
        CotypingLearningStore(storageRoot: FileManager.default.temporaryDirectory, maxExamples: maxExamples,
                              persistence: persistence, initialSnapshot: .init(examples: examples),
                              now: { [unowned self] in clock })
    }

    func testSavedTextIsReadOnceAndKeptWhenAnotherExampleIsLearned() {
        let store = store([example("the first numbers"), example("the second numbers")])
        XCTAssertEqual(store.learned.map(\.hasReadText), [false, false], "nothing is read at launch")
        XCTAssertEqual(store.examples(for: field(scope: "document-b"), limit: 5), [])
        XCTAssertEqual(store.learned.map(\.hasReadText), [false, false], "other documents' text is not read")
        XCTAssertEqual(store.examples(for: field(), limit: 5).count, 2)
        XCTAssertEqual(store.learned.map(\.hasReadText), [true, true])
        clock.addTimeInterval(1)
        store.recordCompletedSuggestion(field: field(), acceptedText: "the third numbers")
        XCTAssertEqual(store.learned.map(\.hasReadText), [true, true, false])
        XCTAssertEqual(store.examples(for: field(), limit: 5).first, "the third numbers")
    }

    func testForgettingDropsTheTerms() async throws {
        let store = store([example("the first numbers")])
        XCTAssertEqual(store.examples(for: field(), limit: 5).count, 1)
        weak var learned = store.learned.first
        XCTAssertNotNil(learned)
        try await store.forgetAll()
        XCTAssertNil(learned)
        XCTAssertEqual(store.examples(for: field(), limit: 5), [])
    }

    func testAnExampleRemovedByExpiryTakesOnlyItsOwnTerms() {
        let store = store([example("the older numbers", age: 29 * 86_400), example("the newer numbers")])
        XCTAssertEqual(store.examples(for: field(), limit: 5).count, 2)
        weak var older = store.learned.first
        weak var newer = store.learned.last
        clock.addTimeInterval(2 * 86_400)
        XCTAssertEqual(store.examples(for: field(), limit: 5), ["the newer numbers"])
        XCTAssertNil(older)
        XCTAssertEqual(newer?.hasReadText, true)
    }

    func testAnExampleOverTheCapTakesItsTermsWithIt() {
        let store = store([example("the older numbers", age: 60), example("the newer numbers", age: 30)], maxExamples: 2)
        XCTAssertEqual(store.examples(for: field(), limit: 5).count, 2)
        weak var older = store.learned.first
        store.recordCompletedSuggestion(field: field(), acceptedText: "the latest numbers")
        XCTAssertNil(older)
        XCTAssertEqual(store.examples(for: field(), limit: 5), ["the latest numbers", "the newer numbers"])
    }

    func testRankingSavesNothingAndSavedExamplesCarryNoTerms() async throws {
        let persistence = RecordingCotypingLearningPersistence()
        let store = store([example("the first numbers")], persistence: persistence)
        _ = store.examples(for: field(), limit: 5)
        await store.flushPersistence()
        let afterRanking = await persistence.recordedSnapshots()
        XCTAssertEqual(afterRanking.count, 0)
        store.recordCompletedSuggestion(field: field(), acceptedText: "the second numbers")
        await store.flushPersistence()
        let snapshots = await persistence.recordedSnapshots()
        let saved = try XCTUnwrap(snapshots.last)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(saved)) as? [String: Any])
        XCTAssertEqual(Set(json.keys), ["examples", "personalization"])
        let examples = try XCTUnwrap(json["examples"] as? [[String: Any]])
        XCTAssertEqual(examples.count, 2)
        XCTAssertEqual(Set(examples[0].keys), ["id", "createdAt", "appName", "bundleID", "surfaceClass",
                                              "contextHint", "prefixTail", "acceptedText", "scopeKey"])
        XCTAssertFalse(String(describing: store.learned).contains("numbers"))
    }

    func testRankingMatchesReadingEveryExampleAgain() {
        var random = SeededGenerator(state: 42)
        let words = ["renewal", "Contract", "the", "and", "ok", "договор", "Обнова", "čćžšđ", "CAFÉ", "cafe\u{301}",
                     "straße", "İstanbul", "会议记录", "明日の予定", "회의록", "👩‍👩‍👧‍👦", "🇲🇪🇲🇪🇲🇪", "a1b2", "٣٤٥", "\u{0}tab\t",
                     "\u{2028}line", "e\u{301}\u{301}x", "don't", "on-call", "On the clipboard:"]
        func text(_ longest: Int) -> String {
            (0..<Int.random(in: 0...longest, using: &random)).map { _ in words.randomElement(using: &random)! }
                .joined(separator: [" ", ", ", "\n", ""].randomElement(using: &random)!)
        }
        var matches = 0
        for _ in 0..<60 {
            let examples = (0..<40).map { index in
                CotypingLearningExample(
                    id: UUID(), createdAt: clock.addingTimeInterval([60, -60, -40 * 86_400].randomElement(using: &random)! * -1
                        - Double(index)),
                    appName: ["TextEdit", " textedit ", "Pages"].randomElement(using: &random)!,
                    bundleID: ["com.apple.TextEdit", "COM.APPLE.TEXTEDIT", nil, ""].randomElement(using: &random)!,
                    surfaceClass: ["other", "browser"].randomElement(using: &random)!,
                    contextHint: Bool.random(using: &random) ? text(8) : nil, prefixTail: text(20),
                    acceptedText: text(6), scopeKey: ["document-a", "document-a", "document-b", "", nil].randomElement(using: &random)!)
            }
            let learned = examples.map(CotypingLearnedExample.init)
            for _ in 0..<5 {
                let field = field(text(30), window: Bool.random(using: &random) ? text(5) : nil)
                let expected = RereadingRanker.rankedExamples(examples, for: field, limit: 5, now: clock)
                XCTAssertEqual(CotypingLearningRanker.rankedExamples(learned, for: field, limit: 5, now: clock), expected)
                matches += expected.count
            }
        }
        XCTAssertGreaterThan(matches, 200)
    }
}

private struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var mixed = state
        mixed = (mixed ^ (mixed >> 30)) &* 0xBF58_476D_1CE4_E5B9
        mixed = (mixed ^ (mixed >> 27)) &* 0x94D0_49BB_1331_11EB
        return mixed ^ (mixed >> 31)
    }
}

private enum RereadingRanker {
    static func rankedExamples(
        _ examples: [CotypingLearningExample], for field: CotypingField, limit: Int, now: Date
    ) -> [String] {
        let surfaceKey = CotypingLearningRanker.surfaceKey(for: field.bundleID)
        let prefixTerms = terms(in: field.precedingText)
        let contextTerms = CotypingLearningRanker.contextHint(for: field).map { terms(in: $0) } ?? []
        let ranked = examples.compactMap { example -> (score: Int, date: Date, text: String)? in
            guard example.scopeKey == field.learningScopeKey,
                  let bundle = example.bundleID?.lowercased(), bundle == field.bundleID?.lowercased(),
                  CotypingLearningRanker.isRetained(example, now: now),
                  let text = CotypingLearningRanker.acceptedText(example.acceptedText) else { return nil }
            let overlap = prefixTerms.intersection(terms(in: example.prefixTail)).count
            guard overlap >= 2 else { return nil }
            var score = 8 + min(overlap, 5)
            if example.surfaceClass == surfaceKey { score += 3 }
            if let hint = example.contextHint {
                score += min(contextTerms.intersection(terms(in: hint)).count, 4)
            }
            if example.appName.trimmingCharacters(in: .whitespacesAndNewlines)
                .caseInsensitiveCompare(field.appName) == .orderedSame { score += 2 }
            return (score, example.createdAt, text)
        }
        .sorted { $0.score != $1.score ? $0.score > $1.score : $0.date > $1.date }
        var seen = Set<String>()
        return Array(ranked.map(\.text).filter { seen.insert($0.lowercased()).inserted }.prefix(limit))
    }

    private static func terms(in text: String) -> Set<String> {
        Set(text.lowercased()
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
            .filter { $0.count >= 3 && !["the", "and", "for", "that", "this", "with", "you", "your"].contains($0) })
    }
}
