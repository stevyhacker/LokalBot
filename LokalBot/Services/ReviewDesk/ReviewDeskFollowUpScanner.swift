import Foundation

struct ReviewFollowUpScanInput: Sendable {
    var documents: [ReviewDocumentRecord]
    var annotationsByDocument: [String: [ReviewAnnotation]]
    var agentSessions: [CodingAgentBurst]
    var agentNotes: [(hit: AgentNoteHit, text: String)]
}

struct ReviewFollowUpScanSummary: Equatable, Sendable {
    var structuredCandidates: Int
    var modelCandidates: Int
    var usedModelPass: Bool
    var modelSkipReason: String?
    var report: ReviewFollowUpUpsertReport
}

struct PreparedAgentSession: Equatable, Sendable {
    var sourceID: String
    var sourceHash: String
    var label: String
    var merged: CodingAgentBurst
}

struct ReviewFollowUpModelEvaluation: Equatable, Sendable {
    var followUps: [ReviewFollowUp]
    var resolvedSourceIDs: Set<String> = []
}

enum ReviewDeskFollowUpScanner {
    static let maxRecentSessions = 6
    static let maxSessionAge: TimeInterval = 48 * 3_600

    private struct ModelFinding: Codable {
        var sourceID: String
        var sourceKind: String
        var kind: String
        var title: String
        var reason: String
        var excerpt: String
        var confidence: Double
    }

    private struct ModelResponse: Codable {
        var followUps: [ModelFinding]
        var resolvedSourceIDs: [String]?
    }

    static func shouldSkipModelPass(
        settings: AppSettings,
        isRecording: Bool,
        hasActivePipelineWork: Bool,
        isDictating: Bool,
        isCotyping: Bool
    ) -> String? {
        if isRecording { return "recording" }
        if hasActivePipelineWork { return "transcribing_or_processing" }
        if isDictating { return "dictating" }
        if isCotyping { return "cotyping" }
        if ModelStackPreset.matching(settings) == .lightweight {
            return "lightweight_preset"
        }
        if !settings.allowsAutomaticMainInference {
            return "remote_approval_required"
        }
        return nil
    }

    static func sessionSourceID(for burst: CodingAgentBurst) -> String {
        "\(burst.agent.rawValue):\(burst.sessionID)"
    }

    static func sessionSourceHash(for merged: CodingAgentBurst) -> String {
        let fields = [
            sessionSourceID(for: merged),
            merged.title,
            merged.project,
            merged.branch ?? "",
            String(Int(merged.end.timeIntervalSince1970)),
            merged.finalReply ?? "",
            merged.prompts.suffix(6).joined(separator: "\u{1e}"),
            merged.actions.map(\.summary).joined(separator: "\u{1e}"),
            merged.pullRequests.joined(separator: "\u{1e}"),
            merged.changedFiles.joined(separator: "\u{1e}"),
        ]
        return ReviewDeskPlanTemplate.sha256Hex(fields.joined(separator: "|"))
    }

    static func prepareAgentSessions(
        _ bursts: [CodingAgentBurst],
        now: Date = Date(),
        maxSessions: Int = maxRecentSessions,
        maxAge: TimeInterval = maxSessionAge
    ) -> [PreparedAgentSession] {
        var grouped: [String: [CodingAgentBurst]] = [:]
        for burst in bursts where !burst.isScheduledRun {
            let burstAge = now.timeIntervalSince(burst.end)
            guard burstAge >= 0, burstAge <= maxAge else { continue }
            grouped[sessionSourceID(for: burst), default: []].append(burst)
        }

        var prepared: [PreparedAgentSession] = []
        prepared.reserveCapacity(grouped.count)
        for (sourceID, group) in grouped {
            guard let merged = CodingAgentBurstBuilder.merging(group) else { continue }
            guard merged.isSettled(at: now) else { continue }
            let age = now.timeIntervalSince(merged.end)
            guard age >= 0, age <= maxAge else { continue }
            let label = merged.title.isEmpty
                ? "\(merged.agent.displayName) · \(merged.project)"
                : "\(merged.agent.displayName) · \(merged.title)"
            prepared.append(PreparedAgentSession(
                sourceID: sourceID,
                sourceHash: sessionSourceHash(for: merged),
                label: label,
                merged: merged))
        }

        prepared.sort { lhs, rhs in
            if lhs.merged.end != rhs.merged.end {
                return lhs.merged.end > rhs.merged.end
            }
            return lhs.sourceID < rhs.sourceID
        }
        return Array(prepared.prefix(max(0, maxSessions)))
    }

