import AppKit
import ApplicationServices
import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

enum ShadowImageProcessor {
    static let maximumDisplayDimension = 1_500
    static let cursorCropDimension = 512

    static func excludedWindowRects(
        windows: [ScreenshotCaptureLayout.Window],
        targetDisplayFrame: CGRect,
        excludedApps: [String],
        ownProcessID: pid_t,
        bundleIdentifierForPID: (pid_t) -> String? = { pid in
            NSRunningApplication(processIdentifier: pid)?.bundleIdentifier
        }
    ) -> [CGRect] {
        windows.compactMap { window in
            guard window.processID != ownProcessID else { return nil }
            let clipped = window.frame.intersection(targetDisplayFrame)
            guard !clipped.isNull, !clipped.isEmpty, clipped.width >= 4, clipped.height >= 4 else { return nil }
            let bundleID = bundleIdentifierForPID(window.processID)
            let appExcluded = ScreenContextPrivacy.isExcluded(
                appName: window.appName,
                bundleIdentifier: bundleID,
                rules: excludedApps)
            let privateWindow = ScreenContextPrivacy.isPrivateWindow(title: window.title)
            guard appExcluded || privateWindow else { return nil }
            return clipped
        }
    }

    static func annotateAndMaskDisplay(
        _ image: CGImage,
        displayFrame: CGRect,
        cursorPoint: CGPoint,
        maskRects: [CGRect],
        maxDimension: Int = maximumDisplayDimension
    ) -> Data? {
        guard image.width > 0, image.height > 0, displayFrame.width > 0, displayFrame.height > 0 else {
            return nil
        }
        let target = scaledSize(width: image.width, height: image.height, maxDimension: maxDimension)
        guard let context = makeBitmapContext(width: target.width, height: target.height) else { return nil }
        let canvasRect = CGRect(x: 0, y: 0, width: target.width, height: target.height)
        context.interpolationQuality = .high
        context.draw(image, in: canvasRect)

        let scaleX = CGFloat(target.width) / displayFrame.width
        let scaleY = CGFloat(target.height) / displayFrame.height

        drawBlackoutMasks(maskRects, in: context, origin: displayFrame.origin,
                          scaleX: scaleX, scaleY: scaleY, canvasHeight: CGFloat(target.height))
        drawCursorReticle(
            in: context,
            at: CGPoint(
                x: (cursorPoint.x - displayFrame.minX) * scaleX,
                y: CGFloat(target.height) - (cursorPoint.y - displayFrame.minY) * scaleY),
            radius: max(12, min(22, CGFloat(target.width) * 0.015)))

        guard let rendered = context.makeImage() else { return nil }
        return encodeJPEG(rendered, quality: 0.78)
    }

    static func cropAroundCursor(
        _ image: CGImage,
        displayFrame: CGRect,
        cursorPoint: CGPoint,
        maskRects: [CGRect],
        cropSize: Int = cursorCropDimension
    ) -> Data? {
        guard image.width > 0, image.height > 0, displayFrame.width > 0, displayFrame.height > 0 else {
            return nil
        }
        let scaleX = CGFloat(image.width) / displayFrame.width
        let scaleY = CGFloat(image.height) / displayFrame.height
        let side = max(64, min(cropSize, min(image.width, image.height)))
        let cursorPixelX = (cursorPoint.x - displayFrame.minX) * scaleX
        let cursorPixelY = (cursorPoint.y - displayFrame.minY) * scaleY
        let half = CGFloat(side) / 2.0
        let cropX = max(0, min(CGFloat(image.width - side), (cursorPixelX - half).rounded()))
        let cropY = max(0, min(CGFloat(image.height - side), (cursorPixelY - half).rounded()))
        let cropRect = CGRect(x: cropX, y: cropY, width: CGFloat(side), height: CGFloat(side))
        guard let cropped = image.cropping(to: cropRect) else { return nil }
        guard let context = makeBitmapContext(width: cropped.width, height: cropped.height) else { return nil }
        context.draw(cropped, in: CGRect(x: 0, y: 0, width: cropped.width, height: cropped.height))

        let cropPointOrigin = CGPoint(
            x: displayFrame.minX + cropX / scaleX,
            y: displayFrame.minY + cropY / scaleY)
        drawBlackoutMasks(maskRects, in: context, origin: cropPointOrigin,
                          scaleX: scaleX, scaleY: scaleY, canvasHeight: CGFloat(cropped.height))
        drawCursorReticle(
            in: context,
            at: CGPoint(
                x: cursorPixelX - cropX,
                y: CGFloat(cropped.height) - (cursorPixelY - cropY)),
            radius: 14)

        guard let rendered = context.makeImage() else { return nil }
        return encodeJPEG(rendered, quality: 0.82)
    }

