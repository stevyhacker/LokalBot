import CoreGraphics
import Foundation

struct ShadowNormalizedBox: Codable, Equatable, Sendable {
    var x1: Int
    var y1: Int
    var x2: Int
    var y2: Int

    init?(x1: Int, y1: Int, x2: Int, y2: Int) {
        let clampedX1 = max(0, min(1_000, x1))
        let clampedY1 = max(0, min(1_000, y1))
        let clampedX2 = max(0, min(1_000, x2))
        let clampedY2 = max(0, min(1_000, y2))
        guard clampedX2 > clampedX1, clampedY2 > clampedY1 else { return nil }
        self.x1 = clampedX1
        self.y1 = clampedY1
        self.x2 = clampedX2
        self.y2 = clampedY2
    }

    init?(array: [Int]) {
        guard array.count == 4 else { return nil }
        self.init(x1: array[0], y1: array[1], x2: array[2], y2: array[3])
    }

    func cgRect(in container: CGRect) -> CGRect {
        let originX = container.minX + container.width * (CGFloat(x1) / 1_000.0)
        let originY = container.minY + container.height * (CGFloat(y1) / 1_000.0)
        let width = container.width * (CGFloat(x2 - x1) / 1_000.0)
        let height = container.height * (CGFloat(y2 - y1) / 1_000.0)
        return CGRect(x: originX, y: originY, width: width, height: height)
    }

    static func from(cgRect rect: CGRect, in container: CGRect) -> Self? {
        guard container.width > 0, container.height > 0, !rect.isNull, !rect.isEmpty else { return nil }
        let clipped = rect.intersection(container)
        guard !clipped.isNull, !clipped.isEmpty else { return nil }
        let x1 = Int(((clipped.minX - container.minX) / container.width * 1_000.0).rounded())
        let y1 = Int(((clipped.minY - container.minY) / container.height * 1_000.0).rounded())
        let x2 = Int(((clipped.maxX - container.minX) / container.width * 1_000.0).rounded())
        let y2 = Int(((clipped.maxY - container.minY) / container.height * 1_000.0).rounded())
        return Self(x1: x1, y1: y1, x2: x2, y2: y2)
    }
}

struct ShadowAXElement: Equatable, Sendable {
    var id: String
    var role: String
    var title: String?
    var value: String?
    var frame: CGRect
    var normalizedBox: ShadowNormalizedBox?

    var summaryLine: String {
        let shortRole = role.hasPrefix("AX") ? String(role.dropFirst(2)) : role
        var parts = ["[\(id)]", shortRole]
        if let title, !title.isEmpty { parts.append("\"\(title)\"") }
        if let value, !value.isEmpty, value != title { parts.append("value=\"\(value)\"") }
        if let box = normalizedBox {
            parts.append("box=[\(box.x1),\(box.y1),\(box.x2),\(box.y2)]")
        }
        return parts.joined(separator: " ")
    }
}

struct ShadowDisplayGeometry: Equatable, Sendable {
    var displayFrame: CGRect
    var primaryDisplayHeight: CGFloat
    var backingScaleFactor: CGFloat

    func appKitRect(fromCGRect cgRect: CGRect) -> CGRect {
        CGRect(
            x: cgRect.origin.x,
            y: primaryDisplayHeight - (cgRect.origin.y + cgRect.height),
            width: cgRect.width,
            height: cgRect.height)
    }

    func cgPoint(fromAppKitPoint appKitPoint: CGPoint) -> CGPoint {
        CGPoint(x: appKitPoint.x, y: primaryDisplayHeight - appKitPoint.y)
    }

    func appKitPoint(fromCGPoint cgPoint: CGPoint) -> CGPoint {
        CGPoint(x: cgPoint.x, y: primaryDisplayHeight - cgPoint.y)
    }
}

struct ShadowCapture: Equatable, Sendable {
    enum Issue: Equatable, Sendable {
        case accessibilityNeeded
        case excludedApp
        case excludedSite
        case privateWindow
        case secureField
        case unreadable

