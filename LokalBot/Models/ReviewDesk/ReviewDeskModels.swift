import CryptoKit
import Foundation

enum ReviewDocumentKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case plan
    case result
    case meeting
    case project
    case file
    case session

    var id: String { rawValue }

    var badgeLabel: String {
        switch self {
        case .plan: "PLAN"
        case .result: "RESULT"
        case .meeting: "MEETING"
        case .project: "PROJECT"
        case .file: "FILE"
        case .session: "SESSION"
        }
    }

    var isPlanBudgeted: Bool {
        self == .plan || self == .result
    }
}

enum ReviewDocumentStatus: String, Codable, CaseIterable, Identifiable, Sendable {
    case ready
    case reviewed
    case archived
    case handedOff

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .ready: "Ready for review"
        case .reviewed: "Reviewed"
        case .archived: "Archived"
        case .handedOff: "Handed off"
        }
    }
}

enum ReviewSourceKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case meeting
    case project
    case agentPlan
    case agentResult
    case agentSession
    case agentNote
    case file

    var id: String { rawValue }
}

enum ReviewPagePreset: String, Codable, CaseIterable, Identifiable, Sendable {
    case a5
    case eink10

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .a5: "A5 Portrait (148 × 210 mm)"
        case .eink10: "SuperNote / reMarkable (10.3\" 3:4)"
        }
    }

    var widthPoints: Double {
        switch self {
        case .a5: 148.0 * 72.0 / 25.4
        case .eink10: 156.0 * 72.0 / 25.4
        }
    }

    var heightPoints: Double {
        switch self {
        case .a5: 210.0 * 72.0 / 25.4
        case .eink10: 208.0 * 72.0 / 25.4
        }
    }

    var marginPoints: Double {
        20.0 * 72.0 / 25.4
    }

    var footerHeightPoints: Double {
        24.0
    }
}

enum ReviewExportStyle: String, Codable, CaseIterable, Identifiable, Sendable {
    case screen
    case einkPrint

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .screen: "Screen / Archive"
        case .einkPrint: "E-ink / Print (High Contrast)"
        }
    }
}

enum ReviewInkExportMode: String, Codable, CaseIterable, Identifiable, Sendable {
    case flattened
    case layered

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .flattened: "Flattened ink"
        case .layered: "Layered PDF annotations"
        }
    }
}

struct ReviewNormalizedPoint: Codable, Equatable, Hashable, Sendable {
    var x: Double
    var y: Double

    var clamped: ReviewNormalizedPoint {
        ReviewNormalizedPoint(
            x: min(1.0, max(0.0, x)),
            y: min(1.0, max(0.0, y)))
    }
}

struct ReviewNormalizedRect: Codable, Equatable, Hashable, Sendable {
    var x: Double
    var y: Double
    var width: Double
    var height: Double

    var clamped: ReviewNormalizedRect {
        let cx = min(1.0, max(0.0, x))
        let cy = min(1.0, max(0.0, y))
        let cw = min(1.0 - cx, max(0.0, width))
        let ch = min(1.0 - cy, max(0.0, height))
        return ReviewNormalizedRect(x: cx, y: cy, width: cw, height: ch)
    }

    func intersects(_ other: ReviewNormalizedRect) -> Bool {
        let maxX = x + width
        let maxY = y + height
        let otherMaxX = other.x + other.width
        let otherMaxY = other.y + other.height
        return x <= otherMaxX && maxX >= other.x && y <= otherMaxY && maxY >= other.y
    }

    func contains(_ point: ReviewNormalizedPoint) -> Bool {
        point.x >= x && point.x <= x + width && point.y >= y && point.y <= y + height
    }
}

enum ReviewInkTool: String, Codable, CaseIterable, Sendable {
    case pen
    case highlighter
}

enum ReviewInkColor: String, Codable, CaseIterable, Identifiable, Sendable {
    case ink
    case crimson
    case cobalt
    case amber
    case sage

    var id: String { rawValue }

    var rgbComponents: (r: Double, g: Double, b: Double) {
        switch self {
        case .ink: (0.12, 0.13, 0.16)
        case .crimson: (0.76, 0.19, 0.18)
        case .cobalt: (0.14, 0.36, 0.72)
        case .amber: (0.93, 0.72, 0.15)
        case .sage: (0.16, 0.52, 0.36)
        }
    }
}

