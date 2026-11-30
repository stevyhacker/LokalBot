import Foundation

public struct ReviewRect: Codable, Sendable, Hashable {
    public var x: Double
    public var y: Double
    public var width: Double
    public var height: Double

    public init(x: Double, y: Double, width: Double, height: Double) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

public struct ReviewPoint: Codable, Sendable, Hashable {
    public var x: Double
    public var y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

public struct ReviewStroke: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var tool: String
    public var color: String
    public var widthNormalized: Double
    public var points: [ReviewPoint]

    public init(id: String = UUID().uuidString.lowercased(), tool: String, color: String,
                widthNormalized: Double, points: [ReviewPoint]) {
        self.id = id
        self.tool = tool
        self.color = color
        self.widthNormalized = widthNormalized
        self.points = points
    }
}

public struct ReviewTextRange: Codable, Sendable, Hashable {
    public var blockId: String
    public var startOffset: Int
    public var endOffset: Int

    public init(blockId: String, startOffset: Int, endOffset: Int) {
        self.blockId = blockId
        self.startOffset = startOffset
        self.endOffset = endOffset
    }
}

public struct ReviewAnnotation: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var revisionHash: String
    public var pageIndex: Int
    public var kind: String
    public var rect: ReviewRect?
    public var strokes: [ReviewStroke]
    public var pencilKitDataBase64: String?
    public var textRange: ReviewTextRange?
    public var excerpt: String?
    public var typedText: String?
    public var transcribedText: String?
    public var transcriptionAccepted: Bool
    public var createdAt: Date
    public var updatedAt: Date
    public var sourceDevice: String?

    public init(
        id: String = UUID().uuidString.lowercased(),
        revisionHash: String,
        pageIndex: Int,
        kind: String,
        rect: ReviewRect? = nil,
        strokes: [ReviewStroke] = [],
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

    public var displayNote: String {
        if let typed = typedText?.trimmingCharacters(in: .whitespacesAndNewlines), !typed.isEmpty {
            return typed
        }
        if let transcribed = transcribedText?.trimmingCharacters(in: .whitespacesAndNewlines), !transcribed.isEmpty {
            return transcribed
        }
        if let excerpt = excerpt?.trimmingCharacters(in: .whitespacesAndNewlines), !excerpt.isEmpty {
            return excerpt
        }
        return kind == "highlight" ? "Highlight" : "Handwritten markup"
    }
}

public struct ReviewLayoutLine: Codable, Sendable, Hashable {
    public var blockId: String
    public var kind: String
    public var text: String
    public var prefix: String?
    public var indentLevel: Int
    public var startOffset: Int
    public var endOffset: Int
    public var rect: ReviewRect
    public var isBold: Bool
    public var isItalic: Bool
    public var isCode: Bool

    public init(
        blockId: String,
        kind: String,
        text: String,
        prefix: String? = nil,
        indentLevel: Int = 0,
        startOffset: Int = 0,
        endOffset: Int = 0,
        rect: ReviewRect,
        isBold: Bool = false,
        isItalic: Bool = false,
        isCode: Bool = false
    ) {
        self.blockId = blockId
        self.kind = kind
        self.text = text
        self.prefix = prefix
        self.indentLevel = indentLevel
        self.startOffset = startOffset
        self.endOffset = endOffset
        self.rect = rect
        self.isBold = isBold
        self.isItalic = isItalic
        self.isCode = isCode
    }
}

public struct ReviewPage: Codable, Sendable, Hashable, Identifiable {
    public var pageIndex: Int
    public var widthPoints: Double
    public var heightPoints: Double
    public var marginPoints: Double
    public var plainText: String
    public var lines: [ReviewLayoutLine]

    public var id: Int { pageIndex }

    public var aspectRatio: Double {
        heightPoints > 0 ? widthPoints / heightPoints : (148.0 / 210.0)
    }

