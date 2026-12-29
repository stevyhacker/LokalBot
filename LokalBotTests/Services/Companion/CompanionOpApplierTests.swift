import XCTest
@testable import LokalBot

@MainActor
final class CompanionOpApplierTests: XCTestCase {
    private var fixture: CompanionFixtureLibrary!
    private var outcomes: OutcomeIndex!
    private var applier: CompanionOpApplier!
    private var meetings: [Meeting] = []

    override func setUp() async throws {
        fixture = try CompanionFixtureLibrary.make()
        let storage = StorageManager(rootURL: fixture.root)
        meetings = try SessionLookup.loadAllMeetings(root: fixture.root)
        outcomes = OutcomeIndex(storage: storage)
        outcomes.refresh(meetings: meetings)
        applier = CompanionOpApplier(outcomes: outcomes, meetings: { [unowned self] in self.meetings })
    }

    override func tearDown() async throws {
        fixture?.remove()
        fixture = nil
    }

    private func op(actionID: String, text: String? = nil, status: String = "done",
                    meetingID: UUID? = nil, type: String = "action.setStatus") throws -> String {
        try CompanionJSON.encode(CompanionSetStatusOp(
            type: type, opId: UUID().uuidString,
            meetingId: (meetingID ?? fixture.designReview.id).uuidString.lowercased(),
            actionId: actionID, actionText: text, status: status, at: CompanionJSON.instant(Date())))
    }

    private func savedStatus(_ actionID: String) -> OutcomeStatus? {
        let folder = fixture.designReview.folderURL(in: StorageManager(rootURL: fixture.root))
        return MeetingOutcomeStore.loadState(from: folder).actions[actionID]?.status
    }

    private func editableLibrary() throws -> AppState {
        let app = AppState(storage: StorageManager(rootURL: fixture.root))
        try app.dreamStore.save(DreamMemory(updatedAt: fixture.now))
        app.appendImportedMeetings(meetings)
        return app
    }

    func testRenamingReplacesTheIndexedTitleAndKeepsTheSameMeeting() async throws {
        let app = try editableLibrary()
        let original = fixture.designReview
        app.selectedMeetingIDs = [original.id]
        app.searchIndex.reindex(original, storage: app.storage)
        XCTAssertThrowsError(try app.renameMeeting(original.id, to: " \n "))
        XCTAssertThrowsError(try app.renameMeeting(UUID(), to: "Missing"))
        let transcript = SessionLookup.transcriptData(for: original, root: fixture.root)
        try app.renameMeeting(original.id, to: "  Meeting   about\nZircon / 設計 ")
        await app.finishSearchIndexingForTesting()
        let saved = try XCTUnwrap(SessionLookup.loadAllMeetings(root: fixture.root).first { $0.id == original.id })
        XCTAssertEqual(saved.displayTitle, "Meeting about Zircon / 設計")
        XCTAssertEqual(saved.displayTitle, app.selectedMeeting?.displayTitle)
        XCTAssertEqual(saved.calendarTitle, original.calendarTitle)
        XCTAssertEqual(saved.relativePath, original.relativePath)
        XCTAssertEqual(SessionLookup.transcriptData(for: saved, root: fixture.root), transcript)
        XCTAssertEqual(app.searchIndex.search("Zircon", kind: .title).map(\.meetingID), [original.id])
        XCTAssertFalse(app.searchIndex.search("onboarding", kind: .title).contains { $0.meetingID == original.id })
        let notes = original.folderURL(in: app.storage).appendingPathComponent(MeetingNotes.fileName)
        try "Delayed notes".write(to: notes, atomically: true, encoding: .utf8)
        app.searchIndex.reindex(original, storage: app.storage)
        XCTAssertEqual(app.searchIndex.search("Delayed", kind: .notes).map(\.meetingID), [original.id])
        XCTAssertEqual(app.searchIndex.search("Zircon", kind: .title).map(\.meetingID), [original.id])
    }

    func testDeviceRenameRequiresAnEligibleSharedMeetingAndRepublishesItsID() async throws {
        let app = try editableLibrary()
        let applier = CompanionOpApplier(outcomes: outcomes, meetings: { app.meetings }, rename: app.renameMeeting)
        func rename(_ meeting: Meeting, _ title: String, sharing: CompanionSharing) throws -> CompanionOpApplier.Outcome {
            let json = try CompanionJSON.encode(["type": "meeting.rename", "meetingId": CompanionJSON.id(meeting.id),
                                                 "title": title])
            return applier.apply(json, sharing: sharing)
        }
        let meeting = fixture.designReview
        var sharing = CompanionSharing(enabled: false)
        XCTAssertEqual(try rename(meeting, "Private", sharing: sharing).result.status, .rejected)
        sharing.enabled = true
        sharing.dataClasses.meetings = false
        XCTAssertEqual(try rename(meeting, "Private", sharing: sharing).result.status, .rejected)
        sharing.dataClasses.meetings = true
        sharing.history = .days30
        XCTAssertEqual(try rename(fixture.olderMeeting, "Old", sharing: sharing).result.status, .unmatched)
        XCTAssertEqual(try rename(fixture.sampleMeeting, "Sample", sharing: sharing).result.status, .unmatched)
        XCTAssertEqual(try rename(meeting, " ", sharing: sharing).result.status, .rejected)
        let outcome = try rename(meeting, "Team sync", sharing: sharing)
        await app.finishSearchIndexingForTesting()
        XCTAssertEqual(outcome.result.status, .applied)
        XCTAssertEqual(outcome.meetingID, meeting.id)
        XCTAssertEqual(app.meetings.first { $0.id == meeting.id }?.title, "Team sync")
    }

