import Foundation

enum CompanionRecordKind: String, CaseIterable, Sendable {
    case manifest, meeting, transcript, day, person, project, reviewDocument, reviewFollowUp

    static let reconciled: [Self] = [
        .meeting, .transcript, .day, .person, .project, .reviewDocument, .reviewFollowUp,
    ]
}

struct CompanionRecord: Equatable, Sendable {
    let kind: CompanionRecordKind
    let key: String
    let bodyJSON: String
}

enum CompanionJSON {
    static func encode<T: Encodable>(_ value: T) throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return String(decoding: try encoder.encode(value), as: UTF8.self)
    }

    static func instant(_ date: Date) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        return formatter.string(from: date)
    }

    static func day(_ date: Date, calendar: Calendar = .current) -> String {
        DreamDay.key(for: date, calendar: calendar)
    }

    static func id(_ uuid: UUID) -> String { uuid.uuidString.lowercased() }
}

struct CompanionManifestBody: Codable, Equatable, Sendable {
    var schemaVersion = 1
    var libraryName: String
    var macName: String
    var dataClasses: CompanionSharing.DataClasses
    var historyDays: Int
    var askEnabled: Bool
    var recordingsEnabled: Bool
    var generatedAt: String
}

struct CompanionCitation: Codable, Equatable, Sendable {
    var start: Double
    var end: Double
    var speaker: String?
    var excerpt: String
}

struct CompanionAction: Codable, Equatable, Sendable {
    var id: String
    var text: String
    var owner: String?
    var ownerIsUser: Bool
    var ownerUnclear: Bool
    var dueDate: String?
    var dueText: String?
    var status: String
    var importance: Int
    var citations: [CompanionCitation]
}

struct CompanionStatement: Codable, Equatable, Sendable {
    var id: String
    var text: String
    var citations: [CompanionCitation]
}

struct CompanionNamedRef: Codable, Equatable, Sendable {
    var id: String
    var displayName: String
}

struct CompanionProjectRef: Codable, Equatable, Sendable {
    var id: String
    var name: String
}

struct CompanionMeetingBody: Codable, Equatable, Sendable {
    var id: String
    var title: String
    var startedAt: String
    var endedAt: String
    var day: String
    var timeZoneOffsetMinutes: Int
    var durationSeconds: Double
    var appName: String?
    var people: [CompanionNamedRef]
    var projects: [CompanionProjectRef]
    var summaryMarkdown: String?
    var notesMarkdown: String?
    var actions: [CompanionAction]
    var decisions: [CompanionStatement]
    var openQuestions: [CompanionStatement]
    var hasTranscript: Bool
    var mergedInto: String?
}

struct CompanionTranscriptBody: Codable, Equatable, Sendable {
    struct Segment: Codable, Equatable, Sendable {
        var start: Double
        var end: Double
        var speaker: String
        var colorIndex: Int
        var text: String
    }

    var meetingId: String
    var segments: [Segment]
}

struct CompanionDayBody: Codable, Equatable, Sendable {
    struct Digest: Codable, Equatable, Sendable {
        struct Sections: Codable, Equatable, Sendable {
            var highlights: [String]
            var decisions: [String]
            var tasks: [String]
            var blockers: [String]
            var followUps: [String]
        }

        var markdown: String
        var generatedAt: String?
        var userEdited: Bool
        var sections: Sections
    }

    struct Seconds: Codable, Equatable, Sendable {
        var name: String
        var seconds: Double
    }

    struct Session: Codable, Equatable, Sendable {
        var start: String
        var end: String
        var title: String
        var kind: String
        var meetingId: String?
        var project: String?
        var apps: [Seconds]
        var windowTitles: [String]?
    }

    struct SavedMoment: Codable, Equatable, Sendable {
        var at: String
        var label: String
    }

    struct Timeline: Codable, Equatable, Sendable {
        var trackedSeconds: Double
        var sessions: [Session]
        var byProject: [Seconds]
        var byApp: [Seconds]
        var savedMoments: [SavedMoment]
    }

    var date: String
    var digest: Digest?
    var timeline: Timeline?
    var meetingIds: [String]
}

struct CompanionPersonBody: Codable, Equatable, Sendable {
    struct OpenWork: Codable, Equatable, Sendable {
        var meetingId: String
        var actionId: String
        var text: String
        var dueDate: String?
        var theirs: Bool
    }

    struct Decision: Codable, Equatable, Sendable {
        var meetingId: String
        var text: String
    }

    var id: String
    var displayName: String
    var lastMetAt: String?
    var openWork: [OpenWork]
    var decisionsTogether: [Decision]
    var meetingIds: [String]
}

struct CompanionProjectBody: Codable, Equatable, Sendable {
    struct YourAction: Codable, Equatable, Sendable {
        var meetingId: String
        var actionId: String
        var text: String
        var dueDate: String?
        var status: String
    }

    struct WaitingOn: Codable, Equatable, Sendable {
        var meetingId: String
        var actionId: String
        var text: String
        var owner: String?
        var dueDate: String?
    }

    var id: String
    var name: String
    var whereItStands: String?
    var yourActions: [YourAction]
    var waitingOnOthers: [WaitingOn]
    var decisions: [CompanionPersonBody.Decision]
    var timeThisWeekSeconds: Double
    var people: [CompanionNamedRef]
    var meetingIds: [String]
}

struct CompanionSetStatusOp: Codable, Equatable, Sendable {
    var type: String
    var opId: String?
    var meetingId: String
    var actionId: String
    var actionText: String?
    var status: String
    var at: String?

