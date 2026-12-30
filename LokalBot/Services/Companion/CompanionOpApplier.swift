import Foundation

enum CompanionOpMatcher {
    enum Match: Equatable {
        case byID(String)
        case byText(String)
        case unmatched
    }

    static func match(actionID: String, actionText: String?,
                      in references: [OutcomeActionReference]) -> Match {
        if references.contains(where: { $0.action.id == actionID }) { return .byID(actionID) }
        let wanted = normalized(actionText ?? "")
        guard !wanted.isEmpty else { return .unmatched }
        let candidates = references.filter { reference in
            [reference.text, reference.action.text, reference.action.displayText]
                .contains { normalized($0) == wanted }
        }
        let ids = Set(candidates.map(\.action.id))
        guard ids.count == 1, let id = ids.first else { return .unmatched }
        return .byText(id)
    }

    static func normalized(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: Locale(identifier: "en_US_POSIX"))
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}

@MainActor
final class CompanionOpApplier {
    private let outcomes: OutcomeIndex
    private let meetings: () -> [Meeting]
    private let rename: ((UUID, String) throws -> Void)?

    init(outcomes: OutcomeIndex, meetings: @escaping () -> [Meeting],
         rename: ((UUID, String) throws -> Void)? = nil) {
        self.outcomes = outcomes
        self.meetings = meetings
        self.rename = rename
    }

    struct Outcome: Equatable {
        var result: CompanionOpResult
        var meetingID: UUID?
    }

    private struct RenameOp: Decodable {
        let type: String
        let meetingId: UUID
        let title: String
    }

    func apply(_ json: String, sharing: CompanionSharing? = nil) -> Outcome {
        let data = Data(json.utf8)
        if let op = try? JSONDecoder().decode(RenameOp.self, from: data), op.type == "meeting.rename" {
            guard let sharing, sharing.enabled, sharing.dataClasses.meetings, let rename else {
                return Outcome(result: .init(status: .rejected, message: "Meetings are not shared."))
            }
            guard let meeting = meetings().first(where: { $0.id == op.meetingId }),
                  CompanionLibrary.isShared(meeting, history: sharing.history, now: Date(), calendar: .current) else {
                return Outcome(result: .init(status: .unmatched, message: "This meeting is no longer shared."))
            }
            do {
                try rename(meeting.id, op.title)
                return Outcome(result: .init(status: .applied), meetingID: meeting.id)
            } catch {
                return Outcome(result: .init(status: .rejected, message: "Your Mac could not rename the meeting."))
            }
        }
        guard let op = try? JSONDecoder().decode(CompanionSetStatusOp.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The change could not be read."))
        }
        guard op.type == CompanionSetStatusOp.typeName else {
            return Outcome(result: .init(status: .rejected, message: "This Mac does not support “\(op.type)” changes."))
        }
        guard let sharing, sharing.enabled, sharing.dataClasses.meetings else {
            return Outcome(result: .init(status: .rejected, message: "Meetings are not shared."))
        }
        guard let status = OutcomeStatus(rawValue: op.status) else {
            return Outcome(result: .init(status: .rejected, message: "“\(op.status)” is not an action status."))
        }
        guard let meetingID = UUID(uuidString: op.meetingId) else {
            return Outcome(result: .init(status: .rejected, message: "The change names no meeting."))
        }
        guard let meeting = meetings().first(where: { $0.id == meetingID }),
              meeting.endedAt != nil,
              CompanionLibrary.isShared(meeting, history: sharing.history, now: Date(), calendar: .current) else {
            return Outcome(result: .init(status: .unmatched, message: "This meeting is no longer shared."),
                           meetingID: meetingID)
        }
        if outcomes.projection(for: meetingID) == nil { outcomes.refresh(meeting: meeting) }
        guard let projection = outcomes.projection(for: meetingID) else {
            return Outcome(result: .init(status: .unmatched, message: "This meeting has no action items on your Mac."),
                           meetingID: meetingID)
        }
        let references = projection.actionReferences
        let actionID: String
        switch CompanionOpMatcher.match(actionID: op.actionId, actionText: op.actionText, in: references) {
        case .byID(let id), .byText(let id): actionID = id
        case .unmatched:
            return Outcome(result: .init(status: .unmatched,
                                         message: "This action changed on your Mac. Open the meeting to update it."),
                           meetingID: meetingID)
        }
        if references.first(where: { $0.action.id == actionID })?.status == status {
            return Outcome(result: .init(status: .applied), meetingID: meetingID)
        }
        guard outcomes.setStatus(status, actionID: actionID, meetingID: meetingID) else {
            return Outcome(result: .init(status: .rejected,
                                         message: outcomes.lastError ?? "Your Mac could not save the change."),
                           meetingID: meetingID)
        }
        return Outcome(result: .init(status: .applied), meetingID: meetingID)
    }
}
