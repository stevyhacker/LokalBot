import Foundation
import Observation

@MainActor @Observable
public final class AskModel {
    public struct Turn: Identifiable, Hashable, Sendable {
        public enum State: Hashable, Sendable {
            case answering
            case answered
            case queued
            case macUnreachable
            case waiting
            case stopped
            case failed(String)
        }

        public var request: AskRequest
        public var answer: String
        public var result: AskResult?
        public var state: State
        public var askedAt: Date
        public var localResults: [SearchHit]?
        public var interrupted = false
        var restartText = false

        public var id: String { request.requestId }
    }

    public struct Conversation: Identifiable, Hashable, Sendable {
        public let id: String
        public var turns: [Turn]

        public var title: String { turns.first?.request.question ?? String(localized: "New question") }
        public var updatedAt: Date { turns.last?.askedAt ?? .distantPast }
    }

    public struct Subjects: Hashable, Sendable {
        public var person: String?
        public var project: String?

        public init(person: String? = nil, project: String? = nil) {
            self.person = person.map { String($0.prefix(60)) }
            self.project = project.map { String($0.prefix(60)) }
        }
    }

    private static let historyLimit = 500
    private static let contextLimit = 6
    @ObservationIgnored private var retryIDs: [String] = []
    public private(set) var conversations: [Conversation] = []
    public var currentID: String? {
        didSet {
            guard currentID != oldValue else { return }
            retryIDs.removeAll()
            guard let last = current?.turns.last else { return }
            scope = last.request.scope
            scopeTitle = nil
        }
    }
    public var draft = ""
    public private(set) var scope: AskRequest.Scope?
    public private(set) var scopeTitle: String?
    public private(set) var subjects = Subjects()
    public private(set) var loaded = false
    private var answering: [String: Task<AskResult, any Error>] = [:]

    public init() {}

    public static func suggestions(for mode: CompanionSession.Mode, subjects: Subjects = .init(),
                                   scope: AskRequest.Scope? = nil) -> [String] {
        if scope != nil {
            return mode == .sample ? ["Summarize it", "What did we decide?", "What's still open?"]
                : [String(localized: "Summarize it"), String(localized: "What did we decide?"), String(localized: "What's still open?")]
        }
        if mode == .sample {
            return ["What came up about onboarding?", "What came up about pricing?", "What came up in the Northwind call?"]
        }
        return [String(localized: "What's overdue?"), String(localized: "Summarize yesterday")]
            + [subjects.person.map { String(localized: "What did \($0) ask me to do?") }, subjects.project.map { String(localized: "Where does \($0) stand?") }].compactMap { $0 }
    }

    public func loadSubjects(_ session: CompanionSession) async {
        let people = (await session.read { try await $0.people() }) ?? []
        let person = people.first { $0.openWork.contains { !$0.theirs } } ?? people.first
        let project = ((await session.read { try await $0.projects() }) ?? []).first
        subjects = Subjects(person: person?.displayName, project: project?.name)
    }

    public func nameScope(_ session: CompanionSession, format: LBFormat = .current) async {
        let scope = scope
        let title: String? = if let day = scope?.day {
            DayKey(day).map(format.longDay) ?? day
        } else if let meetingID = scope?.meetingId {
            (try? await session.store.meeting(id: meetingID))?.title
        } else {
            nil
        }
        if self.scope == scope { scopeTitle = title }
    }

    public func clearScope() {
        scope = nil
        scopeTitle = nil
    }

    public func stop() {
        for turn in current?.turns ?? [] where turn.state == .answering {
            update(turn.id) { $0.state = .stopped }
            answering[turn.id]?.cancel()
        }
    }

    public var current: Conversation? {
        conversations.first { $0.id == currentID }
    }

    public var isAnswering: Bool {
        current?.turns.contains { $0.state == .answering } == true
    }

    public var canSubmit: Bool {
        !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isAnswering
    }