    static func maskedImage(
        _ image: CGImage,
        displayFrame: CGRect,
        maskRects: [CGRect]
    ) -> CGImage? {
        guard !maskRects.isEmpty else { return image }
        guard image.width > 0, image.height > 0, displayFrame.width > 0, displayFrame.height > 0 else {
            return nil
        }
        guard let context = makeBitmapContext(width: image.width, height: image.height) else { return nil }
        let canvasRect = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        context.draw(image, in: canvasRect)
        let scaleX = CGFloat(image.width) / displayFrame.width
        let scaleY = CGFloat(image.height) / displayFrame.height
        drawBlackoutMasks(maskRects, in: context, origin: displayFrame.origin,
                          scaleX: scaleX, scaleY: scaleY, canvasHeight: CGFloat(image.height))
        return context.makeImage()
    }

    static func encodeJPEG(_ image: CGImage, quality: CGFloat) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        let options: [CFString: Any] = [kCGImageDestinationLossyCompressionQuality: quality]
        CGImageDestinationAddImage(destination, image, options as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }

    static func scaledSize(width: Int, height: Int, maxDimension: Int) -> (width: Int, height: Int) {
        let longest = max(width, height)
        guard longest > maxDimension, longest > 0 else { return (width, height) }
        let ratio = CGFloat(maxDimension) / CGFloat(longest)
        return (max(1, Int((CGFloat(width) * ratio).rounded())),
                max(1, Int((CGFloat(height) * ratio).rounded())))
    }

    private static func makeBitmapContext(width: Int, height: Int) -> CGContext? {
        CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    }

    private static func drawBlackoutMasks(
        _ rects: [CGRect],
        in context: CGContext,
        origin: CGPoint,
        scaleX: CGFloat,
        scaleY: CGFloat,
        canvasHeight: CGFloat
    ) {
        guard !rects.isEmpty else { return }
        context.saveGState()
        context.setFillColor(CGColor(red: 0, green: 0, blue: 0, alpha: 1))
        for rect in rects {
            let x = (rect.minX - origin.x) * scaleX
            let width = rect.width * scaleX
            let height = rect.height * scaleY
            let y = canvasHeight - ((rect.minY - origin.y) * scaleY + height)
            context.fill(CGRect(x: x, y: y, width: width, height: height))
        }
        context.restoreGState()
    }

    private static func drawCursorReticle(in context: CGContext, at point: CGPoint, radius: CGFloat) {
        context.saveGState()
        let ringRect = CGRect(
            x: point.x - radius,
            y: point.y - radius,
            width: radius * 2,
            height: radius * 2)
        context.setStrokeColor(CGColor(red: 1, green: 1, blue: 1, alpha: 0.95))
        context.setLineWidth(4)
        context.strokeEllipse(in: ringRect)
        context.setStrokeColor(CGColor(red: 0.96, green: 0.22, blue: 0.18, alpha: 0.95))
        context.setLineWidth(2)
        context.strokeEllipse(in: ringRect)

        let arm = radius * 0.45
        context.beginPath()
        context.move(to: CGPoint(x: point.x - arm, y: point.y))
        context.addLine(to: CGPoint(x: point.x + arm, y: point.y))
        context.move(to: CGPoint(x: point.x, y: point.y - arm))
        context.addLine(to: CGPoint(x: point.x, y: point.y + arm))
        context.strokePath()
        context.restoreGState()
    }
}

struct ShadowPointerProbe: Equatable, Sendable {
    var cursorAppKitPoint: CGPoint
    var cursorTopLeftPoint: CGPoint
    var geometry: ShadowDisplayGeometry
    var targetSource: SelectionSource?
    var hoveredElement: ShadowAXElement?
    var elements: [ShadowAXElement]
    var hoveredWindowTitle: String?
    var hoveredWindowFrame: CGRect?
    var hoveredWindowMatchesFocused: Bool = true
    var hoveredWindowSnapshot: ScreenAccessibilitySnapshot?
}

