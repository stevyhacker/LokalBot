import Combine
import Foundation

@MainActor
protocol RadarLineFeed: AnyObject {
    var linesPublisher: AnyPublisher<[LiveMeetingTranscriber.Line], Never> { get }
    var currentLines: [LiveMeetingTranscriber.Line] { get }
    var isRunning: Bool { get }
    var deliversTurns: Bool { get }
    func activatePreview()
}

extension LiveMeetingTranscriber: RadarLineFeed {
    var linesPublisher: AnyPublisher<[Line], Never> { $lines.eraseToAnyPublisher() }
    var currentLines: [Line] { lines }
    var deliversTurns: Bool { engine != .local }
    func activatePreview() { activate() }
}

@MainActor
final class MeetingRadar: ObservableObject {
    enum State: Equatable {
        case off, running, finishing
        case failed(String)
    }

    struct Timing {
        var minimumInterval: Duration = .seconds(20)
        var turnInterval: Duration = .seconds(3)
        var burstLines = 10
        var idlePoll: Duration = .seconds(1)
        var retryBase: Duration = .seconds(5)
    }

    struct Totals: Equatable {
        var passes = 0
        var cost = 0.0
        var lastPassSeconds: Double?
    }

    typealias ModelCall = @MainActor (_ messages: [[String: Any]], _ schema: [String: Any], _ model: String)
        async throws -> MuseChatClient.Reply
    typealias EngineSource = @MainActor (_ purpose: String) async throws -> TextEngine

    static let passOptions = TextGenerationOptions(maxTokens: 2_000, reasoning: .off, temperature: 0)
    static let answerOptions = TextGenerationOptions(maxTokens: 1_500, reasoning: .off, temperature: 0.1)

    @Published private(set) var items: [RadarItem] = []
    @Published private(set) var state: State = .off
    @Published private(set) var isAnalyzing = false
    @Published private(set) var statusMessage: String?
    @Published private(set) var totals = Totals()
    @Published private(set) var meetingID: Meeting.ID?
    @Published private(set) var model = ""
    @Published private(set) var spotlightID: String?
    @Published private(set) var answerSteps: [String: String] = [:]

    var isActive: Bool { state == .running || state == .finishing }

    static let maximumNewLinesPerPass = 40
    static let contextLines = 24
    static let recalledEarlierLinesLimit = 6
    static let minimumEvidenceWords = 2
    static let evidenceLimit = 6
    static let maximumConsecutiveFailures = 3

    private let transcriber: RadarLineFeed
    private let evidenceSource: RadarEvidenceSource
    private let screenSource: RadarScreenSource?
    private let answerEnvironment: LiveAnswerEnvironment?
    private let answerCall: LiveAnswerSession.Call
    private let settings: () -> AppSettings
    private let call: ModelCall
    private let modelName: (AppSettings) -> String
    private let sendsScreenCrops: Bool
    private let availability: (AppSettings) -> String?
    private let timing: Timing
    private let now: () -> Date

    private var meeting: Meeting?
    private var folder: URL?
    private var record: MeetingRadarRecord?
    private var lines: [UUID: MeetingRadarAnalyzer.Line] = [:]
    private var order: [UUID] = []
    private var pending: [UUID] = []
    private var analyzed: [UUID] = []
    private var nextLineNumber = 0
    private var nextItemNumber = 0
    private var lastPassStart: ContinuousClock.Instant?
    private var failures = 0
    private var retryAfter: ContinuousClock.Instant?
    private var linesSubscription: AnyCancellable?
    private var loop: Task<Void, Never>?
    private var generation = 0
    private var answerTasks: [String: Task<Void, Never>] = [:]
    private var answerEpoch = 0

