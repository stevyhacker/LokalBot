import Foundation

struct ShadowToolOutcome: Equatable, Sendable {
    var text: String
    var summary: String
    var sources: [ShadowSourceCitation] = []
}

@MainActor
protocol ShadowToolRunner: AnyObject {
    var specs: [ChatToolSpec] { get }
    func statusLabel(for toolName: String) -> String
    func run(_ call: ChatToolCall) async -> ShadowToolOutcome
}

extension ShadowToolRunner {
    func openAIToolDefinitions() -> [[String: Any]] {
        specs.map { spec in
            var properties: [String: Any] = [:]
            var required: [String] = []
            for argument in spec.arguments {
                properties[argument.name] = [
                    "type": "string",
                    "description": argument.description,
                ]
                if argument.required { required.append(argument.name) }
            }
            return [
                "type": "function",
                "function": [
                    "name": spec.name,
                    "description": spec.summary,
                    "parameters": [
                        "type": "object",
                        "properties": properties,
                        "required": required,
                    ] as [String: Any],
                ] as [String: Any],
            ]
        }
    }

    func statusLabel(for toolName: String) -> String {
        switch toolName {
        case "search_meetings", "get_meeting", "get_action_items":
            "Checking meetings…"
        case "search_screen":
            "Checking screen memory…"
        case "search_files":
            "Checking files…"
        case "search_agent_notes":
            "Checking coding agent notes…"
        case "search_personal_context":
            "Checking personal context…"
        default:
            "Checking LokalBot memory…"
        }
    }
}

@MainActor
final class ShadowMemoryTools: ShadowToolRunner {
    static let maximumObservationCharacters = 2_000
    static let personalContextToolName = "search_personal_context"
    static let allowedLibraryTools: Set<String> = [
        "search_meetings",
        "get_meeting",
        "get_action_items",
        "search_screen",
        "search_files",
        "search_agent_notes",
    ]

    private let libraryTools: ChatToolRunner
    private let meetingsProvider: () -> [Meeting]
    private let settingsProvider: () -> AppSettings
    private let personalClaimsProvider: () -> [PersonalClaim]

    init(
        libraryTools: ChatToolRunner,
        meetings: @escaping () -> [Meeting],
        settings: @escaping () -> AppSettings,
        personalClaims: @escaping () -> [PersonalClaim]
    ) {
        self.libraryTools = libraryTools
        self.meetingsProvider = meetings
        self.settingsProvider = settings
        self.personalClaimsProvider = personalClaims
    }

    static let personalContextSpec = ChatToolSpec(
        name: personalContextToolName,
        summary: "Search confirmed personal facts, preferences, goals, and principles the user asked LokalBot to remember. Only call when the user's question depends on their personal preferences or background.",
        arguments: [
            .init(name: "query", description: "Keywords describing what to look up.", required: true),
        ])

    var specs: [ChatToolSpec] {
        let settings = settingsProvider()
        guard settings.shadowAllowMemoryTools else { return [] }
        var available = libraryTools.specs.filter { spec in
            guard Self.allowedLibraryTools.contains(spec.name) else { return false }
            if spec.name == "search_screen", !settings.effectiveScreenContextCaptureMode.capturesText { return false }
            return true
        }
        if settings.askMemoryEnabled {
            available.append(Self.personalContextSpec)
        }
        return available
    }

    func run(_ call: ChatToolCall) async -> ShadowToolOutcome {
        let allowed = Set(specs.map(\.name))
        guard allowed.contains(call.name) else {
            return ShadowToolOutcome(
                text: "Tool '\(call.name)' is not enabled.",
                summary: "unavailable")
        }
        if call.name == Self.personalContextToolName {
            return searchPersonalContext(query: call.string("query") ?? "")
        }
        let result = await libraryTools.run(call)
        let clipped = PromptContextSanitizer.sanitize(result.text, maxCharacters: Self.maximumObservationCharacters)
        let sources = buildCitations(for: call.name, evidence: result.evidence, summary: result.summary)
        return ShadowToolOutcome(text: clipped, summary: result.summary, sources: sources)
    }

    private func searchPersonalContext(query: String) -> ShadowToolOutcome {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return ShadowToolOutcome(text: "Provide a 'query' argument.", summary: "missing query")
        }
        let terms = Self.searchTerms(from: trimmed)
        let claims = personalClaimsProvider()
        let ranked = claims
            .map { claim -> (claim: PersonalClaim, score: Int) in
                let haystack = "\(claim.kind.rawValue) \(claim.text)".lowercased()
                let score = terms.reduce(into: 0) { total, term in
                    if haystack.contains(term) { total += 1 }
                }
                return (claim, score)
            }
            .filter { $0.score > 0 }
            .sorted { lhs, rhs in
                if lhs.score != rhs.score { return lhs.score > rhs.score }
                return lhs.claim.updatedAt > rhs.claim.updatedAt
            }
        guard !ranked.isEmpty else {
            return ShadowToolOutcome(text: "No matching personal context items.", summary: "0 items")
        }
        let top = Array(ranked.prefix(8))
        let lines = top.map { "- [\($0.claim.kind.rawValue)] \($0.claim.text)" }
        let sources = top.prefix(3).map {
            ShadowSourceCitation(
                kind: "personal",
                title: "About you",
                detail: String($0.claim.text.prefix(120)))
        }
        let body = PromptContextSanitizer.sanitize(
            lines.joined(separator: "\n"),
            maxCharacters: Self.maximumObservationCharacters)
        return ShadowToolOutcome(text: body, summary: "\(top.count) items", sources: sources)
    }

    private func buildCitations(
        for toolName: String,
        evidence: ChatEvidence,
        summary: String
    ) -> [ShadowSourceCitation] {
        var citations: [ShadowSourceCitation] = []
        if !evidence.meetingIDs.isEmpty {
            let meetingsByShortID = Dictionary(
                meetingsProvider().map { (SessionLookup.shortID($0.id).lowercased(), $0) },
                uniquingKeysWith: { first, _ in first })
            for shortID in evidence.meetingIDs.sorted().prefix(4) {
                if let meeting = meetingsByShortID[shortID.lowercased()] {
                    citations.append(ShadowSourceCitation(
                        kind: "meeting",
                        title: meeting.title,
                        detail: meeting.startedAt.formatted(date: .abbreviated, time: .shortened),
                        meetingID: meeting.id))
                }
            }
        }
        if citations.isEmpty {
            switch toolName {
            case "search_screen":
                if !evidence.screenIDs.isEmpty {
                    citations.append(ShadowSourceCitation(
                        kind: "screen",
                        title: "Screen memory",
                        detail: summary))
                }
            case "search_files":
                if !summary.hasPrefix("0 ") {
                    citations.append(ShadowSourceCitation(
                        kind: "file",
                        title: "Files",
                        detail: summary))
                }
            case "search_agent_notes":
                if !summary.hasPrefix("0 ") {
                    citations.append(ShadowSourceCitation(
                        kind: "agent_note",
                        title: "Coding agent notes",
                        detail: summary))
                }
            default:
                break
            }
        }
        return citations
    }

    private static func searchTerms(from query: String) -> [String] {
        query.lowercased()
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { $0.count >= 2 }
    }
}