    static func scan(
        input: ReviewFollowUpScanInput,
        store: ReviewDeskStore,
        modelEvaluator: ((String) async -> [ReviewFollowUp]?)? = nil,
        scopedModelEvaluator: ((String, [ReviewDocumentRecord], [PreparedAgentSession]) async -> ReviewFollowUpModelEvaluation?)? = nil,
        modelSkipReason: String? = nil,
        forceModelRescan: Bool = false,
        now: Date = Date()
    ) async throws -> ReviewFollowUpScanSummary {
        let preparedSessions = prepareAgentSessions(input.agentSessions, now: now)
        var candidates = structuredPass(input: input, preparedSessions: preparedSessions, now: now)
        let structuredCount = candidates.count
        var modelCount = 0
        var usedModel = false
        var effectiveSkipReason = modelSkipReason
        var scannedSourceHashes: [String: String] = [:]
        var resolvedSourceHashes: [String: String] = [:]

        if modelSkipReason == nil, scopedModelEvaluator != nil || modelEvaluator != nil {
            let previouslyScanned = (try? store.scannedSourceHashes()) ?? [:]
            let suppressedSessions = (try? store.dismissedSessionSourceHashes()) ?? [:]
            let activeDocs = input.documents.filter { $0.document.status != .archived }
            let modelDocs = Array(activeDocs.filter { rec in
                forceModelRescan || previouslyScanned[rec.document.id] != rec.currentRevision.revisionHash
            }.prefix(8))
            let modelSessions = preparedSessions.filter { session in
                suppressedSessions[session.sourceID] != session.sourceHash
                    && (forceModelRescan || previouslyScanned[session.sourceID] != session.sourceHash)
            }
            let promptContext = buildModelContext(documents: modelDocs, sessions: modelSessions, now: now)
            if promptContext.isEmpty {
                effectiveSkipReason = "no_changed_sources"
            } else {
                usedModel = true
                let evaluated: ReviewFollowUpModelEvaluation?
                if let scopedModelEvaluator {
                    evaluated = await scopedModelEvaluator(promptContext, modelDocs, modelSessions)
                } else if let modelEvaluator {
                    evaluated = await modelEvaluator(promptContext).map {
                        ReviewFollowUpModelEvaluation(followUps: $0)
                    }
                } else {
                    evaluated = nil
                }
                if let evaluation = evaluated {
                    let allowedSourceIDs = Set(modelDocs.map(\.document.id))
                        .union(modelSessions.map(\.sourceID))
                    let scopedFindings = evaluation.followUps.filter { allowedSourceIDs.contains($0.sourceID) }
                    modelCount = scopedFindings.count
                    candidates.append(contentsOf: scopedFindings)
                    for doc in modelDocs {
                        scannedSourceHashes[doc.document.id] = doc.currentRevision.revisionHash
                    }
                    for session in modelSessions {
                        scannedSourceHashes[session.sourceID] = session.sourceHash
                    }
                    let findingSourceIDs = Set(scopedFindings.map(\.sourceID))
                    for resolvedID in evaluation.resolvedSourceIDs
                    where allowedSourceIDs.contains(resolvedID) && !findingSourceIDs.contains(resolvedID) {
                        if let hash = scannedSourceHashes[resolvedID] {
                            resolvedSourceHashes[resolvedID] = hash
                        }
                    }
                }
            }
        }

        let report = try store.upsertFollowUps(
            candidates,
            maxNewPerScan: ReviewFollowUp.maxNewItemsPerScan,
            maxOpen: ReviewFollowUp.maxOpenItems,
            resolvedSourceHashes: resolvedSourceHashes,
            scannedSourceHashes: scannedSourceHashes,
            now: now)
        return ReviewFollowUpScanSummary(
            structuredCandidates: structuredCount,
            modelCandidates: modelCount,
            usedModelPass: usedModel,
            modelSkipReason: effectiveSkipReason,
            report: report)
    }

    static func structuredPass(input: ReviewFollowUpScanInput, now: Date = Date()) -> [ReviewFollowUp] {
        structuredPass(
            input: input,
            preparedSessions: prepareAgentSessions(input.agentSessions, now: now),
            now: now)
    }