@MainActor
enum ShadowCapturer {
    nonisolated static let thinTextCharacters = 200
    nonisolated static let maximumManifestElements = 40

    struct Dependencies {
        var isTrusted: @MainActor () -> Bool
        var probePointer: @MainActor () async -> ShadowPointerProbe
        var readDocument: @MainActor (pid_t) async -> ScreenAccessibilitySnapshot?
        var screenCaptureGranted: @MainActor () -> Bool
        var windows: @MainActor () async throws -> [ScreenshotCaptureLayout.Window]
        var captureDisplay: @MainActor (CGPoint, pid_t) async throws -> (image: CGImage, frame: CGRect)?
        var captureWindow: @MainActor (CGWindowID) async throws -> CGImage
        var recognizeText: @MainActor (CGImage) async -> String?
        var ownProcessID: @MainActor () -> pid_t
        var bundleIdentifierForPID: @MainActor (pid_t) -> String?

        static var live: Self {
            let environment = CaptureEnvironment.current
            return Self(
                isTrusted: { environment.accessibility.isTrusted() },
                probePointer: { await ShadowAccessibilityProbe.capture() },
                readDocument: { processID in
                    await Task.detached(priority: .userInitiated) {
                        ScreenAccessibilityReader.resolve(processID: processID, reading: .document)
                    }.value
                },
                screenCaptureGranted: { environment.windows.screenCaptureGranted() },
                windows: { try await environment.windows.onScreenWindows() },
                captureDisplay: { cursorTopLeft, ownPID in
                    try await ShadowDisplayCapture.captureDisplay(containing: cursorTopLeft, excludingPID: ownPID)
                },
                captureWindow: { try await environment.windows.captureImage(windowID: $0) },
                recognizeText: { image in
                    await Task.detached(priority: .userInitiated) {
                        ScreenshotImageProcessing.recognizeTextOrNil(in: image)
                    }.value
                },
                ownProcessID: { ProcessInfo.processInfo.processIdentifier },
                bundleIdentifierForPID: { pid in
                    NSRunningApplication(processIdentifier: pid)?.bundleIdentifier
                })
        }
    }

