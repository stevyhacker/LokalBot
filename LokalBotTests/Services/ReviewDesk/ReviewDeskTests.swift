import Foundation
import PDFKit
import SQLite3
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
        XCTAssertEqual(firstScan.report.added.count, 1)
        XCTAssertEqual(firstScan.report.cappedCount, 3)

        let secondScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: nil,
            modelSkipReason: "recording")
        XCTAssertEqual(secondScan.report.added.count, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let firstFollowUp = try XCTUnwrap(try store.listFollowUps(status: .open).first)
        _ = try store.updateFollowUp(id: firstFollowUp.id, status: .dismissed)
        let afterDismiss = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: nil,
            modelSkipReason: "recording")
        XCTAssertEqual(afterDismiss.report.skippedDismissed, 1)
        XCTAssertEqual(try store.followUp(id: firstFollowUp.id)?.status, .dismissed)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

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
                confidence: idx == 0 ? 0.72 : (idx == 7 ? 0.96 : 0.89))
        }
        let floodReport = try store.upsertFollowUps(
            floodCandidates,
            maxNewPerScan: ReviewFollowUp.maxNewItemsPerScan)
        XCTAssertEqual(floodReport.skippedLowConfidence, 1)
        XCTAssertEqual(floodReport.added.count, ReviewFollowUp.maxNewItemsPerScan)
        XCTAssertEqual(floodReport.added.first?.title, "Failing test 7")
        XCTAssertEqual(floodReport.cappedCount, 13)
        XCTAssertEqual(floodReport.discarded, 1)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)
    }

    func testSingleMostImportantFollowUpReplacesLowerPriorityAndProtectsUserNotes() throws {
        let lower = makeFollowUp(
            sourceKind: .session,
            sourceID: "codex:sess-a",
            sourceHash: "h1",
            sourceLabel: "Codex · Migration",
            kind: .missed,
            title: "Run smoke check on staging",
            reason: "Smoke check was skipped.",
            excerpt: "skipped smoke check",
            confidence: 0.86)
        let firstReport = try store.upsertFollowUps([lower])
        XCTAssertEqual(firstReport.added.count, 1)

        let highest = makeFollowUp(
            sourceKind: .plan,
            sourceID: "doc-plan-1",
            sourceHash: "h2",
            sourceLabel: "Release plan",
            kind: .contradiction,
            title: "Revert broken database migration before tagging",
            reason: "Result dropped foreign key enforcement required by the plan.",
            excerpt: "PRAGMA foreign_keys = OFF",
            confidence: 0.94)
        let middle = makeFollowUp(
            sourceKind: .session,
            sourceID: "codex:sess-b",
            sourceHash: "h3",
            sourceLabel: "Codex · Cleanup",
            kind: .unfinished,
            title: "Fix broken CLI exit code on timeout",
            reason: "Timeout returns 0 instead of 2.",
            excerpt: "exit(0) on timeout",
            confidence: 0.89)
        let replaceReport = try store.upsertFollowUps([middle, highest])
        XCTAssertEqual(replaceReport.added.map(\.title), [highest.title])
        XCTAssertEqual(replaceReport.discarded, 1)
        XCTAssertEqual(replaceReport.cappedCount, 1)
        let openAfterReplace = try store.listFollowUps(status: .open)
        XCTAssertEqual(openAfterReplace.count, 1)
        XCTAssertEqual(openAfterReplace.first?.title, highest.title)

        let weaker = makeFollowUp(
            sourceKind: .session,
            sourceID: "codex:sess-c",
            sourceHash: "h4",
            sourceLabel: "Codex · Docs",
            kind: .unfinished,
            title: "Update changelog date header",
            reason: "Date is yesterday.",
            excerpt: "2026-12-03",
            confidence: 0.87)
        let ignoreWeaker = try store.upsertFollowUps([weaker])
        XCTAssertTrue(ignoreWeaker.added.isEmpty)
        XCTAssertEqual(ignoreWeaker.discarded, 0)
        XCTAssertEqual(ignoreWeaker.cappedCount, 1)
        XCTAssertEqual(try store.listFollowUps(status: .open).map(\.title), [highest.title])

        let currentID = try XCTUnwrap(openAfterReplace.first?.id)
        _ = try store.updateFollowUp(id: currentID, note: .some("Check this myself tonight"))
        let urgent = makeFollowUp(
            sourceKind: .plan,
            sourceID: "doc-plan-2",
            sourceHash: "h5",
            sourceLabel: "Hotfix plan",
            kind: .contradiction,
            title: "Restore missing auth middleware",
            reason: "Auth check removed in final diff.",
            excerpt: "removed requireAuth",
            confidence: 0.99)
        let protectedReport = try store.upsertFollowUps([urgent])
        XCTAssertTrue(protectedReport.added.isEmpty)
        XCTAssertEqual(protectedReport.discarded, 0)
        XCTAssertEqual(protectedReport.cappedCount, 1)
        let stillOpen = try store.listFollowUps(status: .open)
        XCTAssertEqual(stillOpen.count, 1)
        XCTAssertEqual(stillOpen.first?.id, currentID)
    }

    func testPreparedAgentSessionsMergeBurstsSortNewestFirstExcludeOldAndUnsettled() {
        let now = Date(timeIntervalSince1970: 1_796_400_000)
        func burst(
            agent: CodingAgentKind = .t3Code,
            sessionID: String,
            title: String,
            startOffset: TimeInterval,
            endOffset: TimeInterval,
            prompts: [String] = ["Ship 0.14.1"],
            finalReply: String? = nil,
            actions: [CodingAgentAction] = []
        ) -> CodingAgentBurst {
            CodingAgentBurst(
                agent: agent,
                sessionID: sessionID,
                title: title,
                project: "LokalBot",
                branch: "master",
                start: now.addingTimeInterval(startOffset),
                end: now.addingTimeInterval(endOffset),
                activeDuration: max(60, endOffset - startOffset),
                prompts: prompts,
                promptCount: prompts.count,
                finalReply: finalReply,
                changedFiles: ["LokalBot/AppState.swift"],
                changedFileCount: 1,
                actions: actions,
                pullRequests: [],
                toolCallCount: 3)
        }

        let staleOld = burst(
            sessionID: "stale-week-old",
            title: "Old release",
            startOffset: -6 * 86_400,
            endOffset: -6 * 86_400 + 600,
            finalReply: "Waiting on CI")
        let inProgress = burst(
            sessionID: "active-now",
            title: "Active work",
            startOffset: -600,
            endOffset: -120,
            finalReply: "Running build")
        let scheduled = burst(
            sessionID: "cron-run",
            title: "Scheduled check",
            startOffset: -3_600,
            endOffset: -3_000,
            prompts: ["Scheduled automation: check status"],
            finalReply: "Done")
        let part1 = burst(
            sessionID: "release-thread",
            title: "Publish release",
            startOffset: -10_800,
            endOffset: -10_200,
            prompts: ["Open release PR"],
            finalReply: "Holding merge until CI passes")
        let part2 = burst(
            sessionID: "release-thread",
            title: "Publish release",
            startOffset: -7_200,
            endOffset: -6_600,
            prompts: ["Merge and tag"],
            finalReply: "Merged PR #627 and tagged v0.14.1",
            actions: [.mergedPullRequest(number: 627), .release(tag: "v0.14.1")])
        let newest = burst(
            agent: .claudeCode,
            sessionID: "newest-thread",
            title: "Fix search 503",
            startOffset: -3_600,
            endOffset: -1_800,
            prompts: ["Fix HTTP 503"],
            finalReply: "All endpoints still return HTTP 503")

        let prepared = ReviewDeskFollowUpScanner.prepareAgentSessions(
            [staleOld, part1, part2, inProgress, scheduled, newest],
            now: now)
        XCTAssertEqual(prepared.map(\.sourceID), ["claude-code:newest-thread", "t3-code:release-thread"])
        XCTAssertEqual(prepared[1].merged.finalReply, "Merged PR #627 and tagged v0.14.1")
        XCTAssertTrue(prepared[1].merged.actions.contains(.mergedPullRequest(number: 627)))
        XCTAssertTrue(prepared[1].merged.actions.contains(.release(tag: "v0.14.1")))

        let withoutEarlierBurst = ReviewDeskFollowUpScanner.prepareAgentSessions([part2], now: now)
        XCTAssertEqual(withoutEarlierBurst.first?.sourceID, prepared[1].sourceID)
        XCTAssertEqual(
            ReviewDeskFollowUpScanner.sessionSourceHash(for: part2),
            ReviewDeskFollowUpScanner.sessionSourceHash(for: CodingAgentBurst(
                agent: part2.agent,
                sessionID: part2.sessionID,
                title: part2.title,
                project: part2.project,
                branch: part2.branch,
                start: part2.start.addingTimeInterval(-3_600),
                end: part2.end,
                activeDuration: part2.activeDuration,
                prompts: part2.prompts,
                promptCount: part2.promptCount,
                finalReply: part2.finalReply,
                changedFiles: part2.changedFiles,
                changedFileCount: part2.changedFileCount,
                actions: part2.actions,
                pullRequests: part2.pullRequests,
                toolCallCount: part2.toolCallCount)))
    }

    func testRewordedSessionDuplicatesDismissalSuppressionSkipUnchangedAndResolveOnChange() async throws {
        let now = Date(timeIntervalSince1970: 1_796_400_000)
        let sessionBurst = CodingAgentBurst(
            agent: .t3Code,
            sessionID: "cf-search-503",
            title: "Enable Cloudflare Search for Agents",
            project: "dotenv",
            branch: "main",
            start: now.addingTimeInterval(-3_600),
            end: now.addingTimeInterval(-1_800),
            activeDuration: 1_800,
            prompts: ["Enable search endpoints"],
            promptCount: 1,
            finalReply: "All 5 /.well-known/search endpoints still return HTTP 503.",
            changedFiles: ["worker.ts"],
            changedFileCount: 1,
            actions: [],
            pullRequests: [],
            toolCallCount: 4)
        let input = ReviewFollowUpScanInput(
            documents: [],
            annotationsByDocument: [:],
            agentSessions: [sessionBurst],
            agentNotes: [])

        let modelJSON1 = """
        {"followUps":[{"sourceID":"t3-code:cf-search-503","sourceKind":"session","kind":"unfinished","title":"Fix HTTP 503 on all 5 /.well-known/search endpoints","reason":"Public search endpoints fail with 503.","excerpt":"all 5 /.well-known/search endpoints still return HTTP 503","confidence":0.92}]}
        """
        var modelCalls = 0
        let first = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: { _ in
                modelCalls += 1
                return ReviewDeskFollowUpScanner.parseModelResponseResult(modelJSON1, input: input, now: now)
            },
            now: now)
        XCTAssertEqual(modelCalls, 1)
        XCTAssertEqual(first.report.added.count, 1)

        let autoRescan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: { _ in
                modelCalls += 1
                return []
            },
            forceModelRescan: false,
            now: now.addingTimeInterval(60))
        XCTAssertEqual(modelCalls, 1)
        XCTAssertEqual(autoRescan.modelSkipReason, "no_changed_sources")
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let modelJSONReworded = """
        {"followUps":[{"sourceID":"t3-code:cf-search-503","sourceKind":"session","kind":"missed","title":"Fix 503s on all 5 /.well-known/search endpoints","reason":"Endpoints still returning 503.","excerpt":"all 5 /.well-known/search endpoints still return HTTP 503","confidence":0.90}]}
        """
        let forcedRescan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: { _ in
                modelCalls += 1
                return ReviewDeskFollowUpScanner.parseModelResponseResult(modelJSONReworded, input: input, now: now)
            },
            forceModelRescan: true,
            now: now.addingTimeInterval(120))
        XCTAssertEqual(modelCalls, 2)
        XCTAssertTrue(forcedRescan.report.added.isEmpty)
        XCTAssertEqual(forcedRescan.report.merged, 1)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let openItem = try XCTUnwrap(try store.listFollowUps(status: .open).first)
        _ = try store.updateFollowUp(id: openItem.id, status: .dismissed)

        let afterDismissForced = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            modelEvaluator: { _ in
                modelCalls += 1
                return ReviewDeskFollowUpScanner.parseModelResponseResult(modelJSONReworded, input: input, now: now)
            },
            forceModelRescan: true,
            now: now.addingTimeInterval(180))
        XCTAssertEqual(modelCalls, 2)
        XCTAssertEqual(afterDismissForced.modelSkipReason, "no_changed_sources")
        XCTAssertTrue(try store.listFollowUps(status: .open).isEmpty)

        let rewordedCandidate = try XCTUnwrap(
            ReviewDeskFollowUpScanner.parseModelResponse(modelJSONReworded, input: input, now: now).first)
        let directReinsert = try store.upsertFollowUps([rewordedCandidate], now: now)
        XCTAssertEqual(directReinsert.skippedDismissed, 1)
        XCTAssertTrue(directReinsert.added.isEmpty)

        let secondSessionV1 = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "pr-retarget",
            title: "Retarget PR 618",
            project: "LokalBot",
            branch: "master",
            start: now.addingTimeInterval(-3_000),
            end: now.addingTimeInterval(-2_000),
            activeDuration: 1_000,
            prompts: ["Retarget PR 618"],
            promptCount: 1,
            finalReply: "Blocked until PR 617 merges.",
            changedFiles: [],
            changedFileCount: 0,
            actions: [],
            pullRequests: [],
            toolCallCount: 2)
        let inputV1 = ReviewFollowUpScanInput(documents: [], annotationsByDocument: [:], agentSessions: [secondSessionV1], agentNotes: [])
        let openJSON = """
        {"followUps":[{"sourceID":"claude-code:pr-retarget","sourceKind":"session","kind":"unfinished","title":"Retarget PR 618 to master","reason":"Still targets 617 branch.","excerpt":"Blocked until PR 617 merges.","confidence":0.91}]}
        """
        _ = try await ReviewDeskFollowUpScanner.scan(
            input: inputV1,
            store: store,
            modelEvaluator: { _ in ReviewDeskFollowUpScanner.parseModelResponseResult(openJSON, input: inputV1, now: now) },
            now: now)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        var secondSessionV2 = secondSessionV1
        secondSessionV2.end = now.addingTimeInterval(-1_200)
        secondSessionV2.finalReply = "Merged PR 617 and retargeted PR 618 to master."
        secondSessionV2.actions = [.mergedPullRequest(number: 617)]
        let inputV2 = ReviewFollowUpScanInput(documents: [], annotationsByDocument: [:], agentSessions: [secondSessionV2], agentNotes: [])

        let failedModelScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, _, _ in nil },
            now: now)
        XCTAssertEqual(failedModelScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let filteredLowConfidenceScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"claude-code:pr-retarget","sourceKind":"session","kind":"unfinished","title":"Low confidence item","reason":"Below threshold","excerpt":"Merged PR 617","confidence":0.72}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(
                    raw,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(filteredLowConfidenceScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let filteredUnknownSourceScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"t3-code:not-in-prompt","sourceKind":"session","kind":"unfinished","title":"Unknown source","reason":"Hallucinated","excerpt":"x","confidence":0.95}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(
                    raw,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(filteredUnknownSourceScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let filteredLowConfidenceWithResolutionScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"claude-code:pr-retarget","sourceKind":"session","kind":"unfinished","title":"Low confidence item","reason":"Below threshold","excerpt":"Merged PR 617","confidence":0.72}],"resolvedSourceIDs":["claude-code:pr-retarget"]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(
                    raw,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(filteredLowConfidenceWithResolutionScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let explicitEmptyWithoutResolution = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                ReviewDeskFollowUpScanner.parseModelEvaluation(
                    #"{"followUps":[]}"#,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(explicitEmptyWithoutResolution.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)

        let resolvedScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                ReviewDeskFollowUpScanner.parseModelEvaluation(
                    #"{"followUps":[],"resolvedSourceIDs":["claude-code:pr-retarget"]}"#,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(resolvedScan.report.discarded, 1)
        XCTAssertTrue(try store.listFollowUps(status: .open).isEmpty)
    }

    func testStructuredPassIgnoresResolvedLinesRisksAndCommitMessages() throws {
        let now = Date(timeIntervalSince1970: 1_796_400_000)
        let doc = try store.upsertMarkdownDocument(
            title: "Shipped report",
            markdown: """
            # Shipped report

            - [x] Backfill revision hashes
            - **#3 person pages — DONE** (2026-07-03): TODO: none
            - The Timeline assertion failed twice before the layout fix. The third run succeeded.

            ## Risks
            - Cache invalidation could slow down cold starts.

            ## Open Questions
            - Should we rename the badge later?
            """,
            kind: .result,
            sourceKind: .agentResult,
            sourceID: "codex:shipped",
            sourceLabel: "Codex")
        let record = try XCTUnwrap(try store.documentRecord(id: doc.document.id))
        let burst = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "fix-tests",
            title: "Fix test suite",
            project: "LokalBot",
            branch: "fix/tests",
            start: now.addingTimeInterval(-3_600),
            end: now.addingTimeInterval(-1_800),
            activeDuration: 1_800,
            prompts: ["Fix failing test"],
            promptCount: 1,
            finalReply: "Fixed the failing test and all tests passed (0 failed).",
            changedFiles: ["Tests.swift"],
            changedFileCount: 1,
            actions: [.commit(message: "Fix failing test in SettingsUITests")],
            pullRequests: [],
            toolCallCount: 2)

        let found = ReviewDeskFollowUpScanner.structuredPass(
            input: ReviewFollowUpScanInput(
                documents: [record],
                annotationsByDocument: [:],
                agentSessions: [burst],
                agentNotes: []),
            now: now)
        XCTAssertTrue(found.isEmpty, "Unexpected structured follow-ups: \(found.map(\.title))")
    }

    @MainActor
    func testControllerFollowUpActionsDoNotTriggerContentRescanLoop() async throws {
        let controller = ReviewDeskController(store: store)
        var libraryChanges = 0
        var contentChanges = 0
        controller.onLibraryChanged = { libraryChanges += 1 }
        controller.onReviewContentChanged = { contentChanges += 1 }
        controller.agentRoute = { _ in .codexApp }
        controller.openURL = { _ in true }

        let fileURL = root.appendingPathComponent("plan.md")
        try "# Plan\n\n- [ ] Ship fix\n".write(to: fileURL, atomically: true, encoding: .utf8)
        let imported = controller.importDroppedFile(url: fileURL)
        XCTAssertNotNil(imported)
        XCTAssertEqual(libraryChanges, 1)
        XCTAssertEqual(contentChanges, 1)

        var settings = AppSettings()
        settings.reviewDeskEnabled = true
        settings.codingAgentEvidenceEnabled = false
        await controller.runFollowUpScan(
            settings: settings,
            thinkExecution: ThinkExecution(storage: StorageManager(rootURL: root)),
            activityStore: nil,
            isRecording: true,
            hasActivePipelineWork: false,
            isDictating: false,
            isCotyping: false)
        XCTAssertEqual(libraryChanges, 2)
        XCTAssertEqual(contentChanges, 1)

        let item = try XCTUnwrap(controller.followUps.first)
        controller.updateFollowUp(id: item.id, status: .dismissed)
        XCTAssertEqual(libraryChanges, 3)
        XCTAssertEqual(contentChanges, 1)

        controller.updateFollowUp(id: item.id, status: .open, note: .some("Keep watching"))
        XCTAssertEqual(libraryChanges, 4)
        XCTAssertEqual(contentChanges, 1)

        XCTAssertTrue(controller.handOffFollowUp(item, to: .codex))
        XCTAssertEqual(libraryChanges, 5)
        XCTAssertEqual(contentChanges, 1)
    }

    func testV0DatabaseUpgradeMigrationDiscardsLegacyBurstSpamAndPrunesToSingleOpenItem() throws {
        let upgradeRoot = root.appendingPathComponent("legacy-v0", isDirectory: true)
        let dir = upgradeRoot.appendingPathComponent(ReviewDeskStore.directoryName, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dbURL = dir.appendingPathComponent(ReviewDeskStore.databaseFileName)

        var rawDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &rawDB), SQLITE_OK)
        defer {
            if let db = rawDB {
                sqlite3_close(db)
            }
        }
        let opened = try XCTUnwrap(rawDB)

        let seedSQL = """
        CREATE TABLE follow_ups (
            id TEXT PRIMARY KEY,
            dedup_key TEXT NOT NULL UNIQUE,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            source_hash TEXT NOT NULL,
            source_label TEXT NOT NULL,
            source_deep_link TEXT,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            reason TEXT NOT NULL,
            excerpt TEXT NOT NULL,
            confidence REAL NOT NULL,
            status TEXT NOT NULL,
            dismissed_source_hash TEXT,
            handed_off_to TEXT,
            handed_off_at REAL,
            note TEXT,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        INSERT INTO follow_ups VALUES
            ('legacy-1','k1','session','t3-code:08e1a630:1795698464','h1','Review Qwen3.5',NULL,'unfinished','Finish v6 evals 1','r','e',0.92,'open',NULL,NULL,NULL,NULL,100,100),
            ('legacy-2','k2','session','t3-code:08e1a630:1795702658','h2','Review Qwen3.5',NULL,'unfinished','Finish v6 evals 2','r','e',0.90,'open',NULL,NULL,NULL,NULL,101,101),
            ('legacy-note','k3','agentNote','abc123','h3','Codex note',NULL,'unfinished','Historical note','r','e',0.90,'open',NULL,NULL,NULL,NULL,102,102),
            ('plan-low','k4','plan','doc-1','h4','Plan 1',NULL,'missed','Low conf item','r','e',0.74,'open',NULL,NULL,NULL,NULL,103,103),
            ('plan-mid','k5','plan','doc-2','h5','Plan 2',NULL,'unfinished','Mid priority item','r','e',0.86,'open',NULL,NULL,NULL,NULL,104,104),
            ('plan-top','k6','plan','doc-3','h6','Plan 3',NULL,'contradiction','Top priority item','r','e',0.91,'open',NULL,NULL,NULL,NULL,105,105),
            ('kept-dismissed','k7','session','t3-code:old:1795600000','h7','Old session',NULL,'unfinished','Dismissed item','r','e',0.88,'dismissed','h7',NULL,NULL,NULL,106,106),
            ('kept-handoff','k8','plan','doc-4','h8','Plan 4',NULL,'unfinished','Handed off item','r','e',0.88,'handedOff',NULL,'codex',107,NULL,107,107);
        PRAGMA user_version = 0;
        """
        XCTAssertEqual(sqlite3_exec(opened, seedSQL, nil, nil, nil), SQLITE_OK)
        sqlite3_close(opened)
        rawDB = nil

        let migratedStore = ReviewDeskStore(root: upgradeRoot)
        let openItems = try migratedStore.listFollowUps(status: .open)
        XCTAssertEqual(openItems.map(\.id), ["plan-top"])
        let dismissedItems = try migratedStore.listFollowUps(status: .dismissed)
        XCTAssertEqual(dismissedItems.map(\.id), ["kept-dismissed"])
        let handedOffItems = try migratedStore.listFollowUps(status: .handedOff)
        XCTAssertEqual(handedOffItems.map(\.id), ["kept-handoff"])
    }

    func testPreparedSessionsDropOutOfWindowBurstsBeforeMerging() {
        let now = Date(timeIntervalSince1970: 1_796_400_000)
        let oldBurst = CodingAgentBurst(
            agent: .t3Code,
            sessionID: "long-thread",
            title: "Long running task",
            project: "LokalBot",
            branch: "main",
            start: now.addingTimeInterval(-60 * 3_600 - 600),
            end: now.addingTimeInterval(-60 * 3_600),
            activeDuration: 600,
            prompts: ["Ancient prompt from 60 hours ago"],
            promptCount: 1,
            finalReply: "Old state",
            changedFiles: ["OldFile.swift"],
            changedFileCount: 1,
            actions: [.commit(message: "Old commit")],
            pullRequests: ["https://github.com/stevyhacker/LokalBot/pull/100"],
            toolCallCount: 1)
        let recentBurst = CodingAgentBurst(
            agent: .t3Code,
            sessionID: "long-thread",
            title: "Long running task",
            project: "LokalBot",
            branch: "main",
            start: now.addingTimeInterval(-7_800),
            end: now.addingTimeInterval(-7_200),
            activeDuration: 600,
            prompts: ["Recent prompt from 2 hours ago"],
            promptCount: 1,
            finalReply: "Recent state",
            changedFiles: ["RecentFile.swift"],
            changedFileCount: 1,
            actions: [.pushed],
            pullRequests: [],
            toolCallCount: 2)

        let prepared = ReviewDeskFollowUpScanner.prepareAgentSessions([oldBurst, recentBurst], now: now)
        XCTAssertEqual(prepared.count, 1)
        XCTAssertEqual(prepared[0].merged.prompts, ["Recent prompt from 2 hours ago"])
        XCTAssertEqual(prepared[0].merged.changedFiles, ["RecentFile.swift"])
        XCTAssertEqual(prepared[0].merged.actions, [.pushed])
        XCTAssertTrue(prepared[0].merged.pullRequests.isEmpty)
    }

    func testFailingTestNotFixedStaysEligibleWhileNowPassingIsExcluded() throws {
        let doc = try store.upsertMarkdownDocument(
            title: "Regression report",
            markdown: """
            # Regression report

            - The regression test failed and is not fixed.
            - The failing test is now passing.
            """,
            kind: .result,
            sourceKind: .agentResult,
            sourceID: "codex:reg",
            sourceLabel: "Codex")
        let record = try XCTUnwrap(try store.documentRecord(id: doc.document.id))
        let found = ReviewDeskFollowUpScanner.structuredPass(
            input: ReviewFollowUpScanInput(
                documents: [record],
                annotationsByDocument: [:],
                agentSessions: [],
                agentNotes: []))
        XCTAssertEqual(found.count, 1)
        XCTAssertTrue(found[0].title.contains("regression test failed and is not fixed"))
    }

    func testModelParserDropsOutOfPromptSourcesAndDoesNotResolveOmittedOpenItems() async throws {
        let now = Date(timeIntervalSince1970: 1_796_400_000)
        let planA = try store.upsertMarkdownDocument(
            title: "Plan A",
            markdown: "# Plan A\n\nInitial plan A.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:plan-a",
            sourceLabel: "Claude")
        let planB = try store.upsertMarkdownDocument(
            title: "Plan B",
            markdown: "# Plan B\n\nInitial plan B.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:plan-b",
            sourceLabel: "Claude")
        let hiddenSession = CodingAgentBurst(
            agent: .t3Code,
            sessionID: "hidden-session",
            title: "Hidden",
            project: "LokalBot",
            branch: "main",
            start: now.addingTimeInterval(-3_600),
            end: now.addingTimeInterval(-1_800),
            activeDuration: 1_800,
            prompts: ["Do hidden work"],
            promptCount: 1,
            finalReply: "Done",
            changedFiles: [],
            changedFileCount: 0,
            actions: [],
            pullRequests: [],
            toolCallCount: 1)

        let recordA = try XCTUnwrap(try store.documentRecord(id: planA.document.id))
        let parsedHidden = ReviewDeskFollowUpScanner.parseModelResponseResult(
            """
            {"followUps":[{"sourceID":"t3-code:hidden-session:999","sourceKind":"session","kind":"unfinished","title":"Hallucinated item","reason":"Not shown in prompt","excerpt":"Hidden","confidence":0.95}]}
            """,
            documents: [recordA],
            sessions: [],
            now: now)
        XCTAssertEqual(parsedHidden, [])

        let handedOffA = makeFollowUp(
            sourceKind: .plan,
            sourceID: planA.document.id,
            sourceHash: planA.revision.revisionHash,
            sourceLabel: "Plan A",
            kind: .unfinished,
            title: "Blocker in plan A",
            reason: "Needs agent follow-up",
            excerpt: "Initial plan A.",
            confidence: 0.90)
        let addedA = try store.upsertFollowUps([handedOffA], now: now)
        let idA = try XCTUnwrap(addedA.added.first?.id)
        _ = try store.updateFollowUp(id: idA, handedOffTo: "codex", now: now)

        let openB = makeFollowUp(
            sourceKind: .plan,
            sourceID: planB.document.id,
            sourceHash: planB.revision.revisionHash,
            sourceLabel: "Plan B",
            kind: .unfinished,
            title: "Blocker in plan B",
            reason: "Still unresolved in plan B",
            excerpt: "Initial plan B.",
            confidence: 0.91)
        _ = try store.upsertFollowUps([openB], now: now)

        let planBV2 = try store.upsertMarkdownDocument(
            title: "Plan B",
            markdown: "# Plan B\n\nEdited plan B still missing rollback check.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:plan-b",
            sourceLabel: "Claude")
        let recordBV2 = try XCTUnwrap(try store.documentRecord(id: planBV2.document.id))

        let scanSummary = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [recordA, recordBV2],
                annotationsByDocument: [:],
                agentSessions: [hiddenSession],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"\(planA.document.id)","sourceKind":"plan","kind":"unfinished","title":"Blocker in plan A","reason":"Picked plan A for the 1 slot","excerpt":"Initial plan A.","confidence":0.93}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(
                    raw,
                    documents: docs,
                    sessions: sessions,
                    now: now)
            },
            forceModelRescan: true,
            now: now)
        XCTAssertEqual(scanSummary.report.discarded, 0)
        let openAfter = try store.listFollowUps(status: .open)
        XCTAssertEqual(openAfter.count, 1)
        XCTAssertEqual(openAfter.first?.sourceID, planB.document.id)
        let scannedState = try store.scannedSourceHashes()
        XCTAssertEqual(scannedState[planBV2.document.id], planBV2.revision.revisionHash)
    }

    func testDistinctPlansWithSameTitleNeverCrossMergeOrCorruptSourceMetadata() throws {
        let planAFollowUp = makeFollowUp(
            sourceKind: .plan,
            sourceID: "plan-a-id",
            sourceHash: "hash-plan-a",
            sourceLabel: "Plan A",
            sourceDeepLink: "review-desk/plan-a-id?rev=hash-a",
            kind: .unfinished,
            title: "Fix checkout timeout",
            reason: "Timeout in plan A",
            excerpt: "checkout timeout A",
            confidence: 0.88)
        _ = try store.upsertFollowUps([planAFollowUp])

        let planBFollowUp = makeFollowUp(
            sourceKind: .plan,
            sourceID: "plan-b-id",
            sourceHash: "hash-plan-b",
            sourceLabel: "Plan B",
            sourceDeepLink: "review-desk/plan-b-id?rev=hash-b",
            kind: .unfinished,
            title: "Fix checkout timeout",
            reason: "Timeout in plan B",
            excerpt: "checkout timeout B",
            confidence: 0.94)
        let report = try store.upsertFollowUps([planBFollowUp])
        XCTAssertEqual(report.merged, 0)
        XCTAssertEqual(report.added.count, 1)
        XCTAssertEqual(report.discarded, 1)

        let openItems = try store.listFollowUps(status: .open)
        XCTAssertEqual(openItems.count, 1)
        XCTAssertEqual(openItems[0].sourceID, "plan-b-id")
        XCTAssertEqual(openItems[0].sourceLabel, "Plan B")
        XCTAssertEqual(openItems[0].sourceHash, "hash-plan-b")
        XCTAssertEqual(openItems[0].sourceDeepLink, "review-desk/plan-b-id?rev=hash-b")
    }

    func testV0MigrationRollsBackAndRetriesAfterPartialFailure() throws {
        let retryRoot = root.appendingPathComponent("legacy-v0-retry", isDirectory: true)
        let dir = retryRoot.appendingPathComponent(ReviewDeskStore.directoryName, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dbURL = dir.appendingPathComponent(ReviewDeskStore.databaseFileName)

        var rawDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &rawDB), SQLITE_OK)
        defer {
            if let db = rawDB {
                sqlite3_close(db)
            }
        }
        let opened = try XCTUnwrap(rawDB)

        let seedSQL = """
        CREATE TABLE follow_ups (
            id TEXT PRIMARY KEY,
            dedup_key TEXT NOT NULL UNIQUE,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            source_hash TEXT NOT NULL,
            source_label TEXT NOT NULL,
            source_deep_link TEXT,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            reason TEXT NOT NULL,
            excerpt TEXT NOT NULL,
            confidence REAL NOT NULL,
            status TEXT NOT NULL,
            dismissed_source_hash TEXT,
            handed_off_to TEXT,
            handed_off_at REAL,
            note TEXT,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        INSERT INTO follow_ups VALUES
            ('legacy-1','k1','session','t3-code:08e1a630:1795698464','h1','Review Qwen3.5',NULL,'unfinished','Finish v6 evals 1','r','e',0.92,'open',NULL,NULL,NULL,NULL,100,100),
            ('legacy-2','k2','session','t3-code:08e1a630:1795702658','h2','Review Qwen3.5',NULL,'unfinished','Finish v6 evals 2','r','e',0.90,'open',NULL,NULL,NULL,NULL,101,101),
            ('plan-top','k3','plan','doc-3','h3','Plan 3',NULL,'contradiction','Top priority item','r','e',0.91,'open',NULL,NULL,NULL,NULL,102,102),
            ('kept-dismissed','k4','session','t3-code:old:1795600000','h4','Old session',NULL,'unfinished','Dismissed item','r','e',0.88,'dismissed','h4',NULL,NULL,NULL,103,103);
        CREATE TRIGGER fail_second_delete BEFORE DELETE ON follow_ups
        WHEN (SELECT COUNT(*) FROM follow_ups WHERE id IN ('legacy-1', 'legacy-2')) = 1
        BEGIN
            SELECT RAISE(ABORT, 'injected migration failure');
        END;
        PRAGMA user_version = 0;
        """
        XCTAssertEqual(sqlite3_exec(opened, seedSQL, nil, nil, nil), SQLITE_OK)
        sqlite3_close(opened)
        rawDB = nil

        let retryingStore = ReviewDeskStore(root: retryRoot)
        XCTAssertThrowsError(try retryingStore.listFollowUps()) { error in
            guard case ReviewDeskStoreError.database(let message) = error else {
                XCTFail("Expected database error, got \(error)")
                return
            }
            XCTAssertTrue(message.contains("injected migration failure"), message)
        }

        var checkDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &checkDB), SQLITE_OK)
        defer {
            if let db = checkDB {
                sqlite3_close(db)
            }
        }
        let inspected = try XCTUnwrap(checkDB)

        var countStmt: OpaquePointer?
        XCTAssertEqual(
            sqlite3_prepare_v2(
                inspected,
                "SELECT COUNT(*) FROM follow_ups WHERE id IN ('legacy-1', 'legacy-2');",
                -1,
                &countStmt,
                nil),
            SQLITE_OK)
        XCTAssertEqual(sqlite3_step(countStmt), SQLITE_ROW)
        XCTAssertEqual(sqlite3_column_int64(countStmt, 0), 2)
        sqlite3_finalize(countStmt)

        var versionStmt: OpaquePointer?
        XCTAssertEqual(sqlite3_prepare_v2(inspected, "PRAGMA user_version;", -1, &versionStmt, nil), SQLITE_OK)
        XCTAssertEqual(sqlite3_step(versionStmt), SQLITE_ROW)
        XCTAssertEqual(sqlite3_column_int64(versionStmt, 0), 0)
        sqlite3_finalize(versionStmt)

        XCTAssertEqual(sqlite3_exec(inspected, "DROP TRIGGER fail_second_delete;", nil, nil, nil), SQLITE_OK)
        sqlite3_close(inspected)
        checkDB = nil

        let openAfterRetry = try retryingStore.listFollowUps(status: .open)
        XCTAssertEqual(openAfterRetry.map(\.id), ["plan-top"])
        let dismissedAfterRetry = try retryingStore.listFollowUps(status: .dismissed)
        XCTAssertEqual(dismissedAfterRetry.map(\.id), ["kept-dismissed"])
    }

    func testCappedModelFindingRemainsEligibleForLaterAutoScanWhileCleanSourceIsSkipped() async throws {
        let now = Date(timeIntervalSince1970: 1_796_250_000)
        let noted = makeFollowUp(
            sourceKind: .plan,
            sourceID: "plan-noted",
            sourceHash: "h-noted",
            sourceLabel: "Noted plan",
            kind: .unfinished,
            title: "Keep migration notes",
            reason: "User left a note",
            excerpt: "Remember to double-check cutover",
            confidence: 0.90)
        let inserted = try store.upsertFollowUps([noted], now: now)
        let notedID = try XCTUnwrap(inserted.added.first?.id)
        _ = try store.updateFollowUp(id: notedID, note: .some("Check after lunch"), now: now)

        let blockerSession = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "billing-blocker",
            title: "Billing webhook fix",
            project: "LokalBot",
            branch: "fix/billing",
            start: now.addingTimeInterval(-3_600),
            end: now.addingTimeInterval(-1_800),
            activeDuration: 1_800,
            prompts: ["Fix billing webhook"],
            promptCount: 1,
            finalReply: "Webhook retry handler is still broken on 502 responses.",
            changedFiles: ["Billing.swift"],
            changedFileCount: 1,
            actions: [],
            pullRequests: [],
            toolCallCount: 3)
        let cleanSession = CodingAgentBurst(
            agent: .codex,
            sessionID: "docs-cleanup",
            title: "Docs cleanup",
            project: "LokalBot",
            branch: "docs/cleanup",
            start: now.addingTimeInterval(-3_200),
            end: now.addingTimeInterval(-1_600),
            activeDuration: 1_600,
            prompts: ["Fix typo in README"],
            promptCount: 1,
            finalReply: "Updated README and pushed.",
            changedFiles: ["README.md"],
            changedFileCount: 1,
            actions: [.commit(message: "docs: fix typo")],
            pullRequests: [],
            toolCallCount: 2)
        let input = ReviewFollowUpScanInput(
            documents: [],
            annotationsByDocument: [:],
            agentSessions: [blockerSession, cleanSession],
            agentNotes: [])

        var evaluatedSessionSets: [Set<String>] = []
        let firstScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                evaluatedSessionSets.append(Set(sessions.map(\.sourceID)))
                let raw = """
                {"followUps":[{"sourceID":"claude-code:billing-blocker","sourceKind":"session","kind":"unfinished","title":"Fix billing webhook retry on 502","reason":"Webhook retries still drop 502 events.","excerpt":"Webhook retry handler is still broken on 502 responses.","confidence":0.94}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now)
            },
            now: now)
        XCTAssertEqual(evaluatedSessionSets, [Set(["claude-code:billing-blocker", "codex:docs-cleanup"])])
        XCTAssertTrue(firstScan.report.added.isEmpty)
        XCTAssertEqual(firstScan.report.cappedCount, 1)

        let scannedAfterFirst = try store.scannedSourceHashes()
        XCTAssertNotNil(scannedAfterFirst["codex:docs-cleanup"])
        XCTAssertNil(scannedAfterFirst["claude-code:billing-blocker"])

        _ = try store.updateFollowUp(id: notedID, status: .dismissed, now: now.addingTimeInterval(60))

        let secondScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                evaluatedSessionSets.append(Set(sessions.map(\.sourceID)))
                let raw = """
                {"followUps":[{"sourceID":"claude-code:billing-blocker","sourceKind":"session","kind":"unfinished","title":"Fix billing webhook retry on 502","reason":"Webhook retries still drop 502 events.","excerpt":"Webhook retry handler is still broken on 502 responses.","confidence":0.94}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(120))
            },
            now: now.addingTimeInterval(120))
        XCTAssertEqual(evaluatedSessionSets.count, 2)
        XCTAssertEqual(evaluatedSessionSets[1], Set(["claude-code:billing-blocker"]))
        XCTAssertEqual(secondScan.report.added.count, 1)
        XCTAssertEqual(secondScan.report.added.first?.sourceID, "claude-code:billing-blocker")
        XCTAssertNotNil(try store.scannedSourceHashes()["claude-code:billing-blocker"])

        let thirdScan = try await ReviewDeskFollowUpScanner.scan(
            input: input,
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                evaluatedSessionSets.append(Set(sessions.map(\.sourceID)))
                return ReviewFollowUpModelEvaluation(followUps: [])
            },
            now: now.addingTimeInterval(180))
        XCTAssertEqual(evaluatedSessionSets.count, 2)
        XCTAssertEqual(thirdScan.modelSkipReason, "no_changed_sources")
    }

    func testConcurrentV0MigrationDoesNotReRunCleanupAfterAnotherStoreMigrates() throws {
        let raceRoot = root.appendingPathComponent("legacy-v0-race", isDirectory: true)
        let primer = ReviewDeskStore(root: raceRoot)
        _ = try primer.listFollowUps()

        let dbURL = raceRoot
            .appendingPathComponent(ReviewDeskStore.directoryName, isDirectory: true)
            .appendingPathComponent(ReviewDeskStore.databaseFileName)
        var rawDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &rawDB), SQLITE_OK)
        defer {
            if let db = rawDB {
                sqlite3_close(db)
            }
        }
        let writer = try XCTUnwrap(rawDB)
        let setupSQL = """
        INSERT INTO follow_ups VALUES
            ('reopened-legacy','k-reopen','session','claude-code:s1:1700000000','h1','Old session',NULL,'unfinished','Reopened legacy item','r','e',0.91,'dismissed','h1',NULL,NULL,NULL,100,100);
        PRAGMA user_version = 0;
        """
        XCTAssertEqual(sqlite3_exec(writer, setupSQL, nil, nil, nil), SQLITE_OK)

        XCTAssertEqual(sqlite3_exec(writer, "BEGIN IMMEDIATE;", nil, nil, nil), SQLITE_OK)
        let migrateInFlightSQL = """
        UPDATE follow_ups SET status = 'open', dismissed_source_hash = NULL WHERE id = 'reopened-legacy';
        PRAGMA user_version = 1;
        """
        XCTAssertEqual(sqlite3_exec(writer, migrateInFlightSQL, nil, nil, nil), SQLITE_OK)

        let secondStore = ReviewDeskStore(root: raceRoot)
        let done = expectation(description: "second store waits for migration lock")
        var loadedItems: [ReviewFollowUp] = []
        var loadError: Error?
        DispatchQueue.global(qos: .userInitiated).async {
            do {
                loadedItems = try secondStore.listFollowUps()
            } catch {
                loadError = error
            }
            done.fulfill()
        }

        Thread.sleep(forTimeInterval: 0.15)
        XCTAssertEqual(sqlite3_exec(writer, "COMMIT;", nil, nil, nil), SQLITE_OK)
        wait(for: [done], timeout: 5.0)

        XCTAssertNil(loadError)
        XCTAssertEqual(loadedItems.map(\.id), ["reopened-legacy"])
        XCTAssertEqual(loadedItems.first?.status, .open)
    }

    func testStaleDocumentRescanResolutionDoesNotDeleteFollowUpAfterNewerRevisionSaved() async throws {
        let now = Date(timeIntervalSince1970: 1_796_260_000)
        let rev1 = try store.upsertMarkdownDocument(
            title: "Cutover Plan",
            markdown: "# Cutover Plan\n\nInitial plan with missing rollback check.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:cutover-plan",
            sourceLabel: "Claude")
        let initialItem = makeFollowUp(
            sourceKind: .plan,
            sourceID: rev1.document.id,
            sourceHash: rev1.revision.revisionHash,
            sourceLabel: "Cutover Plan",
            kind: .unfinished,
            title: "Add rollback check before cutover",
            reason: "Rollback check missing in rev 1",
            excerpt: "missing rollback check",
            confidence: 0.92)
        _ = try store.upsertFollowUps([initialItem], now: now)

        let rev2 = try store.upsertMarkdownDocument(
            title: "Cutover Plan",
            markdown: "# Cutover Plan\n\nRollback check completed.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:cutover-plan",
            sourceLabel: "Claude")
        let recordV2 = try XCTUnwrap(try store.documentRecord(id: rev2.document.id))

        let rev3 = try store.upsertMarkdownDocument(
            title: "Cutover Plan",
            markdown: "# Cutover Plan\n\nReverted rollback check for further work.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:cutover-plan",
            sourceLabel: "Claude")

        let staleScan = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [recordV2],
                annotationsByDocument: [:],
                agentSessions: [],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, _, _ in
                ReviewFollowUpModelEvaluation(followUps: [], resolvedSourceIDs: [rev2.document.id])
            },
            now: now.addingTimeInterval(60))
        XCTAssertEqual(staleScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).map(\.sourceID), [rev1.document.id])
        XCTAssertNil(try store.scannedSourceHashes()[rev2.document.id])

        let recordV3 = try XCTUnwrap(try store.documentRecord(id: rev3.document.id))
        let currentScan = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [recordV3],
                annotationsByDocument: [:],
                agentSessions: [],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, _, _ in
                ReviewFollowUpModelEvaluation(followUps: [], resolvedSourceIDs: [rev3.document.id])
            },
            now: now.addingTimeInterval(120))
        XCTAssertEqual(currentScan.report.discarded, 1)
        XCTAssertTrue(try store.listFollowUps(status: .open).isEmpty)
        XCTAssertEqual(try store.scannedSourceHashes()[rev3.document.id], rev3.revision.revisionHash)
    }

    func testDistinctClaimsInSameSessionRevisionDoNotMergeAndHigherConfidenceWins() throws {
        let now = Date(timeIntervalSince1970: 1_796_270_000)
        let exportFailure = makeFollowUp(
            sourceKind: .session,
            sourceID: "claude-code:same-rev",
            sourceHash: "rev-hash-1",
            sourceLabel: "Claude Code · Billing",
            kind: .unfinished,
            title: "Export regression test failed",
            reason: "Structured pass saw a failing export test",
            excerpt: "CSV export regression test failed on empty header",
            confidence: 0.90)
        _ = try store.upsertFollowUps([exportFailure], now: now)

        let billingBlocker = makeFollowUp(
            sourceKind: .session,
            sourceID: "claude-code:same-rev",
            sourceHash: "rev-hash-1",
            sourceLabel: "Claude Code · Billing",
            kind: .contradiction,
            title: "Fix Stripe webhook signature rejection",
            reason: "Model found production billing webhook failure",
            excerpt: "Stripe webhook signature check rejects valid live payloads",
            confidence: 0.96)
        let replaceReport = try store.upsertFollowUps([billingBlocker], now: now.addingTimeInterval(30))
        XCTAssertEqual(replaceReport.merged, 0)
        XCTAssertEqual(replaceReport.added.count, 1)
        XCTAssertEqual(replaceReport.discarded, 1)

        let openAfterReplace = try store.listFollowUps(status: .open)
        XCTAssertEqual(openAfterReplace.count, 1)
        XCTAssertEqual(openAfterReplace[0].title, "Fix Stripe webhook signature rejection")
        XCTAssertEqual(openAfterReplace[0].confidence, 0.96, accuracy: 0.001)

        let rewordedSameExcerpt = makeFollowUp(
            sourceKind: .session,
            sourceID: "claude-code:same-rev",
            sourceHash: "rev-hash-1",
            sourceLabel: "Claude Code · Billing",
            kind: .unfinished,
            title: "Repair live webhook validation bug",
            reason: "Same underlying webhook issue",
            excerpt: "Stripe webhook signature check rejects valid live payloads",
            confidence: 0.95)
        let mergeReport = try store.upsertFollowUps([rewordedSameExcerpt], now: now.addingTimeInterval(60))
        XCTAssertEqual(mergeReport.merged, 1)
        XCTAssertTrue(mergeReport.added.isEmpty)
        XCTAssertEqual(try store.listFollowUps(status: .open).count, 1)
    }

    @MainActor
    func testReopenedAndNotedLowConfidenceFollowUpsRemainVisibleAndCounted() throws {
        let lowRoot = root.appendingPathComponent("low-conf-reopen", isDirectory: true)
        let dir = lowRoot.appendingPathComponent(ReviewDeskStore.directoryName, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dbURL = dir.appendingPathComponent(ReviewDeskStore.databaseFileName)

        var rawDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &rawDB), SQLITE_OK)
        defer {
            if let db = rawDB {
                sqlite3_close(db)
            }
        }
        let opened = try XCTUnwrap(rawDB)
        let seedSQL = """
        CREATE TABLE follow_ups (
            id TEXT PRIMARY KEY,
            dedup_key TEXT NOT NULL UNIQUE,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            source_hash TEXT NOT NULL,
            source_label TEXT NOT NULL,
            source_deep_link TEXT,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            reason TEXT NOT NULL,
            excerpt TEXT NOT NULL,
            confidence REAL NOT NULL,
            status TEXT NOT NULL,
            dismissed_source_hash TEXT,
            handed_off_to TEXT,
            handed_off_at REAL,
            note TEXT,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        INSERT INTO follow_ups VALUES
            ('noted-low','k1','plan','doc-1','h1','Plan 1',NULL,'unfinished','Noted legacy item','r','e',0.76,'open',NULL,NULL,NULL,'Keep this visible',100,100),
            ('dismissed-low','k2','plan','doc-2','h2','Plan 2',NULL,'unfinished','Archived legacy item','r','e',0.78,'dismissed','h2',NULL,NULL,NULL,101,101);
        PRAGMA user_version = 0;
        """
        XCTAssertEqual(sqlite3_exec(opened, seedSQL, nil, nil, nil), SQLITE_OK)
        sqlite3_close(opened)
        rawDB = nil

        let lowStore = ReviewDeskStore(root: lowRoot)
        let beforeReopen = try lowStore.listFollowUps()
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(beforeReopen, tab: .all, query: "").map(\.id), ["noted-low"])
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(beforeReopen, tab: .followUps, query: "").map(\.id), ["noted-low"])
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(beforeReopen, tab: .archive, query: "").map(\.id), ["dismissed-low"])
        XCTAssertEqual(try lowStore.summaryCounts().openFollowUps, 1)

        XCTAssertThrowsError(try lowStore.updateFollowUp(id: "dismissed-low", status: .open)) { error in
            XCTAssertEqual(error as? ReviewDeskStoreError, .openFollowUpSlotOccupied)
        }

        let controller = ReviewDeskController(store: lowStore)
        controller.reload()
        var reportedError: String?
        controller.onError = { reportedError = $0 }
        controller.updateFollowUp(id: "dismissed-low", status: .open)
        XCTAssertEqual(controller.lastActionNotice, ReviewDeskStoreError.openFollowUpSlotOccupied.errorDescription)
        XCTAssertEqual(reportedError, ReviewDeskStoreError.openFollowUpSlotOccupied.errorDescription)
        XCTAssertEqual(try lowStore.followUp(id: "dismissed-low")?.status, .dismissed)

        let scanWhileNotedOpen = try lowStore.upsertFollowUps([])
        XCTAssertEqual(scanWhileNotedOpen.discarded, 0)
        XCTAssertEqual(try lowStore.followUp(id: "dismissed-low")?.status, .dismissed)

        _ = try lowStore.updateFollowUp(id: "noted-low", status: .dismissed)
        _ = try lowStore.updateFollowUp(id: "dismissed-low", status: .open)
        let afterReopen = try lowStore.listFollowUps()
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(afterReopen, tab: .all, query: "").map(\.id), ["dismissed-low"])
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(afterReopen, tab: .followUps, query: "").map(\.id), ["dismissed-low"])
        XCTAssertEqual(ReviewDeskWorkspaceView.visibleFollowUps(afterReopen, tab: .archive, query: "").map(\.id), ["noted-low"])
        XCTAssertEqual(try lowStore.summaryCounts().openFollowUps, 1)

        let emptyScan = try lowStore.upsertFollowUps([])
        XCTAssertEqual(emptyScan.discarded, 0)
        XCTAssertEqual(try lowStore.listFollowUps(status: .open).map(\.id), ["dismissed-low"])

        XCTAssertThrowsError(try lowStore.updateFollowUp(id: "noted-low", status: .open)) { error in
            XCTAssertEqual(error as? ReviewDeskStoreError, .openFollowUpSlotOccupied)
        }
        XCTAssertEqual(try lowStore.followUp(id: "noted-low")?.status, .dismissed)

        _ = try lowStore.updateFollowUp(id: "dismissed-low", status: .dismissed)
        _ = try lowStore.updateFollowUp(id: "noted-low", status: .open)
        XCTAssertEqual(try lowStore.listFollowUps(status: .open).map(\.id), ["noted-low"])
    }

    func testReopenedLegacySessionFollowUpUpdatesSourceIDAndResolvesWhenSessionChanges() async throws {
        let legacyRoot = root.appendingPathComponent("legacy-reopen-resolve", isDirectory: true)
        let dir = legacyRoot.appendingPathComponent(ReviewDeskStore.directoryName, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let dbURL = dir.appendingPathComponent(ReviewDeskStore.databaseFileName)

        var rawDB: OpaquePointer?
        XCTAssertEqual(sqlite3_open(dbURL.path, &rawDB), SQLITE_OK)
        defer {
            if let db = rawDB {
                sqlite3_close(db)
            }
        }
        let opened = try XCTUnwrap(rawDB)
        let seedSQL = """
        CREATE TABLE follow_ups (
            id TEXT PRIMARY KEY,
            dedup_key TEXT NOT NULL UNIQUE,
            source_kind TEXT NOT NULL,
            source_id TEXT NOT NULL,
            source_hash TEXT NOT NULL,
            source_label TEXT NOT NULL,
            source_deep_link TEXT,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            reason TEXT NOT NULL,
            excerpt TEXT NOT NULL,
            confidence REAL NOT NULL,
            status TEXT NOT NULL,
            dismissed_source_hash TEXT,
            handed_off_to TEXT,
            handed_off_at REAL,
            note TEXT,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        INSERT INTO follow_ups VALUES
            ('legacy-dismissed','k-legacy','session','claude-code:s1:1700000000','old-hash','Claude Code · Checkout',NULL,'unfinished','Fix checkout webhook retry','Old reason','checkout webhook retry still broken',0.90,'dismissed','old-hash',NULL,NULL,NULL,100,100);
        PRAGMA user_version = 0;
        """
        XCTAssertEqual(sqlite3_exec(opened, seedSQL, nil, nil, nil), SQLITE_OK)
        sqlite3_close(opened)
        rawDB = nil

        let legacyStore = ReviewDeskStore(root: legacyRoot)
        let now = Date(timeIntervalSince1970: 1_796_280_000)
        let sessionV2 = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "s1",
            title: "Checkout",
            project: "LokalBot",
            branch: "fix/checkout",
            start: now.addingTimeInterval(-3_600),
            end: now.addingTimeInterval(-1_800),
            activeDuration: 1_800,
            prompts: ["Fix checkout webhook retry"],
            promptCount: 1,
            finalReply: "checkout webhook retry still broken after first patch",
            changedFiles: ["Checkout.swift"],
            changedFileCount: 1,
            actions: [],
            pullRequests: [],
            toolCallCount: 2)
        let inputV2 = ReviewFollowUpScanInput(
            documents: [],
            annotationsByDocument: [:],
            agentSessions: [sessionV2],
            agentNotes: [])

        _ = try await ReviewDeskFollowUpScanner.scan(
            input: inputV2,
            store: legacyStore,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"claude-code:s1","sourceKind":"session","kind":"unfinished","title":"Fix checkout webhook retry","reason":"Still failing in new burst.","excerpt":"checkout webhook retry still broken after first patch","confidence":0.92}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now)
            },
            now: now)
        let reopened = try XCTUnwrap(try legacyStore.listFollowUps(status: .open).first)
        XCTAssertEqual(reopened.id, "legacy-dismissed")
        XCTAssertEqual(reopened.sourceID, "claude-code:s1")

        var sessionV3 = sessionV2
        sessionV3.end = now.addingTimeInterval(-1_200)
        sessionV3.finalReply = "Checkout webhook retry fixed and verified."
        sessionV3.actions = [.commit(message: "fix: checkout webhook retry")]
        let inputV3 = ReviewFollowUpScanInput(
            documents: [],
            annotationsByDocument: [:],
            agentSessions: [sessionV3],
            agentNotes: [])

        let resolvedScan = try await ReviewDeskFollowUpScanner.scan(
            input: inputV3,
            store: legacyStore,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[],"resolvedSourceIDs":["claude-code:s1"]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(60))
            },
            now: now.addingTimeInterval(60))
        XCTAssertEqual(resolvedScan.report.discarded, 1)
        XCTAssertTrue(try legacyStore.listFollowUps(status: .open).isEmpty)
    }

    func testEvictedModelFindingRemainsEligibleForLaterAutoScanAfterWinnerDismissed() async throws {
        let now = Date(timeIntervalSince1970: 1_796_290_000)
        let sessionA = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "session-a",
            title: "Retry queue fix",
            project: "LokalBot",
            branch: "fix/retry",
            start: now.addingTimeInterval(-4_000),
            end: now.addingTimeInterval(-2_000),
            activeDuration: 2_000,
            prompts: ["Fix retry queue"],
            promptCount: 1,
            finalReply: "Retry queue still drops timed-out jobs.",
            changedFiles: ["RetryQueue.swift"],
            changedFileCount: 1,
            actions: [],
            pullRequests: [],
            toolCallCount: 2)
        let sessionB = CodingAgentBurst(
            agent: .codex,
            sessionID: "session-b",
            title: "Auth refresh crash",
            project: "LokalBot",
            branch: "fix/auth",
            start: now.addingTimeInterval(-3_000),
            end: now.addingTimeInterval(-1_500),
            activeDuration: 1_500,
            prompts: ["Fix auth refresh crash"],
            promptCount: 1,
            finalReply: "Auth refresh crashes when token expires during offline sync.",
            changedFiles: ["AuthRefresh.swift"],
            changedFileCount: 1,
            actions: [],
            pullRequests: [],
            toolCallCount: 3)

        let scan1 = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [],
                annotationsByDocument: [:],
                agentSessions: [sessionA],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"claude-code:session-a","sourceKind":"session","kind":"unfinished","title":"Fix retry queue job drops","reason":"Timed-out jobs are dropped.","excerpt":"Retry queue still drops timed-out jobs.","confidence":0.90}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now)
            },
            now: now)
        XCTAssertEqual(scan1.report.added.map(\.sourceID), ["claude-code:session-a"])
        XCTAssertNotNil(try store.scannedSourceHashes()["claude-code:session-a"])

        let scan2 = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [],
                annotationsByDocument: [:],
                agentSessions: [sessionA, sessionB],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"codex:session-b","sourceKind":"session","kind":"contradiction","title":"Fix auth refresh crash on token expiry","reason":"Production crash on offline sync.","excerpt":"Auth refresh crashes when token expires during offline sync.","confidence":0.96}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(60))
            },
            now: now.addingTimeInterval(60))
        XCTAssertEqual(scan2.report.added.map(\.sourceID), ["codex:session-b"])
        XCTAssertEqual(scan2.report.discarded, 1)
        XCTAssertEqual(scan2.report.resolved, 0)
        XCTAssertNil(try store.scannedSourceHashes()["claude-code:session-a"])
        XCTAssertNotNil(try store.scannedSourceHashes()["codex:session-b"])

        let winnerID = try XCTUnwrap(try store.listFollowUps(status: .open).first?.id)
        _ = try store.updateFollowUp(id: winnerID, status: .dismissed, now: now.addingTimeInterval(90))

        var evaluatedAfterDismiss: Set<String> = []
        let scan3 = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [],
                annotationsByDocument: [:],
                agentSessions: [sessionA, sessionB],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                evaluatedAfterDismiss = Set(sessions.map(\.sourceID))
                let raw = """
                {"followUps":[{"sourceID":"claude-code:session-a","sourceKind":"session","kind":"unfinished","title":"Fix retry queue job drops","reason":"Timed-out jobs are dropped.","excerpt":"Retry queue still drops timed-out jobs.","confidence":0.90}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(120))
            },
            now: now.addingTimeInterval(120))
        XCTAssertEqual(evaluatedAfterDismiss, Set(["claude-code:session-a"]))
        XCTAssertEqual(scan3.report.added.map(\.sourceID), ["claude-code:session-a"])
        XCTAssertEqual(try store.listFollowUps(status: .open).map(\.sourceID), ["claude-code:session-a"])
    }

    func testStaleDocumentFindingIsRejectedBeforeChangingQueue() async throws {
        let now = Date(timeIntervalSince1970: 1_796_300_000)
        let currentItem = makeFollowUp(
            sourceKind: .session,
            sourceID: "claude-code:current-open",
            sourceHash: "h-open",
            sourceLabel: "Claude Code · Current",
            kind: .unfinished,
            title: "Keep current active blocker",
            reason: "Current open blocker",
            excerpt: "current active blocker excerpt",
            confidence: 0.90)
        _ = try store.upsertFollowUps([currentItem], now: now)

        let revB = try store.upsertMarkdownDocument(
            title: "Deploy Plan",
            markdown: "# Deploy Plan\n\nRevision B has a blocker.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:deploy-plan",
            sourceLabel: "Claude")
        let recordB = try XCTUnwrap(try store.documentRecord(id: revB.document.id))

        let revC = try store.upsertMarkdownDocument(
            title: "Deploy Plan",
            markdown: "# Deploy Plan\n\nRevision C fixed the blocker.",
            kind: .plan,
            sourceKind: .agentPlan,
            sourceID: "claude:deploy-plan",
            sourceLabel: "Claude")

        let staleFindingScan = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [recordB],
                annotationsByDocument: [:],
                agentSessions: [],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"\(revB.document.id)","sourceKind":"plan","kind":"contradiction","title":"Stale rev B blocker","reason":"From stale rev B","excerpt":"Revision B has a blocker.","confidence":0.97}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(60))
            },
            now: now.addingTimeInterval(60))
        XCTAssertTrue(staleFindingScan.report.added.isEmpty)
        XCTAssertEqual(staleFindingScan.report.discarded, 0)
        XCTAssertEqual(try store.listFollowUps(status: .open).map(\.sourceID), ["claude-code:current-open"])
        XCTAssertNil(try store.scannedSourceHashes()[revB.document.id])

        let recordC = try XCTUnwrap(try store.documentRecord(id: revC.document.id))
        let currentFindingScan = try await ReviewDeskFollowUpScanner.scan(
            input: ReviewFollowUpScanInput(
                documents: [recordC],
                annotationsByDocument: [:],
                agentSessions: [],
                agentNotes: []),
            store: store,
            scopedModelEvaluator: { _, docs, sessions in
                let raw = """
                {"followUps":[{"sourceID":"\(revC.document.id)","sourceKind":"plan","kind":"contradiction","title":"Current rev C blocker","reason":"Still needs confirmation on rev C","excerpt":"Revision C fixed the blocker.","confidence":0.97}]}
                """
                return ReviewDeskFollowUpScanner.parseModelEvaluation(raw, documents: docs, sessions: sessions, now: now.addingTimeInterval(120))
            },
            now: now.addingTimeInterval(120))
        XCTAssertEqual(currentFindingScan.report.added.map(\.sourceID), [revC.document.id])
        XCTAssertEqual(try store.listFollowUps(status: .open).map(\.sourceID), [revC.document.id])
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
            sourceHash: second.revision.revisionHash,
            sourceLabel: "Plan A",
            sourceDeepLink: "lokalbot://review-desk/\(first.document.id)?rev=\(second.revision.revisionHash)",
            kind: .missed,
            title: "Verify rollback script",
            reason: "Old reason from revision 1",
            excerpt: "A very long original excerpt from revision one that should be replaced on reopen.",
            confidence: 0.85)
        let added = try store.upsertFollowUps([initialFU])
        let storedID = try XCTUnwrap(added.added.first?.id)
        _ = try store.updateFollowUp(id: storedID, status: .dismissed, note: .some("Keep my note"))

        let third = try store.upsertMarkdownDocument(
            title: "Plan A",
            markdown: "# Plan A\n\nRevision three.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/plan-a.md",
            sourceLabel: "plan-a.md")

        let reopenedCandidate = makeFollowUp(
            sourceKind: .plan,
            sourceID: first.document.id,
            sourceHash: third.revision.revisionHash,
            sourceLabel: "Plan A",
            sourceDeepLink: "lokalbot://review-desk/\(first.document.id)?rev=\(third.revision.revisionHash)",
            kind: .missed,
            title: "Verify rollback script",
            reason: "New reason from revision 2",
            excerpt: "Short rev2 excerpt",
            confidence: 0.88)
        _ = try store.upsertFollowUps([reopenedCandidate])
        let refreshed = try XCTUnwrap(try store.followUp(id: storedID))
        XCTAssertEqual(refreshed.status, .open)
        XCTAssertEqual(refreshed.sourceHash, third.revision.revisionHash)
        XCTAssertEqual(refreshed.sourceDeepLink, "lokalbot://review-desk/\(first.document.id)?rev=\(third.revision.revisionHash)")
        XCTAssertEqual(refreshed.reason, "New reason from revision 2")
        XCTAssertEqual(refreshed.excerpt, "Short rev2 excerpt")
        XCTAssertEqual(refreshed.note, "Keep my note")

        let fourth = try store.upsertMarkdownDocument(
            title: "Plan A",
            markdown: "# Plan A\n\nRevision four.",
            kind: .plan,
            sourceKind: .file,
            sourceID: "/tmp/plan-a.md",
            sourceLabel: "plan-a.md")

        let clearedLinkCandidate = makeFollowUp(
            sourceKind: .plan,
            sourceID: first.document.id,
            sourceHash: fourth.revision.revisionHash,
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