    private static func structuredPass(
        input: ReviewFollowUpScanInput,
        preparedSessions: [PreparedAgentSession],
        now: Date
    ) -> [ReviewFollowUp] {
        var found: [ReviewFollowUp] = []

        for record in input.documents where record.document.status != .archived {
            let doc = record.document
            let rev = record.currentRevision
            let sourceKind: ReviewFollowUpSourceKind = switch doc.kind {
            case .plan: .plan
            case .result: .result
            case .meeting: .meeting
            case .project: .project
            case .session: .session
            case .file: .plan
            }
            let deepLink = ReviewDeskDeepLink.document(id: doc.id, revisionHash: rev.shortHash).pathString
            found.append(contentsOf: scanTextBlock(
                text: rev.sourceMarkdown,
                sourceKind: sourceKind,
                sourceID: doc.id,
                sourceHash: rev.revisionHash,
                sourceLabel: doc.title,
                sourceDeepLink: deepLink,
                now: now))

            if let anns = input.annotationsByDocument[doc.id] {
                for ann in anns where ann.revisionHash == rev.revisionHash {
                    if let note = ann.effectiveNoteText,
                       note.localizedCaseInsensitiveContains("todo")
                        || note.localizedCaseInsensitiveContains("fix")
                        || note.localizedCaseInsensitiveContains("missing")
                        || note.contains("?") {
                        let title = String(note.prefix(96))
                        found.append(makeItem(
                            sourceKind: sourceKind,
                            sourceID: doc.id,
                            sourceHash: rev.revisionHash,
                            sourceLabel: doc.title,
                            sourceDeepLink: deepLink,
                            kind: .unfinished,
                            title: title,
                            reason: "Margin note requests follow-up on page \(ann.pageIndex + 1).",
                            excerpt: ann.excerpt ?? note,
                            confidence: 0.86,
                            now: now))
                    }
                }
            }
        }

        found.append(contentsOf: comparePlansAndResults(documents: input.documents, now: now))

        for session in preparedSessions {
            guard let finalReply = session.merged.finalReply, !finalReply.isEmpty else { continue }
            found.append(contentsOf: scanTextBlock(
                text: finalReply,
                sourceKind: .session,
                sourceID: session.sourceID,
                sourceHash: session.sourceHash,
                sourceLabel: session.label,
                sourceDeepLink: nil,
                now: now))
        }

        for pair in input.agentNotes {
            let hash = ReviewDeskPlanTemplate.sha256Hex(pair.text)
            found.append(contentsOf: scanTextBlock(
                text: pair.text,
                sourceKind: .agentNote,
                sourceID: pair.hit.id,
                sourceHash: hash,
                sourceLabel: "\(pair.hit.sourceLabel) · \(pair.hit.title)",
                sourceDeepLink: nil,
                now: now))
        }

        return found
    }

    private static func scanTextBlock(
        text: String,
        sourceKind: ReviewFollowUpSourceKind,
        sourceID: String,
        sourceHash: String,
        sourceLabel: String,
        sourceDeepLink: String?,
        now: Date
    ) -> [ReviewFollowUp] {
        var items: [ReviewFollowUp] = []
        let lines = text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")

        for rawLine in lines {
            let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
            guard !trimmed.isEmpty, !trimmed.hasPrefix("#") else { continue }
            let lowered = trimmed.lowercased()

            if trimmed.hasPrefix("- [ ] ") || trimmed.hasPrefix("* [ ] ") {
                let task = String(trimmed.dropFirst(6)).trimmingCharacters(in: .whitespaces)
                if !task.isEmpty {
                    items.append(makeItem(
                        sourceKind: sourceKind,
                        sourceID: sourceID,
                        sourceHash: sourceHash,
                        sourceLabel: sourceLabel,
                        sourceDeepLink: sourceDeepLink,
                        kind: .unfinished,
                        title: String(task.prefix(110)),
                        reason: "Unchecked checklist item remains open.",
                        excerpt: trimmed,
                        confidence: 0.88,
                        now: now))
                }
                continue
            }

            if isResolvedLine(lowered) {
                continue
            }

            if lowered.contains("todo:") || lowered.contains("fixme:") || lowered.contains("deferred:")
                || lowered.contains("left unfinished") || lowered.contains("not yet implemented") {
                items.append(makeItem(
                    sourceKind: sourceKind,
                    sourceID: sourceID,
                    sourceHash: sourceHash,
                    sourceLabel: sourceLabel,
                    sourceDeepLink: sourceDeepLink,
                    kind: .unfinished,
                    title: cleanedHeadline(trimmed),
                    reason: "Explicit TODO or deferred work marker found.",
                    excerpt: trimmed,
                    confidence: 0.86,
                    now: now))
                continue
            }

            if isFailingTestLine(lowered) {
                items.append(makeItem(
                    sourceKind: sourceKind,
                    sourceID: sourceID,
                    sourceHash: sourceHash,
                    sourceLabel: sourceLabel,
                    sourceDeepLink: sourceDeepLink,
                    kind: .unfinished,
                    title: cleanedHeadline(trimmed),
                    reason: "Failing test or error line reported without resolution.",
                    excerpt: trimmed,
                    confidence: 0.90,
                    now: now))
                continue
            }
        }
        return items
    }

