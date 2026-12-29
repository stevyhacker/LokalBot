import Foundation
import Testing
@testable import LokalBotCompanionKit

@Suite("Ask citations")
struct AskCitationParserTests {
    @Test func markersInOrderOfFirstUse() {
        #expect(AskCitationParser.markers(in: "Cut to three steps [2] and test it [1][2]. Ship it [3].") == [2, 1, 3])
        #expect(AskCitationParser.markers(in: "Grouped [1, 4] markers") == [1, 4])
        #expect(AskCitationParser.markers(in: "No markers, a [link](https://example.com) and [x].") == [])
    }

    @Test func linksOnlyKnownCitations() {
        let linked = AskCitationParser.linkedMarkdown("Three steps [1]. Legal [7]. Flag [1, 2].", valid: [1, 2])
        #expect(linked == "Three steps [1](lokalbot-citation://source/1). Legal [7]. Flag [1](lokalbot-citation://source/1)[2](lokalbot-citation://source/2).")
    }

    @Test func leavesMarkdownLinksAlone() {
        let text = "See [the doc](https://example.com) and [1]."
        #expect(AskCitationParser.linkedMarkdown(text, valid: [1]) == "See [the doc](https://example.com) and [1](lokalbot-citation://source/1).")
    }

    @Test func holdsBackAMarkerCutOffWhileStreaming() {
        #expect(AskCitationParser.linkedMarkdown("You agreed [", valid: [1], streaming: true) == "You agreed ")
        #expect(AskCitationParser.linkedMarkdown("You agreed [1", valid: [1], streaming: true) == "You agreed ")
        #expect(AskCitationParser.linkedMarkdown("You agreed [1, ", valid: [1], streaming: true) == "You agreed ")
        #expect(AskCitationParser.linkedMarkdown("You agreed [1", valid: [1]) == "You agreed [1")
    }

    @Test func citationLinksRoundTrip() throws {
        let url = try #require(URL(string: "lokalbot-citation://source/12"))
        #expect(AskCitationParser.citationNumber(from: url) == 12)
        #expect(AskCitationParser.citationNumber(from: URL(string: "https://source/12")!) == nil)
    }

    @Test func plainTextDropsMarkers() {
        #expect(AskCitationParser.plainText("Three steps [1]. Ship it [2][3].") == "Three steps. Ship it.")
    }

