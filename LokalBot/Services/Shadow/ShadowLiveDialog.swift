import Foundation

enum ShadowLiveIntent: Equatable {
    case end
    case discard
    case confirm
    case source
    case edit
    case ask
    case point(String)
    case select(ShadowSelection)
    case insertAnswer
    case next
    case previous
    case command(ShadowCommand)
    case unknown

    static func nameCorrection(_ original: String, _ candidate: String, _ vocabulary: String) -> Bool {
        guard parse(original, reviewing: true) == .edit,
              parse(candidate, reviewing: true) == .edit else { return false }
        func words(_ text: String) -> [String] {
            text.split { !$0.isLetter && !$0.isNumber }.map { $0.lowercased() }
        }
        let before = words(original)
        let after = words(candidate)
        guard before.count == after.count, before.first == after.first else { return false }
        let edits = before.indices.filter { before[$0] != after[$0] }
        guard edits.count == 1, let index = edits.first else { return false }
        let names = words(vocabulary)
        return !names.contains(before[index]) && names.contains(after[index])
    }

    static func replying(_ words: String) -> Bool {
        [
            "draft a reply", "draft a response", "write a reply", "write a response", "compose a reply",
        ].contains(where: words.hasPrefix)
    }

    static func composing(_ words: String) -> Bool {
        replying(words) || ["draft a summary", "write a summary", "rewrite this"].contains(where: words.hasPrefix)
    }

    static func parse(_ input: String, reviewing: Bool, last: ShadowControl? = nil) -> Self {
        guard ShadowCommand.validDraft(input) else { return .unknown }
        let utterance = input.trimmingCharacters(in: .whitespacesAndNewlines)
        var words = utterance.lowercased()
        while words.hasSuffix(".") || words.hasSuffix("!") { words.removeLast() }
        words = words.trimmingCharacters(in: .whitespaces)
        switch words {
        case "stop", "stop listening", "stop shadow", "stop local shadow", "end session": return .end
        case "never mind", "cancel", "cancel draft", "discard", "discard draft", "discard the draft":
            return reviewing ? .discard : .end
        case "confirm insert", "confirm, insert", "confirm. insert", "confirm insertion", "insert draft", "insert the draft":
            return reviewing ? .confirm : .unknown
        case "open meeting", "open the meeting": return reviewing ? .source : .unknown
        case "next page", "next": return .next
        case "previous page", "go back": return .previous
        default: break
        }
        if reviewing {
            let edits = [
                "keep ", "revise ", "change ", "remove ", "make ", "shorten ", "rewrite ", "drop ",
                "replace ", "add ", "use ", "delete ", "rephrase ", "actually ", "actually, ",
            ]
            return edits.contains(where: words.hasPrefix) ? .edit : .unknown
        }
        if ["insert that", "insert the answer", "insert your answer", "put that here"].contains(words) {
            return .insertAnswer
        }
        if let selection = ShadowSelection(words) { return .select(selection) }
        if let command = ShadowCommand.parse(utterance) { return .command(command) }
        for prefix in ["show me ", "show ", "point to ", "find "] where words.hasPrefix(prefix) {
            let label = String(words.dropFirst(prefix.count)).trimmingCharacters(in: CharacterSet(charactersIn: "?"))
            if !label.isEmpty && label.utf8.count <= 150 { return .point(label) }
        }
        if composing(words) { return .ask }
        for prefix in ["type ", "write "] where words.hasPrefix(prefix) {
            let content = String(utterance.dropFirst(prefix.count)).trimmingCharacters(in: .whitespaces)
            if ShadowCommand.validDraft(content) { return .command(.insert(content)) }
        }
        if let last {
            switch words {
            case "click it", "click that", "do it": return .command(.change(last, nil))
            case "turn it on", "turn that on": return last.isZoom ? .unknown : .command(.change(last, true))
            case "turn it off", "turn that off": return last.isZoom ? .unknown : .command(.change(last, false))
            default: break
            }
        }
        let questions = [
            "what ", "what's ", "what’s ", "whats ", "which ", "how ", "why ", "who ", "where ", "when ",
            "describe ", "summarize ", "summarise ", "read ", "explain ", "is ", "are ", "tell me ",
            "can you see ", "do you see ", "compare ", "and now", "and what ",
        ]
        return questions.contains(where: words.hasPrefix) ? .ask : .unknown
    }
}

