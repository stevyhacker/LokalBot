import Foundation
import Observation

@MainActor @Observable
public final class ReviewDeskModel {
    public enum QueueFilter: String, CaseIterable, Sendable, Identifiable {
        case all = "All"
        case plans = "Plans"
        case results = "Results"
        case followUps = "Follow-ups"
        case archive = "Archive"

        public var id: String { rawValue }
    }

    public var filter: QueueFilter = .all
    public var searchText = ""
    public private(set) var documents: [ReviewDocument] = []
    public private(set) var followUps: [ReviewFollowUp] = []
    public private(set) var failedOps: [ReviewOpFailure] = []
    public private(set) var loaded = false

    public init() {}

    public func load(_ session: CompanionSession) async {
        documents = (try? await session.store.reviewDocuments()) ?? []
        followUps = (try? await session.store.reviewFollowUps()) ?? []
        failedOps = (try? await session.store.failedReviewOps()) ?? []
        loaded = true
    }

    public func retryFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        try? await session.retryFailedReviewOp(opID: failure.opId)
        await load(session)
    }

    public func discardFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        try? await session.discardFailedReviewOp(opID: failure.opId)
        await load(session)
    }

    public var plansAwaitingSignOff: Int {
        documents.filter { $0.kind == "plan" && ($0.status == "open" || $0.status == "ready") }.count
    }

    public var resultsToCheck: Int {
        documents.filter { $0.kind == "result" && ($0.status == "open" || $0.status == "ready") }.count
    }

    public var openFollowUpsCount: Int {
        followUps.filter { $0.status == "open" }.count
    }

    public var filteredDocuments: [ReviewDocument] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return documents.filter { doc in
            switch filter {
            case .all:
                guard doc.status != "archived" else { return false }
            case .plans:
                guard doc.kind == "plan", doc.status != "archived" else { return false }
            case .results:
                guard doc.kind == "result", doc.status != "archived" else { return false }
            case .followUps:
                return false
            case .archive:
                guard doc.status == "archived" || doc.status == "reviewed" else { return false }
            }
            guard !query.isEmpty else { return true }
            return doc.title.lowercased().contains(query)
                || doc.sourceLabel.lowercased().contains(query)
                || (doc.projectName?.lowercased().contains(query) ?? false)
        }
    }

    public var filteredFollowUps: [ReviewFollowUp] {
        guard filter == .all || filter == .followUps else { return [] }
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return followUps.filter { item in
            guard item.status == "open" || filter == .followUps else { return false }
            guard !query.isEmpty else { return true }
            return item.title.lowercased().contains(query)
                || item.reason.lowercased().contains(query)
                || item.sourceLabel.lowercased().contains(query)
        }
    }

    public func document(forMeetingID meetingID: String) -> ReviewDocument? {
        documents.first { $0.sourceMeetingId == meetingID || ($0.sourceKind == "meeting" && $0.sourceId == meetingID) }
    }

    public func document(forProjectID projectID: String) -> ReviewDocument? {
        documents.first { $0.sourceProjectId == projectID || ($0.sourceKind == "project" && $0.sourceId == projectID) }
    }
}

@MainActor @Observable
public final class ReviewDocumentModel {
    public let documentID: String
    public var requestedRevisionHash: String?
    public var selectedRevisionHash: String?
    public var pageIndex = 0
    public private(set) var document: ReviewDocument?
    public private(set) var failedOps: [ReviewOpFailure] = []
    public private(set) var loaded = false
    public var errorMessage: String?

    public init(documentID: String, revisionHash: String? = nil) {
        self.documentID = documentID
        self.requestedRevisionHash = revisionHash
        self.selectedRevisionHash = revisionHash
    }