    @Test func shareTextAppendsUniqueCitedMeetingTitles() {
        let citations = [
            AskCitation(index: 1, meetingId: "m1", at: 724, label: "Design review · 12:04"),
            AskCitation(index: 2, meetingId: "m1", at: 910, label: "Design review · 15:10"),
            AskCitation(index: 3, meetingId: nil, at: nil, label: "Figma · 11:02"),
            AskCitation(index: 4, meetingId: "m2", at: 120, label: "Call with Northwind · 02:00"),
        ]
        let shared = AskCitationParser.shareText(
            answer: "Cut onboarding to three steps [1] and confirm pricing [2][4].",
            citations: citations)
        #expect(shared == """
        Cut onboarding to three steps and confirm pricing.

        Sources:
        - Design review
        - Call with Northwind
        """)
        #expect(AskCitationParser.shareText(answer: "Nothing cited.", citations: []) == "Nothing cited.")
    }

    @Test func linkedMarkdownParsesIntoLinkRuns() {
        let attributed = MarkdownInline.attributed(AskCitationParser.linkedMarkdown("**Yes** [1]", valid: [1]))
        let links = attributed.runs.compactMap(\.link)
        #expect(links == [URL(string: "lokalbot-citation://source/1")!])
        #expect(String(attributed.characters) == "Yes 1")
    }
}

@Suite("Ask model")
@MainActor
struct AskModelTests {
    @Test func onboardingSuggestionFindsPartialMatches() async throws {
        let store = try FixtureStore.sampleLibrary()
        for question in ["What came up about onboarding?", "What came up about onboarding"] {
            let hits = await store.search(question, limit: 2)
            #expect(!hits.isEmpty && hits.count <= 2)
            #expect(hits.contains { $0.title.localizedCaseInsensitiveContains("onboarding") })
        }
    }

    @Test func suggestedQuestionsMatchTheLibraryMode() {
        #expect(AskModel.suggestions(for: .sample) == [
            "What came up about onboarding?", "What came up about pricing?", "What came up in the Northwind call?",
        ])
        #expect(AskModel.suggestions(for: .paired) == ["What's overdue?", "Summarize yesterday"])
        #expect(AskModel.suggestions(for: .paired, subjects: .init(person: "Ana Kovač", project: "Atlas")) == [
            "What's overdue?", "Summarize yesterday", "What did Ana Kovač ask me to do?", "Where does Atlas stand?",
        ])
        #expect(AskModel.suggestions(for: .paired, subjects: .init(person: "Ana"), scope: .init(day: "2026-10-30")) == [
            "Summarize it", "What did we decide?", "What's still open?",
        ])
    }

    @Test func suggestionsNameSomeoneFromTheLibrary() async throws {
        let session = try await session(reachable: true)
        let model = AskModel()
        await model.loadSubjects(session)
        let people = try await session.store.people()
        let projects = try await session.store.projects()
        #expect(people.contains { $0.displayName == model.subjects.person })
        #expect(projects.first?.name == model.subjects.project)
    }

    @Test func showsWhatAQuestionIsAboutUntilItIsCleared() async throws {
        let session = try await session(reachable: true)
        let meeting = try #require(try await session.store.newestMeetings(limit: 1).meetings.first)
        let model = AskModel()
        model.newConversation(scope: .init(meetingId: meeting.id))
        await model.nameScope(session)
        #expect(model.scopeTitle == meeting.title)

        model.clearScope()
        #expect(model.scopeTitle == nil)
        model.draft = "What did we decide?"
        await model.submit(session)
        #expect(model.current?.turns.first?.request.scope == nil)
    }

    @Test func anEarlierConversationKeepsItsOwnSubject() async throws {
        let session = try await session(reachable: true)
        let model = AskModel()
        model.draft = "What did we decide about onboarding?"
        await model.submit(session)
        let general = try #require(model.currentID)
        model.newConversation(scope: .init(day: "2026-10-30"))
        model.draft = "What did we decide about pricing?"
        await model.submit(session)
        let aboutTheDay = try #require(model.currentID)

        model.currentID = general
        #expect(model.scope == nil)
        model.currentID = aboutTheDay
        #expect(model.scope?.day == "2026-10-30")
    }

    @Test func stoppingKeepsWhatWasAnsweredAndFreesTheComposer() async throws {
        let session = try await session(reachable: true)
        let model = AskModel()
        model.draft = "What did we decide about onboarding?"
        let submitting = Task { await model.submit(session) }
        while model.current?.turns.first?.answer.isEmpty != false { try await Task.sleep(for: .milliseconds(5)) }
        #expect(model.isAnswering)
        model.stop()
        #expect(!model.isAnswering)
        await submitting.value
        let turn = try #require(model.current?.turns.first)
        #expect(turn.state == .stopped)
        #expect(!turn.answer.isEmpty)
        #expect(try await session.store.askHistory(limit: 10).isEmpty)
        #expect(try await session.store.queuedQuestions().isEmpty)

        await model.retry(turn.id, session: session)
        #expect(model.turn(turn.id)?.state == .answered)
    }

    func session(reachable: Bool) async throws -> CompanionSession {
        let status = SyncStatus(paired: true, lastSyncAt: SampleLibrary.referenceDate, lastAddress: "192.168.1.20:17890",
                                cursor: 19, macName: "Sample Mac")
        let store = try FixtureStore.sampleLibrary(configuration: .init(
            now: { SampleLibrary.referenceDate }, pairedStatus: status, macReachable: reachable))
        let session = CompanionSession(store: store)
        await session.start()
        return session
    }

    nonisolated private static func history(_ count: Int, conversation: String? = nil) -> [AskExchange] {
        (0..<count).reversed().map { index in
            let request = AskRequest(requestId: "q\(index)", conversationId: conversation ?? "c\(index)", question: "Question \(index)")
            let result = AskResult(requestId: request.id, answer: "Answer \(index)", engineLabel: "Test",
                                   answeredAt: Date(timeIntervalSince1970: TimeInterval(index)))
            return AskExchange(request: request, result: result)
        }
    }

    @Test(arguments: [499, 500, 501], [false, true])
    func savingAnAnswerPreservesTheOpenFollowUpContext(count: Int, otherWindow: Bool) async throws {
        let store = RefreshStubStore(paired: true)
        await store.edit { $0.history = Self.history(count) }
        let session = CompanionSession(store: store)
        await session.start()
        let reader = AskModel()
        await reader.load(session)
        let first = max(count - 500, 0)
        reader.currentID = "c\(first)"
        let writer = otherWindow ? AskModel() : reader
        let revision = session.askRevision
        writer.draft = "Any updates?"
        await writer.submit(session)
        #expect(session.askRevision != revision)
        await reader.load(session)
        #expect(reader.current?.turns.first?.id == "q\(first)")
        #expect(await store.lookups == (count < 500 ? [] : [["q\(first)"]]))
        reader.draft = "And then?"
        await reader.submit(session)
        let sent = try #require(await store.library.history?.first?.request)
        #expect(sent.conversationId == "c\(first)")
        #expect(sent.history.map(\.text) == ["Question \(first)", "Answer \(first)"] + (otherWindow ? [] : ["Any updates?", "Answer"]))
        #expect(await store.historyLimits == [500, 500])
    }

    @Test func onlySixDisplacedExchangesFromTheOpenConversationAreRead() async throws {
        let store = RefreshStubStore(paired: true)
        await store.edit { $0.history = Self.history(20, conversation: "active") }
        let session = CompanionSession(store: store)
        await session.start()
        let reader = AskModel()
        await reader.load(session)
        reader.currentID = "active"
        await store.edit { $0.history?.insert(contentsOf: Self.history(1020).prefix(1000), at: 0) }
        session.askHistoryDidChange()
        await reader.load(session)
        let ids = (14...19).map { "q\($0)" }
        #expect(await store.lookups == [ids])
        #expect(reader.current?.turns.map(\.id) == ids)
        reader.draft = "Continue"
        await reader.submit(session)
        let sent = try #require(await store.library.history?.first?.request)
        #expect(sent.history.count == 12)
        #expect(sent.history.first?.text == "Question 14")
        #expect(sent.history.last?.text == "Answer 19")
        reader.newConversation()
        await reader.load(session)
        #expect(reader.turn("q19") == nil)
        #expect(await store.lookups == [ids])
    }

    @Test(arguments: [true, false])
    func failedHistoryReadsHideDisplacedAnswersAndRetryOnce(lookupOnly: Bool) async throws {
        let store = RefreshStubStore(paired: true)
        await store.edit { $0.history = Self.history(500) }
        let session = CompanionSession(store: store)
        await session.start()
        let model = AskModel()
        await model.load(session)
        model.currentID = "c0"
        model.draft = "Any updates?"
        await model.submit(session)
        await store.edit {
            $0.readsFail = !lookupOnly
            $0.lookupFails = lookupOnly
        }
        await model.load(session)
        #expect(model.turn("q0") == nil)
        await store.edit {
            $0.readsFail = false
            $0.lookupFails = false
        }
        let before = session.askRevision
        await session.syncNow()
        #expect(session.askRevision == before + 1)
        await model.load(session)
        #expect(model.current?.turns.count == 2)
        #expect(model.current?.turns.first?.id == "q0")
        #expect(await store.lookups.last == ["q0"])
        await session.syncNow()
        #expect(session.askRevision == before + 1)
    }

    @Test(arguments: ["remove", "revoke", "replace"])
    func anAbsentAnswerIsNeverCarriedForward(_ change: String) async throws {
        let store = RefreshStubStore(paired: true)
        await store.edit { $0.history = Self.history(500) }
        let session = CompanionSession(store: store)
        await session.start()
        let model = AskModel()
        await model.load(session)
        model.currentID = "c0"
        let remaining = Array(Self.history(501).dropLast())
        if change == "replace" {
            let replacement = RefreshStubStore(paired: true)
            await replacement.edit { $0.history = remaining }
            await session.replaceStore(replacement)
        } else if change == "revoke" {
            await store.setPaired(false)
            await store.edit { $0.history = [] }
            await session.handleRevoked()
        } else {
            await store.edit { $0.history = remaining }
            session.askHistoryDidChange()
        }
        await model.load(session)
        #expect(model.turn("q0") == nil)
        #expect(model.current?.turns.isEmpty == true)
        if change == "revoke" {
            #expect(session.mode == .unpaired)
        } else {
            model.draft = "Continue"
            await model.submit(session)
            let sent = try #require(try await session.store.askHistory(limit: 1).first?.request)
            #expect(sent.history.isEmpty)
        }
    }

    @Test func aLateLookupCannotRestoreAnswersFromAReplacedStore() async {
        let store = RefreshStubStore(paired: true)
        await store.edit { $0.history = Self.history(500) }
        let session = CompanionSession(store: store)
        await session.start()
        let model = AskModel()
        await model.load(session)
        model.currentID = "c0"
        let started = AsyncStream<Void>.makeStream()
        let resume = AsyncStream<Void>.makeStream()
        await store.edit {
            $0.history = Self.history(501)
            $0.beforeLookup = {
                started.continuation.yield()
                for await _ in resume.stream { break }
            }
        }
        let loading = Task {
            await model.load(session)
            started.continuation.finish()
        }
        for await _ in started.stream { break }
        await session.replaceStore(RefreshStubStore(paired: true))
        await model.load(session)
        resume.continuation.finish()
        await loading.value
        #expect(await store.lookups == [["q0"]])
        #expect(model.conversations.allSatisfy { $0.turns.isEmpty })
    }

    @Test(arguments: [true, false])
    func anotherWindowSeesSavedAnswersAndQueuedQuestions(reachable: Bool) async throws {
        let session = try await session(reachable: reachable)
        let writer = AskModel()
        let reader = AskModel()
        await reader.load(session)
        let before = session.askRevision
        let library = session.revision
        writer.draft = "What did we decide?"
        await writer.submit(session)
        let id = try #require(writer.current?.turns.first?.id)
        if !reachable {
            #expect(session.askRevision == before)
            await writer.queue(id, session: session)
        }
        if session.askRevision != before { await reader.load(session) }
        #expect(reader.turn(id)?.state == (reachable ? .answered : .queued))
        #expect(session.revision == library)
    }

    @Test func reloadingAnotherWindowsAnswerKeepsTheLocalQuestionInFlight() async throws {
        let session = try await session(reachable: true)
        let reader = AskModel()
        let writer = AskModel()
        let started = AsyncStream<Void>.makeStream()
        let release = AsyncStream<Void>.makeStream()
        session.discoverAddresses = {
            started.continuation.yield()
            for await _ in release.stream { break }
            return []
        }
        reader.draft = "First question?"
        let sending = Task { await reader.submit(session) }
        for await _ in started.stream { break }
        session.discoverAddresses = { [] }
        let before = session.askRevision
        writer.draft = "Second question?"
        await writer.submit(session)
        if session.askRevision != before { await reader.load(session) }
        #expect(reader.conversations.count == 2)
        #expect(reader.current?.turns.first?.state == .answering)
        release.continuation.finish()
        await sending.value
        #expect(reader.current?.turns.first?.state == .answered)
    }

    @Test func aQueuedTurnStaysInFlightWhileAnotherWindowSaves() async throws {
        let session = try await session(reachable: true)
        let reader = AskModel()
        let writer = AskModel()
        let request = AskRequest(conversationId: "one", question: "First question?", history: [], scope: nil)
        let id = request.requestId
        try await session.store.queueQuestion(request)
        await reader.load(session)
        reader.currentID = request.conversationId
        #expect(reader.turn(id)?.state == .queued)
        let started = AsyncStream<Void>.makeStream()
        let release = AsyncStream<Void>.makeStream()
        defer { release.continuation.finish() }
        session.discoverAddresses = {
            started.continuation.yield()
            for await _ in release.stream { break }
            return []
        }
        let sending = Task { await reader.retry(id, session: session) }
        for await _ in started.stream { break }
        session.discoverAddresses = { [] }
        #expect(reader.turn(id)?.state == .answering)
        #expect(reader.turn(id)?.interrupted == false)
        let before = session.askRevision
        writer.draft = "Second question?"
        await writer.submit(session)
        #expect(session.askRevision != before)
        #expect(try await session.store.queuedQuestions().map(\.requestId) == [id])
        if session.askRevision != before { await reader.load(session) }
        #expect(reader.conversations.count == 2)
        #expect(reader.turn(id)?.state == .answering, "in-flight queued question was reset by another window")
        release.continuation.finish()
        await sending.value
        #expect(reader.turn(id)?.state == .answered)
        #expect(try await session.store.queuedQuestions().isEmpty)
        #expect(try await session.store.askHistory(limit: 3).count == 2)
    }

    @Test func interruptedAndThenAnsweredQuestionsUpdateOnlyAsk() async throws {
        let store = try FixtureStore.sampleLibrary(configuration: .init(
            now: { SampleLibrary.referenceDate }, pairedStatus: SyncStatus(paired: true), droppedAnswers: 1))
        let session = CompanionSession(store: store)
        await session.start()
        let first = AskModel()
        let second = AskModel()
        await second.load(session)
        let before = session.askRevision
        let library = session.revision
        first.draft = "What did we decide?"
        await first.submit(session)
        let id = try #require(first.current?.turns.first?.id)
        if session.askRevision != before { await second.load(session) }
        #expect(second.turn(id)?.state == .queued)
        let queued = session.askRevision
        await session.syncNow()
        if session.askRevision != queued { await second.load(session) }
        #expect(second.turn(id)?.state == .answered)
        #expect(session.revision == library)
    }

    @Test func answersWithCitationsAndKeepsTheConversation() async throws {
        let session = try await session(reachable: true)
        let model = AskModel()
        model.draft = "What did we decide about onboarding?"
        await model.submit(session)
        let turn = try #require(model.current?.turns.first)
        #expect(turn.state == .answered)
        #expect(!(turn.result?.citations.isEmpty ?? true))
        #expect(AskCitationParser.markers(in: turn.answer) == turn.result?.citations.map(\.index))
        #expect(turn.result?.citations.first?.meetingId != nil)

        model.draft = "And pricing?"
        await model.submit(session)
        let second = try #require(model.current?.turns.last)
        #expect(second.request.history.map(\.role) == [.user, .assistant])
        #expect(model.current?.turns.count == 2)

        await model.load(session)
        #expect(model.conversations.count == 1)
        #expect(model.current?.turns.count == 2)
    }

    @Test func sampleQuestionsDoNotDiscoverComputersButPairedQuestionsDo() async throws {
        let sample = CompanionSession(store: try FixtureStore.sampleLibrary())
        await sample.start()
        #expect(sample.mode == .sample)
        var sampleDiscoveries = 0
        sample.discoverAddresses = { sampleDiscoveries += 1; return [] }
        let sampleModel = AskModel()
        sampleModel.draft = "What did we decide about onboarding?"
        await sampleModel.submit(sample)
        #expect(sampleModel.current?.turns.first?.state == .answered)
        #expect(sampleDiscoveries == 0)

        let paired = try await session(reachable: true)
        var pairedDiscoveries = 0
        paired.discoverAddresses = { pairedDiscoveries += 1; return [] }
        let pairedModel = AskModel()
        pairedModel.draft = "What did we decide about onboarding?"
        await pairedModel.submit(paired)
        #expect(pairedModel.current?.turns.first?.state == .answered)
        #expect(pairedDiscoveries == 1)
    }

    @Test func offersLocalSearchAndQueueWhenTheMacIsAway() async throws {
        let session = try await session(reachable: false)
        let model = AskModel()
        model.draft = "What did we decide about the pricing tiers?"
        await model.submit(session)
        let id = try #require(model.current?.turns.first?.id)
        #expect(model.turn(id)?.state == .macUnreachable)

        await model.searchDevice(id, session: session)
        let results = try #require(model.turn(id)?.localResults)
        #expect(!results.isEmpty)
        #expect(results.allSatisfy { $0.meetingId != nil || $0.date != nil })

        await model.queue(id, session: session)
        #expect(model.turn(id)?.state == .queued)
        #expect(try await session.store.queuedQuestions().map(\.requestId) == [id])
        await model.load(session)
        #expect(model.turn(id)?.state == .queued)
    }

    @Test func picksUpAnAnswerCutOffByTheLockScreen() async throws {
        let status = SyncStatus(paired: true, lastSyncAt: SampleLibrary.referenceDate, lastAddress: "192.168.1.20:17890",
                                cursor: 19, macName: "Sample Mac")
        let store = try FixtureStore.sampleLibrary(configuration: .init(
            now: { SampleLibrary.referenceDate }, pairedStatus: status, droppedAnswers: 1))
        let session = CompanionSession(store: store)
        await session.start()
        let model = AskModel()
        model.draft = "What did we decide about onboarding?"
        await model.submit(session)
        let id = try #require(model.current?.turns.first?.id)
        #expect(model.turn(id)?.state == .waiting)
        #expect(try await store.queuedQuestions().map(\.requestId) == [id])
        await model.load(session)
        #expect(model.turn(id)?.state == .waiting)
        #expect(model.turn(id)?.answer.isEmpty == false)

        await model.resumeWaiting(session)
        let turn = try #require(model.turn(id))
        #expect(turn.state == .answered)
        #expect(turn.answer == turn.result?.answer)
        #expect(try await store.queuedQuestions().isEmpty)
        #expect(try await store.askHistory(limit: 10).count == 1)
    }

    @Test func searchTermsDropQuestionWords() {
        #expect(AskModel.searchTerms("What did we decide about the pricing tiers?") == "pricing tiers")
    }

    @Test func askRevocationTransitionsSessionToUnpairedAndSetsNotice() async throws {
        let status = SyncStatus(paired: true, lastSyncAt: SampleLibrary.referenceDate, lastAddress: "192.168.1.20:17890",
                                cursor: 19, macName: "Sample Mac")
        let store = try FixtureStore.sampleLibrary(configuration: .init(
            now: { SampleLibrary.referenceDate }, pairedStatus: status, revokesOnAsk: true))
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.mode == .paired)

        let model = AskModel()
        model.draft = "What did we decide about onboarding?"
        await model.submit(session)

        #expect(session.mode == .unpaired)
        #expect(session.notice == CompanionStoreError.revoked.errorDescription)
    }

    @Test func queuedAskRevocationTransitionsSessionToUnpairedAndSetsNotice() async throws {
        let status = SyncStatus(paired: true, lastSyncAt: SampleLibrary.referenceDate, lastAddress: "192.168.1.20:17890",
                                cursor: 19, macName: "Sample Mac")
        let store = try FixtureStore.sampleLibrary(configuration: .init(
            now: { SampleLibrary.referenceDate }, pairedStatus: status, revokesOnAsk: true))
        try await store.queueQuestion(AskRequest(conversationId: "c1", question: "Queued question?"))
        let session = CompanionSession(store: store)
        await session.start()
        #expect(session.mode == .paired)

        await session.syncNow()

        #expect(session.mode == .unpaired)
        #expect(session.notice == CompanionStoreError.revoked.errorDescription)
    }
}
