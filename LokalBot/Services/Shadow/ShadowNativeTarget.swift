import ApplicationServices
import Foundation

enum ShadowAction: Equatable, Sendable {
    case locate(ShadowControl)
    case change(ShadowControl, Bool?)
    case insert(String)
    case select(ShadowSelection)
}

enum ShadowPlan: Equatable, Sendable {
    case ready(ShadowAction)
    case review(String)
    case draft(String, yesterday: Bool = false)

    init(command: ShadowCommand, control: Bool, canInsert: Bool, meetings: Bool) throws {
        switch command {
        case .stop: throw ShadowControlError.cancelled
        case .show(let name): self = .ready(.locate(name))
        case .change(let name, let desired):
            self = .ready(control ? .change(name, desired) : .locate(name))
        case .insert(let text):
            guard control && canInsert && ShadowCommand.validDraft(text) else { throw ShadowControlError.unsupported }
            self = .review(text)
        case .meeting(let query, let yesterday):
            guard control && canInsert && meetings else { throw ShadowControlError.restricted }
            self = .draft(query, yesterday: yesterday)
        }
    }
}

enum ShadowReceipt: Sendable {
    case located(String, CGRect)
    case verified(String)
}

struct ShadowNativeTarget: Sendable {
    private let origin: ShadowDocument.Origin
    private let document: ShadowDocument
    private let controls: [ShadowNativeControl]

    var destination: String { "\(origin.name) · \(document.title)" }
    var canInsert: Bool { document.field?.canInsert == true }
    func examples(control: Bool, meetings: Bool) -> [String] {
        ShadowCommand.examples(control: control, canInsert: canInsert, meetings: meetings) { name in
            let matches = controls.filter { $0.name == name }
            guard matches.count == 1 else { return nil }
            return matches[0].reading != nil
        }
    }

    init(origin: ShadowDocument.Origin, permit: ShadowPermit) throws {
        try permit.check()
        self.origin = origin
        document = try ShadowDocument.read(origin)
        controls = try ShadowNativeControl.controls(in: document)
        try document.checkFocus()
        try permit.check()
    }

    func check(permit: ShadowPermit, input: ShadowInputSnapshot) throws {
        try permit.check()
        try input.check()
        guard try ShadowDocument.read(origin) == document else { throw ShadowControlError.changed }
        try document.checkFocus()
        try input.check()
        try permit.check()
    }

    func perform(
        _ action: ShadowAction, permit: ShadowPermit, input: ShadowInputSnapshot
    ) throws -> ShadowReceipt {
        try check(permit: permit, input: input)
        switch action {
        case .locate(let name):
            let target = try resolve(name)
            try document.checkFocus()
            try input.check()
            try permit.check()
            return .located(target.guide, target.rect)
        case .change(let name, let desired):
            let target = try resolve(name)
            guard let before = target.reading, target.node.canPress else { throw ShadowControlError.unsupported }
            if let desired, before == .selected(desired) {
                try check(permit: permit, input: input)
                return .verified("\(name.rawValue) · Already \(desired ? "on" : "off")")
            }
            try check(permit: permit, input: input)
            try permit.admit()
            AXUIElementPerformAction(target.node.raw, kAXPressAction as CFString)
            try verify { target.didChange() }
            if case .selected(let wasOn) = before {
                return .verified("\(name.rawValue) · \(wasOn ? "Off" : "On")")
            }
            return .verified(name.rawValue)
        case .select(let motion):
            guard let field = document.field, document.focused.canSet(kAXSelectedTextRangeAttribute) else {
                throw ShadowControlError.unsupported
            }
            let range = try motion.range(in: field.text, old: field.range)
            var selection = CFRange(location: range.location, length: range.length)
            guard let value = AXValueCreate(.cfRange, &selection) else { throw ShadowControlError.unavailable }
            try check(permit: permit, input: input)
            try permit.admit()
            AXUIElementSetAttributeValue(document.focused.raw, kAXSelectedTextRangeAttribute as CFString, value)
            try verify {
                document.focused.string(kAXValueAttribute) == field.text && (try? document.focused.selection()) == range
            }
            return .verified("Selection updated")
        case .insert(let payload):
            guard let field = document.field else { throw ShadowControlError.unsupported }
            let expected = try field.inserting(payload)
            try check(permit: permit, input: input)
            try permit.admit()
            AXUIElementSetAttributeValue(
                document.focused.raw, kAXSelectedTextAttribute as CFString, payload as CFString)
            try verify { document.focused.string(kAXValueAttribute) == expected }
            return .verified("Text inserted and verified")
        }
    }

    private func resolve(_ name: ShadowControl) throws -> ShadowNativeControl {
        let matches = controls.filter { $0.name == name }
        guard let target = matches.first else { throw ShadowControlError.unsupported }
        guard matches.count == 1 else { throw ShadowControlError.ambiguous }
        let current = try ShadowNativeControl.controls(in: document).filter { $0.name == name }
        guard current == [target] else { throw ShadowControlError.changed }
        return target
    }

    private func verify(_ predicate: () -> Bool) throws {
        let deadline = ContinuousClock.now + .milliseconds(350)
        repeat {
            guard !Task.isCancelled, (try? ShadowDocument.checkSession()) != nil,
                  document.application.element(kAXFocusedWindowAttribute) == document.window,
                  document.application.element(kAXFocusedUIElementAttribute) == document.focused,
                  ScreenAccessibilityReader.secureFieldStatus(document.focused.raw) == false else {
                throw ShadowControlError.unverified
            }
            if predicate() { return }
            Thread.sleep(forTimeInterval: 0.008)
        } while ContinuousClock.now < deadline
        throw ShadowControlError.unverified
    }
}