    public init(
        pageIndex: Int,
        widthPoints: Double = 419.53,
        heightPoints: Double = 595.28,
        marginPoints: Double = 56.69,
        plainText: String,
        lines: [ReviewLayoutLine] = []
    ) {
        self.pageIndex = pageIndex
        self.widthPoints = widthPoints
        self.heightPoints = heightPoints
        self.marginPoints = marginPoints
        self.plainText = plainText
        self.lines = lines
    }
}

public struct ReviewRevision: Codable, Sendable, Hashable, Identifiable {
    public var revisionHash: String
    public var shortHash: String
    public var sourceMarkdown: String
    public var pagePreset: String
    public var laidOutPageCount: Int
    public var truncated: Bool
    public var remainderHash: String?
    public var overOnePageWarning: Bool
    public var createdAt: Date
    public var pages: [ReviewPage]

    public var id: String { revisionHash }

    public init(
        revisionHash: String,
        shortHash: String,
        sourceMarkdown: String,
        pagePreset: String = "a5",
        laidOutPageCount: Int = 1,
        truncated: Bool = false,
        remainderHash: String? = nil,
        overOnePageWarning: Bool = false,
        createdAt: Date = Date(),
        pages: [ReviewPage] = []
    ) {
        self.revisionHash = revisionHash
        self.shortHash = shortHash
        self.sourceMarkdown = sourceMarkdown
        self.pagePreset = pagePreset
        self.laidOutPageCount = laidOutPageCount
        self.truncated = truncated
        self.remainderHash = remainderHash
        self.overOnePageWarning = overOnePageWarning
        self.createdAt = createdAt
        self.pages = pages
    }
}

public struct ReviewDocument: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var title: String
    public var kind: String
    public var status: String
    public var sourceKind: String
    public var sourceId: String
    public var sourceLabel: String
    public var sourceMeetingId: String?
    public var sourceProjectId: String?
    public var projectName: String?
    public var currentRevisionHash: String
    public var createdAt: Date
    public var updatedAt: Date
    public var revisions: [ReviewRevision]
    public var annotations: [ReviewAnnotation]

    public init(
        id: String,
        title: String,
        kind: String,
        status: String = "open",
        sourceKind: String,
        sourceId: String,
        sourceLabel: String,
        sourceMeetingId: String? = nil,
        sourceProjectId: String? = nil,
        projectName: String? = nil,
        currentRevisionHash: String,
        createdAt: Date,
        updatedAt: Date,
        revisions: [ReviewRevision],
        annotations: [ReviewAnnotation] = []
    ) {
        self.id = id
        self.title = title
        self.kind = kind
        self.status = status
        self.sourceKind = sourceKind
        self.sourceId = sourceId
        self.sourceLabel = sourceLabel
        self.sourceMeetingId = sourceMeetingId
        self.sourceProjectId = sourceProjectId
        self.projectName = projectName
        self.currentRevisionHash = currentRevisionHash
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.revisions = revisions
        self.annotations = annotations
    }

    public func revision(hash: String?) -> ReviewRevision? {
        if let hash, let match = revisions.first(where: { $0.revisionHash == hash || $0.shortHash == hash }) {
            return match
        }
        return revisions.first(where: { $0.revisionHash == currentRevisionHash }) ?? revisions.first
    }

    public func annotations(for revisionHash: String) -> [ReviewAnnotation] {
        annotations
            .filter { $0.revisionHash == revisionHash }
            .sorted { ($0.pageIndex, $0.createdAt) < ($1.pageIndex, $1.createdAt) }
    }

    public var currentAnnotationsCount: Int {
        annotations.filter { $0.revisionHash == currentRevisionHash }.count
    }

    public var kindLabel: String {
        switch kind {
        case "plan": "Plan"
        case "result": "Result"
        case "meeting": "Meeting"
        case "project": "Project"
        case "codingSession": "Coding Session"
        case "agentNote": "Agent Note"
        case "importedDocument": "Document"
        default: kind.capitalized
        }
    }

    public var statusLabel: String {
        switch status {
        case "open", "ready": "Ready"
        case "reviewed": "Reviewed"
        case "handedOff": "Handed off"
        case "archived": "Archived"
        default: status.capitalized
        }
    }
}

