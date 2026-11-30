import Foundation
import Testing
@testable import LokalBotCompanionKit

@Suite("Review Desk")
struct ReviewDeskTests {
    @Test func sampleLibraryDefaultsReviewDeskToOff() async throws {
        let store = try FixtureStore.sampleLibrary()
        let manifest = try #require(await store.manifest())
        #expect(manifest.dataClasses.reviewDesk == false)
        #expect(await store.reviewDocuments().isEmpty)
        #expect(await store.reviewFollowUps().isEmpty)
    }

    @Test func demoEnvelopesDecodeAndLoadIntoSession() async throws {
        let base = try SampleLibrary.envelopes()
        let demo = try ReviewDeskSampleFixture.demoEnvelopes()
        let store = FixtureStore(envelopes: base + demo)
        let session = await CompanionSession(store: store)
        await session.start()
        #expect(await session.hasReviewDeskContent == true)

        let model = await ReviewDeskModel()
        await model.load(session)
        #expect(await model.documents.count == 1)
        #expect(await model.followUps.count == 1)
        #expect(await model.plansAwaitingSignOff == 1)
        #expect(await model.openFollowUpsCount == 1)

        let linkedMeeting = await model.document(forMeetingID: "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e01")
        #expect(linkedMeeting?.id == ReviewDeskSampleFixture.demoDocumentID)
        let linkedProject = await model.document(forProjectID: "7a1d0c55-2b8f-4f3a-a6c4-5e6f7a8b9c01")
        #expect(linkedProject?.id == ReviewDeskSampleFixture.demoDocumentID)
    }

    @Test func annotationOpEnforcesExactRevisionHash() async throws {
        let store = FixtureStore(envelopes: try ReviewDeskSampleFixture.demoEnvelopes())
        let session = await CompanionSession(store: store)
        await session.start()

        let wrongHash = ReviewAnnotation(
            revisionHash: "0000000000000000",
            pageIndex: 0,
            kind: "note",
            typedText: "Should fail"
        )
        await #expect(throws: CompanionStoreError.self) {
            try await session.upsertReviewAnnotation(
                wrongHash,
                documentID: ReviewDeskSampleFixture.demoDocumentID,
                revisionHash: "0000000000000000"
            )
        }

        let validAnnotation = ReviewAnnotation(
            id: "ann-ipad-1",
            revisionHash: ReviewDeskSampleFixture.demoRevisionHash,
            pageIndex: 0,
            kind: "ink",
            rect: ReviewRect(x: 0.2, y: 0.3, width: 0.3, height: 0.08),
            strokes: [
                ReviewStroke(
                    tool: "pen",
                    color: "#0F766E",
                    widthNormalized: 0.005,
                    points: [ReviewPoint(x: 0.2, y: 0.3), ReviewPoint(x: 0.4, y: 0.35)]
                )
            ],
            transcribedText: "check rollback",
            transcriptionAccepted: true,
            sourceDevice: "ipad"
        )
        try await session.upsertReviewAnnotation(
            validAnnotation,
            documentID: ReviewDeskSampleFixture.demoDocumentID,
            revisionHash: ReviewDeskSampleFixture.demoRevisionHash
        )
        let doc = try #require(await store.reviewDocument(id: ReviewDeskSampleFixture.demoDocumentID))
        #expect(doc.annotations(for: ReviewDeskSampleFixture.demoRevisionHash).count == 2)
        #expect(doc.annotations(for: ReviewDeskSampleFixture.demoPriorRevisionHash).isEmpty)

