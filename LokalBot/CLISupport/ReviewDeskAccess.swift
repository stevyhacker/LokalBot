import Foundation

struct MCPClientIdentity: Equatable, Hashable, Sendable {
    var name: String
    var version: String?
}

struct ReviewDeskFeatureState: Sendable {
    static let fileName = "review-desk-feature.json"
    static let settingsKey = "lokalbotv3.settings"

    private struct FeaturePayload: Codable {
        var enabled: Bool
    }

    private struct SettingsFlagPayload: Decodable {
        var reviewDeskEnabled: Bool?
    }

    var root: URL

    init(root: URL = SessionLookup.storageRootURL) {
        self.root = root
    }

    var controlDirectory: URL { root.appendingPathComponent("control", isDirectory: true) }
    var stateURL: URL { controlDirectory.appendingPathComponent(Self.fileName) }

    func setEnabled(_ enabled: Bool) throws {
        try FileManager.default.createDirectory(
            at: controlDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: controlDirectory.path)
        let data = try JSONEncoder().encode(FeaturePayload(enabled: enabled))
        try data.write(to: stateURL, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: stateURL.path)
    }

    static func isEnabled(
        root: URL,
        defaults: UserDefaults? = nil
    ) -> Bool {
        if let explicit = readStateFile(root: root), !explicit {
            return false
        }
        let resolvedDefaults: UserDefaults?
        if let defaults {
            resolvedDefaults = defaults
        } else if root.standardizedFileURL == SessionLookup.storageRootURL.standardizedFileURL {
            if let suite = UITestRuntime.defaultsSuiteName {
                resolvedDefaults = UserDefaults(suiteName: suite)
            } else {
                resolvedDefaults = UserDefaults(suiteName: AppIdentifiers.bundleID)
            }
        } else {
            resolvedDefaults = nil
        }
        if let resolvedDefaults {
            guard let data = resolvedDefaults.data(forKey: settingsKey),
                  let decoded = try? JSONDecoder().decode(SettingsFlagPayload.self, from: data) else {
                return false
            }
            return decoded.reviewDeskEnabled == true
        }
        return readStateFile(root: root) ?? false
    }

    private static func readStateFile(root: URL) -> Bool? {
        let url = root.appendingPathComponent("control", isDirectory: true)
            .appendingPathComponent(fileName)
        guard FileManager.default.fileExists(atPath: url.path) else {
            return nil
        }
        guard let data = try? Data(contentsOf: url),
              let payload = try? JSONDecoder().decode(FeaturePayload.self, from: data) else {
            return false
        }
        return payload.enabled
    }
}

struct ReviewDeskAccessGate: Sendable {
    static let markerName = "review-desk-access-enabled"

    var root: URL

    init(root: URL = SessionLookup.storageRootURL) {
        self.root = root
    }

    var controlDirectory: URL { root.appendingPathComponent("control", isDirectory: true) }
    var accessMarkerURL: URL { controlDirectory.appendingPathComponent(Self.markerName) }

    var hasAccessMarker: Bool {
        FileManager.default.fileExists(atPath: accessMarkerURL.path)
    }

    var isEnabled: Bool {
        ReviewDeskFeatureState.isEnabled(root: root) && hasAccessMarker
    }

    func enable() throws {
        try FileManager.default.createDirectory(
            at: controlDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: controlDirectory.path)
        try Data(UUID().uuidString.utf8).write(to: accessMarkerURL, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: accessMarkerURL.path)
    }

    func disable() throws {
        guard FileManager.default.fileExists(atPath: accessMarkerURL.path) else { return }
        try FileManager.default.removeItem(at: accessMarkerURL)
    }
}

struct ReviewDeskSubmitAgentGrant: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String
    var label: String
    var allowed: Bool
    var firstSeenAt: Date
    var lastSubmittedAt: Date?
}

struct ReviewDeskSubmitPolicy: Codable, Equatable, Sendable {
    var enabled: Bool = false
    var agents: [ReviewDeskSubmitAgentGrant] = []
}

enum ReviewDeskSubmitAuthResult: Equatable, Sendable {
    case authorized(ReviewDeskSubmitAgentGrant)
    case disabled
    case unauthorized(agentID: String)
}