    public func load(_ session: CompanionSession) async {
        let revision = session.askRevision
        let page = await session.read { try await $0.askHistory(limit: Self.historyLimit) }
        let queued = (await session.read { try await $0.queuedQuestions() }) ?? []
        guard revision == session.askRevision else { return }
        var history = page ?? []
        var saved = Set(history.map(\.id))
        let active = current?.turns.filter { $0.state == .answered }.map(\.id) ?? []
        let missing = Array((retryIDs + active).filter { !saved.contains($0) }.suffix(Self.contextLimit))
        if history.count == Self.historyLimit, !missing.isEmpty, let selected = currentID {
            let exchanges = await session.read { try await $0.askExchanges(requestIDs: missing) }
            guard revision == session.askRevision else { return }
            if currentID == selected {
                retryIDs = exchanges == nil ? missing : []
                for exchange in exchanges ?? [] where exchange.request.conversationId == selected && missing.contains(exchange.id) {
                    if saved.insert(exchange.id).inserted { history.append(exchange) }
                }
            }
        } else {
            retryIDs = page == nil ? missing : []
        }
        var turnsByConversation: [String: [Turn]] = [:]
        for exchange in history {
            turnsByConversation[exchange.request.conversationId, default: []].append(Turn(
                request: exchange.request, answer: exchange.result.answer, result: exchange.result,
                state: .answered, askedAt: exchange.result.answeredAt))
        }
        for request in queued where !saved.contains(request.requestId) {
            if let memory = memoryTurn(request.requestId), memory.interrupted || memory.state == .answering {
                turnsByConversation[request.conversationId, default: []].append(memory)
                continue
            }
            turnsByConversation[request.conversationId, default: []].append(Turn(
                request: request, answer: "", result: nil, state: .queued,
                askedAt: memoryTurn(request.requestId)?.askedAt ?? Date()))
        }
        let known = saved.union(queued.map(\.requestId))
        for conversation in conversations {
            for turn in conversation.turns where !known.contains(turn.id) && turn.state != .queued && turn.state != .answered {
                turnsByConversation[conversation.id, default: []].append(turn)
            }
        }
        conversations = turnsByConversation.map { id, turns in
            Conversation(id: id, turns: turns.sorted { $0.askedAt < $1.askedAt })
        }.sorted { $0.updatedAt > $1.updatedAt }
        if let currentID, !conversations.contains(where: { $0.id == currentID }) {
            conversations.insert(Conversation(id: currentID, turns: []), at: 0)
        }
        loaded = true
    }

    private func memoryTurn(_ id: String) -> Turn? {
        conversations.lazy.flatMap(\.turns).first { $0.id == id }
    }

    public func newConversation(scope: AskRequest.Scope? = nil) {
        currentID = nil
        self.scope = scope
        scopeTitle = nil
        draft = ""
    }

    public func submit(_ session: CompanionSession) async {
        let question = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !question.isEmpty, !isAnswering else { return }
        draft = ""
        let conversationID = currentID ?? UUID().uuidString.lowercased()
        let history = (current?.turns ?? []).filter { $0.state == .answered }.suffix(Self.contextLimit).flatMap { turn in
            [AskRequest.HistoryTurn(role: .user, text: turn.request.question),
             AskRequest.HistoryTurn(role: .assistant, text: AskCitationParser.plainText(turn.answer))]
        }
        let request = AskRequest(conversationId: conversationID, question: question, history: Array(history), scope: scope)
        if currentID == nil {
            conversations.insert(Conversation(id: conversationID, turns: []), at: 0)
            currentID = conversationID
        }
        append(Turn(request: request, answer: "", result: nil, state: .answering, askedAt: Date()))
        await send(request, session: session)
    }

    public func retry(_ turnID: String, session: CompanionSession) async {
        guard let turn = turn(turnID) else { return }
        update(turnID) { $0.state = .answering; $0.answer = ""; $0.localResults = nil }
        await send(turn.request, session: session)
    }