struct ReviewInkStroke: Codable, Equatable, Hashable, Sendable, Identifiable {
    var id: String
    var tool: ReviewInkTool
    var color: ReviewInkColor
    var widthNormalized: Double
    var points: [ReviewNormalizedPoint]

    init(
        id: String = UUID().uuidString.lowercased(),
        tool: ReviewInkTool,
        color: ReviewInkColor,
        widthNormalized: Double,
        points: [ReviewNormalizedPoint]
    ) {
        self.id = id
        self.tool = tool
        self.color = color
        self.widthNormalized = widthNormalized
        self.points = points
    }

    var boundingRect: ReviewNormalizedRect? {
        guard let first = points.first else { return nil }
        var minX = first.x
        var maxX = first.x
        var minY = first.y
        var maxY = first.y
        for pt in points.dropFirst() {
            minX = min(minX, pt.x)
            maxX = max(maxX, pt.x)
            minY = min(minY, pt.y)
            maxY = max(maxY, pt.y)
        }
        let pad = max(0.004, widthNormalized)
        return ReviewNormalizedRect(
            x: max(0.0, minX - pad),
            y: max(0.0, minY - pad),
            width: min(1.0, maxX - minX + pad * 2),
            height: min(1.0, maxY - minY + pad * 2)).clamped
    }
}

struct ReviewTextRange: Codable, Equatable, Hashable, Sendable {
    var blockID: String
    var startOffset: Int
    var endOffset: Int
}

enum ReviewAnnotationKind: String, Codable, CaseIterable, Sendable {
    case ink
    case highlight
    case typedNote
    case importedPDF
}

struct ReviewAnnotation: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String
    var documentID: String
    var revisionHash: String
    var pageIndex: Int
    var kind: ReviewAnnotationKind
    var rect: ReviewNormalizedRect?
    var strokes: [ReviewInkStroke]
    var pencilKitDataBase64: String?
    var textRange: ReviewTextRange?
    var excerpt: String?
    var typedText: String?
    var transcribedText: String?
    var transcriptionAccepted: Bool
    var createdAt: Date
    var updatedAt: Date
    var sourceDevice: String?

    init(
        id: String = UUID().uuidString.lowercased(),
        documentID: String,
        revisionHash: String,
        pageIndex: Int,
        kind: ReviewAnnotationKind,
        rect: ReviewNormalizedRect? = nil,
        strokes: [ReviewInkStroke] = [],
        pencilKitDataBase64: String? = nil,
        textRange: ReviewTextRange? = nil,
        excerpt: String? = nil,
        typedText: String? = nil,
        transcribedText: String? = nil,
        transcriptionAccepted: Bool = false,
        createdAt: Date = Date(),
        updatedAt: Date = Date(),
        sourceDevice: String? = nil
    ) {
        self.id = id
        self.documentID = documentID
        self.revisionHash = revisionHash
        self.pageIndex = pageIndex
        self.kind = kind
        self.rect = rect
        self.strokes = strokes
        self.pencilKitDataBase64 = pencilKitDataBase64
        self.textRange = textRange
        self.excerpt = excerpt
        self.typedText = typedText
        self.transcribedText = transcribedText
        self.transcriptionAccepted = transcriptionAccepted
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.sourceDevice = sourceDevice
    }

    var effectiveNoteText: String? {
        if let typed = typedText?.trimmingCharacters(in: .whitespacesAndNewlines), !typed.isEmpty {
            return typed
        }
        if transcriptionAccepted,
           let transcribed = transcribedText?.trimmingCharacters(in: .whitespacesAndNewlines),
           !transcribed.isEmpty {
            return transcribed
        }
        return nil
    }

    var effectiveBounds: ReviewNormalizedRect? {
        if let rect { return rect }
        let boxes = strokes.compactMap(\.boundingRect)
        guard let first = boxes.first else { return nil }
        var minX = first.x
        var minY = first.y
        var maxX = first.x + first.width
        var maxY = first.y + first.height
        for box in boxes.dropFirst() {
            minX = min(minX, box.x)
            minY = min(minY, box.y)
            maxX = max(maxX, box.x + box.width)
            maxY = max(maxY, box.y + box.height)
        }
        return ReviewNormalizedRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY).clamped
    }
}

enum ReviewLayoutLineKind: String, Codable, Equatable, Hashable, Sendable {
    case h1
    case h2
    case h3
    case body
    case bullet
    case numbered
    case quote
    case code
    case rule
    case truncationMarker
}