    static let typeName = "action.setStatus"
}

struct CompanionOpResult: Equatable, Sendable {
    enum Status: String, Sendable { case applied, unmatched, rejected }
    var status: Status
    var message: String?
}

struct CompanionAskRequest: Codable, Equatable, Sendable {
    struct Turn: Codable, Equatable, Sendable {
        var role: String
        var text: String
    }

    struct Scope: Codable, Equatable, Sendable {
        var day: String?
        var meetingId: String?
    }

    var requestId: String
    var conversationId: String?
    var question: String
    var history: [Turn]?
    var scope: Scope?
}

struct CompanionAskResult: Codable, Equatable, Sendable {
    struct Citation: Codable, Equatable, Sendable {
        var index: Int
        var meetingId: String?
        var at: Double?
        var label: String
    }

    var requestId: String
    var answer: String
    var citations: [Citation]
    var engineLabel: String
    var location: String
    var answeredAt: String
}

struct CompanionReviewRect: Codable, Equatable, Sendable {
    var x: Double
    var y: Double
    var width: Double
    var height: Double
}

struct CompanionReviewPoint: Codable, Equatable, Sendable {
    var x: Double
    var y: Double
}

struct CompanionReviewStroke: Codable, Equatable, Sendable {
    var id: String
    var tool: String
    var color: String
    var widthNormalized: Double
    var points: [CompanionReviewPoint]
}

struct CompanionReviewTextRange: Codable, Equatable, Sendable {
    var blockId: String
    var startOffset: Int
    var endOffset: Int
}

struct CompanionReviewAnnotation: Codable, Equatable, Sendable {
    var id: String
    var revisionHash: String
    var pageIndex: Int
    var kind: String
    var rect: CompanionReviewRect?
    var strokes: [CompanionReviewStroke]
    var pencilKitDataBase64: String?
    var textRange: CompanionReviewTextRange?
    var excerpt: String?
    var typedText: String?
    var transcribedText: String?
    var transcriptionAccepted: Bool
    var createdAt: String
    var updatedAt: String
    var sourceDevice: String?
}

struct CompanionReviewLayoutLine: Codable, Equatable, Sendable {
    var blockId: String
    var kind: String
    var text: String
    var prefix: String?
    var indentLevel: Int
    var startOffset: Int
    var endOffset: Int
    var rect: CompanionReviewRect
    var isBold: Bool
    var isItalic: Bool
    var isCode: Bool
}

struct CompanionReviewPage: Codable, Equatable, Sendable {
    var pageIndex: Int
    var widthPoints: Double
    var heightPoints: Double
    var marginPoints: Double
    var plainText: String
    var lines: [CompanionReviewLayoutLine]
}

struct CompanionReviewRevision: Codable, Equatable, Sendable {
    var revisionHash: String
    var shortHash: String
    var sourceMarkdown: String
    var pagePreset: String
    var laidOutPageCount: Int
    var truncated: Bool
    var remainderHash: String?
    var overOnePageWarning: Bool
    var createdAt: String
    var pages: [CompanionReviewPage]
}

struct CompanionReviewDocumentBody: Codable, Equatable, Sendable {
    var id: String
    var title: String
    var kind: String
    var status: String
    var sourceKind: String
    var sourceId: String
    var sourceLabel: String
    var sourceMeetingId: String?
    var sourceProjectId: String?
    var projectName: String?
    var currentRevisionHash: String
    var createdAt: String
    var updatedAt: String
    var revisions: [CompanionReviewRevision]
    var annotations: [CompanionReviewAnnotation]
}

struct CompanionReviewFollowUpBody: Codable, Equatable, Sendable {
    var id: String
    var sourceKind: String
    var sourceId: String
    var sourceHash: String
    var sourceLabel: String
    var sourceDocumentId: String?
    var sourceMeetingId: String?
    var sourceProjectId: String?
    var kind: String
    var title: String
    var reason: String
    var excerpt: String
    var confidence: Double
    var status: String
    var note: String?
    var handedOffTo: String?
    var updatedAt: String
}

struct CompanionOpEnvelope: Codable, Equatable, Sendable {
    var type: String
    var opId: String?
}

struct CompanionReviewUpsertAnnotationOp: Codable, Equatable, Sendable {
    static let typeName = "review.upsertAnnotation"
    var type: String
    var opId: String?
    var documentId: String
    var revisionHash: String
    var annotation: CompanionReviewAnnotation
    var at: String?
}

struct CompanionReviewDeleteAnnotationOp: Codable, Equatable, Sendable {
    static let typeName = "review.deleteAnnotation"
    var type: String
    var opId: String?
    var documentId: String
    var annotationId: String
    var at: String?
}

struct CompanionReviewSetStatusOp: Codable, Equatable, Sendable {
    static let typeName = "review.setStatus"
    var type: String
    var opId: String?
    var documentId: String
    var status: String
    var at: String?
}

struct CompanionReviewUpdateFollowUpOp: Codable, Equatable, Sendable {
    static let typeName = "review.updateFollowUp"
    var type: String
    var opId: String?
    var followUpId: String
    var status: String?
    var note: String?
    var at: String?
}

struct CompanionReviewQueueAgentHandoffOp: Codable, Equatable, Sendable {
    static let typeName = "review.queueAgentHandoff"
    var type: String
    var opId: String?
    var followUpId: String
    var agent: String
    var at: String?
}