    static func capture(
        excludedApps: [String],
        excludedDomains: [String],
        dependencies: Dependencies = .live
    ) async -> ShadowCapture {
        let probe = await dependencies.probePointer()
        var result = ShadowCapture(
            cursorAppKitPoint: probe.cursorAppKitPoint,
            cursorTopLeftPoint: probe.cursorTopLeftPoint,
            geometry: probe.geometry,
            source: probe.targetSource,
            hoveredElement: nil,
            elements: [])

        guard let source = probe.targetSource else {
            result.issue = .unreadable
            return result
        }
        guard !ScreenContextPrivacy.isExcluded(
            appName: source.appName,
            bundleIdentifier: source.bundleID,
            rules: excludedApps) else {
            result.issue = .excludedApp
            return result
        }
        guard dependencies.isTrusted() else {
            result.issue = .accessibilityNeeded
            return result
        }
        if let hoveredTitle = probe.hoveredWindowTitle,
           ScreenContextPrivacy.isPrivateWindow(title: hoveredTitle) {
            result.issue = .privateWindow
            return result
        }

        let snapshot: ScreenAccessibilitySnapshot
        if !probe.hoveredWindowMatchesFocused {
            guard let hoveredSnapshot = probe.hoveredWindowSnapshot else {
                result.issue = .unreadable
                return result
            }
            snapshot = hoveredSnapshot
        } else {
            guard let focusedSnapshot = await dependencies.readDocument(source.processID) else {
                result.issue = .unreadable
                return result
            }
            let titleMismatch = probe.hoveredWindowTitle != nil
                && probe.hoveredWindowTitle != focusedSnapshot.windowTitle
            let frameMismatch = probe.hoveredWindowFrame != nil
                && focusedSnapshot.windowFrame != nil
                && probe.hoveredWindowFrame != focusedSnapshot.windowFrame
            if titleMismatch || frameMismatch {
                guard let hoveredSnapshot = probe.hoveredWindowSnapshot else {
                    result.issue = .unreadable
                    return result
                }
                snapshot = hoveredSnapshot
            } else {
                snapshot = focusedSnapshot
            }
        }

        if let issue = privacyIssue(
            for: snapshot,
            source: source,
            excludedApps: excludedApps,
            excludedDomains: excludedDomains) {
            result.issue = issue
            return result
        }

        let titleRedaction = snapshot.windowTitle.map(ScreenContextPrivacy.redact)
        let urlRedaction = ScreenContextPrivacy.sanitizedURL(snapshot.sourceURL).map(ScreenContextPrivacy.redact)
        let docRedaction = snapshot.documentName.map(ScreenContextPrivacy.redact)
        result.windowTitle = titleRedaction?.text
        result.sourceURL = urlRedaction?.text
        result.documentName = docRedaction?.text
        result.targetWindowFrame = snapshot.windowFrame

        let redactedText = ScreenContextPrivacy.redact(snapshot.text)
        result.text = redactedText.text
        result.redactions = redactedText.count
            + (titleRedaction?.count ?? 0)
            + (urlRedaction?.count ?? 0)
            + (docRedaction?.count ?? 0)
        if let selected = snapshot.selectedText {
            let redactedSelection = ScreenContextPrivacy.redact(selected)
            result.selection = redactedSelection.text
            result.redactions += redactedSelection.count
        }
        if var hovered = probe.hoveredElement {
            if let title = hovered.title {
                let redacted = ScreenContextPrivacy.redact(title)
                hovered.title = redacted.text
                result.redactions += redacted.count
            }
            if let value = hovered.value {
                let redacted = ScreenContextPrivacy.redact(value)
                hovered.value = redacted.text
                result.redactions += redacted.count
            }
            result.hoveredElement = hovered
        }
        result.elements = probe.elements.map { element in
            var copy = element
            if let title = copy.title {
                let redacted = ScreenContextPrivacy.redact(title)
                copy.title = redacted.text
                result.redactions += redacted.count
            }
            if let value = copy.value {
                let redacted = ScreenContextPrivacy.redact(value)
                copy.value = redacted.text
                result.redactions += redacted.count
            }
            return copy
        }

        guard dependencies.screenCaptureGranted() else { return result }
        let ownPID = dependencies.ownProcessID()
        let onScreenWindows = (try? await dependencies.windows()) ?? []
        let displayResult = try? await dependencies.captureDisplay(probe.cursorTopLeftPoint, ownPID)
        let bundleLookup = dependencies.bundleIdentifierForPID

        if let displayResult {
            result.geometry.displayFrame = displayResult.frame
            if let hovered = result.hoveredElement {
                var updated = hovered
                updated.normalizedBox = ShadowNormalizedBox.from(cgRect: hovered.frame, in: displayResult.frame)
                result.hoveredElement = updated
            }
            result.elements = result.elements.map { element in
                var updated = element
                updated.normalizedBox = ShadowNormalizedBox.from(cgRect: element.frame, in: displayResult.frame)
                return updated
            }
            let maskRects = ShadowImageProcessor.excludedWindowRects(
                windows: onScreenWindows,
                targetDisplayFrame: displayResult.frame,
                excludedApps: excludedApps,
                ownProcessID: ownPID,
                bundleIdentifierForPID: bundleLookup)
            result.maskedExcludedWindows = maskRects.count

            var windowImage: CGImage?
            if let title = snapshot.windowTitle,
               let layout = ScreenshotCaptureLayout.selection(
                   windows: onScreenWindows,
                   frontmostProcessID: source.processID,
                   focusedWindowTitle: title,
                   focusedWindowFrame: snapshot.windowFrame,
                   excludedApps: excludedApps) {
                windowImage = try? await dependencies.captureWindow(layout.windowID)
            }
            var windowScreenPassed = windowImage == nil
            var displayScreenPassed = false
            if let windowImage, result.redactions == 0 || result.text.count < thinTextCharacters {
                if let recognized = await dependencies.recognizeText(windowImage) {
                    windowScreenPassed = true
                    let read = ScreenContextPrivacy.redact(recognized)
                    result.redactions += read.count
                    if result.text.count < thinTextCharacters, read.text.count > result.text.count {
                        result.text = read.text
                        result.textFromScreenshot = true
                    }
                }
            }
            if result.redactions == 0 || (windowImage == nil && result.text.count < thinTextCharacters) {
                if let maskedDisplay = ShadowImageProcessor.maskedImage(
                    displayResult.image,
                    displayFrame: displayResult.frame,
                    maskRects: maskRects),
                   let recognized = await dependencies.recognizeText(maskedDisplay) {
                    displayScreenPassed = true
                    let read = ScreenContextPrivacy.redact(recognized)
                    result.redactions += read.count
                    if windowImage == nil, result.text.count < thinTextCharacters,
                       read.text.count > result.text.count {
                        result.text = read.text
                        result.textFromScreenshot = true
                    }
                }
            }
            if result.redactions == 0, displayScreenPassed, windowScreenPassed {
                result.displayImage = ShadowImageProcessor.annotateAndMaskDisplay(
                    displayResult.image,
                    displayFrame: displayResult.frame,
                    cursorPoint: probe.cursorTopLeftPoint,
                    maskRects: maskRects)
                result.cursorCropImage = ShadowImageProcessor.cropAroundCursor(
                    displayResult.image,
                    displayFrame: displayResult.frame,
                    cursorPoint: probe.cursorTopLeftPoint,
                    maskRects: maskRects)
                if let windowImage {
                    result.rawWindowPNG = WindowHandoffCapturer.pngData(windowImage)
                }
            }
        }
        return result
    }

