import XCTest
@testable import LokalBot

@MainActor
final class AppStateNavigationTests: XCTestCase {
    func testActionsAndTodayAreSeparateDestinations() {
        let app = AppState()
        app.openActions()
        XCTAssertEqual(app.navSection, .actions)

        app.openToday()

        XCTAssertEqual(app.navSection, .today)
    }

    func testOpeningLocalDraftSourceSelectsNotesAndClearsOldPlayback() {
        let app = AppState()
        let meeting = UUID()
        let other = UUID()
        app.meetingWorkspaceTabs[other] = .summary
        app.meetingWorkspaceTabs[meeting] = .transcript
        app.openMeeting(meeting, seek: 18, intent: .play)

        app.openMeetingNotes(meeting)

        XCTAssertEqual(app.navSection, .meetings)
        XCTAssertEqual(app.selectedMeetingIDs, [meeting])
        XCTAssertEqual(app.meetingWorkspaceTabs[meeting], .notes)
        XCTAssertEqual(app.meetingWorkspaceTabs[other], .summary)
        XCTAssertNil(app.navigationHandoff.consumeMeetingEvidence(for: meeting))
    }

    func testActionsHasACaptureAndDeepLinkName() {
        XCTAssertEqual(AppState.NavSection(captureName: "actions"), .actions)
        XCTAssertEqual(AppState.NavSection(captureName: "Actions"), .actions)
    }

    func testBackgroundActivityForTodayOpensToday() {
        for destination in [BackgroundActivity.Destination.day(Date()), .dream] {
            for start in [AppState.NavSection.actions, .agent] {
                let app = AppState()
                app.navSection = start

                app.openBackgroundActivity(destination)

                XCTAssertEqual(app.navSection, .today, "\(destination) from \(start)")
            }
        }
    }
}