struct ReviewLayoutLine: Codable, Equatable, Hashable, Sendable {
    var blockID: String
    var kind: ReviewLayoutLineKind
    var text: String
    var prefix: String?
    var indentLevel: Int
    var startOffset: Int
    var endOffset: Int
    var rect: ReviewNormalizedRect
    var isBold: Bool
    var isItalic: Bool
    var isCode: Bool
}

struct ReviewRenderedPage: Codable, Equatable, Hashable, Sendable {
    var pageIndex: Int
    var widthPoints: Double
    var heightPoints: Double
    var marginPoints: Double
    var lines: [ReviewLayoutLine]
    var plainText: String
    var sourceStartOffset: Int
    var sourceEndOffset: Int
    var isPDFBacked: Bool
}

struct ReviewRevision: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String { "\(documentID)#\(revisionHash)" }
    var documentID: String
    var revisionHash: String
    var shortHash: String
    var sourceMarkdown: String
    var pdfRelativePath: String?
    var pagePreset: ReviewPagePreset
    var pages: [ReviewRenderedPage]
    var laidOutPageCount: Int
    var truncated: Bool
    var remainderHash: String?
    var overOnePageWarning: Bool
    var createdAt: Date

    var pageCount: Int { pages.count }
}

struct ReviewRevisionSummary: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String { revisionHash }
    var revisionHash: String
    var shortHash: String
    var pageCount: Int
    var laidOutPageCount: Int
    var truncated: Bool
    var remainderHash: String?
    var overOnePageWarning: Bool
    var createdAt: Date
    var annotationCount: Int
}

struct ReviewDocument: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String
    var title: String
    var kind: ReviewDocumentKind
    var sourceKind: ReviewSourceKind
    var sourceID: String
    var sourceLabel: String
    var sourceDeepLink: String?
    var projectName: String?
    var status: ReviewDocumentStatus
    var currentRevisionHash: String
    var createdAt: Date
    var updatedAt: Date
    var archivedAt: Date?
}

struct ReviewDocumentRecord: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String { document.id }
    var document: ReviewDocument
    var currentRevision: ReviewRevision
    var revisionSummaries: [ReviewRevisionSummary]
    var annotationCount: Int
}

enum ReviewFollowUpKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case unfinished
    case missed
    case contradiction

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .unfinished: "Unfinished"
        case .missed: "Missed"
        case .contradiction: "Contradiction"
        }
    }
}

enum ReviewFollowUpSourceKind: String, Codable, CaseIterable, Identifiable, Sendable {
    case plan
    case result
    case session
    case agentNote
    case meeting
    case project

    var id: String { rawValue }
}

enum ReviewFollowUpStatus: String, Codable, CaseIterable, Identifiable, Sendable {
    case open
    case dismissed
    case handedOff

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .open: "Open"
        case .dismissed: "Dismissed"
        case .handedOff: "Handed off"
        }
    }
}