    static func privacyIssue(
        for snapshot: ScreenAccessibilitySnapshot,
        source: SelectionSource,
        excludedApps: [String],
        excludedDomains: [String]
    ) -> ShadowCapture.Issue? {
        if let title = snapshot.windowTitle, ScreenContextPrivacy.isPrivateWindow(title: title) {
            return .privateWindow
        }
        guard ScreenContextPrivacy.focusPermitsCapture(
            focusedSecureField: snapshot.focusedSecureField,
            containsSecureField: snapshot.containsSecureField) else {
            return .secureField
        }
        let observation = snapshot.privacyObservation(appName: source.appName, bundleIdentifier: source.bundleID)
        guard ScreenContextPrivacy.permitsContent(
            observation,
            excludedApps: excludedApps,
            excludedDomains: excludedDomains,
            allowsUnknownFocus: true) else {
            return snapshot.windowTitle == nil ? .unreadable : .excludedSite
        }
        return nil
    }
}

private enum ShadowDisplayCapture {
    static func captureDisplay(containing cursorTopLeft: CGPoint, excludingPID: pid_t) async throws -> (image: CGImage, frame: CGRect)? {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.frame.contains(cursorTopLeft) })
            ?? content.displays.first else {
            return nil
        }
        let excludedApps = content.applications.filter { $0.processID == excludingPID }
        let filter = SCContentFilter(display: display, excludingApplications: excludedApps, exceptingWindows: [])
        let config = SCStreamConfiguration()
        let scale = max(1, CGFloat(filter.pointPixelScale))
        config.width = max(1, Int((display.frame.width * scale).rounded()))
        config.height = max(1, Int((display.frame.height * scale).rounded()))
        config.showsCursor = false
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        return (image, display.frame)
    }
}

@MainActor
private enum ShadowAccessibilityProbe {
    nonisolated private static let interactiveRoles: Set<String> = [
        "AXButton", "AXLink", "AXMenuItem", "AXCheckBox", "AXRadioButton",
        "AXPopUpButton", "AXTextField", "AXTextArea", "AXComboBox", "AXTab",
        "AXDisclosureTriangle", "AXSlider", "AXStaticText", "AXMenuButton",
    ]