    private static func comparePlansAndResults(
        documents: [ReviewDocumentRecord],
        now: Date
    ) -> [ReviewFollowUp] {
        let plans = documents.filter { $0.document.kind == .plan && $0.document.status != .archived }
        let results = documents.filter { $0.document.kind == .result && $0.document.status != .archived }
        guard !plans.isEmpty, !results.isEmpty else { return [] }

        var items: [ReviewFollowUp] = []
        for plan in plans {
            let matchingResults = results.filter { res in
                if let pProj = plan.document.projectName?.lowercased(),
                   let rProj = res.document.projectName?.lowercased(),
                   !pProj.isEmpty, pProj == rProj {
                    return true
                }
                return ReviewFollowUp.claimTokenSimilarity(plan.document.title, res.document.title) >= 0.35
            }
            guard !matchingResults.isEmpty else { continue }
            let combinedResultText = matchingResults
                .map { $0.currentRevision.sourceMarkdown.lowercased() }
                .joined(separator: "\n")
            let resultTokens = Set(ReviewFollowUp.normalizeClaim(combinedResultText).split(separator: " ").map(String.init))

            let planSteps = extractNumberedSteps(plan.currentRevision.sourceMarkdown)
            for step in planSteps {
                let stepTokens = significantTokens(step)
                guard stepTokens.count >= 2 else { continue }
                let overlap = Double(stepTokens.intersection(resultTokens).count) / Double(stepTokens.count)
                if overlap < 0.35 {
                    let deepLink = ReviewDeskDeepLink.document(
                        id: plan.document.id,
                        revisionHash: plan.currentRevision.shortHash).pathString
                    items.append(makeItem(
                        sourceKind: .plan,
                        sourceID: plan.document.id,
                        sourceHash: plan.currentRevision.revisionHash,
                        sourceLabel: plan.document.title,
                        sourceDeepLink: deepLink,
                        kind: .missed,
                        title: "Planned step missing from result: \(String(step.prefix(84)))",
                        reason: "This step from the plan was not mentioned in the matching result.",
                        excerpt: step,
                        confidence: 0.86,
                        now: now))
                }
            }
        }
        return items
    }

    private static func extractNumberedSteps(_ markdown: String) -> [String] {
        var steps: [String] = []
        for raw in markdown.components(separatedBy: "\n") {
            let trimmed = raw.trimmingCharacters(in: .whitespaces)
            var idx = trimmed.startIndex
            while idx < trimmed.endIndex && trimmed[idx].isNumber {
                idx = trimmed.index(after: idx)
            }
            if idx > trimmed.startIndex, idx < trimmed.endIndex, trimmed[idx] == "." {
                let after = trimmed.index(after: idx)
                if after < trimmed.endIndex, trimmed[after] == " " {
                    let text = String(trimmed[trimmed.index(after: after)...])
                        .trimmingCharacters(in: .whitespaces)
                    if !text.isEmpty { steps.append(text) }
                }
            }
        }
        return steps
    }

    private static func significantTokens(_ text: String) -> Set<String> {
        let stop: Set<String> = [
            "the", "and", "for", "with", "that", "this", "from", "into", "when", "then",
            "add", "use", "run", "make", "have", "will", "should", "must", "step",
        ]
        let words = ReviewFollowUp.normalizeClaim(text).split(separator: " ").map(String.init)
        return Set(words.filter { $0.count >= 4 && !stop.contains($0) })
    }