    init(transcriber: RadarLineFeed,
         evidenceSource: RadarEvidenceSource,
         screenSource: RadarScreenSource? = nil,
         answerEnvironment: LiveAnswerEnvironment? = nil,
         answerCall: LiveAnswerSession.Call? = nil,
         settings: @escaping () -> AppSettings,
         engine: EngineSource? = nil,
         call: ModelCall? = nil,
         modelName: @escaping (AppSettings) -> String = { $0.thinkModelDisplayName },
         sendsScreenCrops: Bool = false,
         availability: @escaping (AppSettings) -> String? = MeetingRadar.unavailableReason,
         timing: Timing = Timing(),
         now: @escaping () -> Date = Date.init) {
        self.transcriber = transcriber
        self.evidenceSource = evidenceSource
        self.screenSource = screenSource
        self.answerEnvironment = answerEnvironment
        self.answerCall = answerCall ?? { messages, tools, _ in
            guard let engine else { throw TextEngineError.unavailable("Live Radar has no Think model to ask.") }
            return try await ThinkChat.toolCall(from: try await engine("live answer"), messages: messages,
                                                tools: tools, options: Self.answerOptions)
        }
        self.settings = settings
        self.modelName = modelName
        self.sendsScreenCrops = sendsScreenCrops
        self.availability = availability
        self.timing = timing
        self.now = now
        self.call = call ?? { messages, schema, _ in
            guard let engine else { throw TextEngineError.unavailable("Live Radar has no Think model to ask.") }
            return try await ThinkChat.structuredReply(from: try await engine("live radar"), messages: messages,
                                                       schema: schema, options: Self.passOptions)
        }
    }

    static func unavailableReason(_ settings: AppSettings) -> String? {
        settings.liveRadarEnabled ? nil : String(localized: "Turn on Live Radar in Settings → Meetings.")
    }

    func start(meeting: Meeting, folder: URL) {
        if let reason = availability(settings()) {
            state = .failed(reason)
            statusMessage = reason
            return
        }
        if meetingID != meeting.id { reset(for: meeting, folder: folder) }
        guard state != .running else { return }
        failures = 0
        retryAfter = nil
        statusMessage = nil
        state = .running
        if settings().museScreenAnswersEnabled, screenSource != nil || answerEnvironment != nil {
            Task.detached(priority: .utility) { RadarScreenAnswers.warmUp() }
        }
        if !transcriber.isRunning { transcriber.activatePreview() }
        linesSubscription = transcriber.linesPublisher.sink { [weak self] lines in
            Task { @MainActor in self?.ingest(lines) }
        }
        ingest(transcriber.currentLines)
        generation += 1
        let session = generation
        loop = Task { [weak self] in await self?.run(session: session) }
    }

    func stop() {
        cancelLoop()
        cancelAnswers()
        linesSubscription = nil
        if state != .off { state = .off }
        statusMessage = nil
        save()
    }

    func finish() async {
        guard isActive else {
            if case .failed = state { reset(for: nil, folder: nil) }
            return
        }
        cancelLoop()
        linesSubscription = nil
        state = .finishing
        let session = generation
        while !pending.isEmpty, failures < Self.maximumConsecutiveFailures, generation == session {
            await pass(session: session)
        }
        for task in answerTasks.values { await task.value }
        save()
        if generation == session { state = .off }
        statusMessage = nil
    }

    private func reset(for meeting: Meeting?, folder: URL?) {
        cancelLoop()
        cancelAnswers()
        linesSubscription = nil
        self.meeting = meeting
        self.folder = folder
        meetingID = meeting?.id
        lines = [:]
        order = []
        pending = []
        analyzed = []
        nextLineNumber = 0
        lastPassStart = nil
        failures = 0
        retryAfter = nil
        model = modelName(settings())
        let saved = folder.flatMap(MeetingRadarRecord.load(from:))
        record = saved ?? MeetingRadarRecord(model: model)
        items = record?.items ?? []
        spotlightID = nil
        nextItemNumber = items.compactMap { Int($0.id.dropFirst()) }.max() ?? 0
        totals = Totals(passes: record?.passes.count ?? 0, cost: record?.cost ?? 0,
                        lastPassSeconds: record?.passes.last?.seconds)
        state = .off
        statusMessage = nil
    }

    private func ingest(_ incoming: [LiveMeetingTranscriber.Line]) {
        guard isActive else { return }
        for line in incoming where lines[line.id] == nil {
            nextLineNumber += 1
            lines[line.id] = MeetingRadarAnalyzer.Line(
                label: "L\(nextLineNumber)", time: line.time, speaker: line.speaker, text: line.text)
            order.append(line.id)
            pending.append(line.id)
        }
    }

    private func cancelLoop() {
        loop?.cancel()
        loop = nil
        generation += 1
        isAnalyzing = false
    }

