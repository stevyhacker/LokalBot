import Combine
import XCTest
@testable import LokalBot

@MainActor
final class WorkMemoryConnectionsLoadingTests: XCTestCase {
    private var root: URL!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("WorkMemoryConnectionsLoadingTests-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func input(attendees: [String]) -> WorkMemoryConnections.Input {
        let start = Date().addingTimeInterval(-86_400)
        var meeting = Meeting(id: UUID(), title: "Larkspur review", appName: "Meet", startedAt: start,
                              endedAt: start.addingTimeInterval(1_800), relativePath: "meetings/larkspur")
        meeting.calendarParticipantIdentities = attendees.compactMap {
            CalendarParticipantIdentity(name: $0, emailAddress: "\($0.lowercased())@example.com")
        }
        return .init(meetings: [meeting], projections: [], memory: nil, root: root,
                     activityDatabaseURL: root.appendingPathComponent("missing.sqlite"))
    }

    private func wait(_ seconds: TimeInterval = 5, until condition: () -> Bool) async {
        let deadline = Date().addingTimeInterval(seconds)
        while !condition(), Date() < deadline { try? await Task.sleep(for: .milliseconds(5)) }
    }

    func testAStreamOfChangesDoesNotHoldBackTheFirstLoad() async {
        let connections = WorkMemoryConnections()
        let input = input(attendees: ["Mila"])
        let deadline = Date().addingTimeInterval(3)
        while !connections.hasLoaded, Date() < deadline {
            connections.refresh(input)
            try? await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertTrue(connections.hasLoaded, "changes arriving faster than a build must not restart it")
        XCTAssertEqual(connections.people.map(\.name), ["Mila"])
    }

    func testPeopleShowBeforeProjectsAreReady() async {
        let connections = WorkMemoryConnections()
        var loadedWhenPeopleAppeared: Bool?
        var peopleWhenShown: [String] = []
        let observer = connections.$hasLoadedPeople.filter { $0 }.sink { _ in
            loadedWhenPeopleAppeared = connections.hasLoaded
            peopleWhenShown = connections.people.map(\.name)
        }
        connections.refresh(input(attendees: ["Mila"]))
        await wait { connections.hasLoaded }
        XCTAssertEqual(loadedWhenPeopleAppeared, false)
        XCTAssertEqual(peopleWhenShown, ["Mila"])
        withExtendedLifetime(observer) {}
    }

    func testADeletionDropsLoadedPeopleAndTheBuildInProgress() async {
        let connections = WorkMemoryConnections()
        connections.refresh(input(attendees: ["Mila", "Vireo"]))
        await wait { connections.hasLoadedPeople }
        connections.discard()
        XCTAssertTrue(connections.people.isEmpty)
        XCTAssertFalse(connections.hasLoadedPeople)
        try? await Task.sleep(for: .milliseconds(400))
        XCTAssertTrue(connections.people.isEmpty, "a build that started before the deletion must not bring it back")
        XCTAssertFalse(connections.hasLoaded)

        connections.refresh(input(attendees: ["Mila"]))
        await wait { connections.hasLoaded }
        XCTAssertEqual(connections.people.map(\.name), ["Mila"])
        XCTAssertFalse(connections.isLoading)
    }

    func testRemovingEvidenceDropsWhatAHiddenPageWouldShow() async throws {
        let app = AppState()
        app.navSection = .today
        app.connections.refresh(input(attendees: ["Mila"]))
        await wait { app.connections.hasLoaded }
        try app.withPrimaryEvidenceChange(on: [Date()], .revision) {}
        XCTAssertEqual(app.connections.people.map(\.name), ["Mila"], "an edit keeps the last contents")
        try app.withPrimaryEvidenceChange(on: [Date()], .removal) {}
        XCTAssertTrue(app.connections.people.isEmpty)
        XCTAssertFalse(app.connections.hasLoaded)
    }
}
