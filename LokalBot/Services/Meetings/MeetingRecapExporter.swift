import Foundation
import LokalBotSync

enum MeetingRecapExporter {
    static let websiteURL = "https://www.lokalbot.com/"
    static let attributionToggleLabel = "Include 'Captured locally with LokalBot (no meeting bot)'"
    static let plainAttributionLine = "Notes captured locally with LokalBot (no meeting bot) · \(websiteURL)"

    static func followUpCopyText(
        subject: String,
        body: String,
        includeAttribution: Bool = false
    ) -> String {
        let base = "Subject: \(subject)\n\n\(body)"
        guard includeAttribution else { return base }
        return "\(base)\n\n\(plainAttributionLine)"
    }

    static func input(
        meeting: Meeting,
        summary: String?,
        projection: MeetingOutcomeProjection?,
        notes: String? = nil,
        transcript: Transcript? = nil,
        presentation: MeetingSpeakerPresentation
    ) -> MeetingShare {
        let actions = (projection?.actionReferences ?? []).map { reference -> ShareAction in
            let owner = reference.effectiveAction.ownershipIsUnclear ? nil : reference.owner
            let status: ShareStatus = switch reference.status {
            case .open: .open
            case .done: .done
            case .deferred: .deferred
            }
            return ShareAction(
                text: reference.text,
                owner: reference.isForUser ? "Me" : owner.map { presentation.owner($0, isForUser: false) },
                due: reference.resolvedDueDate.map { CompanionJSON.day($0, calendar: .current) } ?? reference.due,
                status: status)
        }
        let turns = transcript.map { transcript in
            transcript.segments.compactMap { segment -> ShareTurn? in
                guard !segment.displayText.isEmpty else { return nil }
                return ShareTurn(start: segment.start,
                                 speaker: presentation.speaker(segment.speaker, in: transcript),
                                 text: segment.displayText)
            }
        } ?? []
        return MeetingShare(
            title: meeting.displayTitle,
            date: meeting.startedAt.formatted(date: .abbreviated, time: .shortened),
            duration: meeting.displayDuration,
            appName: meeting.isMergedMeeting ? nil : meeting.appName,
            summary: summary.flatMap { CompanionRecordBuilder.shareableSummary($0, meeting: meeting) }.map {
                CompanionDigestText.rewritingScreenCitations(presentation.text($0), time: { _ in nil })
            },
            decisions: projection?.outcomes.decisionRecords.map(\.text) ?? [],
            actions: actions,
            openQuestions: projection?.outcomes.openQuestions ?? [],
            notes: notes,
            transcript: turns)
    }
}
