import ApplicationServices
import Foundation

struct ShadowAXNode: @unchecked Sendable, Equatable {
    let raw: AXUIElement
    let pid: pid_t

    init(_ element: AXUIElement, pid: pid_t) throws {
        var owner: pid_t = 0
        guard AXUIElementGetPid(element, &owner) == .success, owner == pid else {
            throw ShadowControlError.changed
        }
        AXUIElementSetMessagingTimeout(element, 0.1)
        self.raw = element
        self.pid = pid
    }

    static func == (left: Self, right: Self) -> Bool {
        left.pid == right.pid && CFEqual(left.raw, right.raw)
    }

    func attribute(_ name: String) -> CFTypeRef? {
        var result: CFTypeRef?
        guard AXUIElementCopyAttributeValue(raw, name as CFString, &result) == .success else { return nil }
        return result
    }

    func string(_ name: String) -> String? { attribute(name) as? String }

    func bool(_ name: String) -> Bool? { attribute(name) as? Bool }

    func element(_ name: String) -> Self? {
        guard let value = attribute(name), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return try? Self(value as! AXUIElement, pid: pid)
    }

    func children() throws -> [Self] {
        var count: CFIndex = 0
        let status = AXUIElementGetAttributeValueCount(raw, kAXChildrenAttribute as CFString, &count)
        if status == .attributeUnsupported || status == .noValue { return [] }
        guard status == .success, (0...100).contains(count) else { throw ShadowControlError.unavailable }
        guard count > 0 else { return [] }
        var array: CFArray?
        guard AXUIElementCopyAttributeValues(raw, kAXChildrenAttribute as CFString, 0, count, &array) == .success,
              let values = array as? [AXUIElement], values.count == count else {
            throw ShadowControlError.changed
        }
        return try values.map { try Self($0, pid: pid) }
    }

    var canPress: Bool {
        var actions: CFArray?
        return bool(kAXEnabledAttribute) == true && bool("AXHidden") != true &&
            AXUIElementCopyActionNames(raw, &actions) == .success &&
            (actions as? [String])?.contains(kAXPressAction) == true
    }

    func canSet(_ name: String) -> Bool {
        var settable = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(raw, name as CFString, &settable) == .success && settable.boolValue
    }

    var role: String? { string(kAXRoleAttribute) }

    var frame: CGRect? {
        guard let position = attribute(kAXPositionAttribute), let size = attribute(kAXSizeAttribute),
              CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero
        var extent = CGSize.zero
        guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
              AXValueGetValue(size as! AXValue, .cgSize, &extent),
              point.x.isFinite, point.y.isFinite, extent.width.isFinite, extent.height.isFinite,
              extent.width > 0, extent.height > 0 else { return nil }
        return CGRect(origin: point, size: extent)
    }

    func selection() throws -> NSRange {
        guard let value = attribute(kAXSelectedTextRangeAttribute),
              CFGetTypeID(value) == AXValueGetTypeID() else { throw ShadowControlError.unsupported }
        var range = CFRange()
        guard AXValueGetValue(value as! AXValue, .cfRange, &range),
              range.location >= 0, range.length >= 0 else { throw ShadowControlError.unsupported }
        return NSRange(location: range.location, length: range.length)
    }
}
