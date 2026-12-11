import Foundation

struct ProjectCuration: Codable, Equatable, Sendable {
    static let currentVersion = 1
    static let fileName = "tracked.json"

    struct TrackedProject: Codable, Equatable, Identifiable, Sendable {
        let id: UUID
        var name: String
        var otherNames: [String]
        let createdAt: Date

        var allNames: [String] { [name] + otherNames }
    }

    struct WorkAssignment: Codable, Equatable, Identifiable, Sendable {
        let id: UUID
        var projectID: UUID?
        let dayKey: String
        let start: Date
        let end: Date
        let createdAt: Date
    }

    struct MatchRule: Codable, Equatable, Identifiable, Sendable {
        enum Kind: String, Codable, Equatable, Sendable {
            case agentProject
            case windowTitle
        }

        let id: UUID
        var projectID: UUID
        let kind: Kind
        let value: String
        let app: String?
        let createdAt: Date
    }

    enum CodingKeys: String, CodingKey {
        case version
        case tracked
        case hiddenNames
        case assignments
        case rules
    }

    var version = currentVersion
    var tracked: [TrackedProject] = []
    var hiddenNames: [String] = []
    var assignments: [WorkAssignment] = []
    var rules: [MatchRule] = []

    init(
        version: Int = currentVersion,
        tracked: [TrackedProject] = [],
        hiddenNames: [String] = [],
        assignments: [WorkAssignment] = [],
        rules: [MatchRule] = []
    ) {
        self.version = version
        self.tracked = tracked
        self.hiddenNames = hiddenNames
        self.assignments = assignments
        self.rules = rules
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        version = try container.decodeIfPresent(Int.self, forKey: .version) ?? Self.currentVersion
        tracked = try container.decodeIfPresent([TrackedProject].self, forKey: .tracked) ?? []
        hiddenNames = try container.decodeIfPresent([String].self, forKey: .hiddenNames) ?? []
        assignments = try container.decodeIfPresent([WorkAssignment].self, forKey: .assignments) ?? []
        rules = try container.decodeIfPresent([MatchRule].self, forKey: .rules) ?? []
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(version, forKey: .version)
        try container.encode(tracked, forKey: .tracked)
        try container.encode(hiddenNames, forKey: .hiddenNames)
        if !assignments.isEmpty {
            try container.encode(assignments, forKey: .assignments)
        }
        if !rules.isEmpty {
            try container.encode(rules, forKey: .rules)
        }
    }

    func tracked(_ id: UUID) -> TrackedProject? { tracked.first { $0.id == id } }

    func isHidden(_ name: String) -> Bool {
        hiddenNames.contains(PeopleDirectory.normalized(name))
    }

    func trackedProject(named name: String) -> TrackedProject? {
        let key = PeopleDirectory.normalized(name)
        guard !key.isEmpty else { return nil }
        return tracked.first { project in
            project.allNames.contains { PeopleDirectory.normalized($0) == key }
        }
    }

    func assignments(for projectID: UUID) -> [WorkAssignment] {
        assignments.filter { $0.projectID == projectID }
    }

    func rules(for projectID: UUID) -> [MatchRule] {
        rules.filter { $0.projectID == projectID }
    }

    func assignment(overlapping start: Date, end: Date) -> WorkAssignment? {
        assignments
            .filter { $0.end > start && $0.start < end }
            .max { lhs, rhs in
                if lhs.createdAt != rhs.createdAt { return lhs.createdAt < rhs.createdAt }
                return lhs.id.uuidString < rhs.id.uuidString
            }
    }

    var trackedNames: [String] { tracked.flatMap(\.allNames) }

    static func load(libraryRoot: URL) -> ProjectCuration? {
        let url = libraryRoot.appendingPathComponent("projects", isDirectory: true)
            .appendingPathComponent(fileName)
        guard let data = try? Data(contentsOf: url) else { return nil }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try? decoder.decode(ProjectCuration.self, from: data)
    }
}

struct ProjectStatusSummary: Codable, Equatable, Sendable {
    static let fileName = "summaries.json"
    static let localLocation = "this Mac"

