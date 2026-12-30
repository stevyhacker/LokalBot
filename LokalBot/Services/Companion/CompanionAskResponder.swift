import Foundation

protocol CompanionAskOutput: AnyObject, Sendable {
    func delta(_ text: String)
    func done(_ resultJSON: String)
    func failed(_ message: String)
}

enum CompanionAskCitations {
    static func map(_ answer: String, meetings: [Meeting]) -> (answer: String, citations: [CompanionAskResult.Citation]) {
        let extracted = ChatCitationParser.extract(answer)
        let citations = extracted.citations.enumerated().map { offset, citation -> CompanionAskResult.Citation in
            let index = offset + 1
            switch citation.kind {
            case .meeting: break
            case .screen: return .init(index: index, label: "Screen moment")
            case .file: return .init(index: index, label: "File")
            case .note: return .init(index: index, label: "Agent note")
            }
            guard let meeting = resolve(citation.meetingID, in: meetings) else {
                return .init(index: index, at: citation.seconds, label: "Meeting")
            }
            let when = citation.seconds.map(clock)
                ?? meeting.startedAt.formatted(date: .abbreviated, time: .omitted)
            return .init(index: index, meetingId: CompanionJSON.id(meeting.id), at: citation.seconds,
                         label: "\(meeting.displayTitle) · \(when)")
        }
        return (extracted.display, citations)
    }

    static func resolve(_ id: String, in meetings: [Meeting]) -> Meeting? {
        let needle = id.lowercased()
        if let uuid = UUID(uuidString: needle) { return meetings.first { $0.id == uuid } }
        let matches = meetings.filter { $0.id.uuidString.lowercased().hasPrefix(needle) }
        return matches.count == 1 ? matches[0] : nil
    }

    static func clock(_ seconds: TimeInterval) -> String {
        let total = max(0, Int(seconds))
        let hours = total / 3600, minutes = (total % 3600) / 60, rest = total % 60
        return hours > 0
            ? String(format: "%d:%02d:%02d", hours, minutes, rest)
            : String(format: "%d:%02d", minutes, rest)
    }
}

final class CompanionAnswerStream {
    private static let markerPrefixes = ["[meeting:", "[meetings:", "[screen:", "[file:", "[note:"]

    private(set) var sent = ""

    func next(_ partial: String) -> String? {
        let stripped = Self.withoutPartialMarker(partial)
        let extracted = ChatCitationParser.extract(stripped).display
        let display = Self.cleanedForStreaming(extracted)
        let displayUTF8 = display.utf8
        let sentUTF8 = sent.utf8
        guard displayUTF8.count > sentUTF8.count, displayUTF8.starts(with: sentUTF8) else { return nil }
        let startIndex = displayUTF8.index(displayUTF8.startIndex, offsetBy: sentUTF8.count)
        let delta = String(decoding: displayUTF8[startIndex...], as: UTF8.self)
        sent = display
        return delta
    }

    private static func withoutPartialMarker(_ text: String) -> String {
        guard let bracket = text.lastIndex(of: "[") else { return text }
        let suffix = text[bracket...]
        guard !suffix.contains("]") else { return text }
        let writing = markerPrefixes.contains { $0.hasPrefix(suffix) || suffix.hasPrefix($0) }
        return writing ? String(text[..<bracket]) : text
    }

