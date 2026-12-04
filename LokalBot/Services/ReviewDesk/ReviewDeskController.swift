import AppKit
import Combine
import Foundation

@MainActor
final class ReviewDeskController: ObservableObject {
    @Published private(set) var documents: [ReviewDocumentRecord] = []
    @Published private(set) var followUps: [ReviewFollowUp] = []
    @Published private(set) var summaryCounts: ReviewDeskSummaryCounts = .zero
    @Published private(set) var submitLog: [ReviewSubmitLogEntry] = []
    @Published private(set) var isScanningFollowUps = false
    @Published var selectedDocumentID: String?
    @Published var selectedRevisionHash: String?
    @Published var selectedFollowUpID: String?
    @Published var lastActionNotice: String?

    let store: ReviewDeskStore
    var onLibraryChanged: (() -> Void)?
    var onReviewContentChanged: (() -> Void)?
    var onError: ((String) -> Void)?
    var agentRoute: (ActionAgentHandoff) -> ActionAgentHandoff.Route? = { ActionAgentAvailability.route(for: $0) }
    var openURL: (URL) -> Bool = { NSWorkspace.shared.open($0) }

    private var watcher: DispatchSourceFileSystemObject?
    private var idleScanTask: Task<Void, Never>?
    private var lastOvernightScanDayKey: String?

    init(root: URL = SessionLookup.storageRootURL) {
        store = ReviewDeskStore(root: root)
    }

    init(store: ReviewDeskStore) {
        self.store = store
    }