    struct Point: Codable, Equatable, Identifiable, Sendable {
        enum SourceKind: String, Codable, Equatable, Sendable {
            case meeting
            case review
            case digest
            case agent
            case timeline
            case moment
        }

        enum CodingKeys: String, CodingKey {
            case text
            case meetingID
            case meetingTitle
            case meetingDate
            case sourceKind
            case dayKey
            case sourceTitle
        }

        var id: String { text }
        let text: String
        let meetingID: UUID?
        let meetingTitle: String?
        let meetingDate: Date?
        let sourceKind: SourceKind?
        let dayKey: String?
        let sourceTitle: String?

        init(
            text: String,
            meetingID: UUID?,
            meetingTitle: String?,
            meetingDate: Date?,
            sourceKind: SourceKind? = nil,
            dayKey: String? = nil,
            sourceTitle: String? = nil
        ) {
            self.text = text
            self.meetingID = meetingID
            self.meetingTitle = meetingTitle
            self.meetingDate = meetingDate
            self.sourceKind = sourceKind
            self.dayKey = dayKey
            self.sourceTitle = sourceTitle
        }

        var resolvedSourceKind: SourceKind {
            if let sourceKind { return sourceKind }
            if meetingID != nil { return .meeting }
            if dayKey != nil { return .timeline }
            return .review
        }
    }

    enum CodingKeys: String, CodingKey {
        case projectID
        case overview
        case points
        case openQuestions
        case meetingIDs
        case sourceDayKeys
        case evidenceSources
        case evidenceFingerprint
        case generatedAt
        case engineName
        case location
    }

    let projectID: UUID
    let overview: String
    let points: [Point]
    let openQuestions: [String]
    let meetingIDs: [UUID]
    let sourceDayKeys: [String]
    let evidenceSources: [Point.SourceKind]
    let evidenceFingerprint: String
    let generatedAt: Date
    let engineName: String
    let location: String

    init(
        projectID: UUID,
        overview: String,
        points: [Point],
        openQuestions: [String],
        meetingIDs: [UUID],
        sourceDayKeys: [String] = [],
        evidenceSources: [Point.SourceKind] = [],
        evidenceFingerprint: String,
        generatedAt: Date,
        engineName: String,
        location: String
    ) {
        self.projectID = projectID
        self.overview = overview
        self.points = points
        self.openQuestions = openQuestions
        self.meetingIDs = meetingIDs
        self.sourceDayKeys = sourceDayKeys
        self.evidenceSources = evidenceSources
        self.evidenceFingerprint = evidenceFingerprint
        self.generatedAt = generatedAt
        self.engineName = engineName
        self.location = location
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        projectID = try container.decode(UUID.self, forKey: .projectID)
        overview = try container.decode(String.self, forKey: .overview)
        points = try container.decode([Point].self, forKey: .points)
        openQuestions = try container.decode([String].self, forKey: .openQuestions)
        meetingIDs = try container.decode([UUID].self, forKey: .meetingIDs)
        sourceDayKeys = try container.decodeIfPresent([String].self, forKey: .sourceDayKeys) ?? []
        evidenceSources = try container.decodeIfPresent([Point.SourceKind].self, forKey: .evidenceSources) ?? []
        evidenceFingerprint = try container.decode(String.self, forKey: .evidenceFingerprint)
        generatedAt = try container.decode(Date.self, forKey: .generatedAt)
        engineName = try container.decode(String.self, forKey: .engineName)
        location = try container.decode(String.self, forKey: .location)
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(projectID, forKey: .projectID)
        try container.encode(overview, forKey: .overview)
        try container.encode(points, forKey: .points)
        try container.encode(openQuestions, forKey: .openQuestions)
        try container.encode(meetingIDs, forKey: .meetingIDs)
        if !sourceDayKeys.isEmpty {
            try container.encode(sourceDayKeys, forKey: .sourceDayKeys)
        }
        if !evidenceSources.isEmpty {
            try container.encode(evidenceSources, forKey: .evidenceSources)
        }
        try container.encode(evidenceFingerprint, forKey: .evidenceFingerprint)
        try container.encode(generatedAt, forKey: .generatedAt)
        try container.encode(engineName, forKey: .engineName)
        try container.encode(location, forKey: .location)
    }
}