    static func capture() async -> ShadowPointerProbe {
        let appKitPoint = NSEvent.mouseLocation
        let screens = NSScreen.screens
        let primaryHeight = screens.first?.frame.height ?? 900
        let activeScreen = screens.first { $0.frame.contains(appKitPoint) } ?? NSScreen.main ?? screens.first
        let scale = activeScreen?.backingScaleFactor ?? 2
        let screenAppKitFrame = activeScreen?.frame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let displayCGFrame = CGRect(
            x: screenAppKitFrame.minX,
            y: primaryHeight - screenAppKitFrame.maxY,
            width: screenAppKitFrame.width,
            height: screenAppKitFrame.height)
        let geometry = ShadowDisplayGeometry(
            displayFrame: displayCGFrame,
            primaryDisplayHeight: primaryHeight,
            backingScaleFactor: scale)
        let cgPoint = geometry.cgPoint(fromAppKitPoint: appKitPoint)
        let ownPID = ProcessInfo.processInfo.processIdentifier
        let fallbackFrontmost = SelectionCapture.currentSource()

        return await Task.detached(priority: .userInitiated) {
            let systemWide = AXUIElementCreateSystemWide()
            var hitElement: AXUIElement?
            let hitStatus = AXUIElementCopyElementAtPosition(
                systemWide,
                Float(cgPoint.x),
                Float(cgPoint.y),
                &hitElement)
            var targetPID: pid_t = 0
            if hitStatus == .success, let hitElement {
                AXUIElementGetPid(hitElement, &targetPID)
            }
            let targetSource: SelectionSource?
            if targetPID > 0, targetPID != ownPID,
               let app = NSRunningApplication(processIdentifier: targetPID) {
                targetSource = SelectionSource(
                    processID: targetPID,
                    bundleID: app.bundleIdentifier,
                    appName: app.localizedName ?? "App")
            } else {
                targetSource = fallbackFrontmost
                targetPID = fallbackFrontmost?.processID ?? 0
            }

            let isPasswordManager = targetSource?.bundleID.map {
                ScreenContextPrivacy.passwordManagerBundleIdentifiers.contains($0.lowercased())
            } ?? false
            guard targetPID > 0, targetPID != ownPID, !isPasswordManager else {
                return ShadowPointerProbe(
                    cursorAppKitPoint: appKitPoint,
                    cursorTopLeftPoint: cgPoint,
                    geometry: geometry,
                    targetSource: targetSource,
                    hoveredElement: nil,
                    elements: [])
            }

            let appElement = AXUIElementCreateApplication(targetPID)
            AXUIElementSetMessagingTimeout(appElement, 0.03)
            let focusedWindow = copyElementAttribute(appElement, attribute: kAXFocusedWindowAttribute)
            let hoveredWindow: AXUIElement? = hitElement.flatMap { element in
                if let parentWindow = copyElementAttribute(element, attribute: kAXWindowAttribute) {
                    return parentWindow
                }
                return copyStringAttribute(element, attribute: kAXRoleAttribute) == (kAXWindowRole as String)
                    ? element : nil
            }
            let hoveredWindowTitle = hoveredWindow.flatMap { copyStringAttribute($0, attribute: kAXTitleAttribute) }
            let hoveredWindowFrame = hoveredWindow.flatMap(copyRect)
            let hoveredWindowMatchesFocused: Bool
            if let hoveredWindow {
                hoveredWindowMatchesFocused = focusedWindow.map { CFEqual(hoveredWindow, $0) } ?? false
            } else {
                hoveredWindowMatchesFocused = true
            }

            var hoveredSnapshot: ScreenAccessibilitySnapshot?
            var hovered: ShadowAXElement?
            var manifest: [ShadowAXElement] = []
            if hoveredWindowTitle.map(ScreenContextPrivacy.isPrivateWindow(title:)) == true {
                return ShadowPointerProbe(
                    cursorAppKitPoint: appKitPoint,
                    cursorTopLeftPoint: cgPoint,
                    geometry: geometry,
                    targetSource: targetSource,
                    hoveredElement: nil,
                    elements: [],
                    hoveredWindowTitle: hoveredWindowTitle,
                    hoveredWindowFrame: hoveredWindowFrame,
                    hoveredWindowMatchesFocused: false,
                    hoveredWindowSnapshot: nil)
            }
            if !hoveredWindowMatchesFocused, let hoveredWindow {
                hoveredSnapshot = ScreenAccessibilityReader.resolve(
                    processID: targetPID, reading: .document, targetWindow: hoveredWindow)
                if let resolved = hoveredSnapshot,
                   ScreenContextPrivacy.focusPermitsCapture(
                    focusedSecureField: resolved.focusedSecureField,
                    containsSecureField: resolved.containsSecureField) {
                    hovered = hitElement.flatMap { describeElement($0, id: "HOVER", container: displayCGFrame) }
                    manifest = collectManifest(root: hoveredWindow, container: displayCGFrame)
                }
            } else {
                if hoveredWindow != nil, let hitElement {
                    hovered = describeElement(hitElement, id: "HOVER", container: displayCGFrame)
                }
                if let root = hoveredWindow ?? focusedWindow {
                    manifest = collectManifest(root: root, container: displayCGFrame)
                }
            }
            return ShadowPointerProbe(
                cursorAppKitPoint: appKitPoint,
                cursorTopLeftPoint: cgPoint,
                geometry: geometry,
                targetSource: targetSource,
                hoveredElement: hovered,
                elements: manifest,
                hoveredWindowTitle: hoveredWindowTitle,
                hoveredWindowFrame: hoveredWindowFrame,
                hoveredWindowMatchesFocused: hoveredWindowMatchesFocused,
                hoveredWindowSnapshot: hoveredSnapshot)
        }.value
    }