public struct ReviewFollowUp: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var sourceKind: String
    public var sourceId: String
    public var sourceHash: String
    public var sourceLabel: String
    public var sourceDocumentId: String?
    public var sourceMeetingId: String?
    public var sourceProjectId: String?
    public var kind: String
    public var title: String
    public var reason: String
    public var excerpt: String
    public var confidence: Double
    public var status: String
    public var note: String?
    public var handedOffTo: String?
    public var updatedAt: Date

    public init(
        id: String,
        sourceKind: String,
        sourceId: String,
        sourceHash: String,
        sourceLabel: String,
        sourceDocumentId: String? = nil,
        sourceMeetingId: String? = nil,
        sourceProjectId: String? = nil,
        kind: String,
        title: String,
        reason: String,
        excerpt: String,
        confidence: Double,
        status: String = "open",
        note: String? = nil,
        handedOffTo: String? = nil,
        updatedAt: Date = Date()
    ) {
        self.id = id
        self.sourceKind = sourceKind
        self.sourceId = sourceId
        self.sourceHash = sourceHash
        self.sourceLabel = sourceLabel
        self.sourceDocumentId = sourceDocumentId
        self.sourceMeetingId = sourceMeetingId
        self.sourceProjectId = sourceProjectId
        self.kind = kind
        self.title = title
        self.reason = reason
        self.excerpt = excerpt
        self.confidence = confidence
        self.status = status
        self.note = note
        self.handedOffTo = handedOffTo
        self.updatedAt = updatedAt
    }

    public var kindLabel: String {
        switch kind {
        case "unmetPlanStep": "Unmet plan step"
        case "unresolvedTodo": "Unresolved TODO"
        case "failingTest": "Failing test"
        case "openQuestion": "Open question"
        case "unverifiedResult": "Unverified result"
        case "stalledWork": "Stalled work"
        default: kind
        }
    }
}

public struct ReviewUpsertAnnotationOp: Codable, Sendable, Equatable {
    public static let typeName = "review.upsertAnnotation"
    public var type: String
    public var opId: String
    public var documentId: String
    public var revisionHash: String
    public var annotation: ReviewAnnotation
    public var at: Date

    public init(
        opId: String = UUID().uuidString.lowercased(),
        documentId: String,
        revisionHash: String,
        annotation: ReviewAnnotation,
        at: Date = Date()
    ) {
        self.type = Self.typeName
        self.opId = opId
        self.documentId = documentId
        self.revisionHash = revisionHash
        self.annotation = annotation
        self.at = at
    }
}

public struct ReviewDeleteAnnotationOp: Codable, Sendable, Equatable {
    public static let typeName = "review.deleteAnnotation"
    public var type: String
    public var opId: String
    public var documentId: String
    public var annotationId: String
    public var at: Date

    public init(
        opId: String = UUID().uuidString.lowercased(),
        documentId: String,
        annotationId: String,
        at: Date = Date()
    ) {
        self.type = Self.typeName
        self.opId = opId
        self.documentId = documentId
        self.annotationId = annotationId
        self.at = at
    }
}

public struct ReviewSetStatusOp: Codable, Sendable, Equatable {
    public static let typeName = "review.setStatus"
    public var type: String
    public var opId: String
    public var documentId: String
    public var status: String
    public var at: Date

    public init(
        opId: String = UUID().uuidString.lowercased(),
        documentId: String,
        status: String,
        at: Date = Date()
    ) {
        self.type = Self.typeName
        self.opId = opId
        self.documentId = documentId
        self.status = status
        self.at = at
    }
}

public struct ReviewUpdateFollowUpOp: Codable, Sendable, Equatable {
    public static let typeName = "review.updateFollowUp"
    public var type: String
    public var opId: String
    public var followUpId: String
    public var status: String?
    public var note: String?
    public var at: Date