    private static func cleanedForStreaming(_ text: String) -> String {
        text.replacingOccurrences(of: #"[ \t]+([.,;:!?])"#, with: "$1", options: .regularExpression)
            .replacingOccurrences(of: #"(?<=\S)[ \t]{2,}"#, with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

@MainActor
final class CompanionAskResponder {
    struct Dependencies {
        var settings: () -> AppSettings
        var makeEngine: () async throws -> TextEngine
        var tools: () -> ChatToolRunner
        var meetings: () -> [Meeting]
        var now: () -> Date = Date.init
    }

    private struct ActiveTask {
        let id: UUID
        let task: Task<Void, Never>
    }

    private let dependencies: Dependencies
    private var tasks: [String: ActiveTask] = [:]

    init(dependencies: Dependencies) {
        self.dependencies = dependencies
    }

    static func scopes(for classes: CompanionSharing.DataClasses) -> Set<AskSourceScope> {
        var scopes: Set<AskSourceScope> = []
        if classes.meetings { scopes.insert(.meetings) }
        if classes.sharesWindowTitles { scopes.insert(.today) }
        return scopes
    }

    private static func sharingStillAllowed(from initial: CompanionSharing, settings: AppSettings) -> Bool {
        let latest = CompanionSharing(settings: settings)
        return latest.enabled
            && latest.answersQuestions
            && !CompanionHost.shouldCancelActiveQuestions(from: initial, to: latest)
    }

    private static func hasDeletedCitedMeeting(
        in answer: String,
        scopedMeetingID: UUID?,
        initialMeetings: [Meeting],
        currentMeetings: [Meeting]
    ) -> Bool {
        let currentIDs = Set(currentMeetings.map(\.id))
        if let scopedMeetingID, !currentIDs.contains(scopedMeetingID) {
            return true
        }
        let extracted = ChatCitationParser.extract(answer)
        for citation in extracted.citations where citation.kind == .meeting {
            if let initial = CompanionAskCitations.resolve(citation.meetingID, in: initialMeetings),
               !currentIDs.contains(initial.id) {
                return true
            }
        }
        return false
    }

    func answer(_ requestJSON: String, output: CompanionAskOutput) {
        guard let request = try? JSONDecoder().decode(CompanionAskRequest.self, from: Data(requestJSON.utf8)),
              !request.question.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            output.failed("Your Mac could not read this question.")
            return
        }
        let settings = dependencies.settings()
        let sharing = CompanionSharing(settings: settings)
        guard sharing.enabled, sharing.answersQuestions else {
            output.failed("Answering questions from your devices is turned off on your Mac.")
            return
        }
        let scopes = Self.scopes(for: sharing.dataClasses)
        guard !scopes.isEmpty else {
            output.failed("Your Mac shares no meetings or Timeline with this device, so it has nothing to answer from.")
            return
        }
        let now = dependencies.now()
        let includeMeetings = scopes.contains(.meetings)
        let initialSharedMeetings: [Meeting] = includeMeetings
            ? dependencies.meetings()
                .filter { CompanionLibrary.isShared($0, history: sharing.history, now: now, calendar: .current) }
            : []
        let meetingIDs = Set(initialSharedMeetings.map(\.id))
        let historyIsLimited = sharing.history != .all
        let meetingScope = historyIsLimited
            ? "meetings from the \(sharing.history.displayName.lowercased()), "
                + "the history the user shares with this device"
            : nil
        let activityNotBefore = sharing.history.startOfWindow(now: now)
        var focus: [String] = []
        let scopedMeetingID: UUID?
        if let raw = request.scope?.meetingId {
            guard includeMeetings, let id = UUID(uuidString: raw), meetingIDs.contains(id),
                  let meeting = initialSharedMeetings.first(where: { $0.id == id }) else {
                output.failed("That meeting is not shared with this device.")
                return
            }
            scopedMeetingID = id
            focus.append("the meeting “\(meeting.displayTitle)” [\(SessionLookup.shortID(meeting.id))] "
                + "on \(meeting.startedAt.formatted(date: .abbreviated, time: .omitted))")
        } else {
            scopedMeetingID = nil
        }
        if let day = request.scope?.day {
            guard let dates = AskDateScope(storageKey: day), dates.firstDay == dates.lastDay,
                  let date = AskDayScope.date(for: day), sharing.history.contains(date, now: now) else {
                output.failed("That day is not shared with this device.")
                return
            }
            focus.append("the day \(dates.dateLabel)")
        }
        let startingPoint = focus.isEmpty ? nil : focus.joined(separator: " and ")
        let history = (request.history ?? []).compactMap { turn in
            ChatRole(rawValue: turn.role).map { ChatAgent.Turn(role: $0, text: turn.text) }
        }
        let presentation = InferencePresentation(settings: settings)
        let engineLabel = settings.thinkModelDisplayName
        let dependencies = dependencies
        let tokenID = UUID()
        tasks[request.requestId]?.task.cancel()
        let task = Task { [weak self] in
            defer {
                if self?.tasks[request.requestId]?.id == tokenID {
                    self?.tasks.removeValue(forKey: request.requestId)
                }
            }
            do {
                let engine = try await dependencies.makeEngine()
                try Task.checkCancellation()
                guard Self.sharingStillAllowed(from: sharing, settings: dependencies.settings()) else {
                    output.failed("Your Mac stopped answering this question.")
                    return
                }
                let runner = ScopedChatToolRunner(base: dependencies.tools(), scopes: scopes,
                                                  meetingIDs: meetingIDs, meetingScope: meetingScope,
                                                  namesMeetingLimit: historyIsLimited,
                                                  activityNotBefore: activityNotBefore,
                                                  focus: startingPoint,
                                                  includeTranscripts: sharing.dataClasses.sharesTranscripts)
                await runner.prepareMeetings(for: request.question)
                try Task.checkCancellation()
                var agent = ChatAgent(engine: engine, runner: runner)
                agent.adaptLimits(to: engine)
                let stream = CompanionAnswerStream()
                let answer = try await agent.respond(history: history, latest: request.question) { event in
                    guard !Task.isCancelled,
                          Self.sharingStillAllowed(from: sharing, settings: dependencies.settings()),
                          case .answerPartial(let text) = event,
                          let delta = stream.next(text) else {
                        return
                    }
                    output.delta(delta)
                }
                try Task.checkCancellation()
                guard Self.sharingStillAllowed(from: sharing, settings: dependencies.settings()) else {
                    output.failed("Your Mac stopped answering this question.")
                    return
                }
                let sharedMeetings = dependencies.meetings().filter { meetingIDs.contains($0.id) }
                if Self.hasDeletedCitedMeeting(
                    in: answer,
                    scopedMeetingID: scopedMeetingID,
                    initialMeetings: initialSharedMeetings,
                    currentMeetings: sharedMeetings
                ) {
                    output.failed("That meeting is no longer available.")
                    return
                }
                let mapped = CompanionAskCitations.map(answer, meetings: sharedMeetings)
                let result = CompanionAskResult(
                    requestId: request.requestId,
                    answer: mapped.answer,
                    citations: mapped.citations,
                    engineLabel: engineLabel,
                    location: presentation.isRemote ? "remote" : "mac",
                    answeredAt: CompanionJSON.instant(dependencies.now()))
                output.done(try CompanionJSON.encode(result))
            } catch is CancellationError {
                output.failed("Your Mac stopped answering this question.")
            } catch {
                lokalbotLog("companion ask failed: \(error.localizedDescription)")
                output.failed(ChatViewModel.friendlyFailureMessage(for: error))
            }
        }
        tasks[request.requestId] = ActiveTask(id: tokenID, task: task)
    }

    func cancelAll() {
        for entry in tasks.values { entry.task.cancel() }
        tasks = [:]
    }
}