struct ReviewFollowUp: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String
    var dedupKey: String
    var sourceKind: ReviewFollowUpSourceKind
    var sourceID: String
    var sourceHash: String
    var sourceLabel: String
    var sourceDeepLink: String?
    var kind: ReviewFollowUpKind
    var title: String
    var reason: String
    var excerpt: String
    var confidence: Double
    var status: ReviewFollowUpStatus
    var dismissedSourceHash: String?
    var handedOffTo: String?
    var handedOffAt: Date?
    var note: String?
    var createdAt: Date
    var updatedAt: Date

    static let minimumConfidence: Double = 0.85
    static let maxNewItemsPerScan: Int = 1
    static let maxOpenItems: Int = 1

    var hasUserNote: Bool {
        guard let note else { return false }
        return !note.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    static func makeDedupKey(sourceID: String, kind: ReviewFollowUpKind, claim: String) -> String {
        let normalized = normalizeClaim(claim)
        return "\(sourceID.lowercased())|\(kind.rawValue)|\(normalized)"
    }

    static func normalizeClaim(_ text: String) -> String {
        let lowered = text.lowercased()
        let tokens = lowered.components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }
        return tokens.joined(separator: " ")
    }

    static func claimTokenSimilarity(_ lhs: String, _ rhs: String) -> Double {
        let a = Set(normalizeClaim(lhs).split(separator: " ").map(String.init))
        let b = Set(normalizeClaim(rhs).split(separator: " ").map(String.init))
        guard !a.isEmpty || !b.isEmpty else { return 1.0 }
        let intersection = a.intersection(b).count
        let union = a.union(b).count
        return union == 0 ? 0.0 : Double(intersection) / Double(union)
    }

    static func significantTokens(_ text: String) -> Set<String> {
        let stop: Set<String> = [
            "the", "and", "for", "with", "that", "this", "from", "into", "when", "then",
            "once", "after", "before", "all", "are", "was", "were", "has", "have", "had",
            "will", "should", "must", "still", "remaining", "final", "new", "its", "them",
            "check", "confirm", "verify", "finish", "complete", "create", "deliver",
            "produce", "write", "update", "report", "add", "use", "run", "make", "step",
            "doc", "document", "artifact", "summary", "release",
        ]
        let words = normalizeClaim(text).split(separator: " ").map(String.init)
        return Set(words.filter { word in
            guard !stop.contains(word) else { return false }
            if word.count >= 3 { return true }
            if word.allSatisfy(\.isNumber) { return true }
            if word.count == 2, word.first == "v", word.dropFirst().allSatisfy(\.isNumber) { return true }
            return false
        })
    }

    static func significantTokenSimilarity(_ lhs: String, _ rhs: String) -> Double {
        let a = significantTokens(lhs)
        let b = significantTokens(rhs)
        guard !a.isEmpty, !b.isEmpty else { return claimTokenSimilarity(lhs, rhs) }
        let intersection = a.intersection(b).count
        let union = a.union(b).count
        return union == 0 ? 0.0 : Double(intersection) / Double(union)
    }

    static func sessionFamilyID(from sourceID: String) -> String? {
        let parts = sourceID.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count >= 2 else { return nil }
        let prefix = parts[0].lowercased()
        guard prefix == "claude-code" || prefix == "codex" || prefix == "antigravity" || prefix == "t3-code" else {
            return nil
        }
        return "\(prefix):\(parts[1].lowercased())"
    }

    static func isLegacyBurstSourceID(_ sourceID: String) -> Bool {
        let parts = sourceID.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count >= 3, sessionFamilyID(from: sourceID) != nil else { return false }
        let tail = parts[parts.count - 1]
        return !tail.isEmpty && tail.allSatisfy(\.isNumber)
    }

    static func isMoreImportant(_ lhs: ReviewFollowUp, than rhs: ReviewFollowUp) -> Bool {
        if lhs.confidence != rhs.confidence {
            return lhs.confidence > rhs.confidence
        }
        let lhsKindRank = kindPriority(lhs.kind)
        let rhsKindRank = kindPriority(rhs.kind)
        if lhsKindRank != rhsKindRank {
            return lhsKindRank > rhsKindRank
        }
        let lhsSourceRank = sourcePriority(lhs.sourceKind)
        let rhsSourceRank = sourcePriority(rhs.sourceKind)
        if lhsSourceRank != rhsSourceRank {
            return lhsSourceRank > rhsSourceRank
        }
        if lhs.updatedAt != rhs.updatedAt {
            return lhs.updatedAt > rhs.updatedAt
        }
        if lhs.dedupKey != rhs.dedupKey {
            return lhs.dedupKey < rhs.dedupKey
        }
        return lhs.id < rhs.id
    }

    static func hasEqualImportanceTier(_ lhs: ReviewFollowUp, _ rhs: ReviewFollowUp) -> Bool {
        lhs.confidence == rhs.confidence
            && kindPriority(lhs.kind) == kindPriority(rhs.kind)
            && sourcePriority(lhs.sourceKind) == sourcePriority(rhs.sourceKind)
            && lhs.updatedAt == rhs.updatedAt
    }

    private static func kindPriority(_ kind: ReviewFollowUpKind) -> Int {
        switch kind {
        case .contradiction: 3
        case .unfinished: 2
        case .missed: 1
        }
    }

    private static func sourcePriority(_ kind: ReviewFollowUpSourceKind) -> Int {
        switch kind {
        case .plan, .result: 3
        case .meeting, .project: 2
        case .session: 1
        case .agentNote: 0
        }
    }
}

enum ReviewSubmitOutcome: String, Codable, CaseIterable, Sendable {
    case accepted
    case deduplicated
    case truncated
    case rejected
}

