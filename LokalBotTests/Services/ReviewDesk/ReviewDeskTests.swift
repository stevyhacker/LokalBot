import Foundation
import PDFKit
import XCTest
@testable import LokalBot

final class ReviewDeskTests: XCTestCase {
    private var root: URL!
    private var store: ReviewDeskStore!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("review-desk-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        store = ReviewDeskStore(root: root)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
        store = nil
        root = nil
    }

    private func makeFollowUp(
        sourceKind: ReviewFollowUpSourceKind,
        sourceID: String,
        sourceHash: String,
        sourceLabel: String,
        sourceDeepLink: String? = nil,
        kind: ReviewFollowUpKind,
        title: String,
        reason: String,
        excerpt: String,
        confidence: Double
    ) -> ReviewFollowUp {
        let now = Date()
        return ReviewFollowUp(
            id: UUID().uuidString.lowercased(),
            dedupKey: ReviewFollowUp.makeDedupKey(sourceID: sourceID, kind: kind, claim: title),
            sourceKind: sourceKind,
            sourceID: sourceID,
            sourceHash: sourceHash,
            sourceLabel: sourceLabel,
            sourceDeepLink: sourceDeepLink,
            kind: kind,
            title: title,
            reason: reason,
            excerpt: excerpt,
            confidence: confidence,
            status: .open,
            dismissedSourceHash: nil,
            handedOffTo: nil,
            handedOffAt: nil,
            note: nil,
            createdAt: now,
            updatedAt: now)
    }

    func testImmutableHashedRevisionsNeverReflowAnnotationsOntoNewHash() throws {
        let first = try store.upsertMarkdownDocument(
            title: "Onboarding plan",
            markdown: "# Onboarding plan\n\n## Goal\nCut onboarding to three steps.",
            kind: .plan,
            sourceKind: .meeting,
            sourceID: "meeting-1",
            sourceLabel: "Design review",
            preset: .a5)
        XCTAssertTrue(first.isNewDocument)
        XCTAssertTrue(first.isNewRevision)

        let ink = ReviewAnnotation(
            documentID: first.document.id,
            revisionHash: first.revision.revisionHash,
            pageIndex: 0,
            kind: .ink,
            rect: ReviewNormalizedRect(x: 0.2, y: 0.25, width: 0.3, height: 0.08),
            strokes: [
                ReviewInkStroke(
                    tool: .pen,
                    color: .crimson,
                    widthNormalized: 0.004,
                    points: [
                        ReviewNormalizedPoint(x: 0.2, y: 0.26),
                        ReviewNormalizedPoint(x: 0.48, y: 0.28),
                    ])
            ],
            excerpt: "Cut onboarding to three steps.",
            typedText: "Keep behind a feature flag.")
        _ = try store.upsertAnnotation(ink)

        let regenerated = try store.upsertMarkdownDocument(
            title: "Onboarding plan",
            markdown: "# Onboarding plan\n\n## Goal\nCut onboarding to three steps and add pilot telemetry.",
            kind: .plan,
            sourceKind: .meeting,
            sourceID: "meeting-1",
            sourceLabel: "Design review",
            preset: .a5)
        XCTAssertFalse(regenerated.isNewDocument)
        XCTAssertTrue(regenerated.isNewRevision)
        XCTAssertEqual(regenerated.document.id, first.document.id)
        XCTAssertNotEqual(regenerated.revision.revisionHash, first.revision.revisionHash)

        let revisions = try store.allRevisions(documentID: first.document.id)
        XCTAssertEqual(revisions.count, 2)
        XCTAssertEqual(try store.annotations(documentID: first.document.id, revisionHash: first.revision.revisionHash).count, 1)
        XCTAssertEqual(try store.annotations(documentID: first.document.id, revisionHash: regenerated.revision.revisionHash).count, 0)

        let wrongHash = ReviewAnnotation(
            documentID: first.document.id,
            revisionHash: "deadbeef0000111122223333444455556666777788889999aaaabbbbccccdddd",
            pageIndex: 0,
            kind: .typedNote,
            typedText: "Should never attach")
        XCTAssertThrowsError(try store.upsertAnnotation(wrongHash)) { error in
            guard case ReviewDeskStoreError.revisionNotFound = error else {
                XCTFail("Expected revisionNotFound, got \(error)")
                return
            }
        }
    }