    private func run(session: Int) async {
        while !Task.isCancelled, generation == session, state == .running {
            if shouldPass() {
                await pass(session: session)
                if failures >= Self.maximumConsecutiveFailures, generation == session {
                    let message = "Radar stopped after \(failures) failed requests. \(statusMessage ?? "") "
                        + "Recording continues; press Retry Radar to try again."
                    state = .failed(message)
                    statusMessage = message
                    linesSubscription = nil
                    return
                }
            } else {
                try? await Task.sleep(for: timing.idlePoll)
            }
        }
    }

    private func shouldPass() -> Bool {
        guard !pending.isEmpty else { return false }
        if let retryAfter, ContinuousClock.now < retryAfter { return false }
        guard let lastPassStart else { return true }
        let interval = transcriber.deliversTurns ? timing.turnInterval : timing.minimumInterval
        return pending.count >= timing.burstLines || ContinuousClock.now - lastPassStart >= interval
    }

    func isLookingUp(_ itemID: String) -> Bool {
        answerSteps[itemID] != nil || answerTasks[itemID] != nil || answerTasks["live-" + itemID] != nil
    }

    func lookupAnswer(for itemID: String) {
        guard let item = items.first(where: { $0.id == itemID }),
              item.kind == .question, item.answer == nil, item.screenAnswer == nil else { return }
        let current = settings()
        if answerEnvironment != nil, current.liveAnswersEnabled {
            answerLive(item)
        } else if screenSource != nil, current.museScreenAnswersEnabled {
            answerFromScreen(item)
        }
    }

    static func contextLines(for newLines: [MeetingRadarAnalyzer.Line],
                             from analyzed: [MeetingRadarAnalyzer.Line]) -> [MeetingRadarAnalyzer.Line] {
        let recent = Array(analyzed.suffix(contextLines))
        guard analyzed.count > contextLines else { return recent.sorted { $0.time < $1.time } }
        let queryWords = PersonalContextSelection.contentWords(newLines.map(\.text).joined(separator: " "))
        guard !queryWords.isEmpty else { return recent.sorted { $0.time < $1.time } }
        let older = analyzed.dropLast(contextLines)
        let scored = older.compactMap { line -> (line: MeetingRadarAnalyzer.Line, score: Int)? in
            let shared = queryWords.intersection(PersonalContextSelection.contentWords(line.text))
            guard shared.count >= 2 || shared.contains(where: { $0.contains(where: \.isNumber) }) else { return nil }
            return (line, shared.count)
        }
        let recalled = scored.sorted { lhs, rhs in
            lhs.score == rhs.score ? lhs.line.time > rhs.line.time : lhs.score > rhs.score
        }.prefix(recalledEarlierLinesLimit).map(\.line)
        return (recalled + recent).sorted { $0.time < $1.time }
    }

    private static let backchannelWords: Set<String> = [
        "okay", "sure", "yeah", "yep", "yes", "nope", "right", "thanks", "thank",
        "cool", "great", "good", "nice", "fine", "sounds", "alright", "hello", "hey",
        "bye", "got", "gotcha", "makes", "sense", "totally", "exactly", "agree", "agreed",
    ]

    static func evidenceQuery(for newLines: [MeetingRadarAnalyzer.Line],
                              recentEarlier: [MeetingRadarAnalyzer.Line]) -> String? {
        let newText = newLines.map(\.text).joined(separator: " ")
        let words = PersonalContextSelection.contentWords(newText).subtracting(backchannelWords)
        guard words.count >= minimumEvidenceWords else { return nil }
        if newLines.count == 1, words.count < 5, !recentEarlier.isEmpty {
            let prefix = recentEarlier.suffix(2).map(\.text).joined(separator: " ")
            return prefix + " " + newText
        }
        return newText
    }

