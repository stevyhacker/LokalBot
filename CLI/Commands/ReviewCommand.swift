import ArgumentParser
import Foundation

struct ReviewCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "review",
        abstract: "Read Review Desk documents, annotations, and follow-ups, or submit one-page plans/results.",
        subcommands: [
            ReviewListCommand.self,
            ReviewGetCommand.self,
            ReviewAnnotationsCommand.self,
            ReviewFollowUpsCommand.self,
            ReviewFollowUpDetailCommand.self,
            ReviewSubmitCommand.self,
        ])
}

private func emitToolResult(_ result: ToolResult) throws {
    if result.isError {
        FileHandle.standardError.write(Data((result.text + "\n").utf8))
        throw ExitCode.failure
    }
    print(result.text)
}

struct ReviewListCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "list",
        abstract: "List Review Desk documents.")

    @Option(name: .long, help: "Filter by kind: all, plan, result, meeting, project, file, session.")
    var kind: String?

    @Option(name: .long, help: "Filter by status: all, ready, reviewed, archived, handedOff.")
    var status: String?

    @Option(name: .long, help: "Maximum documents to return.")
    var limit: Int = 30

    func run() async throws {
        let result = ReviewDeskTools.listDocs(
            root: SessionLookup.storageRootURL,
            kind: kind,
            status: status,
            limit: limit)
        try emitToolResult(result)
    }
}

struct ReviewGetCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "get",
        abstract: "Read one Review Desk document and its revision Markdown.")

    @Argument(help: "Review Desk document ID.")
    var id: String

    @Option(name: .long, help: "Optional full or 7-character revision hash.")
    var rev: String?

    func run() async throws {
        let result = ReviewDeskTools.getDoc(
            root: SessionLookup.storageRootURL,
            id: id,
            revisionHash: rev)
        try emitToolResult(result)
    }
}

struct ReviewAnnotationsCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "annotations",
        abstract: "Read typed notes, handwriting transcriptions, anchors, and render PNG page images.")

    @Argument(help: "Review Desk document ID.")
    var id: String

    @Option(name: .long, help: "Optional full or 7-character revision hash.")
    var rev: String?

    @Option(name: .long, help: "Output directory for JSON sidecar and rendered PNG page images.")
    var out: String?

    @Flag(name: .long, help: "Render PNG page images of annotated pages.")
    var includeImages: Bool = false

    @Flag(name: .long, help: "Skip rendering page PNG images.")
    var noImages: Bool = false

    func run() async throws {
        let outURL = out.map { URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath, isDirectory: true) }
        let rendersImages = !noImages && (includeImages || outURL != nil)
        let result = ReviewDeskTools.getAnnotations(
            root: SessionLookup.storageRootURL,
            id: id,
            revisionHash: rev,
            outputDirectory: outURL,
            includeImages: rendersImages)
        try emitToolResult(result)
    }
}

struct ReviewFollowUpsCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "follow-ups",
        abstract: "List Review Desk follow-ups surfaced from plans, results, and agent sessions.")

    @Option(name: .long, help: "Filter by status: open (default), dismissed, handed_off, or all.")
    var status: String = "open"

    @Option(name: .long, help: "Maximum follow-ups to return.")
    var limit: Int = 30

    func run() async throws {
        let result = ReviewDeskTools.listFollowUps(
            root: SessionLookup.storageRootURL,
            status: status,
            limit: limit)
        try emitToolResult(result)
    }
}

struct ReviewFollowUpDetailCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "follow-up",
        abstract: "Read one Review Desk follow-up item in full.")

    @Argument(help: "Follow-up item ID.")
    var id: String

    func run() async throws {
        let result = ReviewDeskTools.getFollowUp(
            root: SessionLookup.storageRootURL,
            id: id)
        try emitToolResult(result)
    }
}

struct ReviewSubmitCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "submit",
        abstract: "Submit a one-page Markdown plan or result to Review Desk (requires per-agent submit grant).",
        discussion: """
            Target a single A5 page using the template:
              # Title
              **Goal.** ...
              **Context.** ...
              **Approach.** ...
              **Risks / open questions.** ...
              **Done when.** ...
            Pass --file <path> or pipe Markdown on stdin. Requires Settings → AI agents →
            Allow agents to submit to Review Desk and a grant for the --agent id.
            """)

    @Option(name: .long, help: "Agent identifier (e.g. claude-code, codex). Falls back to LOKALBOT_AGENT_ID.")
    var agent: String?

    @Option(name: .long, help: "Path to a Markdown file to submit (reads stdin if omitted).")
    var file: String?

    @Option(name: .long, help: "Document kind: plan (default) or result.")
    var kind: String?

    @Option(name: .long, help: "Optional title overriding YAML front matter or H1.")
    var title: String?

    @Option(name: .long, help: "Optional project name.")
    var project: String?

    @Option(name: .long, help: "Optional coding-agent session ID.")
    var session: String?

    func run() async throws {
        let markdown: String
        if let file {
            let url = URL(fileURLWithPath: (file as NSString).expandingTildeInPath)
            markdown = try String(contentsOf: url, encoding: .utf8)
        } else {
            let data = FileHandle.standardInput.readDataToEndOfFile()
            markdown = String(decoding: data, as: UTF8.self)
        }
        let resolvedAgent = agent
            ?? ProcessInfo.processInfo.environment["LOKALBOT_AGENT_ID"]
            ?? ProcessAncestry.describe(pid: getppid())
        let result = ReviewDeskTools.submitDoc(
            root: SessionLookup.storageRootURL,
            rawAgentID: resolvedAgent,
            agentLabel: agent,
            markdown: markdown,
            kindRaw: kind,
            title: title,
            project: project,
            sourceSessionID: session)
        try emitToolResult(result)
    }
}