    public init(
        opId: String = UUID().uuidString.lowercased(),
        followUpId: String,
        status: String? = nil,
        note: String? = nil,
        at: Date = Date()
    ) {
        self.type = Self.typeName
        self.opId = opId
        self.followUpId = followUpId
        self.status = status
        self.note = note
        self.at = at
    }
}

public struct ReviewQueueAgentHandoffOp: Codable, Sendable, Equatable {
    public static let typeName = "review.queueAgentHandoff"
    public var type: String
    public var opId: String
    public var followUpId: String
    public var agent: String
    public var at: Date

    public init(
        opId: String = UUID().uuidString.lowercased(),
        followUpId: String,
        agent: String,
        at: Date = Date()
    ) {
        self.type = Self.typeName
        self.opId = opId
        self.followUpId = followUpId
        self.agent = agent
        self.at = at
    }
}

public struct ReviewOpFailure: Codable, Sendable, Hashable, Identifiable {
    public var opId: String
    public var opType: String
    public var dedupKey: String
    public var bodyJson: String
    public var result: String
    public var message: String?
    public var failedAt: String

    public var id: String { opId }

    public init(
        opId: String,
        opType: String,
        dedupKey: String,
        bodyJson: String,
        result: String,
        message: String? = nil,
        failedAt: String = ""
    ) {
        self.opId = opId
        self.opType = opType
        self.dedupKey = dedupKey
        self.bodyJson = bodyJson
        self.result = result
        self.message = message
        self.failedAt = failedAt
    }

    public var displayMessage: String {
        if let message = message?.trimmingCharacters(in: .whitespacesAndNewlines), !message.isEmpty {
            return message
        }
        return "Change could not be applied on your Mac (\(result))."
    }

    public var failedUpsertOp: ReviewUpsertAnnotationOp? {
        guard opType == ReviewUpsertAnnotationOp.typeName else { return nil }
        return try? CompanionJSON.decode(ReviewUpsertAnnotationOp.self, from: bodyJson)
    }

    public var targetDocumentID: String? {
        switch opType {
        case ReviewUpsertAnnotationOp.typeName:
            return (try? CompanionJSON.decode(ReviewUpsertAnnotationOp.self, from: bodyJson))?.documentId
        case ReviewDeleteAnnotationOp.typeName:
            return (try? CompanionJSON.decode(ReviewDeleteAnnotationOp.self, from: bodyJson))?.documentId
        case ReviewSetStatusOp.typeName:
            return (try? CompanionJSON.decode(ReviewSetStatusOp.self, from: bodyJson))?.documentId
        default:
            return nil
        }
    }

    public var targetFollowUpID: String? {
        switch opType {
        case ReviewUpdateFollowUpOp.typeName:
            return (try? CompanionJSON.decode(ReviewUpdateFollowUpOp.self, from: bodyJson))?.followUpId
        case ReviewQueueAgentHandoffOp.typeName:
            return (try? CompanionJSON.decode(ReviewQueueAgentHandoffOp.self, from: bodyJson))?.followUpId
        default:
            return nil
        }
    }
}

public enum ReviewDeskDeepLink: Equatable, Sendable {
    case queue
    case document(id: String, revisionHash: String?)
    case followUp(id: String)

    public static func parse(_ url: URL) -> ReviewDeskDeepLink? {
        let host = url.host?.lowercased()
        let pathParts = url.pathComponents.filter { $0 != "/" }
        let segments: [String]
        if host == "review-desk" {
            segments = pathParts
        } else if let first = pathParts.first?.lowercased(), first == "review-desk" {
            segments = Array(pathParts.dropFirst())
        } else {
            return nil
        }
        if segments.isEmpty {
            return .queue
        }
        if segments.count >= 2 && segments[0].lowercased() == "follow-ups" {
            return .followUp(id: segments[1])
        }
        let rev = URLComponents(url: url, resolvingAgainstBaseURL: false)?
            .queryItems?
            .first(where: { $0.name == "rev" })?
            .value
        return .document(id: segments[0], revisionHash: rev)
    }
}