    func testOnePagePlanBudgetWarnsOverOnePageAndTruncatesAtTwoPages() {
        let shortPlan = """
        # Plan: Small change

        ## Goal
        Keep it on a single page.

        ## Steps
        1. Add setting toggle.
        2. Run unit tests.
        """
        let shortLayout = ReviewDeskPaginator.paginateMarkdown(
            shortPlan,
            fallbackTitle: "Short",
            preset: .a5,
            enforcePlanBudget: true)
        XCTAssertEqual(shortLayout.pages.count, 1)
        XCTAssertFalse(shortLayout.overOnePageWarning)
        XCTAssertFalse(shortLayout.truncated)
        XCTAssertNil(shortLayout.remainderHash)

        let mediumParagraphs = (1...24).map { idx in
            "## Step \(idx)\nVerify migration boundary \(idx) with deterministic assertions across local SQLite records and sync payloads."
        }.joined(separator: "\n\n")
        let mediumLayout = ReviewDeskPaginator.paginateMarkdown(
            "# Plan: Medium\n\n\(mediumParagraphs)",
            fallbackTitle: "Medium",
            preset: .a5,
            enforcePlanBudget: true)
        XCTAssertTrue(mediumLayout.overOnePageWarning)
        XCTAssertLessThanOrEqual(mediumLayout.pages.count, 2)

        let hugeParagraphs = (1...90).map { idx in
            "## Section \(idx)\nLong detailed implementation step number \(idx) describing data retention, schema validation, rollback verification, and error handling across local storage."
        }.joined(separator: "\n\n")
        let longLayout = ReviewDeskPaginator.paginateMarkdown(
            "# Plan: Oversized\n\n\(hugeParagraphs)",
            fallbackTitle: "Oversized",
            preset: .a5,
            enforcePlanBudget: true)
        XCTAssertTrue(longLayout.overOnePageWarning)
        XCTAssertTrue(longLayout.truncated)
        XCTAssertEqual(longLayout.pages.count, 2)
        XCTAssertGreaterThan(longLayout.laidOutPageCount, 2)
        XCTAssertNotNil(longLayout.remainderHash)
        XCTAssertTrue(longLayout.pages[1].plainText.contains("truncated (remainder"))
    }

    func testPDFExportLayeredAndFlattenedAndManualAnnotatedImportMatchesHash() throws {
        let outcome = try store.upsertMarkdownDocument(
            title: "Pricing rollout",
            markdown: "# Pricing rollout\n\n## Goal\nKeep three tiers and 15% annual discount.\n\n## Steps\n1. Update legal copy.\n2. Publish new table.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/pricing.md",
            sourceLabel: "pricing.md",
            preset: .a5)

        let ink = ReviewAnnotation(
            documentID: outcome.document.id,
            revisionHash: outcome.revision.revisionHash,
            pageIndex: 0,
            kind: .ink,
            rect: ReviewNormalizedRect(x: 0.18, y: 0.22, width: 0.35, height: 0.06),
            strokes: [
                ReviewInkStroke(
                    tool: .pen,
                    color: .cobalt,
                    widthNormalized: 0.004,
                    points: [
                        ReviewNormalizedPoint(x: 0.18, y: 0.24),
                        ReviewNormalizedPoint(x: 0.50, y: 0.26),
                    ])
            ],
            typedText: "Double-check enterprise tier cap.")
        _ = try store.upsertAnnotation(ink)
        let saved = try store.annotations(documentID: outcome.document.id, revisionHash: outcome.revision.revisionHash)

        let flattenedData = try ReviewDeskPageRenderer.exportPDF(
            document: outcome.document,
            revision: outcome.revision,
            annotations: saved,
            preset: .a5,
            style: .screen,
            inkMode: .flattened)
        let flattenedDoc = try XCTUnwrap(PDFDocument(data: flattenedData))
        XCTAssertEqual(flattenedDoc.pageCount, outcome.revision.pages.count)
        let subject = flattenedDoc.documentAttributes?[PDFDocumentAttribute.subjectAttribute] as? String
        XCTAssertEqual(subject, "\(ReviewDeskPageRenderer.hashAttributePrefix)\(outcome.revision.revisionHash)")

        let exportFolder = root.appendingPathComponent("eink-export", isDirectory: true)
        let layeredURL = try ReviewDeskPageRenderer.exportPDFToFolder(
            document: outcome.document,
            revision: outcome.revision,
            annotations: saved,
            preset: .eink10,
            style: .einkPrint,
            inkMode: .layered,
            folderURL: exportFolder)
        XCTAssertTrue(FileManager.default.fileExists(atPath: layeredURL.path))
        XCTAssertTrue(layeredURL.lastPathComponent.contains(outcome.revision.shortHash))

        let known = try store.allRevisionsAcrossLibrary()
        let imported = try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: layeredURL,
            knownRevisions: known)
        XCTAssertEqual(imported.documentID, outcome.document.id)
        XCTAssertEqual(imported.revisionHash, outcome.revision.revisionHash)
        XCTAssertFalse(imported.importedAnnotations.isEmpty)
        XCTAssertTrue(imported.importedAnnotations.allSatisfy { $0.revisionHash == outcome.revision.revisionHash })

