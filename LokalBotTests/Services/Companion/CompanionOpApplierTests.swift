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

    func testSetStatusByID() throws {
        let outcome = applier.apply(try op(actionID: "act-deck"))
        XCTAssertEqual(outcome.result.status, .applied)
        XCTAssertEqual(outcome.meetingID, fixture.designReview.id)
        XCTAssertEqual(savedStatus("act-deck"), .done)
        XCTAssertEqual(outcomes.projection(for: fixture.designReview.id)?
            .actionReferences.first { $0.action.id == "act-deck" }?.status, .done)
    }

    func testSetStatusFallsBackToTheTextSnapshot() throws {
        let outcome = applier.apply(try op(actionID: "act-id-before-reprocessing",
                                           text: "send the revised pricing deck to Maya!", status: "deferred"))
        XCTAssertEqual(outcome.result.status, .applied)
        XCTAssertEqual(savedStatus("act-deck"), .deferred)
    }

    func testUnknownActionIsUnmatchedAndChangesNothing() throws {
        let outcome = applier.apply(try op(actionID: "act-gone", text: "Book the offsite venue"))
        XCTAssertEqual(outcome.result.status, .unmatched)
        XCTAssertNotNil(outcome.result.message)
        XCTAssertNil(savedStatus("act-deck"))

        let missingMeeting = applier.apply(try op(actionID: "act-deck", meetingID: UUID()))
        XCTAssertEqual(missingMeeting.result.status, .unmatched)
    }

    func testMalformedOpsAreRejected() throws {
        XCTAssertEqual(applier.apply("{").result.status, .rejected)
        XCTAssertEqual(applier.apply(try op(actionID: "act-deck", status: "archived")).result.status, .rejected)
        XCTAssertEqual(applier.apply(try op(actionID: "act-deck", type: "action.delete")).result.status, .rejected)
        XCTAssertNil(savedStatus("act-deck"))
    }

    func testSampleMeetingsCannotBeChangedFromADevice() throws {
        let outcome = applier.apply(try op(actionID: "act-deck", meetingID: fixture.sampleMeeting.id))
        XCTAssertEqual(outcome.result.status, .unmatched)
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

    func testReviewDeskOpsEnforceRevisionHashAndUpdateFollowUps() throws {
        let reviewController = ReviewDeskController(root: fixture.root)
        let reviewApplier = CompanionOpApplier(
            outcomes: outcomes,
            meetings: { [unowned self] in self.meetings },
            reviewDesk: { reviewController })
        let created = try reviewController.store.upsertMarkdownDocument(
            title: "Plan: iPad sync",
            markdown: "# Plan: iPad sync\n\nVerify hash matching on annotation ops.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:ipad",
            sourceLabel: "Claude Code")

        let wrongHashOp = try CompanionJSON.encode(CompanionReviewUpsertAnnotationOp(
            type: CompanionReviewUpsertAnnotationOp.typeName,
            opId: UUID().uuidString,
            documentId: created.document.id,
            revisionHash: "0000111122223333",
            annotation: CompanionReviewAnnotation(
                id: "ann-bad",
                revisionHash: "0000111122223333",
                pageIndex: 0,
                kind: "typedNote",
                rect: nil,
                strokes: [],
                pencilKitDataBase64: nil,
                textRange: nil,
                excerpt: nil,
                typedText: "Should not apply",
                transcribedText: nil,
                transcriptionAccepted: false,
                createdAt: CompanionJSON.instant(Date()),
                updatedAt: CompanionJSON.instant(Date()),
                sourceDevice: "ipad"),
            at: CompanionJSON.instant(Date())))
        let wrongResult = reviewApplier.apply(wrongHashOp)
        XCTAssertEqual(wrongResult.result.status, .unmatched)
        XCTAssertTrue(wrongResult.isReviewDesk)

        let validOp = try CompanionJSON.encode(CompanionReviewUpsertAnnotationOp(
            type: CompanionReviewUpsertAnnotationOp.typeName,
            opId: UUID().uuidString,
            documentId: created.document.id,
            revisionHash: created.revision.revisionHash,
            annotation: CompanionReviewAnnotation(
                id: "ann-good",
                revisionHash: created.revision.revisionHash,
                pageIndex: 0,
                kind: "typedNote",
                rect: CompanionReviewRect(x: 0.2, y: 0.2, width: 0.3, height: 0.05),
                strokes: [],
                pencilKitDataBase64: nil,
                textRange: nil,
                excerpt: "Verify hash matching",
                typedText: "Looks good on iPad",
                transcribedText: nil,
                transcriptionAccepted: false,
                createdAt: CompanionJSON.instant(Date()),
                updatedAt: CompanionJSON.instant(Date()),
                sourceDevice: "ipad"),
            at: CompanionJSON.instant(Date())))
        XCTAssertEqual(reviewApplier.apply(validOp).result.status, .applied)
        XCTAssertEqual(
            try reviewController.store.annotations(
                documentID: created.document.id,
                revisionHash: created.revision.revisionHash).count,
            1)

        let statusOp = try CompanionJSON.encode(CompanionReviewSetStatusOp(
            type: CompanionReviewSetStatusOp.typeName,
            opId: UUID().uuidString,
            documentId: created.document.id,
            status: "reviewed",
            at: CompanionJSON.instant(Date())))
        XCTAssertEqual(reviewApplier.apply(statusOp).result.status, .applied)
        XCTAssertEqual(try reviewController.store.documentRecord(id: created.document.id)?.document.status, .reviewed)

        let now = Date()
        let report = try reviewController.store.upsertFollowUps([
            ReviewFollowUp(
                id: UUID().uuidString.lowercased(),
                dedupKey: ReviewFollowUp.makeDedupKey(sourceID: created.document.id, kind: .missed, claim: "Check offline queue"),
                sourceKind: .plan,
                sourceID: created.document.id,
                sourceHash: created.revision.revisionHash,
                sourceLabel: "Plan: iPad sync",
                sourceDeepLink: nil,
                kind: .missed,
                title: "Check offline queue",
                reason: "Verify offline edits survive restart.",
                excerpt: "Verify hash matching",
                confidence: 0.9,
                status: .open,
                dismissedSourceHash: nil,
                handedOffTo: nil,
                handedOffAt: nil,
                note: nil,
                createdAt: now,
                updatedAt: now)
        ])
        let followUp = try XCTUnwrap(report.added.first)
        var openedURLs: [URL] = []
        reviewController.agentRoute = { _ in .codexApp }
        reviewController.openURL = { url in
            openedURLs.append(url)
            return true
        }
        let handoffOp = try CompanionJSON.encode(CompanionReviewQueueAgentHandoffOp(
            type: CompanionReviewQueueAgentHandoffOp.typeName,
            opId: UUID().uuidString,
            followUpId: followUp.id,
            agent: "codex",
            at: CompanionJSON.instant(Date())))
        XCTAssertEqual(reviewApplier.apply(handoffOp).result.status, .applied)
        XCTAssertEqual(openedURLs.count, 1)
        let updatedFollowUp = try XCTUnwrap(try reviewController.store.followUp(id: followUp.id))
        XCTAssertNotNil(updatedFollowUp.handedOffTo)

        reviewController.openURL = { _ in false }
        let failedOutcome = reviewApplier.apply(handoffOp)
        XCTAssertEqual(failedOutcome.result.status, .rejected)
        XCTAssertTrue(CompanionOpApplier.isReviewOp(handoffOp))

        let disabledApplier = CompanionOpApplier(
            outcomes: outcomes,
            meetings: { [unowned self] in self.meetings },
            reviewDesk: { nil })
        XCTAssertEqual(disabledApplier.apply(handoffOp).result.status, .rejected)
    }
}
