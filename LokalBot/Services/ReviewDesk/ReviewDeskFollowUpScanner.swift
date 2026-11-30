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

enum ReviewDeskFollowUpScanner {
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

    static func scan(
        input: ReviewFollowUpScanInput,
        store: ReviewDeskStore,
        modelEvaluator: ((String) async -> [ReviewFollowUp])? = nil,
        modelSkipReason: String? = nil,
        now: Date = Date()
    ) async throws -> ReviewFollowUpScanSummary {
        var candidates = structuredPass(input: input, now: now)
        let structuredCount = candidates.count
        var modelCount = 0
        var usedModel = false

        if modelSkipReason == nil, let modelEvaluator {
            let promptContext = buildModelContext(input: input)
            if !promptContext.isEmpty {
                usedModel = true
                let modelFound = await modelEvaluator(promptContext)
                modelCount = modelFound.count
                candidates.append(contentsOf: modelFound)
            }
        }

        let report = try store.upsertFollowUps(
            candidates,
            maxNewPerScan: ReviewFollowUp.maxNewItemsPerScan,
            now: now)
        return ReviewFollowUpScanSummary(
            structuredCandidates: structuredCount,
            modelCandidates: modelCount,
            usedModelPass: usedModel,
            modelSkipReason: modelSkipReason,
            report: report)
    }

    static func structuredPass(input: ReviewFollowUpScanInput, now: Date = Date()) -> [ReviewFollowUp] {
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
                            confidence: 0.82,
                            now: now))
                    }
                }
            }
        }

        found.append(contentsOf: comparePlansAndResults(documents: input.documents, now: now))

        for burst in input.agentSessions {
            let hash = ReviewDeskPlanTemplate.sha256Hex(burst.signatureFields.joined(separator: "|"))
            let label = burst.title.isEmpty
                ? "\(burst.agent.displayName) · \(burst.project)"
                : "\(burst.agent.displayName) · \(burst.title)"
            let body = [
                burst.finalReply ?? "",
                burst.actions.map(\.summary).joined(separator: "\n"),
            ].joined(separator: "\n")
            found.append(contentsOf: scanTextBlock(
                text: body,
                sourceKind: .session,
                sourceID: burst.id,
                sourceHash: hash,
                sourceLabel: label,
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
        var inOpenQuestions = false
        var inRisks = false

        for rawLine in lines {
            let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
            let lowered = trimmed.lowercased()
            if trimmed.hasPrefix("#") {
                inOpenQuestions = lowered.contains("open question") || lowered.contains("questions")
                inRisks = lowered.contains("risk")
                continue
            }
            guard !trimmed.isEmpty else { continue }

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

            let isBulletOrQuestion = trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") || trimmed.hasSuffix("?")
            if inOpenQuestions || inRisks, isBulletOrQuestion {
                let body = trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ")
                    ? String(trimmed.dropFirst(2))
                    : trimmed
                if body.count >= 8 {
                    items.append(makeItem(
                        sourceKind: sourceKind,
                        sourceID: sourceID,
                        sourceHash: sourceHash,
                        sourceLabel: sourceLabel,
                        sourceDeepLink: sourceDeepLink,
                        kind: .missed,
                        title: cleanedHeadline(body),
                        reason: inOpenQuestions
                            ? "Open question still unanswered."
                            : "Listed risk or edge case needs verification.",
                        excerpt: trimmed,
                        confidence: inOpenQuestions ? 0.78 : 0.74,
                        now: now))
                }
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
                        confidence: 0.80,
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

    private static func isFailingTestLine(_ lowered: String) -> Bool {
        if lowered.contains("0 failed") || lowered.contains("no failures") || lowered.contains("all tests passed") {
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

    private static func buildModelContext(input: ReviewFollowUpScanInput) -> String {
        var sections: [String] = []
        for rec in input.documents.prefix(8) where rec.document.status != .archived {
            sections.append("""
                [SOURCE kind=\(rec.document.kind.rawValue) id=\(rec.document.id) hash=\(rec.currentRevision.shortHash) title=\(rec.document.title)]
                \(String(rec.currentRevision.sourceMarkdown.prefix(1600)))
                """)
        }
        for burst in input.agentSessions.prefix(6) {
            sections.append("""
                [SOURCE kind=session id=\(burst.id) title=\(burst.title)]
                \(String(burst.evidenceText().prefix(900)))
                """)
        }
        return sections.joined(separator: "\n\n")
    }

    static func evaluateWithThinkModel(
        context: String,
        input: ReviewFollowUpScanInput,
        settings: AppSettings,
        thinkExecution: ThinkExecution
    ) async -> [ReviewFollowUp] {
        guard let engine = try? await thinkExecution.makeTextEngine(
            settings,
            server: .shared,
            priority: .background,
            purpose: "review-desk-follow-ups") else {
            return []
        }
        let systemPrompt = """
            You review coding-agent plans, results, and sessions to surface concrete follow-ups that were missed, \
            left unfinished, or contradict a plan. Return JSON only:
            {"followUps":[{"sourceID":"...","sourceKind":"plan|result|session","kind":"unfinished|missed|contradiction",\
            "title":"short actionable title","reason":"why this needs follow-up","excerpt":"exact short quote","confidence":0.85}]}
            Only return high-signal items with confidence >= 0.70. Return {"followUps":[]} if nothing is missing.
            """
        let options = TextGenerationOptions(maxTokens: 1200, temperature: 0.1)
        guard let raw = try? await engine.generate(
            system: systemPrompt,
            prompt: context,
            context: [],
            options: options) else { return [] }
        return parseModelResponse(raw, input: input)
    }

    static func parseModelResponse(_ raw: String, input: ReviewFollowUpScanInput, now: Date = Date()) -> [ReviewFollowUp] {
        let cleaned = extractJSONObject(raw)
        guard let data = cleaned.data(using: .utf8),
              let decoded = try? JSONDecoder().decode(ModelResponse.self, from: data) else {
            return []
        }
        let docMap = Dictionary(uniqueKeysWithValues: input.documents.map { ($0.document.id, $0) })
        let sessionMap = Dictionary(uniqueKeysWithValues: input.agentSessions.map { ($0.id, $0) })

        var results: [ReviewFollowUp] = []
        for item in decoded.followUps where item.confidence >= ReviewFollowUp.minimumConfidence {
            let kind = ReviewFollowUpKind(rawValue: item.kind.lowercased()) ?? .missed
            if let doc = docMap[item.sourceID] {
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
            } else if let burst = sessionMap[item.sourceID] {
                let hash = ReviewDeskPlanTemplate.sha256Hex(burst.signatureFields.joined(separator: "|"))
                results.append(makeItem(
                    sourceKind: .session,
                    sourceID: burst.id,
                    sourceHash: hash,
                    sourceLabel: burst.title.isEmpty ? burst.project : burst.title,
                    sourceDeepLink: nil,
                    kind: kind,
                    title: String(item.title.prefix(110)),
                    reason: item.reason,
                    excerpt: item.excerpt,
                    confidence: item.confidence,
                    now: now))
            }
        }
        return results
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