        let droppedPDFOutcome = try store.upsertPDFDocument(
            title: "Dropped PDF",
            pdfData: flattenedData,
            sourceID: layeredURL.path,
            sourceLabel: "dropped.pdf")
        XCTAssertEqual(droppedPDFOutcome.document.kind, .file)
        XCTAssertGreaterThan(droppedPDFOutcome.revision.pages.count, 0)

        let unmatchedURL = root.appendingPathComponent("stranger.pdf")
        let strangerPDF = PDFDocument()
        let blankPage = PDFPage()
        strangerPDF.insert(blankPage, at: 0)
        strangerPDF.write(to: unmatchedURL)
        XCTAssertThrowsError(
            try ReviewDeskPageRenderer.extractAnnotatedPDFImport(url: unmatchedURL, knownRevisions: known)
        ) { error in
            guard case ReviewPDFError.revisionHashNotMatched = error else {
                XCTFail("Expected revisionHashNotMatched, got \(error)")
                return
            }
        }
    }

    func testFeedbackBundleFormatsMarkdownAndRendersPNG() throws {
        let outcome = try store.upsertMarkdownDocument(
            title: "Sync architecture",
            markdown: "# Sync architecture\n\nVerify catch-up cursor moves only on done=true.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude-code:sync",
            sourceLabel: "Claude Code")
        let note = ReviewAnnotation(
            documentID: outcome.document.id,
            revisionHash: outcome.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            rect: ReviewNormalizedRect(x: 0.15, y: 0.2, width: 0.4, height: 0.05),
            excerpt: "Verify catch-up cursor moves only on done=true.",
            typedText: "Add a regression test for interrupted batches.",
            sourceDevice: "mac")
        _ = try store.upsertAnnotation(note)

        let bundle = try ReviewDeskFeedbackFormatter.buildFeedbackBundle(
            document: outcome.document,
            revision: outcome.revision,
            annotations: [note],
            outputDirectory: root.appendingPathComponent("feedback", isDirectory: true))
        XCTAssertTrue(bundle.markdown.contains("Sync architecture"))
        XCTAssertTrue(bundle.markdown.contains(outcome.revision.shortHash))
        XCTAssertTrue(bundle.markdown.contains("Add a regression test for interrupted batches."))
        XCTAssertEqual(bundle.pageImages.count, 1)
        XCTAssertEqual(Array(bundle.pageImages[0].pngData.prefix(4)), [0x89, 0x50, 0x4E, 0x47])
    }

    func testFollowUpScannerDeduplicatesRespectsDismissalCapsAtTenAndGuardsModelPass() async throws {
        let lightweightSettings = ModelStackPreset.lightweight.patch.applying(to: AppSettings())
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.shouldSkipModelPass(
                settings: lightweightSettings,
                isRecording: false,
                hasActivePipelineWork: false,
                isDictating: false,
                isCotyping: false),
            "lightweight_preset")

        let balancedSettings = ModelStackPreset.recommended.patch.applying(to: AppSettings())
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.shouldSkipModelPass(
                settings: balancedSettings,
                isRecording: true,
                hasActivePipelineWork: false,
                isDictating: false,
                isCotyping: false),
            "recording")
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.shouldSkipModelPass(
                settings: balancedSettings,
                isRecording: false,
                hasActivePipelineWork: true,
                isDictating: false,
                isCotyping: false),
            "transcribing_or_processing")
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.shouldSkipModelPass(
                settings: balancedSettings,
                isRecording: false,
                hasActivePipelineWork: false,
                isDictating: true,
                isCotyping: false),
            "dictating")
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.shouldSkipModelPass(
                settings: balancedSettings,
                isRecording: false,
                hasActivePipelineWork: false,
                isDictating: false,
                isCotyping: true),
            "cotyping")

        let docOutcome = try store.upsertMarkdownDocument(
            title: "Migration checklist",
            markdown: """
            # Migration checklist

            - [ ] Backfill revision hashes
            - [ ] Verify rollback test fails without fix
            TODO: verify export folder permissions
            FIXME: handle empty PDF pages
            """,
            kind: .result,
            sourceKind: .agentResult,
            sourceID: "codex:mig",
            sourceLabel: "Codex")
        let record = try XCTUnwrap(try store.documentRecord(id: docOutcome.document.id))
        let input = ReviewFollowUpScanInput(
            documents: [record],
            annotationsByDocument: [:],
            agentSessions: [],
            agentNotes: [])

        var modelCalls = 0
        let firstScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: { _ in
                modelCalls += 1
                return []
            },
            modelSkipReason: "recording")
        XCTAssertEqual(modelCalls, 0)
        XCTAssertFalse(firstScan.usedModelPass)
        XCTAssertGreaterThanOrEqual(firstScan.report.added.count, 2)

        let secondScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: nil,
            modelSkipReason: "recording")
        XCTAssertEqual(secondScan.report.added.count, 0)

        let firstFollowUp = try XCTUnwrap(try store.listFollowUps().first)
        _ = try store.updateFollowUp(id: firstFollowUp.id, status: .dismissed)
        let afterDismiss = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: nil,
            modelSkipReason: "recording")
        XCTAssertEqual(afterDismiss.report.added.count, 0)
        XCTAssertEqual(try store.followUp(id: firstFollowUp.id)?.status, .dismissed)

        let floodCandidates = (0..<15).map { idx in
            makeFollowUp(
                sourceKind: .session,
                sourceID: "flood-\(idx)",
                sourceHash: "hash-\(idx)",
                sourceLabel: "Session \(idx)",
                kind: .unfinished,
                title: "Failing test \(idx)",
                reason: "Test suite reported failure \(idx).",
                excerpt: "testCase\(idx) failed",
                confidence: idx == 0 ? 0.5 : 0.88)
        }
        let floodReport = try store.upsertFollowUps(
            floodCandidates,
            maxNewPerScan: ReviewFollowUp.maxNewItemsPerScan)
        XCTAssertEqual(floodReport.skippedLowConfidence, 1)
        XCTAssertEqual(floodReport.added.count, ReviewFollowUp.maxNewItemsPerScan)
        XCTAssertEqual(floodReport.cappedCount, 4)
    }

    func testPaginatorPreservesSourceOffsetsThroughMarkdownCleanupAndWrapping() throws {
        let headingMD = "# Ship"
        let headingLayout = ReviewDeskPaginator.paginateMarkdown(headingMD, fallbackTitle: "Ship", preset: .a5)
        let headingLine = try XCTUnwrap(headingLayout.pages.first?.lines.first)
        XCTAssertEqual(headingLine.text, "Ship")
        XCTAssertEqual(headingLine.startOffset, 2)
        XCTAssertEqual(headingLine.endOffset, 6)
        let headingSlice = String(Array(headingMD)[headingLine.startOffset..<headingLine.endOffset])
        XCTAssertEqual(headingSlice, "Ship")

        let inlineMD = "Check **bold** and [docs](https://example.com) now."
        let inlineLayout = ReviewDeskPaginator.paginateMarkdown(inlineMD, fallbackTitle: "Inline", preset: .a5)
        let inlineLine = try XCTUnwrap(inlineLayout.pages.first?.lines.first)
        XCTAssertEqual(inlineLine.text, "Check bold and docs now.")
        XCTAssertEqual(inlineLine.startOffset, 0)
        XCTAssertEqual(inlineLine.endOffset, inlineMD.count)
    }

    func testAnnotationConflictRejectionAtomicBatchAndFollowUpEvidenceRefresh() throws {
        let first = try store.upsertMarkdownDocument(
            title: "Plan A",
            markdown: "# Plan A\n\nRevision one.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/plan-a.md",
            sourceLabel: "plan-a.md")
        let second = try store.upsertMarkdownDocument(
            title: "Plan A",
            markdown: "# Plan A\n\nRevision two.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/plan-a.md",
            sourceLabel: "plan-a.md")

        let annA = ReviewAnnotation(
            id: "shared-ann-id",
            documentID: first.document.id,
            revisionHash: first.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            typedText: "Original on rev A")
        _ = try store.upsertAnnotation(annA)

        var updatedA = annA
        updatedA.typedText = "Edited on rev A"
        _ = try store.upsertAnnotation(updatedA)
        XCTAssertEqual(
            try store.annotations(documentID: first.document.id, revisionHash: first.revision.revisionHash).first?.typedText,
            "Edited on rev A")

        let conflictingB = ReviewAnnotation(
            id: "shared-ann-id",
            documentID: second.document.id,
            revisionHash: second.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            typedText: "Should conflict")
        XCTAssertThrowsError(try store.upsertAnnotation(conflictingB)) { error in
            guard case ReviewDeskStoreError.annotationConflict = error else {
                XCTFail("Expected annotationConflict, got \(error)")
                return
            }
        }
        XCTAssertEqual(
            try store.annotations(documentID: first.document.id, revisionHash: first.revision.revisionHash).first?.typedText,
            "Edited on rev A")

        let validBatchItem = ReviewAnnotation(
            id: "batch-item-1",
            documentID: second.document.id,
            revisionHash: second.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            typedText: "First batch item")
        XCTAssertThrowsError(try store.upsertAnnotationsBatch([validBatchItem, conflictingB]))
        XCTAssertTrue(try store.annotations(documentID: second.document.id, revisionHash: second.revision.revisionHash).isEmpty)

        let initialFU = makeFollowUp(
            sourceKind: .plan,
            sourceID: first.document.id,
            sourceHash: "hash-v1",
            sourceLabel: "Plan A",
            sourceDeepLink: "lokalbot://review-desk/\(first.document.id)?rev=hash-v1",
            kind: .missed,
            title: "Verify rollback script",
            reason: "Old reason from revision 1",
            excerpt: "A very long original excerpt from revision one that should be replaced on reopen.",
            confidence: 0.85)
        let added = try store.upsertFollowUps([initialFU])
        let storedID = try XCTUnwrap(added.added.first?.id)
        _ = try store.updateFollowUp(id: storedID, status: .dismissed, note: .some("Keep my note"))

        let reopenedCandidate = makeFollowUp(
            sourceKind: .plan,
            sourceID: first.document.id,
            sourceHash: "hash-v2",
            sourceLabel: "Plan A",
            sourceDeepLink: "lokalbot://review-desk/\(first.document.id)?rev=hash-v2",
            kind: .missed,
            title: "Verify rollback script",
            reason: "New reason from revision 2",
            excerpt: "Short rev2 excerpt",
            confidence: 0.88)
        _ = try store.upsertFollowUps([reopenedCandidate])
        let refreshed = try XCTUnwrap(try store.followUp(id: storedID))
        XCTAssertEqual(refreshed.status, .open)
        XCTAssertEqual(refreshed.sourceHash, "hash-v2")
        XCTAssertEqual(refreshed.sourceDeepLink, "lokalbot://review-desk/\(first.document.id)?rev=hash-v2")
        XCTAssertEqual(refreshed.reason, "New reason from revision 2")
        XCTAssertEqual(refreshed.excerpt, "Short rev2 excerpt")
        XCTAssertEqual(refreshed.note, "Keep my note")

        let clearedLinkCandidate = makeFollowUp(
            sourceKind: .plan,
            sourceID: first.document.id,
            sourceHash: "hash-v3",
            sourceLabel: "Plan A",
            sourceDeepLink: nil,
            kind: .missed,
            title: "Verify rollback script",
            reason: "Revision 3 reason",
            excerpt: "Short rev3 excerpt",
            confidence: 0.89)
        _ = try store.upsertFollowUps([clearedLinkCandidate])
        let refreshedV3 = try XCTUnwrap(try store.followUp(id: storedID))
        XCTAssertNil(refreshedV3.sourceDeepLink)
    }

    func testPDFExportIncludesTypedNoteLegendDisambiguatesIdenticalDocsAndPreservesAnnotatedLayout() throws {
        let sharedMD = "# Shared Plan\n\nConfirm the rollback plan before rollout."
        let docA = try store.upsertMarkdownDocument(
            title: "Shared Plan",
            markdown: sharedMD,
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/shared-a.md",
            sourceLabel: "shared-a.md",
            preset: .a5)
        let docB = try store.upsertMarkdownDocument(
            title: "Shared Plan",
            markdown: sharedMD,
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/shared-b.md",
            sourceLabel: "shared-b.md",
            preset: .a5)
        XCTAssertEqual(docA.revision.revisionHash, docB.revision.revisionHash)

        let uniqueNoteText = "Ask Maya for the rollback owner"
        let typedNote = ReviewAnnotation(
            documentID: docB.document.id,
            revisionHash: docB.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            rect: ReviewNormalizedRect(x: 0.80, y: 0.20, width: 0.05, height: 0.04),
            typedText: uniqueNoteText)
        _ = try store.upsertAnnotation(typedNote)

        let flattened = try ReviewDeskPageRenderer.exportPDF(
            document: docB.document,
            revision: docB.revision,
            annotations: [typedNote],
            preset: .eink10,
            style: .screen,
            inkMode: .flattened)
        let flattenedPDF = try XCTUnwrap(PDFDocument(data: flattened))
        XCTAssertEqual(flattenedPDF.pageCount, 2)
        let page0Text = flattenedPDF.page(at: 0)?.string ?? ""
        let appendixText = flattenedPDF.page(at: 1)?.string ?? ""
        XCTAssertTrue(page0Text.contains("Confirm the rollback plan before rollout."), page0Text)
        XCTAssertFalse(page0Text.contains(uniqueNoteText), page0Text)
        XCTAssertTrue(appendixText.contains("Review Notes"), appendixText)
        XCTAssertTrue(appendixText.contains(uniqueNoteText), appendixText)
        let box = try XCTUnwrap(flattenedPDF.page(at: 0)?.bounds(for: .mediaBox))
        XCTAssertEqual(Double(box.width), ReviewPagePreset.a5.widthPoints, accuracy: 1.0)

        let layeredURL = root.appendingPathComponent("doc-b-layered.pdf")
        let layeredData = try ReviewDeskPageRenderer.exportPDF(
            document: docB.document,
            revision: docB.revision,
            annotations: [typedNote],
            preset: .a5,
            style: .screen,
            inkMode: .layered)
        try layeredData.write(to: layeredURL)
        let imported = try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: layeredURL,
            knownRevisions: [(docA.document, docA.revision), (docB.document, docB.revision)])
        XCTAssertEqual(imported.documentID, docB.document.id)
        XCTAssertEqual(imported.revisionHash, docB.revision.revisionHash)
    }

    func testReflowedPDFExportIsRejectedOnImportAndLongNotesPaginateToContinuationPages() throws {
        let doc = try store.upsertMarkdownDocument(
            title: "Reflow Check",
            markdown: "# Reflow Check\n\nParagraph content for export testing.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/reflow.md",
            sourceLabel: "reflow.md",
            preset: .a5)

        let exportDir = root.appendingPathComponent("exports", isDirectory: true)
        let reflowedURL = try ReviewDeskPageRenderer.exportPDFToFolder(
            document: doc.document,
            revision: doc.revision,
            annotations: [],
            preset: .eink10,
            style: .einkPrint,
            inkMode: .flattened,
            folderURL: exportDir)
        XCTAssertTrue(
            reflowedURL.lastPathComponent.hasSuffix("-eink10-\(doc.revision.shortHash)-reflowed.pdf"),
            reflowedURL.lastPathComponent)

        let docV2 = try store.upsertMarkdownDocument(
            title: "Reflow Check",
            markdown: "# Reflow Check\n\nUpdated paragraph content for revision two.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/reflow.md",
            sourceLabel: "reflow.md",
            preset: .a5)
        let reflowedV2URL = try ReviewDeskPageRenderer.exportPDFToFolder(
            document: docV2.document,
            revision: docV2.revision,
            annotations: [],
            preset: .eink10,
            style: .einkPrint,
            inkMode: .flattened,
            folderURL: exportDir)
        XCTAssertNotEqual(reflowedURL.lastPathComponent, reflowedV2URL.lastPathComponent)
        XCTAssertTrue(FileManager.default.fileExists(atPath: reflowedURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: reflowedV2URL.path))

        let reflowedPDF = try XCTUnwrap(PDFDocument(url: reflowedURL))
        let reflowedText = reflowedPDF.page(at: 0)?.string ?? ""
        XCTAssertTrue(reflowedText.contains("reflowed"), reflowedText)
        XCTAssertFalse(reflowedText.contains(doc.revision.shortHash), reflowedText)

        XCTAssertThrowsError(try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: reflowedURL,
            knownRevisions: [(doc.document, doc.revision)]))

        let renamedReflowedURL = exportDir.appendingPathComponent("Reflow-Check-\(doc.revision.shortHash).pdf")
        try FileManager.default.copyItem(at: reflowedURL, to: renamedReflowedURL)
        XCTAssertThrowsError(try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: renamedReflowedURL,
            knownRevisions: [(doc.document, doc.revision)]))

        let manyNotes = (1...45).map { idx in
            ReviewAnnotation(
                documentID: doc.document.id,
                revisionHash: doc.revision.revisionHash,
                pageIndex: 0,
                kind: .typedNote,
                rect: ReviewNormalizedRect(x: 0.80, y: 0.10, width: 0.04, height: 0.03),
                typedText: "Overflow note #\(idx) with extra detail to wrap onto appendix pages.")
        }
        let multiData = try ReviewDeskPageRenderer.exportPDF(
            document: doc.document,
            revision: doc.revision,
            annotations: manyNotes,
            preset: .a5,
            style: .einkPrint,
            inkMode: .flattened)
        let multiPDF = try XCTUnwrap(PDFDocument(data: multiData))
        XCTAssertGreaterThanOrEqual(multiPDF.pageCount, 3)
        let appendixAllText = (1..<multiPDF.pageCount)
            .compactMap { multiPDF.page(at: $0)?.string }
            .joined(separator: "\n")
        XCTAssertTrue(appendixAllText.contains("Overflow note #1"))
        XCTAssertTrue(appendixAllText.contains("Overflow note #45"))
    }

    func testFrontMatterProducesDistinctRevisionHashWithMatchingSourceOffsets() throws {
        let plain = "# Ship\n\nBody paragraph."
        let withFrontMatter = "---\ntitle: Ship Plan\n---\n\n# Ship\n\nBody paragraph."
        let plainPaginated = ReviewDeskPaginator.paginateMarkdown(plain, preset: .a5)
        let fmPaginated = ReviewDeskPaginator.paginateMarkdown(withFrontMatter, preset: .a5)
        XCTAssertNotEqual(plainPaginated.revisionHash, fmPaginated.revisionHash)

        let headingLine = try XCTUnwrap(fmPaginated.pages.first?.lines.first { $0.text == "Ship" })
        let startIdx = withFrontMatter.index(withFrontMatter.startIndex, offsetBy: headingLine.startOffset)
        let endIdx = withFrontMatter.index(withFrontMatter.startIndex, offsetBy: headingLine.endOffset)
        XCTAssertEqual(String(withFrontMatter[startIdx..<endIdx]), "Ship")
    }

    @MainActor
    func testAppendixPageMarkupIsNeverSilentlyDroppedOrReplacedByPlaceholderOnImport() throws {
        let doc = try store.upsertMarkdownDocument(
            title: "Appendix Import Check",
            markdown: "# Appendix Import Check\n\nMain body line.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/appendix-import.md",
            sourceLabel: "appendix-import.md",
            preset: .a5)
        let note = ReviewAnnotation(
            documentID: doc.document.id,
            revisionHash: doc.revision.revisionHash,
            pageIndex: 0,
            kind: .typedNote,
            rect: ReviewNormalizedRect(x: 0.75, y: 0.20, width: 0.05, height: 0.04),
            typedText: "Check retry handling")
        let flattenedData = try ReviewDeskPageRenderer.exportPDF(
            document: doc.document,
            revision: doc.revision,
            annotations: [note],
            preset: .a5,
            style: .screen,
            inkMode: .flattened)
        let known = try store.allRevisionsAcrossLibrary()

        let untouchedURL = root.appendingPathComponent("flattened-with-appendix.pdf")
        try flattenedData.write(to: untouchedURL)
        XCTAssertThrowsError(try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: untouchedURL,
            knownRevisions: known)
        ) { error in
            XCTAssertEqual(error as? ReviewPDFError, .unmappedAppendixPages(skippedPages: 1))
        }

        let appendixOnlyPDF = try XCTUnwrap(PDFDocument(data: flattenedData))
        let appendixPage = try XCTUnwrap(appendixOnlyPDF.page(at: 1))
        let appendixNote = PDFAnnotation(bounds: CGRect(x: 40, y: 200, width: 140, height: 30), forType: .freeText, withProperties: nil)
        appendixNote.contents = "Comment written on notes page"
        appendixPage.addAnnotation(appendixNote)
        let appendixOnlyURL = root.appendingPathComponent("appendix-only-markup.pdf")
        XCTAssertTrue(appendixOnlyPDF.write(to: appendixOnlyURL))
        XCTAssertThrowsError(try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: appendixOnlyURL,
            knownRevisions: known)
        ) { error in
            XCTAssertEqual(
                error as? ReviewPDFError,
                .unmappedAppendixMarkup(skippedPages: 1, skippedAnnotations: 1))
        }

        let mixedPDF = try XCTUnwrap(PDFDocument(data: flattenedData))
        let bodyPage = try XCTUnwrap(mixedPDF.page(at: 0))
        let bodyNote = PDFAnnotation(bounds: CGRect(x: 40, y: 250, width: 140, height: 30), forType: .freeText, withProperties: nil)
        bodyNote.contents = "Comment on main page"
        bodyPage.addAnnotation(bodyNote)
        let mixedAppendixPage = try XCTUnwrap(mixedPDF.page(at: 1))
        let mixedAppendixNote = PDFAnnotation(bounds: CGRect(x: 40, y: 200, width: 140, height: 30), forType: .freeText, withProperties: nil)
        mixedAppendixNote.contents = "Comment on appendix page"
        mixedAppendixPage.addAnnotation(mixedAppendixNote)
        let mixedURL = root.appendingPathComponent("mixed-body-and-appendix.pdf")
        XCTAssertTrue(mixedPDF.write(to: mixedURL))

        let extracted = try ReviewDeskPageRenderer.extractAnnotatedPDFImport(
            url: mixedURL,
            knownRevisions: known)
        XCTAssertEqual(extracted.importedAnnotations.count, 1)
        XCTAssertEqual(extracted.skippedPageCount, 1)
        XCTAssertEqual(extracted.skippedAnnotationCount, 1)
        XCTAssertFalse(extracted.usedPlaceholder)

        var controllerErrors: [String] = []
        let controller = ReviewDeskController(store: store)
        controller.onError = { controllerErrors.append($0) }
        controller.importAnnotatedPDF(url: appendixOnlyURL)
        XCTAssertEqual(controllerErrors.count, 1)
        XCTAssertTrue(try store.annotations(documentID: doc.document.id, revisionHash: doc.revision.revisionHash).isEmpty)

        controllerErrors.removeAll()
        controller.importAnnotatedPDF(url: mixedURL)
        XCTAssertEqual(controllerErrors.count, 1)
        XCTAssertTrue(controllerErrors[0].contains("skipped 1 annotation(s) on 1 appendix"))
        XCTAssertNil(controller.lastActionNotice)
        let savedAfterMixed = try store.annotations(documentID: doc.document.id, revisionHash: doc.revision.revisionHash)
        XCTAssertEqual(savedAfterMixed.count, 1)
        XCTAssertEqual(savedAfterMixed[0].typedText, "Comment on main page")
    }
}
