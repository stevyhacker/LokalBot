import Foundation

enum CotypingAppMode: String, Codable, CaseIterable, Identifiable, Sendable {
    case `default`
    case enabled
    case disabled

    var id: String { rawValue }
    var label: String {
        switch self {
        case .default: "Default"
        case .enabled: "Enabled"
        case .disabled: "Disabled"
        }
    }
}

struct CotypingAppOverride: Codable, Equatable, Identifiable, Sendable {
    var appIdentifier: String
    var displayName: String
    var mode: CotypingAppMode = .default
    var completeInCodeEditors: Bool = false
    var completeInTerminal: Bool = false

    var id: String { appIdentifier.lowercased() }

    func matches(appName: String, bundleID: String?) -> Bool {
        let needle = appIdentifier.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !needle.isEmpty else { return false }
        if let bundle = bundleID?.lowercased(), !bundle.isEmpty, bundle == needle || bundle.hasPrefix(needle + ".") {
            return true
        }
        let name = appName.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return !name.isEmpty && name == needle
    }
}

enum CotypingAppOverridePolicy {
    static func match(
        in overrides: [CotypingAppOverride],
        appName: String,
        bundleID: String?
    ) -> CotypingAppOverride? {
        overrides.first { $0.matches(appName: appName, bundleID: bundleID) }
    }
}

enum CotypingTerminalPromptDetector {
    static let codingAgentHints: [String] = [
        "claude", "codex", "opencode", "kilo", "copilot", "pi",
        "tmux", "zellij", "herdr", "orca",
    ]

    static func looksLikeCodingAgentTerminal(windowTitle: String?, precedingText: String) -> Bool {
        if let title = windowTitle?.lowercased(),
           codingAgentHints.contains(where: { title.contains($0) }) {
            return true
        }
        let tail = precedingText.split(separator: "\n", omittingEmptySubsequences: false).last.map(String.init) ?? ""
        let trimmed = tail.trimmingCharacters(in: .whitespaces)
        return trimmed.hasPrefix("❯ ") || trimmed.hasPrefix("› ") || trimmed.hasPrefix("> ")
    }

    static func cleanedPromptText(from precedingText: String) -> String {
        let lines = precedingText.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        guard let last = lines.last else { return precedingText }
        for marker in ["❯ ", "› ", "> "] {
            if let range = last.range(of: marker) {
                let candidate = String(last[range.upperBound...])
                if !candidate.isEmpty { return candidate }
            }
        }
        return precedingText
    }
}

enum CotypingCodeEditorDetector {
    static func isCodeBuffer(
        surfaceClass: CotypingSurfaceClass,
        role: String,
        domClassList: [String],
        roleDescription: String?
    ) -> Bool {
        guard surfaceClass == .codeEditor else { return false }
        let classes = domClassList.map { $0.lowercased() }
        if classes.contains(where: { $0.contains("inputarea") || $0.contains("monaco-editor") || $0.contains("cm-content") }) {
            return true
        }
        if let desc = roleDescription?.lowercased(), desc.contains("source code") || desc.contains("code editor") {
            return true
        }
        return role == "AXTextArea" && classes.isEmpty
    }
}
