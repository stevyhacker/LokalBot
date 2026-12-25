import Foundation

enum ChatControlTokens {
    private static let marker = try? NSRegularExpression(
        pattern: #"<([|｜][A-Za-z_/]|[A-Za-z_]+[|｜]>|(?:start|end)_of_turn>|/?(?:think|tool_call|tool_response)>)"#)
    private static let bracket = try? NSRegularExpression(pattern: #"\[(/?INST\])"#)

    static func defused(_ text: String) -> String {
        var result = text
        if result.contains("<") { result = spaced(result, marker, "< $1") }
        if result.contains("INST]") { result = spaced(result, bracket, "[ $1") }
        return result
    }

    private static func spaced(_ text: String, _ expression: NSRegularExpression?, _ template: String) -> String {
        expression?.stringByReplacingMatches(
            in: text, range: NSRange(text.startIndex..., in: text), withTemplate: template) ?? text
    }
}