    func startWatching() {
        reload()
        guard watcher == nil else { return }
        try? FileManager.default.createDirectory(
            at: store.directoryURL,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        let fd = open(store.directoryURL.path, O_EVTONLY)
        guard fd >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: fd,
            eventMask: [.write, .rename, .extend],
            queue: .main)
        source.setEventHandler { [weak self] in
            Task { @MainActor in
                self?.reload()
            }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
        watcher = source
    }

    func stopWatching() {
        watcher?.cancel()
        watcher = nil
        idleScanTask?.cancel()
        idleScanTask = nil
    }

    func reload() {
        guard store.databaseExists else {
            documents = []
            followUps = []
            summaryCounts = .zero
            submitLog = []
            return
        }
        do {
            documents = try store.listDocumentRecords(includeArchived: true)
            followUps = try store.listFollowUps()
            summaryCounts = try store.summaryCounts()
            submitLog = try store.listSubmitLog(limit: 100)
        } catch {
            onError?("Could not load Review Desk: \(error.localizedDescription)")
        }
    }

    func badgeRecord(sourceKind: ReviewSourceKind, sourceID: String) -> ReviewDocumentRecord? {
        documents.first {
            $0.document.sourceKind == sourceKind && $0.document.sourceID == sourceID
        }
    }

    func annotations(documentID: String, revisionHash: String) -> [ReviewAnnotation] {
        (try? store.annotations(documentID: documentID, revisionHash: revisionHash)) ?? []
    }

    func revision(documentID: String, hash: String?) -> ReviewRevision? {
        if let hash, !hash.isEmpty {
            return try? store.revision(documentID: documentID, shortOrFullHash: hash)
        }
        guard let record = documents.first(where: { $0.document.id == documentID }) else { return nil }
        return record.currentRevision
    }

    @discardableResult
    func sendMeeting(
        meeting: Meeting,
        summaryMarkdown: String?,
        projection: MeetingOutcomeProjection?,
        preset: ReviewPagePreset = .a5
    ) -> ReviewDocumentRecord? {
        let md = ReviewDeskSourceBuilder.meetingMarkdown(
            meeting: meeting,
            summaryMarkdown: summaryMarkdown,
            projection: projection)
        return upsertSource(
            title: meeting.displayTitle,
            markdown: md,
            kind: .meeting,
            sourceKind: .meeting,
            sourceID: meeting.id.uuidString,
            sourceLabel: "Meeting · \(meeting.displayTitle)",
            sourceDeepLink: "lokalbot-dream://meeting/\(meeting.id.uuidString)",
            projectName: nil,
            preset: preset,
            enforcePlanBudget: false)
    }

    @discardableResult
    func sendProject(
        profile: ProjectProfile,
        summary: ProjectStatusSummary?,
        preset: ReviewPagePreset = .a5
    ) -> ReviewDocumentRecord? {
        let md = ReviewDeskSourceBuilder.projectMarkdown(profile: profile, summary: summary)
        return upsertSource(
            title: "\(profile.name) — Where it stands",
            markdown: md,
            kind: .project,
            sourceKind: .project,
            sourceID: profile.id,
            sourceLabel: "Project · \(profile.name)",
            sourceDeepLink: "lokalbot-project://\(profile.id)",
            projectName: profile.name,
            preset: preset,
            enforcePlanBudget: false)
    }

    @discardableResult
    func sendAgentSession(
        burst: CodingAgentBurst,
        preset: ReviewPagePreset = .a5
    ) -> ReviewDocumentRecord? {
        let md = ReviewDeskSourceBuilder.agentSessionMarkdown(burst: burst)
        let title = burst.title.isEmpty ? "\(burst.agent.displayName) · \(burst.project)" : burst.title
        return upsertSource(
            title: title,
            markdown: md,
            kind: .session,
            sourceKind: .agentSession,
            sourceID: burst.id,
            sourceLabel: "\(burst.agent.displayName) · \(burst.project)",
            sourceDeepLink: "lokalbot-timeline://\(DreamDay.key(for: burst.start))",
            projectName: burst.project,
            preset: preset,
            enforcePlanBudget: false)
    }

    @discardableResult
    func importDroppedFile(url: URL, preset: ReviewPagePreset = .a5) -> ReviewDocumentRecord? {
        let ext = url.pathExtension.lowercased()
        let title = url.deletingPathExtension().lastPathComponent
        do {
            if ext == "pdf" {
                let data = try Data(contentsOf: url)
                let outcome = try store.upsertPDFDocument(
                    title: title,
                    pdfData: data,
                    sourceID: url.standardizedFileURL.path,
                    sourceLabel: url.lastPathComponent,
                    sourceDeepLink: url.absoluteString,
                    preset: preset)
                reload()
                onLibraryChanged?()
                onReviewContentChanged?()
                selectedDocumentID = outcome.document.id
                selectedRevisionHash = outcome.revision.revisionHash
                selectedFollowUpID = nil
                return documents.first { $0.document.id == outcome.document.id }
            }
            if ext == "md" || ext == "markdown" || ext == "txt" {
                let text = try String(contentsOf: url, encoding: .utf8)
                let front = ReviewDeskPaginator.parseFrontMatter(text)
                let kind = front.kind ?? .file
                return upsertSource(
                    title: front.title ?? title,
                    markdown: text,
                    kind: kind,
                    sourceKind: .file,
                    sourceID: url.standardizedFileURL.path,
                    sourceLabel: url.lastPathComponent,
                    sourceDeepLink: url.absoluteString,
                    projectName: front.project,
                    preset: preset,
                    enforcePlanBudget: false)
            }
            onError?("Review Desk accepts Markdown (.md) and PDF (.pdf) files.")
            return nil
        } catch {
            onError?("Could not import \(url.lastPathComponent): \(error.localizedDescription)")
            return nil
        }
    }

    private func upsertSource(
        title: String,
        markdown: String,
        kind: ReviewDocumentKind,
        sourceKind: ReviewSourceKind,
        sourceID: String,
        sourceLabel: String,
        sourceDeepLink: String?,
        projectName: String?,
        preset: ReviewPagePreset,
        enforcePlanBudget: Bool
    ) -> ReviewDocumentRecord? {
        do {
            let outcome = try store.upsertMarkdownDocument(
                title: title,
                markdown: markdown,
                kind: kind,
                sourceKind: sourceKind,
                sourceID: sourceID,
                sourceLabel: sourceLabel,
                sourceDeepLink: sourceDeepLink,
                projectName: projectName,
                preset: preset,
                enforcePlanBudget: enforcePlanBudget)
            reload()
            onLibraryChanged?()
            onReviewContentChanged?()
            selectedDocumentID = outcome.document.id
            selectedRevisionHash = outcome.revision.revisionHash
            selectedFollowUpID = nil
            return documents.first { $0.document.id == outcome.document.id }
        } catch {
            onError?("Could not send to Review Desk: \(error.localizedDescription)")
            return nil
        }
    }

    func saveAnnotation(_ annotation: ReviewAnnotation) {
        do {
            _ = try store.upsertAnnotation(annotation)
            reload()
            onLibraryChanged?()
            onReviewContentChanged?()
        } catch {
            onError?(error.localizedDescription)
        }
    }

    func deleteAnnotation(id: String) {
        do {
            try store.deleteAnnotation(id: id)
            reload()
            onLibraryChanged?()
        } catch {
            onError?(error.localizedDescription)
        }
    }

    func transcribeAnnotationOnDevice(_ annotation: ReviewAnnotation, page: ReviewRenderedPage) async {
        guard !annotation.strokes.isEmpty else { return }
        if let text = await ReviewDeskHandwritingTranscriber.recognizeOnDevice(
            strokes: annotation.strokes,
            pageWidth: page.widthPoints,
            pageHeight: page.heightPoints) {
            var updated = annotation
            updated.transcribedText = text
            updated.transcriptionAccepted = true
            updated.updatedAt = Date()
            saveAnnotation(updated)
            lastActionNotice = "Transcribed handwriting on device."
        } else {
            lastActionNotice = "No readable handwriting found in those strokes."
        }
    }

    func setStatus(documentID: String, status: ReviewDocumentStatus) {
        do {
            _ = try store.setDocumentStatus(documentID: documentID, status: status)
            reload()
            onLibraryChanged?()
        } catch {
            onError?(error.localizedDescription)
        }
    }

    func copyFeedback(documentID: String, revisionHash: String, includeImages: Bool = true) {
        guard let record = documents.first(where: { $0.document.id == documentID }),
              let revision = try? store.revision(documentID: documentID, revisionHash: revisionHash) else {
            return
        }
        let anns = annotations(documentID: documentID, revisionHash: revisionHash)
        let pdfData = store.loadPDFBlob(relativePath: revision.pdfRelativePath)
        let exportDir = store.exportsDirectoryURL
            .appendingPathComponent("\(documentID)-\(revision.shortHash)", isDirectory: true)
        do {
            let bundle = try ReviewDeskFeedbackFormatter.buildFeedbackBundle(
                document: record.document,
                revision: revision,
                annotations: anns,
                pdfSourceData: pdfData,
                outputDirectory: exportDir,
                includeAllPages: anns.isEmpty && includeImages)
            let pasteboard = NSPasteboard.general
            pasteboard.clearContents()
            var items: [NSPasteboardWriting] = [bundle.markdown as NSString]
            if includeImages {
                for img in bundle.pageImages {
                    items.append(img.fileURL as NSURL)
                }
            }
            pasteboard.writeObjects(items)
            let suffix = includeImages && !bundle.pageImages.isEmpty
                ? " and \(bundle.pageImages.count) page image(s)"
                : ""
            lastActionNotice = "Copied feedback Markdown\(suffix)."
        } catch {
            onError?("Could not build feedback: \(error.localizedDescription)")
        }
    }

    func exportPDF(
        documentID: String,
        revisionHash: String,
        preset: ReviewPagePreset,
        style: ReviewExportStyle,
        inkMode: ReviewInkExportMode,
        destinationURL: URL? = nil,
        folderURL: URL? = nil
    ) -> URL? {
        guard let record = documents.first(where: { $0.document.id == documentID }),
              let revision = try? store.revision(documentID: documentID, revisionHash: revisionHash) else {
            return nil
        }
        let anns = annotations(documentID: documentID, revisionHash: revisionHash)
        let pdfData = store.loadPDFBlob(relativePath: revision.pdfRelativePath)
        do {
            if let folderURL {
                let written = try ReviewDeskPageRenderer.exportPDFToFolder(
                    document: record.document,
                    revision: revision,
                    annotations: anns,
                    preset: preset,
                    style: style,
                    inkMode: inkMode,
                    folderURL: folderURL,
                    pdfSourceData: pdfData)
                lastActionNotice = "Exported \(written.lastPathComponent)."
                return written
            }
            let data = try ReviewDeskPageRenderer.exportPDF(
                document: record.document,
                revision: revision,
                annotations: anns,
                preset: preset,
                style: style,
                inkMode: inkMode,
                pdfSourceData: pdfData)
            if let destinationURL {
                try data.write(to: destinationURL, options: .atomic)
                lastActionNotice = "Exported \(destinationURL.lastPathComponent)."
                return destinationURL
            }
            return nil
        } catch {
            onError?("PDF export failed: \(error.localizedDescription)")
            return nil
        }
    }

    func importAnnotatedPDF(url: URL) {
        do {
            let known = try store.allRevisionsAcrossLibrary()
            let result = try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
                url: url,
                knownRevisions: known)
            _ = try store.upsertAnnotationsBatch(result.importedAnnotations)
            reload()
            onLibraryChanged?()
            onReviewContentChanged?()
            selectedDocumentID = result.documentID
            selectedRevisionHash = result.revisionHash
            selectedFollowUpID = nil
            let shortHash = ReviewDeskPlanTemplate.shortHash(result.revisionHash)
            if result.skippedAnnotationCount > 0 {
                lastActionNotice = nil
                onError?("Imported \(result.importedAnnotations.count) annotation(s) onto revision \(shortHash), but skipped \(result.skippedAnnotationCount) annotation(s) on \(result.skippedPageCount) appendix or extra page(s) that could not be mapped to this revision.")
            } else if result.skippedPageCount > 0 {
                lastActionNotice = "Imported \(result.importedAnnotations.count) annotation(s) onto revision \(shortHash). Skipped \(result.skippedPageCount) appendix or extra page(s)."
            } else if result.usedPlaceholder {
                lastActionNotice = "Linked annotated PDF \(url.lastPathComponent) to revision \(shortHash) (no individual PDF annotations found)."
            } else {
                lastActionNotice = "Imported \(result.importedAnnotations.count) annotation(s) onto revision \(shortHash)."
            }
        } catch {
            onError?(error.localizedDescription)
        }
    }