        var userMessage: String {
            switch self {
            case .accessibilityNeeded:
                "Grant Accessibility access in System Settings so Shadow Mode can inspect the window under your cursor."
            case .excludedApp:
                "Shadow Mode skips excluded apps and password managers."
            case .excludedSite:
                "Shadow Mode skips excluded websites."
            case .privateWindow:
                "Shadow Mode skips private and incognito browser windows."
            case .secureField:
                "Shadow Mode skips windows with a password field."
            case .unreadable:
                "LokalBot could not read the window under your cursor."
            }
        }
    }

    var cursorAppKitPoint: CGPoint = .zero
    var cursorTopLeftPoint: CGPoint = .zero
    var geometry = ShadowDisplayGeometry(
        displayFrame: CGRect(x: 0, y: 0, width: 1440, height: 900),
        primaryDisplayHeight: 900,
        backingScaleFactor: 2)
    var source: SelectionSource?
    var windowTitle: String?
    var sourceURL: String?
    var documentName: String?
    var targetWindowFrame: CGRect?
    var hoveredElement: ShadowAXElement?
    var elements: [ShadowAXElement] = []
    var text: String = ""
    var selection: String?
    var displayImage: Data?
    var cursorCropImage: Data?
    var rawWindowPNG: Data?
    var maskedExcludedWindows: Int = 0
    var redactions: Int = 0
    var textFromScreenshot: Bool = false
    var capturedAt: Date = Date()
    var issue: Issue?

    var hasVisuals: Bool { displayImage != nil || cursorCropImage != nil }

    var hasContent: Bool {
        issue == nil && (
            hasVisuals
                || !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || hoveredElement != nil
                || !elements.isEmpty)
    }

    var cursorNormalizedPoint: (x: Int, y: Int)? {
        let frame = geometry.displayFrame
        guard frame.width > 0, frame.height > 0 else { return nil }
        let x = Int(((cursorTopLeftPoint.x - frame.minX) / frame.width * 1_000.0).rounded())
        let y = Int(((cursorTopLeftPoint.y - frame.minY) / frame.height * 1_000.0).rounded())
        return (max(0, min(1_000, x)), max(0, min(1_000, y)))
    }

    func toWindowHandoffCapture() -> WindowHandoffCapture {
        WindowHandoffCapture(
            source: source,
            windowTitle: windowTitle,
            sourceURL: sourceURL,
            documentName: documentName,
            text: text,
            selection: selection,
            screenshot: redactions == 0 ? rawWindowPNG : nil,
            textFromScreenshot: textFromScreenshot,
            redactions: redactions,
            capturedAt: capturedAt,
            issue: nil)
    }
}

struct ShadowHighlight: Equatable, Identifiable, Sendable {
    var id = UUID()
    var label: String
    var axElementID: String?
    var box: ShadowNormalizedBox?
    var appKitRect: CGRect
    var step: Int = 1
}

struct ShadowTurn: Equatable, Identifiable, Sendable {
    var id = UUID()
    var prompt: String
    var spoken: String
    var display: String?
    var appName: String?
    var windowTitle: String?
}

struct ShadowHandoffProposal: Equatable, Sendable {
    var title: String
    var brief: String
    var suggestedTarget: WindowHandoffTarget
}

struct ShadowSourceCitation: Equatable, Identifiable, Sendable {
    var id: String { "\(kind)|\(title)|\(detail ?? "")|\(meetingID?.uuidString ?? "")" }
    var kind: String
    var title: String
    var detail: String?
    var meetingID: UUID?
    var time: Double?
    var url: String?
}

struct ShadowResponse: Equatable, Sendable {
    var spoken: String
    var display: String?
    var highlights: [ShadowHighlight]
    var handoff: ShadowHandoffProposal?
    var sources: [ShadowSourceCitation]
    var toolsUsed: [String]
    var usedVision: Bool
    var modelName: String
}

enum ShadowPhase: Equatable, Sendable {
    case idle
    case listening(startedAt: Date)
    case transcribing
    case thinking(status: String)
    case answered(ShadowResponse)
    case failed(String)

    var isBusy: Bool {
        switch self {
        case .listening, .transcribing, .thinking: true
        case .idle, .answered, .failed: false
        }
    }

    var isListening: Bool {
        if case .listening = self { true } else { false }
    }

    var isVisible: Bool {
        if case .idle = self { false } else { true }
    }
}