    private static func hasNegatedResolution(_ lowered: String) -> Bool {
        lowered.contains("not fixed")
            || lowered.contains("not yet fixed")
            || lowered.contains("unfixed")
            || lowered.contains("not resolved")
            || lowered.contains("not yet resolved")
            || lowered.contains("unresolved")
            || lowered.contains("still failing")
            || lowered.contains("still fails")
            || lowered.contains("not passing")
    }

    private static func isResolvedLine(_ lowered: String) -> Bool {
        if lowered.hasPrefix("- [x]") || lowered.hasPrefix("* [x]") {
            return true
        }
        guard !hasNegatedResolution(lowered) else { return false }
        return lowered.contains("— done")
            || lowered.contains(" - done")
            || lowered.contains("[done]")
            || lowered.contains("status: done")
            || lowered.contains("already fixed")
            || lowered.contains("already resolved")
            || lowered.contains("fixed the failing")
            || lowered.contains("now passes")
            || lowered.contains("now passing")
            || lowered.contains("before the layout fix")
            || lowered.contains("before the fix")
    }

    private static func isFailingTestLine(_ lowered: String) -> Bool {
        if lowered.contains("0 failed")
            || lowered.contains("no failures")
            || lowered.contains("all tests passed") {
            return false
        }
        if !hasNegatedResolution(lowered),
           lowered.contains("succeeded")
            || lowered.contains("resolved")
            || lowered.contains("fixed") {
            return false
        }
        return lowered.contains("test failed")
            || lowered.contains("tests failed")
            || lowered.contains("failing test")
            || lowered.hasPrefix("fail:")
            || lowered.contains("assertion failed")
    }

    private static func cleanedHeadline(_ raw: String) -> String {
        let stripped = raw
            .replacingOccurrences(of: "**", with: "")
            .replacingOccurrences(of: "`", with: "")
            .trimmingCharacters(in: CharacterSet(charactersIn: "-*•[] "))
        return String(stripped.prefix(110))
    }

    private static func makeItem(
        sourceKind: ReviewFollowUpSourceKind,
        sourceID: String,
        sourceHash: String,
        sourceLabel: String,
        sourceDeepLink: String?,
        kind: ReviewFollowUpKind,
        title: String,
        reason: String,
        excerpt: String,
        confidence: Double,
        now: Date
    ) -> ReviewFollowUp {
        ReviewFollowUp(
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
            excerpt: String(excerpt.prefix(320)),
            confidence: min(1.0, max(0.0, confidence)),
            status: .open,
            dismissedSourceHash: nil,
            handedOffTo: nil,
            handedOffAt: nil,
            note: nil,
            createdAt: now,
            updatedAt: now)
    }

    static func buildModelContext(
        documents: [ReviewDocumentRecord],
        sessions: [PreparedAgentSession],
        now: Date = Date()
    ) -> String {
        guard !documents.isEmpty || !sessions.isEmpty else { return "" }
        let formatter = ISO8601DateFormatter()
        var sections: [String] = ["Current time: \(formatter.string(from: now))"]
        for rec in documents where rec.document.status != .archived {
            sections.append("""
                [SOURCE kind=\(rec.document.kind.rawValue) id=\(rec.document.id) hash=\(rec.currentRevision.shortHash) title=\(rec.document.title)]
                \(String(rec.currentRevision.sourceMarkdown.prefix(1600)))
                """)
        }
        for session in sessions {
            let endedAt = formatter.string(from: session.merged.end)
            sections.append("""
                [SOURCE kind=session id=\(session.sourceID) ended=\(endedAt) title=\(session.label)]
                \(String(formatSessionEvidence(session.merged).prefix(1400)))
                """)
        }
        return sections.joined(separator: "\n\n")
    }