    public func resumeWaiting(_ session: CompanionSession) async {
        guard !isAnswering,
              let waiting = conversations.lazy.flatMap(\.turns).last(where: { $0.state == .waiting }) else { return }
        update(waiting.id) { $0.state = .answering; $0.restartText = true }
        await send(waiting.request, session: session)
    }

    private func send(_ request: AskRequest, session: CompanionSession) async {
        let id = request.requestId
        session.askingIDs.insert(id)
        defer { session.askingIDs.remove(id) }
        let addresses = session.mode == .sample ? [] : await session.discoverAddresses()
        guard turn(id)?.state != .stopped else { return }
        let store = session.store
        let work = Task {
            try await store.ask(request, extraAddresses: addresses) { [weak self] delta in
                Task { @MainActor in
                    self?.update(id) {
                        guard $0.state == .answering else { return }
                        $0.answer = $0.restartText ? delta : $0.answer + delta
                        $0.restartText = false
                    }
                }
            }
        }
        answering[id] = work
        defer { answering[id] = nil }
        do {
            let result = try await withTaskCancellationHandler { try await work.value } onCancel: { work.cancel() }
            update(id) {
                $0.result = result
                $0.answer = result.answer
                $0.state = .answered
            }
            session.askHistoryDidChange()
        } catch where turn(id)?.state == .stopped {
            return
        } catch CompanionStoreError.interrupted {
            update(id) { $0.state = .waiting; $0.interrupted = true }
            session.askHistoryDidChange()
        } catch CompanionStoreError.revoked {
            update(id) { $0.state = .failed(CompanionStoreError.revoked.errorDescription ?? "") }
            await session.handleRevoked()
        } catch CompanionStoreError.unreachable, CompanionStoreError.notPaired {
            update(id) { $0.state = $0.interrupted ? .waiting : .macUnreachable }
        } catch {
            update(id) { $0.state = .failed(error.localizedDescription) }
        }
    }

    public func queue(_ turnID: String, session: CompanionSession) async {
        guard let turn = turn(turnID) else { return }
        do {
            try await session.store.queueQuestion(turn.request)
            update(turnID) { $0.state = .queued }
            session.askHistoryDidChange()
        } catch {
            update(turnID) { $0.state = .failed(error.localizedDescription) }
        }
    }

    public func searchDevice(_ turnID: String, session: CompanionSession) async {
        guard let turn = turn(turnID) else { return }
        let terms = Self.searchTerms(turn.request.question)
        var hits = (try? await session.store.search(terms, limit: 30)) ?? []
        if hits.isEmpty, terms.contains(" ") {
            for term in terms.split(separator: " ") where hits.count < 30 {
                hits += (try? await session.store.search(String(term), limit: 10)) ?? []
            }
        }
        var seen = Set<String>()
        update(turnID) { $0.localResults = hits.filter { seen.insert($0.id).inserted } }
    }

    static func searchTerms(_ question: String) -> String {
        let stopWords: Set<String> = [
            "what", "when", "where", "which", "who", "why", "how", "about", "this", "that", "with", "week",
            "have", "does", "did", "from", "were", "will", "the", "and", "for", "are", "was", "you", "your",
            "our", "we", "i", "me", "my", "do", "is", "it", "to", "of", "on", "in", "a", "an", "at", "decide",
            "decided", "say", "said", "today", "yesterday",
        ]
        return question.lowercased()
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
            .filter { $0.count > 2 && !stopWords.contains($0) }
            .joined(separator: " ")
    }

    public func turn(_ id: String) -> Turn? {
        for conversation in conversations {
            if let turn = conversation.turns.first(where: { $0.id == id }) { return turn }
        }
        return nil
    }

    private func append(_ turn: Turn) {
        guard let index = conversations.firstIndex(where: { $0.id == turn.request.conversationId }) else { return }
        conversations[index].turns.append(turn)
    }

    private func update(_ id: String, _ change: (inout Turn) -> Void) {
        for c in conversations.indices {
            if let t = conversations[c].turns.firstIndex(where: { $0.id == id }) {
                change(&conversations[c].turns[t])
                return
            }
        }
    }
}