    private nonisolated static func collectManifest(
        root: AXUIElement,
        container: CGRect
    ) -> [ShadowAXElement] {
        var queue: [AXUIElement] = [root]
        var cursor = 0
        var results: [ShadowAXElement] = []
        var visited = 0
        let maxVisited = 220

        while cursor < queue.count, visited < maxVisited, results.count < ShadowCapturer.maximumManifestElements {
            let current = queue[cursor]
            cursor += 1
            visited += 1
            if ScreenAccessibilityReader.secureFieldStatus(current) == true {
                continue
            }
            if let element = describeElement(
                current,
                id: "E\(results.count + 1)",
                container: container,
                requireInteractive: true) {
                results.append(element)
            }
            var childrenRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(current, kAXChildrenAttribute as CFString, &childrenRef) == .success,
               let children = childrenRef as? [AXUIElement] {
                for child in children.prefix(32) where queue.count < maxVisited {
                    queue.append(child)
                }
            }
        }
        return results
    }

    private nonisolated static func describeElement(
        _ element: AXUIElement,
        id: String,
        container: CGRect,
        requireInteractive: Bool = false
    ) -> ShadowAXElement? {
        AXUIElementSetMessagingTimeout(element, 0.015)
        guard ScreenAccessibilityReader.secureFieldStatus(element) == false else { return nil }
        let role = copyStringAttribute(element, attribute: kAXRoleAttribute) ?? ""
        if requireInteractive, !interactiveRoles.contains(role) { return nil }
        guard let frame = copyRect(element), !frame.isNull, !frame.isEmpty,
              frame.width >= 4, frame.height >= 4, frame.intersects(container) else { return nil }
        let title = copyStringAttribute(element, attribute: kAXTitleAttribute)
            ?? copyStringAttribute(element, attribute: kAXDescriptionAttribute)
            ?? copyStringAttribute(element, attribute: kAXHelpAttribute)
        let rawValue = copyStringAttribute(element, attribute: kAXValueAttribute)
        let clippedTitle = title.map { String($0.trimmingCharacters(in: .whitespacesAndNewlines).prefix(80)) }
        let clippedValue = rawValue.map { String($0.trimmingCharacters(in: .whitespacesAndNewlines).prefix(80)) }
        let noTitle = clippedTitle?.isEmpty ?? true
        let noValue = clippedValue?.isEmpty ?? true
        if requireInteractive, noTitle, noValue {
            return nil
        }
        return ShadowAXElement(
            id: id,
            role: role,
            title: clippedTitle?.isEmpty == true ? nil : clippedTitle,
            value: clippedValue?.isEmpty == true ? nil : clippedValue,
            frame: frame,
            normalizedBox: ShadowNormalizedBox.from(cgRect: frame, in: container))
    }

    private nonisolated static func copyElementAttribute(_ element: AXUIElement, attribute: String) -> AXUIElement? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success,
              let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    private nonisolated static func copyStringAttribute(_ element: AXUIElement, attribute: String) -> String? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success else { return nil }
        return value as? String
    }

    private nonisolated static func copyRect(_ element: AXUIElement) -> CGRect? {
        var positionValue: CFTypeRef?
        var sizeValue: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, kAXPositionAttribute as CFString, &positionValue) == .success,
              AXUIElementCopyAttributeValue(element, kAXSizeAttribute as CFString, &sizeValue) == .success,
              let positionValue, let sizeValue,
              CFGetTypeID(positionValue) == AXValueGetTypeID(),
              CFGetTypeID(sizeValue) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero
        var size = CGSize.zero
        guard AXValueGetValue(positionValue as! AXValue, .cgPoint, &point),
              AXValueGetValue(sizeValue as! AXValue, .cgSize, &size) else { return nil }
        return CGRect(origin: point, size: size)
    }
}