struct ReviewSubmitLogEntry: Codable, Equatable, Hashable, Identifiable, Sendable {
    var id: String
    var timestamp: Date
    var agentID: String
    var agentLabel: String
    var title: String
    var contentHash: String
    var kind: ReviewDocumentKind
    var outcome: ReviewSubmitOutcome
    var laidOutPageCount: Int
    var rejectionReason: String?

    init(
        id: String = UUID().uuidString.lowercased(),
        timestamp: Date = Date(),
        agentID: String,
        agentLabel: String,
        title: String,
        contentHash: String,
        kind: ReviewDocumentKind,
        outcome: ReviewSubmitOutcome,
        laidOutPageCount: Int,
        rejectionReason: String? = nil
    ) {
        self.id = id
        self.timestamp = timestamp
        self.agentID = agentID
        self.agentLabel = agentLabel
        self.title = title
        self.contentHash = contentHash
        self.kind = kind
        self.outcome = outcome
        self.laidOutPageCount = laidOutPageCount
        self.rejectionReason = rejectionReason
    }
}

struct ReviewDeskSummaryCounts: Equatable, Sendable {
    var plansAwaitingSignOff: Int
    var resultsToCheck: Int
    var openFollowUps: Int

    var totalAttentionCount: Int {
        plansAwaitingSignOff + resultsToCheck + openFollowUps
    }

    static let zero = ReviewDeskSummaryCounts(
        plansAwaitingSignOff: 0,
        resultsToCheck: 0,
        openFollowUps: 0)
}

struct ReviewFrontMatter: Equatable, Sendable {
    var title: String?
    var kind: ReviewDocumentKind?
    var project: String?
    var source: String?
    var body: String
}

enum ReviewDeskDeepLink: Equatable, Hashable, Sendable {
    case document(id: String, revisionHash: String?)
    case followUp(id: String)

    static let scheme = "lokalbot-review"

    var pathString: String {
        switch self {
        case .document(let id, let rev):
            if let rev, !rev.isEmpty {
                return "review-desk/\(id)?rev=\(rev)"
            }
            return "review-desk/\(id)"
        case .followUp(let id):
            return "review-desk/follow-ups/\(id)"
        }
    }

    var url: URL? {
        URL(string: "\(Self.scheme)://\(pathString)")
    }

    static func parse(_ raw: String) -> ReviewDeskDeepLink? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized: String
        if trimmed.hasPrefix("\(scheme)://") {
            normalized = String(trimmed.dropFirst("\(scheme)://".count))
        } else {
            normalized = trimmed.hasPrefix("/") ? String(trimmed.dropFirst()) : trimmed
        }
        guard normalized.hasPrefix("review-desk/") else { return nil }
        let rest = String(normalized.dropFirst("review-desk/".count))
        let parts = rest.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
        let pathPart = String(parts[0])
        let queryPart = parts.count > 1 ? String(parts[1]) : nil

        if pathPart.hasPrefix("follow-ups/") {
            let itemID = String(pathPart.dropFirst("follow-ups/".count))
            return itemID.isEmpty ? nil : .followUp(id: itemID)
        }
        guard !pathPart.isEmpty, !pathPart.contains("/") else { return nil }
        var rev: String?
        if let queryPart {
            for pair in queryPart.split(separator: "&") {
                let kv = pair.split(separator: "=", maxSplits: 1)
                if kv.count == 2 && kv[0] == "rev" {
                    rev = String(kv[1]).removingPercentEncoding ?? String(kv[1])
                }
            }
        }
        return .document(id: pathPart, revisionHash: rev)
    }

    static func parse(url: URL) -> ReviewDeskDeepLink? {
        guard url.scheme?.lowercased() == scheme else { return nil }
        return parse(url.absoluteString)
    }
}

enum ReviewDeskPlanTemplate {
    static let targetPageCount = 1
    static let hardPageCap = 2
    static let layoutVersion = "v1"

    static let markdown = """
        # Title

        **Goal.** One or two sentences on what this change is for.

        **Context.** Short paragraph or bullets: why now, constraints, what already exists.

        **Approach.** Numbered steps — the work to review.

        **Risks / open questions.** Optional short bullets.

        **Done when.** Optional acceptance checks.
        """

    static func sha256Hex(_ text: String) -> String {
        SHA256.hash(data: Data(text.utf8))
            .map { String(format: "%02x", $0) }
            .joined()
    }

    static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data)
            .map { String(format: "%02x", $0) }
            .joined()
    }

    static func shortHash(_ fullHash: String) -> String {
        String(fullHash.prefix(7))
    }
}