    func testSetStatusByID() throws {
        let sharing = CompanionSharing(enabled: true)
        let outcome = applier.apply(try op(actionID: "act-deck"), sharing: sharing)
        XCTAssertEqual(outcome.result.status, .applied)
        XCTAssertEqual(outcome.meetingID, fixture.designReview.id)
        XCTAssertEqual(savedStatus("act-deck"), .done)
        XCTAssertEqual(outcomes.projection(for: fixture.designReview.id)?
            .actionReferences.first { $0.action.id == "act-deck" }?.status, .done)
    }

    func testSetStatusFallsBackToTheTextSnapshot() throws {
        let sharing = CompanionSharing(enabled: true)
        let outcome = applier.apply(try op(actionID: "act-id-before-reprocessing",
                                           text: "send the revised pricing deck to Maya!", status: "deferred"),
                                    sharing: sharing)
        XCTAssertEqual(outcome.result.status, .applied)
        XCTAssertEqual(savedStatus("act-deck"), .deferred)
    }

    func testUnknownActionIsUnmatchedAndChangesNothing() throws {
        let sharing = CompanionSharing(enabled: true)
        let outcome = applier.apply(try op(actionID: "act-gone", text: "Book the offsite venue"), sharing: sharing)
        XCTAssertEqual(outcome.result.status, .unmatched)
        XCTAssertNotNil(outcome.result.message)
        XCTAssertNil(savedStatus("act-deck"))

        let missingMeeting = applier.apply(try op(actionID: "act-deck", meetingID: UUID()), sharing: sharing)
        XCTAssertEqual(missingMeeting.result.status, .unmatched)
    }

    func testDeviceCannotSubmitOrApproveDesktopCommands() throws {
        let sharing = CompanionSharing(enabled: true)
        for type in ["shadow.run", "shadow.approve", "shadow.listen", "shadow.frame", "shadow.confirm"] {
            let operation = try op(actionID: "act-deck", text: "Click Bold", type: type)
            XCTAssertEqual(applier.apply(operation, sharing: sharing).result.status, .rejected)
            XCTAssertNil(savedStatus("act-deck"))
        }
    }

    func testMalformedOpsAreRejected() throws {
        let sharing = CompanionSharing(enabled: true)
        XCTAssertEqual(applier.apply("{", sharing: sharing).result.status, .rejected)
        XCTAssertEqual(applier.apply(try op(actionID: "act-deck", status: "archived"), sharing: sharing).result.status, .rejected)
        XCTAssertEqual(applier.apply(try op(actionID: "act-deck", type: "action.delete"), sharing: sharing).result.status, .rejected)
        XCTAssertNil(savedStatus("act-deck"))
    }

    func testSampleMeetingsCannotBeChangedFromADevice() throws {
        let sharing = CompanionSharing(enabled: true)
        let outcome = applier.apply(try op(actionID: "act-deck", meetingID: fixture.sampleMeeting.id), sharing: sharing)
        XCTAssertEqual(outcome.result.status, .unmatched)
    }

    func testSetStatusEnforcesSharingScopeMeetingsFlagHistoryAndFinishedMeetings() throws {
        let request = try op(actionID: "act-deck")
        XCTAssertEqual(applier.apply(request, sharing: nil).result.status, .rejected)
        XCTAssertNil(savedStatus("act-deck"))

        var sharing = CompanionSharing(enabled: false)
        XCTAssertEqual(applier.apply(request, sharing: sharing).result.status, .rejected)
        XCTAssertNil(savedStatus("act-deck"))

        sharing.enabled = true
        sharing.dataClasses.meetings = false
        XCTAssertEqual(applier.apply(request, sharing: sharing).result.status, .rejected)
        XCTAssertNil(savedStatus("act-deck"))

        sharing.dataClasses.meetings = true
        sharing.history = .days30
        XCTAssertEqual(
            applier.apply(try op(actionID: "act-deck", meetingID: fixture.olderMeeting.id), sharing: sharing).result.status,
            .unmatched)

        let ongoing = Meeting(
            id: UUID(),
            title: fixture.designReview.title,
            appName: fixture.designReview.appName,
            startedAt: fixture.designReview.startedAt,
            endedAt: nil,
            relativePath: fixture.designReview.relativePath)
        meetings.append(ongoing)
        XCTAssertEqual(
            applier.apply(try op(actionID: "act-deck", meetingID: ongoing.id), sharing: sharing).result.status,
            .unmatched)
        XCTAssertNil(savedStatus("act-deck"))
    }

    func testMatcherNeedsAnUnambiguousText() {
        let meeting = fixture.designReview
        func reference(_ id: String, _ text: String) -> OutcomeActionReference {
            OutcomeActionReference(
                meetingID: meeting.id, meetingTitle: meeting.title, meetingStartedAt: meeting.startedAt,
                action: MeetingOutcomes.ActionItem(id: id, text: text, isForUser: true),
                status: .open, text: text, owner: "Me", due: nil, stateUpdatedAt: meeting.startedAt,
                textWasCorrected: false, ownerWasCorrected: false, dueWasCorrected: false)
        }
        let references = [reference("a", "Send the deck"), reference("b", "Send the deck"), reference("c", "Call Ana")]
        XCTAssertEqual(CompanionOpMatcher.match(actionID: "c", actionText: "anything", in: references), .byID("c"))
        XCTAssertEqual(CompanionOpMatcher.match(actionID: "x", actionText: "call  ANA.", in: references), .byText("c"))
        XCTAssertEqual(CompanionOpMatcher.match(actionID: "x", actionText: "Send the deck", in: references), .unmatched)
        XCTAssertEqual(CompanionOpMatcher.match(actionID: "x", actionText: nil, in: references), .unmatched)
    }
}
