import Foundation

enum ShadowControl: String, CaseIterable, Sendable {
    case bold = "Bold"
    case italic = "Italic"
    case underline = "Underline"
    case zoomIn = "Zoom in"
    case zoomOut = "Zoom out"

    var isZoom: Bool { self == .zoomIn || self == .zoomOut }

    static func named(_ name: String) -> Self? {
        if name == "italics" { return .italic }
        return allCases.first { $0.rawValue.lowercased() == name }
    }
}

enum ShadowCommand: Equatable, Sendable {
    case stop
    case show(ShadowControl)
    case change(ShadowControl, Bool?)
    case insert(String)
    case meeting(String, yesterday: Bool = false)

    static func examples(
        control: Bool, canInsert: Bool, meetings: Bool, adjustable: (ShadowControl) -> Bool?
    ) -> [String] {
        var choices: [String] = []
        if control && canInsert {
            choices.append("Insert hello")
            if meetings { choices.append("Draft from meeting Northwind") }
        }
        for name in ShadowControl.allCases {
            guard let adjustable = adjustable(name) else { continue }
            if !control || !adjustable {
                choices.append("Show \(name.rawValue)")
            } else {
                choices.append(name.isZoom ? name.rawValue : "Click \(name.rawValue)")
            }
            if choices.count == 3 { break }
        }
        return choices
    }

    static func validDraft(_ text: String) -> Bool {
        guard text.utf8.count <= 4096, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        return !text.unicodeScalars.contains { scalar in
            switch scalar.value {
            case 9, 10: false
            case 0...31, 127...159, 0x202A...0x202E, 0x2066...0x2069: true
            default: false
            }
        }
    }

    static func parse(_ input: String) -> Self? {
        let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard validDraft(text) else { return nil }
        func argument(_ prefix: String, in line: String) -> String? {
            guard line.prefix(prefix.count).lowercased() == prefix else { return nil }
            let suffix = line.dropFirst(prefix.count).trimmingCharacters(in: .whitespacesAndNewlines)
            return suffix.isEmpty ? nil : suffix
        }
        if let payload = argument("insert ", in: text) { return .insert(payload) }
        if let query = argument("draft from meeting ", in: text) {
            return query.utf8.count <= 200 ? .meeting(query) : nil
        }
        var words = text.lowercased()
        if words.hasSuffix(".") || words.hasSuffix("!") { words.removeLast() }
        for prefix in ["use yesterday's ", "use yesterday’s "] {
            guard let rest = argument(prefix, in: words) else { continue }
            for suffix in [" decision to draft two lines here", " decision to draft 2 lines here"]
                where rest.hasSuffix(suffix) {
                let title = rest.dropLast(suffix.count).trimmingCharacters(in: .whitespacesAndNewlines)
                guard !title.isEmpty, title.utf8.count <= 200 else { return nil }
                return .meeting(title, yesterday: true)
            }
        }
        guard text.utf8.allSatisfy({ $0 < 128 }) else { return nil }
        if ["stop", "cancel", "never mind"].contains(words) { return .stop }
        var question = words
        while question.hasSuffix("?") { question.removeLast() }
        for prefix in ["show ", "show me ", "where is ", "find "] {
            if let name = argument(prefix, in: question), let control = ShadowControl.named(name) {
                return .show(control)
            }
        }
        if let control = ShadowControl.named(words), control.isZoom { return .change(control, nil) }
        let forms: [(String, Bool?)] = [
            ("click ", nil), ("toggle ", nil), ("turn on ", true), ("turn off ", false), ("make this ", true),
        ]
        for (prefix, state) in forms {
            if let name = argument(prefix, in: words),
               let control = ShadowControl.named(name), !control.isZoom || prefix == "click " {
                return .change(control, state)
            }
        }
        return nil
    }
}

enum ShadowControlError: Error, Equatable, Sendable {
    case cancelled
    case unavailable
    case unsupported
    case ambiguous
    case restricted
    case changed
    case unverified
    case missingSpeech
    case missingScreen
    case missingWriter
    case noMeeting
    case missingAccessibility
    case microphone
}

final class ShadowPermit: @unchecked Sendable {
    let control: Bool
    private let expires: ContinuousClock.Instant
    private let lock = NSLock()
    private var stopped = false
    private var used = false

    init(control: Bool, duration: Duration = .seconds(90)) {
        self.control = control
        expires = .now + duration
    }

    func cancel() {
        lock.withLock { stopped = true }
    }

    func check() throws {
        guard lock.withLock({ !stopped && .now < expires }), !Task.isCancelled else {
            throw ShadowControlError.cancelled
        }
    }

    func admit() throws {
        try lock.withLock {
            guard control else { throw ShadowControlError.restricted }
            guard !stopped, !used, .now < expires, !Task.isCancelled else { throw ShadowControlError.cancelled }
            used = true
        }
    }
}