    private static func formatSessionEvidence(_ merged: CodingAgentBurst) -> String {
        var lines: [String] = [
            "Agent: \(merged.agent.displayName)",
            "Project: \(merged.workProject ?? merged.project)" + (merged.branch.map { " (branch \($0))" } ?? ""),
        ]
        if !merged.prompts.isEmpty {
            lines.append("Recent requests:")
            let recent = Array(merged.prompts.suffix(4))
            if merged.prompts.count > 4, let first = merged.prompts.first, !recent.contains(first) {
                lines.append("- (initial) \(first)")
            }
            lines += recent.map { "- \($0)" }
        }
        if !merged.actions.isEmpty {
            lines.append("Recorded actions: " + merged.actions.map(\.summary).joined(separator: "; "))
        }
        if !merged.pullRequests.isEmpty {
            lines.append("Pull requests: " + merged.pullRequests.joined(separator: ", "))
        }
        if !merged.changedFiles.isEmpty {
            let hidden = merged.changedFileCount - merged.changedFiles.count
            lines.append(
                "Changed files (\(merged.changedFileCount)): " + merged.changedFiles.joined(separator: ", ")
                    + (hidden > 0 ? ", +\(hidden) more" : ""))
        }
        if let finalReply = merged.finalReply, !finalReply.isEmpty {
            lines.append("Latest final report: \(finalReply)")
        }
        return lines.joined(separator: "\n")
    }

    static func evaluateWithThinkModel(
        context: String,
        documents: [ReviewDocumentRecord],
        sessions: [PreparedAgentSession],
        settings: AppSettings,
        thinkExecution: ThinkExecution,
        now: Date = Date()
    ) async -> ReviewFollowUpModelEvaluation? {
        guard let engine = try? await thinkExecution.makeTextEngine(
            settings,
            server: .shared,
            priority: .background,
            purpose: "review-desk-follow-ups") else {
            return nil
        }
        let systemPrompt = """
            You review Review Desk documents and recent completed coding-agent sessions to pick at most ONE \
            follow-up task: ONLY the single most important concrete blocker, broken deliverable, or plan contradiction \
            that still requires user action. Discard everything else.
            Return JSON only:
            {"followUps":[{"sourceID":"...","sourceKind":"plan|result|session","kind":"unfinished|missed|contradiction",\
            "title":"short actionable title","reason":"why this is the single most important follow-up","excerpt":"exact short quote","confidence":0.90}],\
            "resolvedSourceIDs":["sourceID whose earlier work is explicitly confirmed complete"]}
            Rules:
            - Return at most 1 item in followUps. Return {"followUps":[],"resolvedSourceIDs":[]} if nothing is genuinely critical and concretely unresolved.
            - Only return items with confidence >= 0.85.
            - Only include a sourceID in resolvedSourceIDs when the latest evidence in that source explicitly confirms its previously unfinished work is now complete.
            - Never emit speculative checks ("verify/confirm/check that X was submitted, saved, pushed, deleted, or finished") just because logs are brief.
            - Never emit follow-ups for background CI/training/eval jobs that were merely still running unless a concrete failure or manual blocker remains.
            - Never emit follow-ups for work completed or superseded by later actions, commits, PR merges, or reports in the session.
            - Never emit cleanup, housekeeping, or nice-to-have reminders.
            """
        let options = TextGenerationOptions(maxTokens: 500, temperature: 0.0)
        guard let raw = try? await engine.generate(
            system: systemPrompt,
            prompt: context,
            context: [],
            options: options) else { return nil }
        return parseModelEvaluation(raw, documents: documents, sessions: sessions, now: now)
    }

    static func evaluateWithThinkModel(
        context: String,
        input: ReviewFollowUpScanInput,
        settings: AppSettings,
        thinkExecution: ThinkExecution,
        now: Date = Date()
    ) async -> [ReviewFollowUp]? {
        let documents = Array(input.documents.filter { $0.document.status != .archived }.prefix(8))
        let sessions = prepareAgentSessions(input.agentSessions, now: now)
        return await evaluateWithThinkModel(
            context: context,
            documents: documents,
            sessions: sessions,
            settings: settings,
            thinkExecution: thinkExecution,
            now: now)?.followUps
    }

    static func parseModelResponse(
        _ raw: String,
        input: ReviewFollowUpScanInput,
        now: Date = Date()
    ) -> [ReviewFollowUp] {
        parseModelResponseResult(raw, input: input, now: now) ?? []
    }

    static func parseModelResponseResult(
        _ raw: String,
        input: ReviewFollowUpScanInput,
        now: Date = Date()
    ) -> [ReviewFollowUp]? {
        let documents = Array(input.documents.filter { $0.document.status != .archived }.prefix(8))
        let sessions = prepareAgentSessions(input.agentSessions, now: now)
        return parseModelEvaluation(raw, documents: documents, sessions: sessions, now: now)?.followUps
    }