    func updateFollowUp(id: String, status: ReviewFollowUpStatus? = nil, note: String?? = nil) {
        do {
            _ = try store.updateFollowUp(id: id, status: status, note: note)
            reload()
            onLibraryChanged?()
        } catch let error as ReviewDeskStoreError {
            lastActionNotice = error.localizedDescription
            onError?(error.localizedDescription)
        } catch {
            onError?(error.localizedDescription)
        }
    }

    func handOffFollowUp(_ item: ReviewFollowUp, to agent: ActionAgentHandoff) -> Bool {
        guard let route = agentRoute(agent) else {
            onError?("\(agent.rawValue) is not installed on this Mac.")
            return false
        }
        let prompt = Self.followUpHandoffPrompt(item)
        let clipped = String(prompt.prefix(ActionAgentHandoff.promptCharacterLimit))
        guard let url = route.url(prompt: clipped) else { return false }
        guard openURL(url) else {
            onError?("Could not open \(agent.rawValue).")
            return false
        }
        do {
            _ = try store.updateFollowUp(id: item.id, handedOffTo: agent.rawValue)
            reload()
            onLibraryChanged?()
            lastActionNotice = "Sent follow-up to \(agent.rawValue)."
            return true
        } catch {
            onError?(error.localizedDescription)
            return false
        }
    }

