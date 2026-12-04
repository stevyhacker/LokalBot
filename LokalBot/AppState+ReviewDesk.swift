import AppKit
import Foundation

extension AppState {
    func applyReviewDeskSetting() {
        do {
            try ReviewDeskFeatureState(root: storage.rootURL).setEnabled(settings.reviewDeskEnabled)
        } catch {
            lastError = "Could not update Review Desk feature state: \(error.localizedDescription)"
        }
        if settings.reviewDeskEnabled {
            reviewDesk.startWatching()
        } else {
            reviewDesk.stopWatching()
            reviewDeskAccess.setEnabled(false)
            reviewDeskSubmitAccess.setEnabled(false)
            if navSection == .reviewDesk {
                navSection = .today
            }
        }
    }

    func openReviewDesk(documentID: String? = nil, revisionHash: String? = nil) {
        guard settings.reviewDeskEnabled else { return }
        reviewDesk.reload()
        if let documentID {
            reviewDesk.selectedDocumentID = documentID
            reviewDesk.selectedRevisionHash = revisionHash
            reviewDesk.selectedFollowUpID = nil
        }
        evidenceReturnSection = nil
        navSection = .reviewDesk
    }

    func openReviewDeskFollowUp(id: String) {
        guard settings.reviewDeskEnabled else { return }
        reviewDesk.reload()
        reviewDesk.selectedFollowUpID = id
        reviewDesk.selectedDocumentID = nil
        reviewDesk.selectedRevisionHash = nil
        evidenceReturnSection = nil
        navSection = .reviewDesk
    }

    func openReviewDeskDeepLink(_ raw: String) {
        guard let link = ReviewDeskDeepLink.parse(raw) else { return }
        switch link {
        case .document(let id, let rev):
            openReviewDesk(documentID: id, revisionHash: rev)
        case .followUp(let id):
            openReviewDeskFollowUp(id: id)
        }
    }

    func openReviewDeskSource(deepLink: String?, sourceKind: ReviewSourceKind, sourceID: String) {
        switch sourceKind {
        case .meeting:
            if let uuid = UUID(uuidString: sourceID) {
                openMeeting(uuid)
                return
            }
        case .project:
            openProject(sourceID)
            return
        case .agentSession:
            if let deepLink, deepLink.hasPrefix("lokalbot-timeline://") {
                let dayKey = String(deepLink.dropFirst("lokalbot-timeline://".count))
                if let day = DreamDay.date(fromKey: dayKey) {
                    openTimelineDay(day)
                    return
                }
            }
            navSection = .timeline
            return
        case .file:
            let fileURL = URL(fileURLWithPath: sourceID)
            if FileManager.default.fileExists(atPath: fileURL.path) {
                NSWorkspace.shared.activateFileViewerSelecting([fileURL])
            }
            return
        case .agentNote:
            openAgentNoteCitation(sourceID)
            return
        case .agentPlan, .agentResult:
            navSection = .timeline
            return
        }
        if let deepLink, let url = URL(string: deepLink) {
            if let meetingID = DreamBriefPresentation.meetingID(for: url, meetings: meetings) {
                openMeeting(meetingID)
            } else if url.isFileURL {
                NSWorkspace.shared.activateFileViewerSelecting([url])
            }
        }
    }

    func openReviewDeskFollowUpSource(_ item: ReviewFollowUp) {
        if let link = item.sourceDeepLink, ReviewDeskDeepLink.parse(link) != nil {
            openReviewDeskDeepLink(link)
            return
        }
        switch item.sourceKind {
        case .plan, .result:
            openReviewDesk(documentID: item.sourceID, revisionHash: item.sourceHash)
        case .meeting:
            if let uuid = UUID(uuidString: item.sourceID) { openMeeting(uuid) }
        case .project:
            openProject(item.sourceID)
        case .session:
            navSection = .timeline
        case .agentNote:
            openAgentNoteCitation(item.sourceID)
        }
    }

    @discardableResult
    func sendMeetingToReviewDesk(_ meeting: Meeting) -> ReviewDocumentRecord? {
        guard settings.reviewDeskEnabled else { return nil }
        let summaryURL = meeting.folderURL(in: storage).appendingPathComponent("summary.md")
        let summary = try? String(contentsOf: summaryURL, encoding: .utf8)
        let projection = MeetingOutcomeProjection.load(for: meeting, root: storage.rootURL)
        let rec = reviewDesk.sendMeeting(
            meeting: meeting,
            summaryMarkdown: summary,
            projection: projection,
            preset: settings.reviewDeskExportPreset)
        if let rec {
            openReviewDesk(documentID: rec.document.id, revisionHash: rec.currentRevision.revisionHash)
        }
        return rec
    }

    @discardableResult
    func sendProjectToReviewDesk(_ profile: ProjectProfile, summary: ProjectStatusSummary?) -> ReviewDocumentRecord? {
        guard settings.reviewDeskEnabled else { return nil }
        let rec = reviewDesk.sendProject(
            profile: profile,
            summary: summary,
            preset: settings.reviewDeskExportPreset)
        if let rec {
            openReviewDesk(documentID: rec.document.id, revisionHash: rec.currentRevision.revisionHash)
        }
        return rec
    }

    @discardableResult
    func sendAgentSessionToReviewDesk(_ burst: CodingAgentBurst) -> ReviewDocumentRecord? {
        guard settings.reviewDeskEnabled else { return nil }
        let rec = reviewDesk.sendAgentSession(
            burst: burst,
            preset: settings.reviewDeskExportPreset)
        if let rec {
            openReviewDesk(documentID: rec.document.id, revisionHash: rec.currentRevision.revisionHash)
        }
        return rec
    }

    func scanReviewDeskFollowUps() {
        guard settings.reviewDeskEnabled else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            await self.performReviewDeskFollowUpScan(manual: true)
        }
    }

    func scheduleReviewDeskIdleFollowUpScan() {
        guard settings.reviewDeskEnabled, !Self.isUnitTesting, !Self.isUITesting else { return }
        reviewDesk.scheduleIdleFollowUpScan(delaySeconds: 30) { [weak self] in
            guard let self else { return }
            guard !self.recording.isRecording, !self.pipeline.hasActiveWork else { return }
            await self.performReviewDeskFollowUpScan(manual: false)
        }
    }

    func runOvernightReviewDeskScan(dayKey: String) async {
        guard settings.reviewDeskEnabled else { return }
        await reviewDesk.runOvernightScanIfNeeded(dayKey: dayKey) { [weak self] in
            guard let self else { return }
            await self.performReviewDeskFollowUpScan(manual: false)
        }
    }

    func performReviewDeskFollowUpScan(manual: Bool = false) async {
        let isCotyping: Bool
        if case .generating = cotyping.state {
            isCotyping = true
        } else {
            isCotyping = false
        }
        await reviewDesk.runFollowUpScan(
            settings: settings,
            thinkExecution: thinkExecution,
            activityStore: activityStore,
            isRecording: recording.isRecording || recording.isStarting,
            hasActivePipelineWork: pipeline.hasActiveWork,
            isDictating: dictation.isStarting || dictation.state.isWorking,
            isCotyping: isCotyping,
            manual: manual)
    }

    func companionReviewDeskDidChange() {
        companion.reviewDeskDidChange()
    }
}
