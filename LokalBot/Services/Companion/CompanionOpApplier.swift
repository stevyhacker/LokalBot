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
    private let reviewDesk: (() -> ReviewDeskController?)?

    init(
        outcomes: OutcomeIndex,
        meetings: @escaping () -> [Meeting],
        reviewDesk: (() -> ReviewDeskController?)? = nil
    ) {
        self.outcomes = outcomes
        self.meetings = meetings
        self.reviewDesk = reviewDesk
    }

    struct Outcome: Equatable {
        var result: CompanionOpResult
        var meetingID: UUID?
        var isReviewDesk: Bool = false
    }

    static func isReviewOp(_ json: String) -> Bool {
        guard let envelope = try? JSONDecoder().decode(CompanionOpEnvelope.self, from: Data(json.utf8)) else {
            return false
        }
        return envelope.type.hasPrefix("review.")
    }

    func apply(_ json: String) -> Outcome {
        let data = Data(json.utf8)
        guard let envelope = try? JSONDecoder().decode(CompanionOpEnvelope.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The change could not be read."))
        }
        switch envelope.type {
        case CompanionSetStatusOp.typeName:
            return applyActionStatus(data)
        case CompanionReviewUpsertAnnotationOp.typeName:
            return applyReviewUpsertAnnotation(data)
        case CompanionReviewDeleteAnnotationOp.typeName:
            return applyReviewDeleteAnnotation(data)
        case CompanionReviewSetStatusOp.typeName:
            return applyReviewSetStatus(data)
        case CompanionReviewUpdateFollowUpOp.typeName:
            return applyReviewUpdateFollowUp(data)
        case CompanionReviewQueueAgentHandoffOp.typeName:
            return applyReviewQueueAgentHandoff(data)
        default:
            return Outcome(result: .init(status: .rejected, message: "This Mac does not support “\(envelope.type)” changes."))
        }
    }

    private func applyActionStatus(_ data: Data) -> Outcome {
        guard let op = try? JSONDecoder().decode(CompanionSetStatusOp.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The change could not be read."))
        }
        guard let status = OutcomeStatus(rawValue: op.status) else {
            return Outcome(result: .init(status: .rejected, message: "“\(op.status)” is not an action status."))
        }
        guard let meetingID = UUID(uuidString: op.meetingId) else {
            return Outcome(result: .init(status: .rejected, message: "The change names no meeting."))
        }
        guard let meeting = meetings().first(where: { $0.id == meetingID }), meeting.isOwnWork else {
            return Outcome(result: .init(status: .unmatched, message: "This meeting is no longer on your Mac."),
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

    private func applyReviewUpsertAnnotation(_ data: Data) -> Outcome {
        guard let controller = reviewDesk?() else {
            return Outcome(result: .init(status: .rejected, message: "Review Desk is unavailable on this Mac."), isReviewDesk: true)
        }
        guard let op = try? JSONDecoder().decode(CompanionReviewUpsertAnnotationOp.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The annotation change could not be read."), isReviewDesk: true)
        }
        let ann = op.annotation
        guard ann.revisionHash == op.revisionHash else {
            return Outcome(result: .init(status: .unmatched, message: "Annotation revision hash did not match."), isReviewDesk: true)
        }
        guard (try? controller.store.revision(documentID: op.documentId, revisionHash: op.revisionHash)) != nil else {
            return Outcome(
                result: .init(status: .unmatched, message: "That revision no longer exists on your Mac; ink was not moved onto another hash."),
                isReviewDesk: true)
        }
        let kind = ReviewAnnotationKind(rawValue: ann.kind) ?? (ann.kind == "note" ? .typedNote : .ink)
        let mapped = ReviewAnnotation(
            id: ann.id,
            documentID: op.documentId,
            revisionHash: op.revisionHash,
            pageIndex: ann.pageIndex,
            kind: kind,
            rect: ann.rect.map { ReviewNormalizedRect(x: $0.x, y: $0.y, width: $0.width, height: $0.height).clamped },
            strokes: ann.strokes.map { stroke in
                ReviewInkStroke(
                    id: stroke.id,
                    tool: ReviewInkTool(rawValue: stroke.tool) ?? .pen,
                    color: ReviewInkColor(rawValue: stroke.color) ?? .ink,
                    widthNormalized: stroke.widthNormalized,
                    points: stroke.points.map { ReviewNormalizedPoint(x: $0.x, y: $0.y).clamped })
            },
            pencilKitDataBase64: ann.pencilKitDataBase64,
            textRange: ann.textRange.map {
                ReviewTextRange(blockID: $0.blockId, startOffset: $0.startOffset, endOffset: $0.endOffset)
            },
            excerpt: ann.excerpt,
            typedText: ann.typedText,
            transcribedText: ann.transcribedText,
            transcriptionAccepted: ann.transcriptionAccepted,
            createdAt: parseISO(ann.createdAt) ?? Date(),
            updatedAt: parseISO(ann.updatedAt) ?? Date(),
            sourceDevice: ann.sourceDevice ?? "ipad")
        do {
            _ = try controller.store.upsertAnnotation(mapped)
            controller.reload()
            return Outcome(result: .init(status: .applied), isReviewDesk: true)
        } catch {
            return Outcome(result: .init(status: .unmatched, message: error.localizedDescription), isReviewDesk: true)
        }
    }

    private func applyReviewDeleteAnnotation(_ data: Data) -> Outcome {
        guard let controller = reviewDesk?() else {
            return Outcome(result: .init(status: .rejected, message: "Review Desk is unavailable on this Mac."), isReviewDesk: true)
        }
        guard let op = try? JSONDecoder().decode(CompanionReviewDeleteAnnotationOp.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The delete change could not be read."), isReviewDesk: true)
        }
        do {
            try controller.store.deleteAnnotation(id: op.annotationId)
            controller.reload()
            return Outcome(result: .init(status: .applied), isReviewDesk: true)
        } catch {
            return Outcome(result: .init(status: .rejected, message: error.localizedDescription), isReviewDesk: true)
        }
    }

    private func applyReviewSetStatus(_ data: Data) -> Outcome {
        guard let controller = reviewDesk?() else {
            return Outcome(result: .init(status: .rejected, message: "Review Desk is unavailable on this Mac."), isReviewDesk: true)
        }
        guard let op = try? JSONDecoder().decode(CompanionReviewSetStatusOp.self, from: data),
              let status = ReviewDocumentStatus(rawValue: op.status) ?? (op.status == "open" ? .ready : nil) else {
            return Outcome(result: .init(status: .rejected, message: "The Review Desk status change could not be read."), isReviewDesk: true)
        }
        do {
            _ = try controller.store.setDocumentStatus(documentID: op.documentId, status: status)
            controller.reload()
            return Outcome(result: .init(status: .applied), isReviewDesk: true)
        } catch {
            return Outcome(result: .init(status: .unmatched, message: error.localizedDescription), isReviewDesk: true)
        }
    }

    private func applyReviewUpdateFollowUp(_ data: Data) -> Outcome {
        guard let controller = reviewDesk?() else {
            return Outcome(result: .init(status: .rejected, message: "Review Desk is unavailable on this Mac."), isReviewDesk: true)
        }
        guard let op = try? JSONDecoder().decode(CompanionReviewUpdateFollowUpOp.self, from: data) else {
            return Outcome(result: .init(status: .rejected, message: "The follow-up update could not be read."), isReviewDesk: true)
        }
        let status = op.status.flatMap(ReviewFollowUpStatus.init(rawValue:))
        do {
            _ = try controller.store.updateFollowUp(
                id: op.followUpId,
                status: status,
                note: op.note != nil ? .some(op.note) : nil)
            controller.reload()
            return Outcome(result: .init(status: .applied), isReviewDesk: true)
        } catch {
            return Outcome(result: .init(status: .unmatched, message: error.localizedDescription), isReviewDesk: true)
        }
    }

    private func applyReviewQueueAgentHandoff(_ data: Data) -> Outcome {
        guard let controller = reviewDesk?() else {
            return Outcome(result: .init(status: .rejected, message: "Review Desk is unavailable on this Mac."), isReviewDesk: true)
        }
        guard let op = try? JSONDecoder().decode(CompanionReviewQueueAgentHandoffOp.self, from: data),
              let item = try? controller.store.followUp(id: op.followUpId) else {
            return Outcome(result: .init(status: .unmatched, message: "That follow-up is no longer on your Mac."), isReviewDesk: true)
        }
        let agent: ActionAgentHandoff = op.agent.lowercased().contains("codex") ? .codex : .claudeCode
        guard controller.handOffFollowUp(item, to: agent) else {
            return Outcome(
                result: .init(status: .rejected, message: "Could not hand off this follow-up on your Mac."),
                isReviewDesk: true)
        }
        return Outcome(result: .init(status: .applied), isReviewDesk: true)
    }

    private func parseISO(_ raw: String) -> Date? {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = formatter.date(from: raw) { return date }
        formatter.formatOptions = [.withInternetDateTime]
        return formatter.date(from: raw)
    }
}