    private func pass(session: Int) async {
        guard let meeting else { return }
        let batch = Array(pending.prefix(Self.maximumNewLinesPerPass))
        let newLines = batch.compactMap { lines[$0] }.sorted { $0.time < $1.time }
        let allAnalyzed = analyzed.compactMap { lines[$0] }
        let earlierLines = Self.contextLines(for: newLines, from: allAnalyzed)
        let recentEarlier = Array(allAnalyzed.suffix(2)).sorted { $0.time < $1.time }
        lastPassStart = .now
        isAnalyzing = true
        defer { if generation == session { isAnalyzing = false } }

        let started = ContinuousClock.now
        let evidence: [RadarEvidence]
        if let query = Self.evidenceQuery(for: newLines, recentEarlier: recentEarlier) {
            evidence = await evidenceSource.evidence(for: query, meeting: meeting, limit: Self.evidenceLimit)
        } else {
            evidence = []
        }
        guard generation == session else { return }
        var request = MeetingRadarAnalyzer.Request(
            meetingID: meeting.id, meetingTitle: meeting.displayTitle, meetingDate: meeting.startedAt,
            attendees: meeting.resolvedCalendarParticipantIdentities.compactMap(\.suggestedSpeakerName),
            existing: items, earlierLines: earlierLines, newLines: newLines)
        request.excerpts = evidence.enumerated().map { .init(label: "E\($0.offset + 1)", evidence: $0.element) }
        let messages: [[String: Any]] = [
            ["role": "system", "content": MeetingRadarAnalyzer.system],
            ["role": "user", "content": MeetingRadarAnalyzer.prompt(request)],
        ]
        let model = model
        do {
            let reply = try await call(messages, MeetingRadarAnalyzer.schema, model)
            guard generation == session else { return }
            var next = nextItemNumber
            let outcome = MeetingRadarAnalyzer.apply(reply: reply.content, to: request, nextID: &next,
                                                     model: model, now: now())
            nextItemNumber = next
            for id in outcome.answeredIDs {
                if let index = items.firstIndex(where: { $0.id == id }) { items[index].answered = true }
            }
            items.append(contentsOf: outcome.added)
            if let contradiction = outcome.added.first(where: { $0.kind == .contradiction }) {
                spotlightID = contradiction.id
            }
            for question in outcome.added where question.kind == .question {
                answerQuestionAutomatically(question)
            }
            let consumed = Set(batch)
            pending.removeAll { consumed.contains($0) }
            analyzed.append(contentsOf: batch)
            failures = 0
            retryAfter = nil
            statusMessage = nil
            let elapsed = (ContinuousClock.now - started).components
            let seconds = Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
            let pass = RadarPass(
                at: now(), seconds: seconds, newLines: newLines.count, evidence: evidence.count,
                inputTokens: reply.usage.inputTokens, outputTokens: reply.usage.outputTokens,
                reasoningTokens: reply.usage.reasoningTokens,
                cost: MetaModelAPI.cost(of: reply.usage, model: model),
                added: outcome.added.count, rejected: outcome.rejected)
            record?.passes.append(pass)
            totals = Totals(passes: totals.passes + 1, cost: totals.cost + pass.cost, lastPassSeconds: seconds)
            lokalbotLog("live radar pass lines=\(newLines.count) evidence=\(evidence.count) "
                + "added=\(outcome.added.count) rejected=\(outcome.rejected) seconds=\(String(format: "%.2f", seconds))")
            save()
        } catch is CancellationError {
            return
        } catch {
            guard generation == session else { return }
            failures += 1
            let delay = timing.retryBase * (1 << min(failures - 1, 4))
            retryAfter = .now + delay
            statusMessage = "Radar request failed: \(error.localizedDescription)"
            lokalbotLog("live radar pass failed attempt=\(failures) error=\(error.localizedDescription)")
        }
    }

    private func answerQuestionAutomatically(_ question: RadarItem) {
        let current = settings()
        if answerEnvironment != nil, current.liveAnswersEnabled, !sendsScreenCrops {
            answerLive(question)
            return
        }
        if screenSource != nil, current.museScreenAnswersEnabled {
            answerFromScreen(question)
        }
        if answerEnvironment != nil, current.liveAnswersEnabled {
            answerLive(question)
        }
    }

    private func cancelAnswers() {
        answerTasks.values.forEach { $0.cancel() }
        answerTasks = [:]
        answerSteps = [:]
        answerEpoch += 1
    }