    static func followUpHandoffPrompt(_ item: ReviewFollowUp) -> String {
        var lines = [
            "Please address this follow-up from LokalBot Review Desk:",
            "",
            "Title: \(item.title)",
            "Kind: \(item.kind.displayName) (confidence \(Int((item.confidence * 100).rounded()))%)",
            "Reason: \(item.reason)",
            "Source: \(item.sourceLabel)",
            "",
            "Cited excerpt:",
            "> \(item.excerpt)",
        ]
        if let note = item.note, !note.isEmpty {
            lines.append("")
            lines.append("Operator note: \(note)")
        }
        return lines.joined(separator: "\n")
    }

    func runFollowUpScan(
        settings: AppSettings,
        thinkExecution: ThinkExecution,
        activityStore: ActivityStore?,
        isRecording: Bool,
        hasActivePipelineWork: Bool,
        isDictating: Bool,
        isCotyping: Bool,
        manual: Bool = false
    ) async {
        guard settings.reviewDeskEnabled, !isScanningFollowUps else { return }
        isScanningFollowUps = true
        defer { isScanningFollowUps = false }

        let now = Date()
        let docs = (try? store.listDocumentRecords(includeArchived: false)) ?? []
        var annsByDoc: [String: [ReviewAnnotation]] = [:]
        for doc in docs {
            annsByDoc[doc.document.id] = (try? store.annotations(
                documentID: doc.document.id,
                revisionHash: doc.currentRevision.revisionHash)) ?? []
        }

        var bursts: [CodingAgentBurst] = []
        if settings.codingAgentEvidenceEnabled, let activityStore {
            let weekAgo = now.addingTimeInterval(-7 * 86_400)
            bursts = activityStore.codingAgentBursts(in: DateInterval(start: weekAgo, end: now))
        }

        let input = ReviewFollowUpScanInput(
            documents: docs,
            annotationsByDocument: annsByDoc,
            agentSessions: bursts,
            agentNotes: [])
        let skipReason = ReviewDeskFollowUpScanner.shouldSkipModelPass(
            settings: settings,
            isRecording: isRecording,
            hasActivePipelineWork: hasActivePipelineWork,
            isDictating: isDictating,
            isCotyping: isCotyping)

        do {
            let summary = try await ReviewDeskFollowUpScanner.scan(
                input: input,
                store: store,
                scopedModelEvaluator: { context, documents, sessions in
                    await ReviewDeskFollowUpScanner.evaluateWithThinkModel(
                        context: context,
                        documents: documents,
                        sessions: sessions,
                        settings: settings,
                        thinkExecution: thinkExecution,
                        now: now)
                },
                modelSkipReason: skipReason,
                forceModelRescan: manual,
                now: now)
            reload()
            if !summary.report.added.isEmpty || summary.report.discarded > 0 {
                onLibraryChanged?()
            }
            if !summary.report.added.isEmpty {
                let count = summary.report.added.count
                lastActionNotice = count == 1
                    ? "Found 1 important follow-up."
                    : "Found \(count) follow-ups."
            } else if summary.report.resolved > 0 && summary.report.resolved == summary.report.discarded {
                lastActionNotice = "Follow-up scan complete — cleared resolved items."
            } else if summary.report.discarded > 0 {
                lastActionNotice = "Follow-up scan complete — updated top follow-up."
            } else {
                lastActionNotice = "Follow-up scan complete — no new items."
            }
        } catch {
            onError?("Follow-up scan failed: \(error.localizedDescription)")
        }
    }

    func scheduleIdleFollowUpScan(
        delaySeconds: TimeInterval = 30,
        action: @escaping @MainActor () async -> Void
    ) {
        idleScanTask?.cancel()
        idleScanTask = Task { [weak self] in
            let nanos = UInt64(max(1.0, delaySeconds) * 1_000_000_000)
            try? await Task.sleep(nanoseconds: nanos)
            guard !Task.isCancelled, self != nil else { return }
            await action()
        }
    }

    func runOvernightScanIfNeeded(
        dayKey: String,
        action: @escaping @MainActor () async -> Void
    ) async {
        guard lastOvernightScanDayKey != dayKey else { return }
        lastOvernightScanDayKey = dayKey
        await action()
    }
}
