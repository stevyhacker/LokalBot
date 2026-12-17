import AppKit
import Carbon.HIToolbox
import Foundation

struct ShadowInputSnapshot: Equatable, Sendable {
    private static let moveTolerance: CGFloat = 24
    private let events: [UInt32]
    private let pointer: CGPoint

    init() {
        let types: [CGEventType] = [
            .keyDown, .leftMouseDown, .otherMouseDown, .rightMouseDown,
            .leftMouseDragged, .rightMouseDragged, .scrollWheel,
        ]
        events = types.map { CGEventSource.counterForEventType(.combinedSessionState, eventType: $0) }
        pointer = CGEvent(source: nil)?.location ?? .zero
    }

    func check() throws {
        let current = Self()
        guard events == current.events else { throw ShadowControlError.cancelled }
        let dx = current.pointer.x - pointer.x
        let dy = current.pointer.y - pointer.y
        guard dx * dx + dy * dy <= Self.moveTolerance * Self.moveTolerance else {
            throw ShadowControlError.cancelled
        }
    }
}

struct ShadowDocument: Equatable, Sendable {
    enum Application: String, CaseIterable, Sendable {
        case textEdit = "com.apple.TextEdit"
        case preview = "com.apple.Preview"

        var name: String {
            switch self {
            case .textEdit: "TextEdit"
            case .preview: "Preview"
            }
        }

        static func trusted(bundle: String?, path: String?) throws -> Self {
            guard let bundle, let app = Self(rawValue: bundle),
                  path == "/System/Applications/\(app.name).app" else { throw ShadowControlError.unsupported }
            return app
        }
    }

    struct Origin: Sendable {
        let pid: pid_t
        let app: Application
        let name: String
        let excludedApps: [String]
        let excludedDomains: [String]

        @MainActor
        init(settings: AppSettings) throws {
            guard let front = NSWorkspace.shared.frontmostApplication,
                  !front.isTerminated, front.processIdentifier > 0 else { throw ShadowControlError.unavailable }
            app = try Application.trusted(bundle: front.bundleIdentifier, path: front.bundleURL?.path)
            name = front.localizedName ?? app.name
            pid = front.processIdentifier
            excludedApps = settings.excludedAppList
            excludedDomains = settings.excludedScreenDomainList
            guard !ScreenContextPrivacy.isExcluded(
                appName: app.name, bundleIdentifier: app.rawValue, rules: excludedApps),
                !ScreenContextPrivacy.isExcluded(
                    appName: name, bundleIdentifier: app.rawValue, rules: excludedApps) else {
                throw ShadowControlError.restricted
            }
        }
    }

    struct Field: Equatable, Sendable {
        let text: String
        let range: NSRange
        let editable: Bool

        static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.range == rhs.range && lhs.editable == rhs.editable && lhs.text.utf16.elementsEqual(rhs.text.utf16)
        }

        private var caret: String.Index? {
            guard editable, range.length == 0, range.location >= 0, range.location <= text.utf16.count else { return nil }
            let offset = text.utf16.index(text.utf16.startIndex, offsetBy: range.location)
            return String.Index(offset, within: text)
        }

        var canInsert: Bool { caret != nil }

        func inserting(_ payload: String) throws -> String {
            guard let caret, ShadowCommand.validDraft(payload),
                  text.utf16.count + payload.utf16.count <= 16_384 else { throw ShadowControlError.unsupported }
            return text.replacingCharacters(in: caret..<caret, with: payload)
        }

        static func read(_ node: ShadowAXNode) throws -> Self {
            guard node.role == kAXTextAreaRole,
                  let count = node.attribute(kAXNumberOfCharactersAttribute) as? Int,
                  (0...16_384).contains(count), let value = node.string(kAXValueAttribute),
                  value.utf16.count == count, ScreenContextPrivacy.redact(value).count == 0 else {
                throw ShadowControlError.restricted
            }
            let selection = try node.selection()
            guard selection.location <= count, selection.length <= count - selection.location else {
                throw ShadowControlError.changed
            }
            return Self(text: value, range: selection, editable: node.canSet(kAXSelectedTextAttribute))
        }
    }

    let application: ShadowAXNode
    let window: ShadowAXNode
    let focused: ShadowAXNode
    let title: String
    let identifier: String?
    let field: Field?

    static func checkSession() throws {
        guard AXIsProcessTrusted() else { throw ShadowControlError.missingAccessibility }
        guard !IsSecureEventInputEnabled(),
              let session = CGSessionCopyCurrentDictionary() as? [String: Any],
              session[kCGSessionOnConsoleKey as String] as? Bool == true,
              session["CGSSessionScreenIsLocked"] as? Bool != true else { throw ShadowControlError.restricted }
    }

    static func read(_ origin: Origin) throws -> Self {
        try checkSession()
        let app = try ShadowAXNode(AXUIElementCreateApplication(origin.pid), pid: origin.pid)
        guard app.bool(kAXFrontmostAttribute) == true,
              let window = app.element(kAXFocusedWindowAttribute),
              window.role == kAXWindowRole, window.string(kAXSubroleAttribute) == kAXStandardWindowSubrole,
              window.bool(kAXMinimizedAttribute) == false,
              let title = window.string(kAXTitleAttribute), !title.isEmpty,
              let focused = app.element(kAXFocusedUIElementAttribute),
              focused.element(kAXWindowAttribute) == window || focused == window else {
            throw ShadowControlError.changed
        }
        let observation = ScreenContextPrivacy.Observation(
            appName: origin.name, bundleIdentifier: origin.app.rawValue, windowTitle: title, sourceURL: nil,
            focusedSecureField: ScreenAccessibilityReader.secureFieldStatus(focused.raw))
        guard ScreenContextPrivacy.permitsContent(
            observation, excludedApps: origin.excludedApps, excludedDomains: origin.excludedDomains),
            ScreenContextPrivacy.redact(title).count == 0, focused.role != "AXWebArea" else {
            throw ShadowControlError.restricted
        }
        let field: Field?
        switch origin.app {
        case .textEdit:
            field = try Field.read(focused)
        case .preview:
            guard let role = focused.role,
                  [kAXWindowRole, kAXScrollAreaRole, kAXGroupRole, kAXSplitGroupRole, "AXPDFView", "AXImage"]
                    .contains(role) else { throw ShadowControlError.unsupported }
            field = nil
        }
        return Self(application: app, window: window, focused: focused, title: title,
                    identifier: window.string(kAXDocumentAttribute), field: field)
    }

    func checkFocus() throws {
        try Self.checkSession()
        guard application.bool(kAXFrontmostAttribute) == true,
              application.element(kAXFocusedWindowAttribute) == window,
              application.element(kAXFocusedUIElementAttribute) == focused,
              window.string(kAXTitleAttribute) == title,
              window.string(kAXDocumentAttribute) == identifier else { throw ShadowControlError.changed }
    }
}
