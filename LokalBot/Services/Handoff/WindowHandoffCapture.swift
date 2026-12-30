import AppKit
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

struct WindowHandoffCapture: Equatable, Sendable {
    enum Issue: Equatable, Sendable {
        case accessibilityNeeded
        case excludedApp
        case excludedSite
        case secureField
        case unreadable
    }

    var source: SelectionSource?
    var windowTitle: String?
    var sourceURL: String?
    var documentName: String?
    var text = ""
    var selection: String?
    var screenshot: Data?
    var textFromScreenshot = false
    var redactions = 0
    var capturedAt = Date()
    var issue: Issue?

    var hasContent: Bool { issue == nil && !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

@MainActor
enum WindowHandoffCapturer {
    static let thinTextCharacters = 200

    struct Dependencies {
        var source: @MainActor () -> SelectionSource?
        var isTrusted: @MainActor () -> Bool
        var readDocument: @MainActor (pid_t) async -> ScreenAccessibilitySnapshot?
        var readVisible: @MainActor (pid_t) async -> ScreenAccessibilityCaptureResult
        var frontmostProcessID: @MainActor () -> pid_t?
        var screenCaptureGranted: @MainActor () -> Bool
        var windows: @MainActor () async throws -> [ScreenshotCaptureLayout.Window]
        var captureImage: @MainActor (CGWindowID) async throws -> CGImage
        var recognizeText: @MainActor (CGImage) async -> String?

        static var live: Self {
            let environment = CaptureEnvironment.current
            return Self(
                source: SelectionCapture.currentSource,
                isTrusted: { environment.accessibility.isTrusted() },
                readDocument: { processID in
                    await Task.detached(priority: .userInitiated) {
                        ScreenAccessibilityReader.resolve(processID: processID, reading: .document)
                    }.value
                },
                readVisible: { await ScreenAccessibilityReader.shared.capture(processID: $0) },
                frontmostProcessID: { environment.workspace.frontmostApplication()?.processIdentifier },
                screenCaptureGranted: { environment.windows.screenCaptureGranted() },
                windows: { try await environment.windows.onScreenWindows() },
                captureImage: { try await environment.windows.captureImage(windowID: $0) },
                recognizeText: { image in
                    await Task.detached(priority: .userInitiated) {
                        ScreenshotImageProcessing.recognizeTextOrNil(in: image)
                    }.value
                })
        }
    }

    static func capture(excludedApps: [String], excludedDomains: [String],
                        dependencies: Dependencies = .live) async -> WindowHandoffCapture {
        guard let source = dependencies.source() else {
            return WindowHandoffCapture(issue: .unreadable)
        }
        var result = WindowHandoffCapture(source: source)
        guard !ScreenContextPrivacy.isExcluded(
            appName: source.appName, bundleIdentifier: source.bundleID, rules: excludedApps) else {
            result.issue = .excludedApp
            return result
        }
        guard dependencies.isTrusted() else {
            result.issue = .accessibilityNeeded
            return result
        }
        guard let snapshot = await dependencies.readDocument(source.processID) else {
            result.issue = .unreadable
            return result
        }
        let titleRedaction = snapshot.windowTitle.map(ScreenContextPrivacy.redact)
        let urlRedaction = ScreenContextPrivacy.sanitizedURL(snapshot.sourceURL).map(ScreenContextPrivacy.redact)
        let docRedaction = snapshot.documentName.map(ScreenContextPrivacy.redact)
        result.windowTitle = titleRedaction?.text
        result.sourceURL = urlRedaction?.text
        result.documentName = docRedaction?.text
        if let issue = issue(for: snapshot, source: source,
                             excludedApps: excludedApps, excludedDomains: excludedDomains) {
            result.issue = issue
            return result
        }

        let text = ScreenContextPrivacy.redact(snapshot.text)
        result.text = text.text
        result.redactions = text.count
            + (titleRedaction?.count ?? 0)
            + (urlRedaction?.count ?? 0)
            + (docRedaction?.count ?? 0)
        if let selected = snapshot.selectedText {
            let selection = ScreenContextPrivacy.redact(selected)
            result.selection = selection.text
            result.redactions += selection.count
        }

        if dependencies.screenCaptureGranted(),
           result.redactions == 0 || result.text.count < thinTextCharacters,
           let image = await screenshot(of: snapshot, source: source, excludedApps: excludedApps,
                                        excludedDomains: excludedDomains, dependencies: dependencies) {
            if let recognized = await dependencies.recognizeText(image) {
                let read = ScreenContextPrivacy.redact(recognized)
                result.redactions += read.count
                if result.text.count < thinTextCharacters, read.text.count > result.text.count {
                    result.text = read.text
                    result.textFromScreenshot = true
                }
                if result.redactions == 0 { result.screenshot = pngData(image) }
            }
        }
        return result
    }

    static func issue(for snapshot: ScreenAccessibilitySnapshot, source: SelectionSource,
                      excludedApps: [String], excludedDomains: [String]) -> WindowHandoffCapture.Issue? {
        guard ScreenContextPrivacy.focusPermitsCapture(
            focusedSecureField: snapshot.focusedSecureField,
            containsSecureField: snapshot.containsSecureField) else { return .secureField }
        let observation = snapshot.privacyObservation(appName: source.appName, bundleIdentifier: source.bundleID)
        guard ScreenContextPrivacy.permitsContent(
            observation, excludedApps: excludedApps, excludedDomains: excludedDomains,
            allowsUnknownFocus: true) else {
            return snapshot.windowTitle == nil ? .unreadable : .excludedSite
        }
        return nil
    }

    private static func screenshot(of snapshot: ScreenAccessibilitySnapshot, source: SelectionSource,
                                   excludedApps: [String], excludedDomains: [String],
                                   dependencies: Dependencies) async -> CGImage? {
        guard let title = snapshot.windowTitle,
              let windows = try? await dependencies.windows(),
              let layout = ScreenshotCaptureLayout.selection(
                windows: windows, frontmostProcessID: source.processID,
                focusedWindowTitle: title, focusedWindowFrame: snapshot.windowFrame,
                excludedApps: excludedApps),
              let image = try? await dependencies.captureImage(layout.windowID) else { return nil }
        let current = await dependencies.readVisible(source.processID)
        guard dependencies.frontmostProcessID() == source.processID,
              ScreenshotWindowFocusValidation.matches(expected: snapshot, current: current),
              let currentSnapshot = current.snapshot,
              issue(for: currentSnapshot, source: source,
                    excludedApps: excludedApps, excludedDomains: excludedDomains) == nil else { return nil }
        return image
    }

    static func pngData(_ image: CGImage) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            data, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }
}