    public func load(_ session: CompanionSession) async {
        document = try? await session.store.reviewDocument(id: documentID)
        failedOps = ((try? await session.store.failedReviewOps()) ?? []).filter {
            $0.targetDocumentID == documentID
        }
        loaded = true
        guard let document else { return }
        if let selected = selectedRevisionHash,
           document.revisions.contains(where: { $0.revisionHash == selected || $0.shortHash == selected }) {
            selectedRevisionHash = document.revision(hash: selected)?.revisionHash
        } else if let requested = requestedRevisionHash,
                  let match = document.revision(hash: requested) {
            selectedRevisionHash = match.revisionHash
        } else {
            selectedRevisionHash = document.currentRevisionHash
        }
        clampPage()
    }

    public var activeRevision: ReviewRevision? {
        document?.revision(hash: selectedRevisionHash)
    }

    public var activePage: ReviewPage? {
        guard let pages = activeRevision?.pages, !pages.isEmpty else { return nil }
        return pages[min(max(0, pageIndex), pages.count - 1)]
    }

    public var activeAnnotations: [ReviewAnnotation] {
        guard let document, let revision = activeRevision else { return [] }
        return document.annotations(for: revision.revisionHash)
    }

    public var currentPageAnnotations: [ReviewAnnotation] {
        activeAnnotations.filter { $0.pageIndex == pageIndex }
    }

    public func selectRevision(_ hash: String) {
        selectedRevisionHash = hash
        pageIndex = 0
        clampPage()
    }

    public func clampPage() {
        let count = activeRevision?.pages.count ?? 0
        if count == 0 {
            pageIndex = 0
        } else {
            pageIndex = min(max(0, pageIndex), count - 1)
        }
    }

    public func saveAnnotation(_ annotation: ReviewAnnotation, session: CompanionSession) async {
        guard let revision = activeRevision else { return }
        var copy = annotation
        copy.revisionHash = revision.revisionHash
        copy.updatedAt = Date()
        do {
            try await session.upsertReviewAnnotation(copy, documentID: documentID, revisionHash: revision.revisionHash)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func deleteAnnotation(id: String, session: CompanionSession) async {
        do {
            try await session.deleteReviewAnnotation(documentID: documentID, annotationID: id)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func setStatus(_ status: String, session: CompanionSession) async {
        do {
            try await session.setReviewDocumentStatus(status, documentID: documentID)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func retryFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        do {
            try await session.retryFailedReviewOp(opID: failure.opId)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func discardFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        do {
            try await session.discardFailedReviewOp(opID: failure.opId)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}

@MainActor @Observable
public final class ReviewFollowUpModel {
    public let followUpID: String
    public private(set) var item: ReviewFollowUp?
    public private(set) var failedOps: [ReviewOpFailure] = []
    public private(set) var loaded = false
    public var noteDraft = ""
    public var errorMessage: String?

    public init(followUpID: String) {
        self.followUpID = followUpID
    }

    public func load(_ session: CompanionSession) async {
        item = try? await session.store.reviewFollowUp(id: followUpID)
        failedOps = ((try? await session.store.failedReviewOps()) ?? []).filter {
            $0.targetFollowUpID == followUpID
        }
        if let item, noteDraft.isEmpty {
            noteDraft = item.note ?? ""
        }
        loaded = true
    }

    public func retryFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        do {
            try await session.retryFailedReviewOp(opID: failure.opId)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func discardFailedOp(_ failure: ReviewOpFailure, session: CompanionSession) async {
        do {
            try await session.discardFailedReviewOp(opID: failure.opId)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func saveNote(session: CompanionSession) async {
        do {
            try await session.updateReviewFollowUp(id: followUpID, status: nil, note: noteDraft)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func dismiss(session: CompanionSession) async {
        do {
            try await session.updateReviewFollowUp(id: followUpID, status: "dismissed", note: noteDraft.isEmpty ? nil : noteDraft)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func reopen(session: CompanionSession) async {
        do {
            try await session.updateReviewFollowUp(id: followUpID, status: "open", note: noteDraft.isEmpty ? nil : noteDraft)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func queueHandoff(agent: String, session: CompanionSession) async {
        do {
            try await session.queueFollowUpAgentHandoff(id: followUpID, agent: agent)
            errorMessage = nil
            await load(session)
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
