import LokalBotCompanionKit
import SwiftUI

struct MeetingRoute: Hashable {
    let id: String
    var offset: Double?
}

struct ActionRoute: Hashable {
    let meetingID: String
    let actionID: String

    init(meetingID: String, actionID: String) {
        self.meetingID = meetingID
        self.actionID = actionID
    }

    init(_ row: ActionRow) {
        self.init(meetingID: row.meetingId, actionID: row.action.id)
    }
}

struct PersonRoute: Hashable {
    let id: String
}

struct ProjectRoute: Hashable {
    let id: String
}

struct DayRoute: Hashable {
    let day: DayKey
}

struct ReviewDocRoute: Hashable {
    let id: String
    var revisionHash: String?
}

struct ReviewFollowUpRoute: Hashable {
    let id: String
}

extension View {
    func companionDestinations() -> some View {
        navigationDestination(for: MeetingRoute.self) { MeetingDetailScreen(meetingID: $0.id, focus: $0.offset) }
            .navigationDestination(for: ActionRoute.self) { ActionDetailScreen(route: $0) }
            .navigationDestination(for: PersonRoute.self) { PersonDetailScreen(personID: $0.id) }
            .navigationDestination(for: ProjectRoute.self) { ProjectDetailScreen(projectID: $0.id) }
            .navigationDestination(for: DayRoute.self) { DayDigestScreen(day: $0.day) }
            .navigationDestination(for: ReviewDocRoute.self) { ReviewDeskReaderScreen(documentID: $0.id, revisionHash: $0.revisionHash) }
            .navigationDestination(for: ReviewFollowUpRoute.self) { ReviewDeskFollowUpScreen(followUpID: $0.id) }
    }
}
