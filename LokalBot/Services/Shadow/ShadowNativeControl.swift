import ApplicationServices
import Foundation

struct ShadowNativeControl: Equatable, Sendable {
    enum Reading: Equatable, Sendable {
        case selected(Bool)
        case zoom(ShadowAXNode, CGFloat)
    }

    let name: ShadowControl
    let node: ShadowAXNode
    let guide: String
    let rect: CGRect
    let reading: Reading?

    static func controls(in document: ShadowDocument) throws -> [Self] {
        let limit = ContinuousClock.now + .milliseconds(900)
        let roots = try document.window.children()
        let toolbar = roots.filter { $0.role == kAXToolbarRole }
        guard toolbar.count <= 1 else { throw ShadowControlError.ambiguous }
        let indicator = document.field == nil ? try zoomIndicator(from: roots, limit: limit) : nil
        var controls: [Self] = []
        if let root = toolbar.first {
            let matches = try toolbarItems(root, limit: limit)
            for (name, node) in matches where name.isZoom == (document.field == nil) {
                guard node.element(kAXWindowAttribute) == document.window,
                      let frame = node.frame, let toolbarFrame = root.frame,
                      frame.intersects(toolbarFrame), node.canPress else { continue }
                let state = name.isZoom ? indicator : selection(node)
                controls.append(Self(name: name, node: node, guide: name.rawValue, rect: frame, reading: state))
            }
        }
        if document.field != nil {
            let menu = try fontItems(in: document.application, limit: limit)
            let names = Set(controls.map(\.name))
            controls += menu.filter { !names.contains($0.name) }
        }
        guard ContinuousClock.now < limit else { throw ShadowControlError.unavailable }
        return controls
    }

    private static func toolbarItems(
        _ toolbar: ShadowAXNode, limit: ContinuousClock.Instant
    ) throws -> [(ShadowControl, ShadowAXNode)] {
        var items: [(ShadowControl, ShadowAXNode)] = []
        var pending = try toolbar.children()
        var scanned = 0
        while let node = pending.popLast() {
            scanned += 1
            guard scanned <= 120, ContinuousClock.now < limit else { throw ShadowControlError.unavailable }
            switch node.role {
            case kAXGroupRole, kAXRadioGroupRole, "AXSegmentedControl":
                pending += try node.children()
            case kAXButtonRole, kAXCheckBoxRole, kAXRadioButtonRole:
                let names = [kAXTitleAttribute, kAXDescriptionAttribute, kAXHelpAttribute]
                    .compactMap { node.string($0)?.lowercased() }
                    .compactMap(ShadowControl.named)
                if let name = names.first, Set(names).count == 1 {
                    items.append((name, node))
                }
            default:
                continue
            }
        }
        return items
    }

    private static func selection(_ item: ShadowAXNode) -> Reading? {
        if item.role == kAXMenuItemRole {
            var mark: CFTypeRef?
            let status = AXUIElementCopyAttributeValue(item.raw, kAXMenuItemMarkCharAttribute as CFString, &mark)
            if status == .noValue { return .selected(false) }
            guard status == .success, let text = mark as? String else { return nil }
            if text.isEmpty { return .selected(false) }
            return ["✓", "✔", "•"].contains(text) ? .selected(true) : nil
        }
        guard let value = item.attribute(kAXValueAttribute) as? NSNumber,
              value == 0 || value == 1 else { return nil }
        return .selected(value.boolValue)
    }

    private static func fontItems(
        in application: ShadowAXNode, limit: ContinuousClock.Instant
    ) throws -> [Self] {
        guard let bar = application.element(kAXMenuBarAttribute) else { return [] }
        func menuItem(_ parent: ShadowAXNode, _ title: String) throws -> ShadowAXNode? {
            guard ContinuousClock.now < limit else { throw ShadowControlError.unavailable }
            let items = try parent.children().filter {
                ($0.role == kAXMenuBarItemRole || $0.role == kAXMenuItemRole) && $0.string(kAXTitleAttribute) == title
            }
            guard items.count <= 1 else { throw ShadowControlError.ambiguous }
            return items.first
        }
        func menu(_ item: ShadowAXNode) throws -> ShadowAXNode? {
            let items = try item.children()
            return items.count == 1 && items[0].role == kAXMenuRole ? items[0] : nil
        }
        guard let format = try menuItem(bar, "Format"), let frame = format.frame,
              let options = try menu(format), let font = try menuItem(options, "Font"),
              let actions = try menu(font) else { return [] }
        return try actions.children().compactMap { item in
            guard item.role == kAXMenuItemRole, let label = item.string(kAXTitleAttribute),
                  let name = ShadowControl(rawValue: label), !name.isZoom, item.canPress else { return nil }
            return Self(name: name, node: item, guide: "Format › Font › \(label)", rect: frame, reading: selection(item))
        }
    }

    private static func zoomIndicator(
        from roots: [ShadowAXNode], limit: ContinuousClock.Instant
    ) throws -> Reading? {
        var queue = roots
        var scanned = 0
        var best: (CGFloat, Reading)?
        while let node = queue.popLast() {
            scanned += 1
            guard scanned <= 100, ContinuousClock.now < limit else { throw ShadowControlError.unavailable }
            if node.role == kAXGroupRole || node.role == kAXSplitGroupRole {
                queue += try node.children()
            }
            guard node.role == kAXScrollAreaRole, let area = node.frame,
                  let bar = node.element(kAXVerticalScrollBarAttribute), let barFrame = bar.frame,
                  let thumb = try bar.children().first(where: { $0.role == kAXValueIndicatorRole }),
                  let height = thumb.frame?.height, height > 0, height < barFrame.height else { continue }
            let size = area.width * area.height
            if size > (best?.0 ?? 0) { best = (size, .zoom(thumb, height)) }
        }
        return best?.1
    }

    func didChange() -> Bool {
        switch reading {
        case .selected(let state):
            return Self.selection(node) == .selected(!state)
        case .zoom(let thumb, let before):
            guard let after = thumb.frame?.height else { return false }
            return name == .zoomIn ? after < before : after > before
        case nil:
            return false
        }
    }
}