        try await session.deleteReviewAnnotation(
            documentID: ReviewDeskSampleFixture.demoDocumentID,
            annotationID: "ann-ipad-1"
        )
        let afterDelete = try #require(await store.reviewDocument(id: ReviewDeskSampleFixture.demoDocumentID))
        #expect(afterDelete.annotations(for: ReviewDeskSampleFixture.demoRevisionHash).count == 1)
    }

    @Test func followUpUpdateAndQueuedAgentHandoff() async throws {
        let store = FixtureStore(
            envelopes: try ReviewDeskSampleFixture.demoEnvelopes(),
            configuration: .init(keepsChangesPending: true, pairedStatus: SyncStatus(paired: true, macName: "Mac"))
        )
        let session = await CompanionSession(store: store)
        await session.start()

        try await session.updateReviewFollowUp(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            status: nil,
            note: "Focus on SQLite rollback test"
        )
        try await session.queueFollowUpAgentHandoff(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            agent: "claudeCode"
        )
        let item = try #require(await store.reviewFollowUp(id: ReviewDeskSampleFixture.demoFollowUpID))
        #expect(item.note == "Focus on SQLite rollback test")
        #expect(item.handedOffTo == "claudeCode")
        #expect(item.status == "handedOff")
    }

    @Test func deepLinkParsingHandlesDocumentsRevisionsAndFollowUps() {
        let docURL = URL(string: "lokalbot://review-desk/doc-123?rev=4f8a9c12")!
        #expect(ReviewDeskDeepLink.parse(docURL) == .document(id: "doc-123", revisionHash: "4f8a9c12"))

        let docNoRev = URL(string: "lokalbot://review-desk/doc-123")!
        #expect(ReviewDeskDeepLink.parse(docNoRev) == .document(id: "doc-123", revisionHash: nil))

        let followUpURL = URL(string: "lokalbot://review-desk/follow-ups/fu-99")!
        #expect(ReviewDeskDeepLink.parse(followUpURL) == .followUp(id: "fu-99"))

        let rootURL = URL(string: "lokalbot://review-desk")!
        #expect(ReviewDeskDeepLink.parse(rootURL) == .queue)

        let unrelated = URL(string: "lokalbot://meetings/123")!
        #expect(ReviewDeskDeepLink.parse(unrelated) == nil)
    }

    @Test func offlineFollowUpUpdatesPreserveBothNoteAndStatus() async throws {
        let store = FixtureStore(
            envelopes: try ReviewDeskSampleFixture.demoEnvelopes(),
            configuration: .init(keepsChangesPending: true, pairedStatus: SyncStatus(paired: true, macName: "Mac"), macReachable: false)
        )
        let session = await CompanionSession(store: store)
        await session.start()

        try await session.updateReviewFollowUp(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            status: nil,
            note: "Confirmed offline"
        )
        try await session.updateReviewFollowUp(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            status: "dismissed",
            note: nil
        )
        let item = try #require(await store.reviewFollowUp(id: ReviewDeskSampleFixture.demoFollowUpID))
        #expect(item.note == "Confirmed offline")
        #expect(item.status == "dismissed")
    }

    @Test func failedReviewOpsSurfaceOnDocumentModelUntilRetriedOrDiscarded() async throws {
        let store = FixtureStore(
            envelopes: try ReviewDeskSampleFixture.demoEnvelopes(),
            configuration: .init(pairedStatus: SyncStatus(paired: true, macName: "Mac"))
        )
        let failedOp = ReviewUpsertAnnotationOp(
            opId: "failed-op-1",
            documentId: ReviewDeskSampleFixture.demoDocumentID,
            revisionHash: ReviewDeskSampleFixture.demoRevisionHash,
            annotation: ReviewAnnotation(
                id: "ann-failed",
                revisionHash: ReviewDeskSampleFixture.demoRevisionHash,
                pageIndex: 0,
                kind: "typedNote",
                typedText: "Keep until retried"
            )
        )
        let bodyJson = try CompanionJSON.encodeString(failedOp)
        await store.recordFailedReviewOp(ReviewOpFailure(
            opId: "failed-op-1",
            opType: ReviewUpsertAnnotationOp.typeName,
            dedupKey: "\(ReviewDeskSampleFixture.demoDocumentID):ann-failed",
            bodyJson: bodyJson,
            result: "rejected",
            message: "Review Desk sharing is turned off on your Mac."
        ))

        let session = await CompanionSession(store: store)
        await session.start()
        let model = await ReviewDocumentModel(documentID: ReviewDeskSampleFixture.demoDocumentID)
        await model.load(session)
        #expect(await model.failedOps.count == 1)
        #expect(await model.failedOps.first?.displayMessage == "Review Desk sharing is turned off on your Mac.")

        let failure = try #require(await model.failedOps.first)
        await model.retryFailedOp(failure, session: session)
        #expect(await model.failedOps.isEmpty)
        let doc = try #require(await store.reviewDocument(id: ReviewDeskSampleFixture.demoDocumentID))
        #expect(doc.annotations.contains { $0.id == "ann-failed" })
    }

    @Test func offlineAgentHandoffPreservesHandedOffStatusAcrossSubsequentNoteOnlyEdits() async throws {
        let store = FixtureStore(
            envelopes: try ReviewDeskSampleFixture.demoEnvelopes(),
            configuration: .init(keepsChangesPending: true, pairedStatus: SyncStatus(paired: true, macName: "Mac"), macReachable: false)
        )
        let session = await CompanionSession(store: store)
        await session.start()

        try await session.updateReviewFollowUp(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            status: "open",
            note: nil
        )
        try await session.queueFollowUpAgentHandoff(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            agent: "claudeCode"
        )
        try await session.updateReviewFollowUp(
            id: ReviewDeskSampleFixture.demoFollowUpID,
            status: nil,
            note: "Attach migration rollback check"
        )
        let item = try #require(await store.reviewFollowUp(id: ReviewDeskSampleFixture.demoFollowUpID))
        #expect(item.status == "handedOff")
        #expect(item.note == "Attach migration rollback check")
    }

    @Test func retryingInvalidFailedReviewOpRetainsFailure() async throws {
        let store = FixtureStore(
            envelopes: try ReviewDeskSampleFixture.demoEnvelopes(),
            configuration: .init(pairedStatus: SyncStatus(paired: true, macName: "Mac"))
        )
        let invalidOp = ReviewUpsertAnnotationOp(
            opId: "failed-invalid-rev",
            documentId: ReviewDeskSampleFixture.demoDocumentID,
            revisionHash: "0000000000000000",
            annotation: ReviewAnnotation(
                id: "ann-invalid-rev",
                revisionHash: "0000000000000000",
                pageIndex: 0,
                kind: "typedNote",
                typedText: "Stale revision"
            )
        )
        let bodyJson = try CompanionJSON.encodeString(invalidOp)
        await store.recordFailedReviewOp(ReviewOpFailure(
            opId: "failed-invalid-rev",
            opType: ReviewUpsertAnnotationOp.typeName,
            dedupKey: "\(ReviewDeskSampleFixture.demoDocumentID):ann-invalid-rev",
            bodyJson: bodyJson,
            result: "unmatched",
            message: "Revision no longer exists."
        ))

        let session = await CompanionSession(store: store)
        await session.start()

        await #expect(throws: CompanionStoreError.self) {
            try await session.retryFailedReviewOp(opID: "failed-invalid-rev")
        }
        let remaining = await store.failedReviewOps()
        #expect(remaining.count == 1)
        #expect(remaining.first?.opId == "failed-invalid-rev")
    }
}