struct ReviewDeskSubmitGate: Sendable {
    static let policyFileName = "review-desk-submit.json"

    var root: URL

    init(root: URL = SessionLookup.storageRootURL) {
        self.root = root
    }

    var controlDirectory: URL { root.appendingPathComponent("control", isDirectory: true) }
    var policyURL: URL { controlDirectory.appendingPathComponent(Self.policyFileName) }

    func loadPolicy() -> ReviewDeskSubmitPolicy {
        guard let data = try? Data(contentsOf: policyURL) else { return ReviewDeskSubmitPolicy() }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return (try? decoder.decode(ReviewDeskSubmitPolicy.self, from: data)) ?? ReviewDeskSubmitPolicy()
    }

    func savePolicy(_ policy: ReviewDeskSubmitPolicy) throws {
        try FileManager.default.createDirectory(
            at: controlDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: controlDirectory.path)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        encoder.dateEncodingStrategy = .iso8601
        let data = try encoder.encode(policy)
        try data.write(to: policyURL, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: policyURL.path)
    }

    var isEnabled: Bool {
        ReviewDeskFeatureState.isEnabled(root: root) && loadPolicy().enabled
    }

    func setEnabled(_ enabled: Bool) throws {
        var policy = loadPolicy()
        policy.enabled = enabled
        try savePolicy(policy)
    }

    func setAgentGrant(id: String, label: String? = nil, allowed: Bool, now: Date = Date()) throws {
        let normalized = Self.normalizeAgentID(id)
        guard !normalized.isEmpty else { return }
        var policy = loadPolicy()
        if let idx = policy.agents.firstIndex(where: { $0.id == normalized }) {
            policy.agents[idx].allowed = allowed
            if let label, !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                policy.agents[idx].label = label.trimmingCharacters(in: .whitespacesAndNewlines)
            }
        } else {
            let resolvedLabel = (label?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
                ? label!.trimmingCharacters(in: .whitespacesAndNewlines)
                : Self.defaultLabel(for: normalized)
            policy.agents.append(ReviewDeskSubmitAgentGrant(
                id: normalized,
                label: resolvedLabel,
                allowed: allowed,
                firstSeenAt: now,
                lastSubmittedAt: nil))
        }
        try savePolicy(policy)
    }

    func removeAgent(id: String) throws {
        let normalized = Self.normalizeAgentID(id)
        var policy = loadPolicy()
        policy.agents.removeAll { $0.id == normalized }
        try savePolicy(policy)
    }

    func authorize(
        rawAgentID: String?,
        displayLabel: String? = nil,
        featureEnabled: Bool? = nil,
        now: Date = Date()
    ) -> ReviewDeskSubmitAuthResult {
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root) else {
            return .disabled
        }
        var policy = loadPolicy()
        guard policy.enabled else { return .disabled }
        let normalized = Self.normalizeAgentID(rawAgentID ?? "")
        guard !normalized.isEmpty else { return .unauthorized(agentID: "unknown") }

        if let idx = policy.agents.firstIndex(where: { $0.id == normalized }) {
            if policy.agents[idx].allowed {
                policy.agents[idx].lastSubmittedAt = now
                try? savePolicy(policy)
                return .authorized(policy.agents[idx])
            }
            return .unauthorized(agentID: normalized)
        }

        let label = (displayLabel?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            ? displayLabel!.trimmingCharacters(in: .whitespacesAndNewlines)
            : Self.defaultLabel(for: normalized)
        if policy.agents.count < 64 {
            policy.agents.append(ReviewDeskSubmitAgentGrant(
                id: normalized,
                label: label,
                allowed: false,
                firstSeenAt: now,
                lastSubmittedAt: nil))
            try? savePolicy(policy)
        }
        return .unauthorized(agentID: normalized)
    }