    private func answerFromScreen(_ question: RadarItem) {
        guard let screenSource, let meeting, let folder, answerTasks[question.id] == nil else { return }
        let model = model, call = call, epoch = answerEpoch, sendsScreenCrops = sendsScreenCrops
        let asked = RadarScreenAnswers.question(question)
        let id = question.id
        answerSteps[id] = String(localized: "Checking what you saw on screen…")
        answerTasks[id] = Task { [weak self] in
            defer {
                if let self, self.answerEpoch == epoch {
                    self.answerTasks[id] = nil
                    self.answerSteps[id] = nil
                }
            }
            let crops = await RadarScreenAnswers.crops(for: asked, from: screenSource)
            guard !crops.isEmpty, !Task.isCancelled else { return }
            let started = ContinuousClock.now
            do {
                let messages = sendsScreenCrops
                    ? RadarScreenAnswers.messages(question: asked, meetingTitle: meeting.displayTitle,
                                                  meetingDate: meeting.startedAt, crops: crops)
                    : RadarScreenAnswers.textMessages(question: asked, meetingTitle: meeting.displayTitle,
                                                      meetingDate: meeting.startedAt, crops: crops)
                let reply = try await call(messages, RadarScreenAnswers.schema, model)
                guard let self, self.answerEpoch == epoch else { return }
                self.recordScreenAnswer(reply, crops: crops, question: id, folder: folder,
                                        model: model, started: started)
            } catch {
                if !(error is CancellationError) {
                    lokalbotLog("live radar screen answer failed error=\(error.localizedDescription)")
                }
            }
        }
    }

