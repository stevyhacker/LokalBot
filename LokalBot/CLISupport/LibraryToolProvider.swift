import Foundation

struct ToolDefinition {
    var name: String
    var description: String
    var inputSchema: JSONValue

    var json: JSONValue {
        .object([
            "name": .string(name),
            "description": .string(description),
            "inputSchema": inputSchema,
        ])
    }
}

enum ToolErrorCode: String {
    case accessDisabled = "access_disabled"
    case screenAccessDisabled = "screen_access_disabled"
    case personalContextDisabled = "personal_context_disabled"
    case personalContextUnavailable = "personal_context_unavailable"
    case filesAccessDisabled = "files_access_disabled"
    case filesUnavailable = "files_unavailable"
    case agentNotesAccessDisabled = "agent_notes_access_disabled"
    case agentNotesUnavailable = "agent_notes_unavailable"
    case reviewDeskAccessDisabled = "review_desk_access_disabled"
    case reviewDocNotFound = "review_doc_not_found"
    case reviewFollowUpNotFound = "review_follow_up_not_found"
    case reviewSubmitDisabled = "review_submit_disabled"
    case reviewSubmitUnauthorized = "review_submit_unauthorized"
    case screenMemoryUnavailable = "screen_memory_unavailable"
    case screenshotNotFound = "screenshot_not_found"
    case appNotRunning = "app_not_running"
    case engineUnavailable = "engine_unavailable"
    case modelLoadingTimeout = "model_loading_timeout"
    case meetingNotFound = "meeting_not_found"
    case ambiguousID = "ambiguous_id"
    case unknownTool = "unknown_tool"
    case invalidArguments = "invalid_arguments"
}

struct CodedCommandError: LocalizedError, Equatable {
    let code: ToolErrorCode
    let message: String

    var errorDescription: String? { "[\(code.rawValue)] \(message)" }
}

struct ToolResult {
    struct ImageContent: Equatable, Sendable {
        var data: String
        var mimeType: String
    }

    var text: String
    var isError: Bool
    var images: [ImageContent] = []

    static func text(_ text: String) -> ToolResult {
        ToolResult(text: text, isError: false)
    }

    static func error(_ code: ToolErrorCode, _ message: String) -> ToolResult {
        ToolResult(text: "[\(code.rawValue)] \(message)", isError: true)
    }

    var json: JSONValue {
        var blocks: [JSONValue] = [
            .object(["type": "text", "text": .string(text)]),
        ]
        for image in images {
            blocks.append(.object([
                "type": "image",
                "data": .string(image.data),
                "mimeType": .string(image.mimeType),
            ]))
        }
        return .object([
            "content": .array(blocks),
            "isError": .bool(isError),
        ])
    }
}

protocol LibraryToolProvider {
    var tools: [ToolDefinition] { get }
    func call(name: String, arguments: JSONValue?) async -> ToolResult
    func call(name: String, arguments: JSONValue?, client: MCPClientIdentity?) async -> ToolResult
}

extension LibraryToolProvider {
    func call(name: String, arguments: JSONValue?, client: MCPClientIdentity?) async -> ToolResult {
        await call(name: name, arguments: arguments)
    }
}