    static func normalizeAgentID(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmed.isEmpty else { return "" }
        if trimmed == "claude" || trimmed == "claude code" || trimmed == "claude-code" || trimmed.contains("claude-code") {
            return "claude-code"
        }
        if trimmed == "codex" || trimmed == "openai-codex" || trimmed == "codex-cli" || trimmed.contains("codex") {
            return "codex"
        }
        var out = ""
        var prevDash = false
        for scalar in trimmed.unicodeScalars {
            if CharacterSet.alphanumerics.contains(scalar) {
                out.append(Character(scalar))
                prevDash = false
            } else if !prevDash && !out.isEmpty {
                out.append("-")
                prevDash = true
            }
        }
        return out.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
    }

    static func defaultLabel(for normalizedID: String) -> String {
        switch normalizedID {
        case "claude-code": "Claude Code"
        case "codex": "Codex"
        default: normalizedID
        }
    }
}

enum ReviewDeskTools {
    static let readDisabledMessage =
        "External agent access to Review Desk is off. The user can turn it on in "
        + AgentReadAccessCopy.path(ticking: "Review Desk") + "."

    static let submitDisabledMessage =
        "Agent submissions to Review Desk are off. The user can turn on \"Allow agents to submit to Review Desk\" in "
        + "Settings → AI agents (External Agents) and grant this client."

    static func submitUnauthorizedMessage(agentID: String) -> String {
        "Agent \"\(agentID)\" is not granted permission to submit to Review Desk. "
            + "The user can allow \"\(agentID)\" under Settings → AI agents → Allow agents to submit to Review Desk."
    }

    static func listDocs(
        root: URL,
        kind: String? = nil,
        status: String? = nil,
        limit: Int = 30,
        featureEnabled: Bool? = nil
    ) -> ToolResult {
        let gate = ReviewDeskAccessGate(root: root)
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root), gate.hasAccessMarker else {
            return .error(.reviewDeskAccessDisabled, readDisabledMessage)
        }
        let kindFilter: ReviewDocumentKind?
        if let kind, !kind.isEmpty, kind != "all" {
            let normalized = kind == "spec" || kind == "specs" ? "plan" : kind
            guard let parsed = ReviewDocumentKind(rawValue: normalized) else {
                return .error(.invalidArguments, "Unknown kind \"\(kind)\". Expected plan, result, meeting, project, file, or session.")
            }
            kindFilter = parsed
        } else {
            kindFilter = nil
        }
        let statusFilter: ReviewDocumentStatus?
        if let status, !status.isEmpty, status != "all" {
            guard let parsed = ReviewDocumentStatus(rawValue: status) else {
                return .error(.invalidArguments, "Unknown status \"\(status)\". Expected ready, reviewed, archived, or handedOff.")
            }
            statusFilter = parsed
        } else {
            statusFilter = nil
        }