enum ShadowSelection: Equatable, Sendable {
    case phrase(String)
    case all
    case start
    case end
    case clear

    init?(_ words: String) {
        switch words {
        case "select all", "select all text": self = .all
        case "go to the start", "move to the start", "move to the beginning": self = .start
        case "go to the end", "move to the end": self = .end
        case "clear selection", "clear the selection", "deselect": self = .clear
        default:
            guard words.hasPrefix("select ") else { return nil }
            let query = String(words.dropFirst(7)).trimmingCharacters(in: .whitespaces)
            guard !query.isEmpty, query.utf8.count <= 160,
                  query.allSatisfy({ $0.isLetter || $0.isNumber || " -'’".contains($0) }) else { return nil }
            self = .phrase(query)
        }
    }

    func range(in text: String, old: NSRange) throws -> NSRange {
        let length = text.utf16.count
        switch self {
        case .all where length > 0: return NSRange(location: 0, length: length)
        case .start: return NSRange(location: 0, length: 0)
        case .end: return NSRange(location: length, length: 0)
        case .clear where Range(old, in: text) != nil: return NSRange(location: NSMaxRange(old), length: 0)
        case .phrase(let value):
            guard !value.isEmpty else { throw ShadowControlError.unsupported }
            let word = #"[\p{L}\p{N}\p{M}_]"#
            let escaped = value.split(separator: " ").map { NSRegularExpression.escapedPattern(for: String($0)) }
                .joined(separator: " *")
            guard !escaped.isEmpty else { throw ShadowControlError.unsupported }
            let regex = try NSRegularExpression(
                pattern: "(?<!\(word))(?=(\(escaped))(?!\(word)))", options: .caseInsensitive)
            let matches = regex.matches(in: text, range: NSRange(location: 0, length: length))
            guard let hit = matches.first else { throw ShadowControlError.unsupported }
            guard matches.count == 1 else { throw ShadowControlError.ambiguous }
            let output = hit.range(at: 1)
            guard Range(output, in: text) != nil else { throw ShadowControlError.unsupported }
            return output
        default: throw ShadowControlError.unsupported
        }
    }
}

struct ShadowLivePages {
    let pages: [String]
    private(set) var index = 0
    private var seen = 0
    private var painted: ContinuousClock.Instant?
    private var ticket: UUID?

    init(_ text: String = "") {
        var result: [String] = []
        var page = ""
        var column = 0
        var line = 0
        for scalar in text.unicodeScalars {
            let width = scalar == "\t" ? 8 : (scalar.isASCII ? 1 : 2)
            if scalar == "\n" || column + width > 36 {
                line += 1
                column = 0
            }
            if line >= 6 {
                result.append(page)
                page = ""
                line = 0
            }
            column += width
            page.unicodeScalars.append(scalar)
        }
        if !page.isEmpty { result.append(page) }
        pages = result
    }

    var current: String { pages.indices.contains(index) ? pages[index] : "" }
    var hasNext: Bool { index + 1 < pages.count }

    mutating func navigate(forward: Bool) {
        if forward && seen > index && hasNext {
            index += 1
        } else if !forward {
            index = max(0, index - 1)
        }
    }

    mutating func present(_ token: UUID?) {
        ticket = token
        painted = nil
    }

    mutating func rendered(_ token: UUID, at time: ContinuousClock.Instant = .now) {
        guard ticket == token else { return }
        ticket = nil
        painted = time
        seen = max(seen, index + 1)
    }

    func confirmable(at earliest: ContinuousClock.Instant) -> Bool {
        guard let painted, seen == pages.count, index + 1 == pages.count else { return false }
        return earliest >= painted + .milliseconds(240)
    }
}