    private func recordScreenAnswer(_ reply: MuseChatClient.Reply,
                                    crops: [(capture: RadarScreenCapture, crop: RadarScreenCrop)],
                                    question id: String, folder: URL, model: String, started: ContinuousClock.Instant) {
        let elapsed = (ContinuousClock.now - started).components
        let seconds = Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
        let found = RadarScreenAnswers.answer(from: reply.content, crops: crops.map(\.crop))
        var stored: RadarScreenAnswer?
        if let found, let index = items.firstIndex(where: { $0.id == id }) {
            let capture = crops[found.index].capture
            let name = "\(RadarScreenAnswers.folderName)/\(id).jpg"
            do {
                let directory = folder.appendingPathComponent(RadarScreenAnswers.folderName, isDirectory: true)
                try FileManager.default.createDirectory(
                    at: directory,
                    withIntermediateDirectories: true,
                    attributes: [.posixPermissions: 0o700])
                let imageURL = folder.appendingPathComponent(name)
                try crops[found.index].crop.jpeg.write(to: imageURL, options: .atomic)
                try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: imageURL.path)
                stored = RadarScreenAnswer(text: found.text, quote: found.quote, snapshotID: capture.snapshotID,
                                           capturedAt: capture.capturedAt, app: capture.app,
                                           windowTitle: capture.windowTitle, image: name, model: model)
                items[index].screenAnswer = stored
                spotlight(answered: id)
            } catch {
                lokalbotLog("live radar screen answer save failed error=\(error.localizedDescription)")
            }
        }
        let request = RadarPass(
            at: now(), seconds: seconds, newLines: 0, evidence: crops.count,
            inputTokens: reply.usage.inputTokens, outputTokens: reply.usage.outputTokens,
            reasoningTokens: reply.usage.reasoningTokens, cost: MetaModelAPI.cost(of: reply.usage, model: model),
            added: stored == nil ? 0 : 1, rejected: found == nil ? 1 : 0)
        let earlier = record?.screenAnswerRequests ?? []
        record?.screenAnswerRequests = earlier + [request]
        totals.cost += request.cost
        answerTasks[id] = nil
        answerSteps[id] = nil
        lokalbotLog("live radar screen answer crops=\(crops.count) found=\(stored != nil) "
            + "seconds=\(String(format: "%.2f", seconds))")
        save()
    }

    private func answerLive(_ question: RadarItem) {
        let key = "live-" + question.id
        guard let answerEnvironment, let meeting, answerTasks[key] == nil else { return }
        let model = model, call = answerCall, epoch = answerEpoch, id = question.id, folder = folder
        let recent = order.suffix(10).compactMap { lines[$0] }.sorted { $0.time < $1.time }
            .map { "\($0.speakerName): \($0.text)" }
        let context = LiveAnswerMeeting(title: meeting.displayTitle, date: meeting.startedAt, recentLines: recent)
        answerSteps[id] = String(localized: "Checking what LokalBot remembers…")
        answerTasks[key] = Task { [weak self] in
            do {
                var outcome = try await LiveAnswerSession.run(
                    question: question.text, quote: question.quote, meeting: context,
                    environment: answerEnvironment, model: model, call: call) { step in
                        guard let self, self.answerEpoch == epoch else { return }
                        self.answerSteps[id] = step
                    }
                if var answer = outcome.answer, let folder {
                    answer = await Self.attachScreenCrops(
                        to: answer, question: question, environment: answerEnvironment, folder: folder)
                    outcome.answer = answer
                }
                guard let self, self.answerEpoch == epoch else { return }
                self.recordLiveAnswer(outcome, question: id, model: model)
            } catch {
                guard let self, self.answerEpoch == epoch else { return }
                self.answerSteps[id] = nil
                self.answerTasks[key] = nil
                if !(error is CancellationError) {
                    lokalbotLog("live answer failed error=\(error.localizedDescription)")
                }
            }
        }
    }

    private static func attachScreenCrops(to answer: RadarAnswer, question: RadarItem,
                                          environment: LiveAnswerEnvironment, folder: URL) async -> RadarAnswer {
        var enriched = answer
        for index in enriched.sources.indices {
            guard enriched.sources[index].kind == .screen,
                  let snapshotID = enriched.sources[index].snapshotID,
                  enriched.sources[index].image == nil,
                  let capture = await environment.screenCapture(id: snapshotID),
                  let data = await capture.imageData() else { continue }
            let quoteTerms = RadarScreenAnswers.terms(enriched.sources[index].quote)
            let fallbackTerms = RadarScreenAnswers.terms(RadarScreenAnswers.question(question))
            let crop = await Task.detached(priority: .userInitiated) {
                RadarScreenAnswers.crop(data, terms: quoteTerms)
                    ?? RadarScreenAnswers.crop(data, terms: fallbackTerms)
            }.value
            guard let crop else { continue }
            let name = "\(RadarScreenAnswers.folderName)/\(question.id)-\(snapshotID).jpg"
            do {
                let directory = folder.appendingPathComponent(RadarScreenAnswers.folderName, isDirectory: true)
                try FileManager.default.createDirectory(
                    at: directory,
                    withIntermediateDirectories: true,
                    attributes: [.posixPermissions: 0o700])
                let imageURL = folder.appendingPathComponent(name)
                try crop.jpeg.write(to: imageURL, options: .atomic)
                try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: imageURL.path)
                enriched.sources[index].image = name
            } catch {
                lokalbotLog("live answer screen crop save failed error=\(error.localizedDescription)")
            }
        }
        return enriched
    }

    private func recordLiveAnswer(_ outcome: LiveAnswerSession.Outcome, question id: String, model: String) {
        answerSteps[id] = nil
        answerTasks["live-" + id] = nil
        if let answer = outcome.answer, let index = items.firstIndex(where: { $0.id == id }) {
            items[index].answer = answer
            spotlight(answered: id)
        }
        let request = RadarPass(
            at: now(), seconds: outcome.seconds, newLines: 0, evidence: outcome.turns,
            inputTokens: outcome.usage.inputTokens, outputTokens: outcome.usage.outputTokens,
            reasoningTokens: outcome.usage.reasoningTokens, cost: MetaModelAPI.cost(of: outcome.usage, model: model),
            added: outcome.answer == nil ? 0 : 1, rejected: 0)
        let earlier = record?.answerRequests ?? []
        record?.answerRequests = earlier + [request]
        totals.cost += request.cost
        lokalbotLog("live answer turns=\(outcome.turns) found=\(outcome.answer != nil) "
            + "seconds=\(String(format: "%.2f", outcome.seconds)) reason=\(outcome.reason ?? "-")")
        save()
    }

    private func spotlight(answered id: String) {
        spotlightID = id
    }

    private func save() {
        guard let folder, var record else { return }
        record.items = items
        record.model = model
        self.record = record
        do {
            try record.write(to: folder)
        } catch {
            lokalbotLog("live radar save failed error=\(error.localizedDescription)")
        }
    }
}