        let store = ReviewDeskStore(root: root)
        guard store.databaseExists else {
            return .text(encodeJSON(.object(["documents": .array([]), "count": 0])))
        }
        do {
            let records = try store.listDocumentRecords(
                kind: kindFilter,
                status: statusFilter,
                includeArchived: statusFilter == .archived || status == "all")
            let limited = Array(records.prefix(max(1, min(100, limit))))
            let items: [JSONValue] = limited.map { rec in
                var obj: [String: JSONValue] = [
                    "id": .string(rec.document.id),
                    "title": .string(rec.document.title),
                    "kind": .string(rec.document.kind.rawValue),
                    "status": .string(rec.document.status.rawValue),
                    "sourceKind": .string(rec.document.sourceKind.rawValue),
                    "sourceLabel": .string(rec.document.sourceLabel),
                    "currentRevisionHash": .string(rec.currentRevision.revisionHash),
                    "shortHash": .string(rec.currentRevision.shortHash),
                    "pageCount": .number(Double(rec.currentRevision.pageCount)),
                    "laidOutPageCount": .number(Double(rec.currentRevision.laidOutPageCount)),
                    "truncated": .bool(rec.currentRevision.truncated),
                    "annotationCount": .number(Double(rec.annotationCount)),
                    "revisionCount": .number(Double(rec.revisionSummaries.count)),
                    "deepLink": .string(ReviewDeskDeepLink.document(
                        id: rec.document.id,
                        revisionHash: rec.currentRevision.shortHash).pathString),
                    "updatedAt": .string(iso8601(rec.document.updatedAt)),
                ]
                if let proj = rec.document.projectName { obj["project"] = .string(proj) }
                if let link = rec.document.sourceDeepLink { obj["sourceDeepLink"] = .string(link) }
                return .object(obj)
            }
            return .text(encodeJSON(.object([
                "count": .number(Double(items.count)),
                "documents": .array(items),
            ])))
        } catch {
            return .error(.invalidArguments, error.localizedDescription)
        }
    }

    static func getDoc(
        root: URL,
        id: String,
        revisionHash: String? = nil,
        featureEnabled: Bool? = nil
    ) -> ToolResult {
        let gate = ReviewDeskAccessGate(root: root)
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root), gate.hasAccessMarker else {
            return .error(.reviewDeskAccessDisabled, readDisabledMessage)
        }
        let store = ReviewDeskStore(root: root)
        do {
            guard let record = try store.documentRecord(id: id) else {
                return .error(.reviewDocNotFound, "No Review Desk document with id \"\(id)\".")
            }
            let revision: ReviewRevision
            if let revisionHash, !revisionHash.isEmpty {
                guard let found = try store.revision(documentID: id, shortOrFullHash: revisionHash) else {
                    return .error(.reviewDocNotFound, "No revision \"\(revisionHash)\" on document \"\(id)\".")
                }
                revision = found
            } else {
                revision = record.currentRevision
            }
            let annotations = try store.annotations(documentID: id, revisionHash: revision.revisionHash)
            let revItems: [JSONValue] = record.revisionSummaries.map { summary in
                var obj: [String: JSONValue] = [
                    "revisionHash": .string(summary.revisionHash),
                    "shortHash": .string(summary.shortHash),
                    "pageCount": .number(Double(summary.pageCount)),
                    "truncated": .bool(summary.truncated),
                    "annotationCount": .number(Double(summary.annotationCount)),
                    "createdAt": .string(iso8601(summary.createdAt)),
                ]
                if let rem = summary.remainderHash { obj["remainderHash"] = .string(rem) }
                return .object(obj)
            }
            let pageItems: [JSONValue] = revision.pages.map { page in
                .object([
                    "pageNumber": .number(Double(page.pageIndex + 1)),
                    "plainText": .string(page.plainText),
                    "widthPoints": .number(page.widthPoints),
                    "heightPoints": .number(page.heightPoints),
                ])
            }
            var payload: [String: JSONValue] = [
                "id": .string(record.document.id),
                "title": .string(record.document.title),
                "kind": .string(record.document.kind.rawValue),
                "status": .string(record.document.status.rawValue),
                "sourceKind": .string(record.document.sourceKind.rawValue),
                "sourceID": .string(record.document.sourceID),
                "sourceLabel": .string(record.document.sourceLabel),
                "revisionHash": .string(revision.revisionHash),
                "shortHash": .string(revision.shortHash),
                "pagePreset": .string(revision.pagePreset.rawValue),
                "pageCount": .number(Double(revision.pageCount)),
                "laidOutPageCount": .number(Double(revision.laidOutPageCount)),
                "overOnePageWarning": .bool(revision.overOnePageWarning),
                "truncated": .bool(revision.truncated),
                "markdown": .string(revision.sourceMarkdown),
                "pages": .array(pageItems),
                "annotationCount": .number(Double(annotations.count)),
                "revisions": .array(revItems),
                "deepLink": .string(ReviewDeskDeepLink.document(
                    id: record.document.id,
                    revisionHash: revision.shortHash).pathString),
            ]
            if let rem = revision.remainderHash { payload["remainderHash"] = .string(rem) }
            if let proj = record.document.projectName { payload["project"] = .string(proj) }
            if let link = record.document.sourceDeepLink { payload["sourceDeepLink"] = .string(link) }
            return .text(encodeJSON(.object(payload)))
        } catch {
            return .error(.invalidArguments, error.localizedDescription)
        }
    }

    static func getAnnotations(
        root: URL,
        id: String,
        revisionHash: String? = nil,
        outputDirectory: URL? = nil,
        includeImages: Bool = false,
        featureEnabled: Bool? = nil
    ) -> ToolResult {
        let gate = ReviewDeskAccessGate(root: root)
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root), gate.hasAccessMarker else {
            return .error(.reviewDeskAccessDisabled, readDisabledMessage)
        }
        let store = ReviewDeskStore(root: root)
        do {
            guard let record = try store.documentRecord(id: id) else {
                return .error(.reviewDocNotFound, "No Review Desk document with id \"\(id)\".")
            }
            let revision: ReviewRevision
            if let revisionHash, !revisionHash.isEmpty {
                guard let found = try store.revision(documentID: id, shortOrFullHash: revisionHash) else {
                    return .error(.reviewDocNotFound, "No revision \"\(revisionHash)\" on document \"\(id)\".")
                }
                revision = found
            } else {
                revision = record.currentRevision
            }
            let annotations = try store.annotations(documentID: id, revisionHash: revision.revisionHash)
            let pdfData = store.loadPDFBlob(relativePath: revision.pdfRelativePath)
            var temporaryImageDirectory: URL?
            defer {
                if let temporaryImageDirectory {
                    try? FileManager.default.removeItem(at: temporaryImageDirectory)
                }
            }
            let renderedImages: [ReviewRenderedPageImage]
            if includeImages {
                let targetDir: URL
                if let outputDirectory {
                    targetDir = outputDirectory
                } else {
                    let temp = FileManager.default.temporaryDirectory
                        .appendingPathComponent("lokalbot-review-ann-\(UUID().uuidString)", isDirectory: true)
                    try FileManager.default.createDirectory(
                        at: temp,
                        withIntermediateDirectories: true,
                        attributes: [.posixPermissions: 0o700])
                    temporaryImageDirectory = temp
                    targetDir = temp
                }
                renderedImages = try ReviewDeskFeedbackFormatter.renderAnnotatedPageImages(
                    document: record.document,
                    revision: revision,
                    annotations: annotations,
                    pdfSourceData: pdfData,
                    outputDirectory: targetDir,
                    includeAllPages: false)
            } else {
                renderedImages = []
            }
            let imagePathByPage: [Int: String] = outputDirectory != nil
                ? Dictionary(uniqueKeysWithValues: renderedImages.map { ($0.pageIndex, $0.fileURL.path) })
                : [:]
            let markdown = ReviewDeskFeedbackFormatter.markdown(
                document: record.document,
                revision: revision,
                annotations: annotations,
                imagePathsByPage: imagePathByPage)

            let annValues: [JSONValue] = annotations.map { ann in
                var obj: [String: JSONValue] = [
                    "id": .string(ann.id),
                    "revisionHash": .string(ann.revisionHash),
                    "page": .number(Double(ann.pageIndex + 1)),
                    "kind": .string(ann.kind.rawValue),
                    "hasInk": .bool(!ann.strokes.isEmpty),
                    "strokeCount": .number(Double(ann.strokes.count)),
                    "transcriptionAccepted": .bool(ann.transcriptionAccepted),
                    "createdAt": .string(iso8601(ann.createdAt)),
                ]
                if let typed = ann.typedText { obj["typedText"] = .string(typed) }
                if let transcribed = ann.transcribedText { obj["transcribedText"] = .string(transcribed) }
                if let note = ann.effectiveNoteText { obj["note"] = .string(note) }
                if let excerpt = ann.excerpt { obj["excerpt"] = .string(excerpt) }
                if let range = ann.textRange {
                    obj["textRange"] = .object([
                        "blockID": .string(range.blockID),
                        "startOffset": .number(Double(range.startOffset)),
                        "endOffset": .number(Double(range.endOffset)),
                    ])
                }
                if let bounds = ann.effectiveBounds {
                    obj["rect"] = .object([
                        "x": .number(bounds.x),
                        "y": .number(bounds.y),
                        "width": .number(bounds.width),
                        "height": .number(bounds.height),
                    ])
                }
                if let device = ann.sourceDevice { obj["sourceDevice"] = .string(device) }
                return .object(obj)
            }

            let imageValues: [JSONValue] = renderedImages.map { img in
                var entry: [String: JSONValue] = [
                    "page": .number(Double(img.pageNumber)),
                    "mimeType": "image/png",
                ]
                if outputDirectory != nil {
                    entry["path"] = .string(img.fileURL.path)
                }
                return .object(entry)
            }

            let jsonString = encodeJSON(.object([
                "documentID": .string(record.document.id),
                "title": .string(record.document.title),
                "revisionHash": .string(revision.revisionHash),
                "shortHash": .string(revision.shortHash),
                "status": .string(record.document.status.rawValue),
                "annotationCount": .number(Double(annotations.count)),
                "annotations": .array(annValues),
                "pageImages": .array(imageValues),
                "feedbackMarkdown": .string(markdown),
            ]))

            if let outputDirectory {
                let sidecar = outputDirectory.appendingPathComponent(
                    "\(record.document.id)-\(revision.shortHash)-annotations.json")
                try Data(jsonString.utf8).write(to: sidecar, options: .atomic)
            }

            let imageContents = renderedImages.map {
                ToolResult.ImageContent(data: $0.pngData.base64EncodedString(), mimeType: "image/png")
            }
            return ToolResult(text: jsonString, isError: false, images: imageContents)
        } catch {
            return .error(.invalidArguments, error.localizedDescription)
        }
    }

    static func listFollowUps(
        root: URL,
        status: String? = "open",
        limit: Int = 30,
        featureEnabled: Bool? = nil
    ) -> ToolResult {
        let gate = ReviewDeskAccessGate(root: root)
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root), gate.hasAccessMarker else {
            return .error(.reviewDeskAccessDisabled, readDisabledMessage)
        }
        let statusFilter: ReviewFollowUpStatus?
        if let status, !status.isEmpty, status != "all" {
            let normalized = status == "handed_off" ? "handedOff" : status
            guard let parsed = ReviewFollowUpStatus(rawValue: normalized) else {
                return .error(.invalidArguments, "Unknown status \"\(status)\". Expected open, dismissed, handed_off, or all.")
            }
            statusFilter = parsed
        } else {
            statusFilter = nil
        }

        let store = ReviewDeskStore(root: root)
        guard store.databaseExists else {
            return .text(encodeJSON(.object(["count": 0, "followUps": .array([])])))
        }
        do {
            let items = try store.listFollowUps(status: statusFilter)
                .filter { $0.confidence >= ReviewFollowUp.minimumConfidence }
                .prefix(max(1, min(100, limit)))
            let rows = items.map(followUpJSON)
            return .text(encodeJSON(.object([
                "count": .number(Double(rows.count)),
                "followUps": .array(rows),
            ])))
        } catch {
            return .error(.invalidArguments, error.localizedDescription)
        }
    }

    static func getFollowUp(
        root: URL,
        id: String,
        featureEnabled: Bool? = nil
    ) -> ToolResult {
        let gate = ReviewDeskAccessGate(root: root)
        guard featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root), gate.hasAccessMarker else {
            return .error(.reviewDeskAccessDisabled, readDisabledMessage)
        }
        let store = ReviewDeskStore(root: root)
        do {
            guard let item = try store.followUp(id: id) else {
                return .error(.reviewFollowUpNotFound, "No follow-up with id \"\(id)\".")
            }
            return .text(encodeJSON(followUpJSON(item)))
        } catch {
            return .error(.invalidArguments, error.localizedDescription)
        }
    }

    static func submitDoc(
        root: URL,
        rawAgentID: String?,
        agentLabel: String? = nil,
        markdown: String,
        kindRaw: String? = nil,
        title: String? = nil,
        project: String? = nil,
        sourceSessionID: String? = nil,
        featureEnabled: Bool? = nil,
        now: Date = Date()
    ) -> ToolResult {
        let submitGate = ReviewDeskSubmitGate(root: root)
        let store = ReviewDeskStore(root: root)
        let trimmed = markdown.trimmingCharacters(in: .whitespacesAndNewlines)
        let front = ReviewDeskPaginator.parseFrontMatter(markdown)
        let resolvedKind: ReviewDocumentKind
        if let kindRaw, !kindRaw.isEmpty {
            let lowered = kindRaw.lowercased()
            if lowered == "plan" || lowered == "spec" {
                resolvedKind = .plan
            } else if lowered == "result" {
                resolvedKind = .result
            } else {
                return .error(.invalidArguments, "kind must be \"plan\" or \"result\".")
            }
        } else if let fmKind = front.kind, fmKind == .plan || fmKind == .result {
            resolvedKind = fmKind
        } else {
            resolvedKind = .plan
        }

        let inferredTitle = (title?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            ? title!.trimmingCharacters(in: .whitespacesAndNewlines)
            : ReviewDeskPaginator.inferTitle(from: front, fallback: "Untitled \(resolvedKind.rawValue)")

        let auth = submitGate.authorize(
            rawAgentID: rawAgentID,
            displayLabel: agentLabel,
            featureEnabled: featureEnabled,
            now: now)
        switch auth {
        case .disabled:
            if featureEnabled ?? ReviewDeskFeatureState.isEnabled(root: root) {
                let fallbackHash = ReviewDeskPlanTemplate.shortHash(ReviewDeskPlanTemplate.sha256Hex(trimmed))
                try? store.appendSubmitLog(ReviewSubmitLogEntry(
                    timestamp: now,
                    agentID: ReviewDeskSubmitGate.normalizeAgentID(rawAgentID ?? "unknown"),
                    agentLabel: agentLabel ?? rawAgentID ?? "unknown",
                    title: inferredTitle,
                    contentHash: fallbackHash,
                    kind: resolvedKind,
                    outcome: .rejected,
                    laidOutPageCount: 0,
                    rejectionReason: "review_submit_disabled"))
            }
            return .error(.reviewSubmitDisabled, submitDisabledMessage)
        case .unauthorized(let agentID):
            let fallbackHash = ReviewDeskPlanTemplate.shortHash(ReviewDeskPlanTemplate.sha256Hex(trimmed))
            try? store.appendSubmitLog(ReviewSubmitLogEntry(
                timestamp: now,
                agentID: agentID,
                agentLabel: agentLabel ?? ReviewDeskSubmitGate.defaultLabel(for: agentID),
                title: inferredTitle,
                contentHash: fallbackHash,
                kind: resolvedKind,
                outcome: .rejected,
                laidOutPageCount: 0,
                rejectionReason: "review_submit_unauthorized"))
            return .error(.reviewSubmitUnauthorized, submitUnauthorizedMessage(agentID: agentID))
        case .authorized(let grant):
            guard !trimmed.isEmpty else {
                try? store.appendSubmitLog(ReviewSubmitLogEntry(
                    timestamp: now,
                    agentID: grant.id,
                    agentLabel: grant.label,
                    title: inferredTitle,
                    contentHash: "",
                    kind: resolvedKind,
                    outcome: .rejected,
                    laidOutPageCount: 0,
                    rejectionReason: "empty_body"))
                return .error(.invalidArguments, "Submitted Markdown body cannot be empty.")
            }

            let paginated = ReviewDeskPaginator.paginateMarkdown(
                markdown,
                fallbackTitle: inferredTitle,
                preset: .a5,
                enforcePlanBudget: true)

            if let existing = try? store.findExistingAgentSubmission(
                agentID: grant.id,
                contentHash: paginated.revisionHash) {
                try? store.appendSubmitLog(ReviewSubmitLogEntry(
                    timestamp: now,
                    agentID: grant.id,
                    agentLabel: grant.label,
                    title: existing.document.title,
                    contentHash: paginated.revisionHash,
                    kind: resolvedKind,
                    outcome: .deduplicated,
                    laidOutPageCount: paginated.laidOutPageCount))
                return .text(encodeJSON(submitResponseJSON(
                    document: existing.document,
                    revision: existing.currentRevision,
                    deduplicated: true,
                    agentID: grant.id)))
            }

            let sourceKind: ReviewSourceKind = resolvedKind == .result ? .agentResult : .agentPlan
            let slugKey = ReviewFollowUp.normalizeClaim(inferredTitle)
                .replacingOccurrences(of: " ", with: "-")
            let sessionPart = sourceSessionID?.trimmingCharacters(in: .whitespacesAndNewlines)
            let sourceID = "\(grant.id):\(resolvedKind.rawValue):\(sessionPart?.isEmpty == false ? sessionPart! : String(slugKey.prefix(48)))"
            let sourceLabel = [grant.label, project ?? front.project].compactMap { $0 }.joined(separator: " · ")

            do {
                let outcome = try store.upsertMarkdownDocument(
                    title: inferredTitle,
                    markdown: markdown,
                    kind: resolvedKind,
                    sourceKind: sourceKind,
                    sourceID: sourceID,
                    sourceLabel: sourceLabel.isEmpty ? grant.label : sourceLabel,
                    sourceDeepLink: sessionPart.map { "lokalbot-session://\($0)" },
                    projectName: project ?? front.project,
                    preset: .a5,
                    enforcePlanBudget: true,
                    now: now)
                let logOutcome: ReviewSubmitOutcome = outcome.deduplicated
                    ? .deduplicated
                    : (outcome.revision.truncated ? .truncated : .accepted)
                try? store.appendSubmitLog(ReviewSubmitLogEntry(
                    timestamp: now,
                    agentID: grant.id,
                    agentLabel: grant.label,
                    title: outcome.document.title,
                    contentHash: outcome.revision.revisionHash,
                    kind: resolvedKind,
                    outcome: logOutcome,
                    laidOutPageCount: outcome.revision.laidOutPageCount))
                return .text(encodeJSON(submitResponseJSON(
                    document: outcome.document,
                    revision: outcome.revision,
                    deduplicated: outcome.deduplicated,
                    agentID: grant.id)))
            } catch {
                return .error(.invalidArguments, error.localizedDescription)
            }
        }
    }

    private static func submitResponseJSON(
        document: ReviewDocument,
        revision: ReviewRevision,
        deduplicated: Bool,
        agentID: String
    ) -> JSONValue {
        var warnings: [JSONValue] = []
        if revision.overOnePageWarning {
            warnings.append(.string("over_one_page"))
        }
        if revision.truncated {
            warnings.append(.string("truncated_at_two_pages"))
        }
        var obj: [String: JSONValue] = [
            "documentID": .string(document.id),
            "title": .string(document.title),
            "kind": .string(document.kind.rawValue),
            "status": .string(document.status.rawValue),
            "agentID": .string(agentID),
            "revisionHash": .string(revision.revisionHash),
            "shortHash": .string(revision.shortHash),
            "pageCount": .number(Double(revision.pageCount)),
            "laidOutPageCount": .number(Double(revision.laidOutPageCount)),
            "overOnePageWarning": .bool(revision.overOnePageWarning),
            "truncated": .bool(revision.truncated),
            "deduplicated": .bool(deduplicated),
            "warnings": .array(warnings),
            "deepLink": .string(ReviewDeskDeepLink.document(
                id: document.id,
                revisionHash: revision.shortHash).pathString),
        ]
        if let rem = revision.remainderHash {
            obj["remainderHash"] = .string(rem)
        }
        return .object(obj)
    }

    private static func followUpJSON(_ item: ReviewFollowUp) -> JSONValue {
        var obj: [String: JSONValue] = [
            "id": .string(item.id),
            "title": .string(item.title),
            "kind": .string(item.kind.rawValue),
            "reason": .string(item.reason),
            "excerpt": .string(item.excerpt),
            "confidence": .number(item.confidence),
            "status": .string(item.status.rawValue),
            "sourceKind": .string(item.sourceKind.rawValue),
            "sourceID": .string(item.sourceID),
            "sourceHash": .string(item.sourceHash),
            "sourceLabel": .string(item.sourceLabel),
            "deepLink": .string(ReviewDeskDeepLink.followUp(id: item.id).pathString),
            "updatedAt": .string(iso8601(item.updatedAt)),
        ]
        if let link = item.sourceDeepLink { obj["sourceDeepLink"] = .string(link) }
        if let note = item.note { obj["note"] = .string(note) }
        if let handedOffTo = item.handedOffTo { obj["handedOffTo"] = .string(handedOffTo) }
        return .object(obj)
    }

    private static func iso8601(_ date: Date) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.string(from: date)
    }

    private static func encodeJSON(_ value: JSONValue) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(value) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}