    static func parseModelResponseResult(
        _ raw: String,
        documents: [ReviewDocumentRecord],
        sessions: [PreparedAgentSession],
        now: Date = Date()
    ) -> [ReviewFollowUp]? {
        parseModelEvaluation(raw, documents: documents, sessions: sessions, now: now)?.followUps
    }

    static func parseModelEvaluation(
        _ raw: String,
        documents: [ReviewDocumentRecord],
        sessions: [PreparedAgentSession],
        now: Date = Date()
    ) -> ReviewFollowUpModelEvaluation? {
        let cleaned = extractJSONObject(raw)
        guard let data = cleaned.data(using: .utf8),
              let decoded = try? JSONDecoder().decode(ModelResponse.self, from: data) else {
            return nil
        }
        let docMap = Dictionary(uniqueKeysWithValues: documents.map { ($0.document.id, $0) })
        let sessionMap = Dictionary(uniqueKeysWithValues: sessions.map { ($0.sourceID, $0) })
        let sessionFamilyMap = Dictionary(
            sessions.compactMap { session in
                ReviewFollowUp.sessionFamilyID(from: session.sourceID).map { ($0, session) }
            },
            uniquingKeysWith: { first, _ in first })

        var results: [ReviewFollowUp] = []
        var rawFindingSourceIDs: Set<String> = []
        for item in decoded.followUps {
            let resolvedDoc = docMap[item.sourceID]
            let resolvedSession = resolvedDoc == nil
                ? (sessionMap[item.sourceID]
                    ?? ReviewFollowUp.sessionFamilyID(from: item.sourceID).flatMap({ sessionFamilyMap[$0] }))
                : nil
            if let doc = resolvedDoc {
                rawFindingSourceIDs.insert(doc.document.id)
            } else if let session = resolvedSession {
                rawFindingSourceIDs.insert(session.sourceID)
            }
            guard item.confidence >= ReviewFollowUp.minimumConfidence else { continue }
            let kind = ReviewFollowUpKind(rawValue: item.kind.lowercased()) ?? .missed
            if let doc = resolvedDoc {
                let sKind: ReviewFollowUpSourceKind = doc.document.kind == .result ? .result : .plan
                results.append(makeItem(
                    sourceKind: sKind,
                    sourceID: doc.document.id,
                    sourceHash: doc.currentRevision.revisionHash,
                    sourceLabel: doc.document.title,
                    sourceDeepLink: ReviewDeskDeepLink.document(
                        id: doc.document.id,
                        revisionHash: doc.currentRevision.shortHash).pathString,
                    kind: kind,
                    title: String(item.title.prefix(110)),
                    reason: item.reason,
                    excerpt: item.excerpt,
                    confidence: item.confidence,
                    now: now))
            } else if let session = resolvedSession {
                results.append(makeItem(
                    sourceKind: .session,
                    sourceID: session.sourceID,
                    sourceHash: session.sourceHash,
                    sourceLabel: session.label,
                    sourceDeepLink: nil,
                    kind: kind,
                    title: String(item.title.prefix(110)),
                    reason: item.reason,
                    excerpt: item.excerpt,
                    confidence: item.confidence,
                    now: now))
            }
        }
        results.sort { ReviewFollowUp.isMoreImportant($0, than: $1) }
        let kept = Array(results.prefix(ReviewFollowUp.maxOpenItems))

        var resolvedSourceIDs: Set<String> = []
        for rawSourceID in decoded.resolvedSourceIDs ?? [] {
            let resolvedID: String?
            if let doc = docMap[rawSourceID] {
                resolvedID = doc.document.id
            } else if let session = sessionMap[rawSourceID]
                ?? ReviewFollowUp.sessionFamilyID(from: rawSourceID).flatMap({ sessionFamilyMap[$0] }) {
                resolvedID = session.sourceID
            } else {
                resolvedID = nil
            }
            if let resolvedID, !rawFindingSourceIDs.contains(resolvedID) {
                resolvedSourceIDs.insert(resolvedID)
            }
        }
        return ReviewFollowUpModelEvaluation(followUps: kept, resolvedSourceIDs: resolvedSourceIDs)
    }

    private static func extractJSONObject(_ raw: String) -> String {
        guard let start = raw.firstIndex(of: "{"),
              let end = raw.lastIndex(of: "}"),
              start <= end else {
            return raw
        }
        return String(raw[start...end])
    }
}
