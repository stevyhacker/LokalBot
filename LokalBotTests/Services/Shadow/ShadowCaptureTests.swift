import CoreGraphics
import ImageIO
import XCTest
@testable import LokalBot

@MainActor
final class ShadowCaptureTests: XCTestCase {
    private func makeSolidImage(width: Int, height: Int, red: UInt8, green: UInt8, blue: UInt8) throws -> CGImage {
        var bytes = [UInt8](repeating: 255, count: width * height * 4)
        for index in stride(from: 0, to: bytes.count, by: 4) {
            bytes[index] = red
            bytes[index + 1] = green
            bytes[index + 2] = blue
            bytes[index + 3] = 255
        }
        let provider = try XCTUnwrap(CGDataProvider(data: Data(bytes) as CFData))
        return try XCTUnwrap(CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider,
            decode: nil,
            shouldInterpolate: false,
            intent: .defaultIntent))
    }

    private func decodePixel(in jpegData: Data, atX x: Int, y: Int) throws -> (r: UInt8, g: UInt8, b: UInt8) {
        let source = try XCTUnwrap(CGImageSourceCreateWithData(jpegData as CFData, nil))
        let image = try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil))
        var pixel = [UInt8](repeating: 0, count: 4)
        let context = try XCTUnwrap(CGContext(
            data: &pixel,
            width: 1,
            height: 1,
            bitsPerComponent: 8,
            bytesPerRow: 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        let flippedY = image.height - 1 - y
        context.draw(image, in: CGRect(x: -x, y: -flippedY, width: image.width, height: image.height))
        return (pixel[0], pixel[1], pixel[2])
    }

    func testNormalizedBoxAndDisplayGeometryConversion() throws {
        let displayFrame = CGRect(x: 0, y: 0, width: 1_000, height: 500)
        let rect = CGRect(x: 250, y: 100, width: 500, height: 200)
        let box = try XCTUnwrap(ShadowNormalizedBox.from(cgRect: rect, in: displayFrame))
        XCTAssertEqual(box, ShadowNormalizedBox(x1: 250, y1: 200, x2: 750, y2: 600))
        XCTAssertEqual(box.cgRect(in: displayFrame), rect)

        let geometry = ShadowDisplayGeometry(
            displayFrame: displayFrame,
            primaryDisplayHeight: 500,
            backingScaleFactor: 2)
        let appKit = geometry.appKitRect(fromCGRect: rect)
        XCTAssertEqual(appKit, CGRect(x: 250, y: 200, width: 500, height: 200))
        XCTAssertNil(ShadowNormalizedBox(x1: 500, y1: 100, x2: 500, y2: 200))
    }

    func testOverlayCardOriginClampsInsideVisibleScreen() {
        let visible = CGRect(x: 0, y: 0, width: 1_440, height: 875)
        let nearRightEdge = ShadowOverlayGeometry.cardOrigin(
            near: CGPoint(x: 1_410, y: 400),
            cardSize: CGSize(width: 340, height: 180),
            visibleFrame: visible)
        XCTAssertLessThanOrEqual(nearRightEdge.x + 340, visible.maxX - ShadowOverlayGeometry.screenMargin)

        let nearBottomEdge = ShadowOverlayGeometry.cardOrigin(
            near: CGPoint(x: 400, y: 40),
            cardSize: CGSize(width: 340, height: 180),
            visibleFrame: visible)
        XCTAssertGreaterThanOrEqual(nearBottomEdge.y, visible.minY + ShadowOverlayGeometry.screenMargin)
    }

    func testExcludedWindowMaskPaintsExcludedRegionsBlack() throws {
        let displayFrame = CGRect(x: 0, y: 0, width: 400, height: 300)
        let windows = [
            ScreenshotCaptureLayout.Window(
                id: 1, processID: 100, appName: "Xcode", title: "Project",
                frame: CGRect(x: 0, y: 0, width: 200, height: 300)),
            ScreenshotCaptureLayout.Window(
                id: 2, processID: 200, appName: "1Password", title: "Vault",
                frame: CGRect(x: 200, y: 0, width: 200, height: 300)),
            ScreenshotCaptureLayout.Window(
                id: 3, processID: 300, appName: "Google Chrome", title: "Bank — Incognito",
                frame: CGRect(x: 0, y: 200, width: 100, height: 100)),
        ]
        let masks = ShadowImageProcessor.excludedWindowRects(
            windows: windows,
            targetDisplayFrame: displayFrame,
            excludedApps: [],
            ownProcessID: 999,
            bundleIdentifierForPID: { pid in pid == 200 ? "com.1password.1password" : nil })
        XCTAssertEqual(masks.count, 2)

        let bright = try makeSolidImage(width: 400, height: 300, red: 240, green: 240, blue: 240)
        let jpeg = try XCTUnwrap(ShadowImageProcessor.annotateAndMaskDisplay(
            bright,
            displayFrame: displayFrame,
            cursorPoint: CGPoint(x: 50, y: 50),
            maskRects: masks))

        let maskedPixel = try decodePixel(in: jpeg, atX: 300, y: 150)
        XCTAssertLessThan(maskedPixel.r, 15)
        XCTAssertLessThan(maskedPixel.g, 15)
        XCTAssertLessThan(maskedPixel.b, 15)

        let visiblePixel = try decodePixel(in: jpeg, atX: 120, y: 80)
        XCTAssertGreaterThan(visiblePixel.r, 200)
    }

    func testCaptureSkipsExcludedAppSitePrivateWindowAndSecureField() async {
        let hovered = ShadowAXElement(
            id: "HOVER", role: "AXTextField", title: "Secret", value: "top-secret-password",
            frame: CGRect(x: 10, y: 10, width: 120, height: 24), normalizedBox: nil)
        let probe = ShadowPointerProbe(
            cursorAppKitPoint: CGPoint(x: 100, y: 200),
            cursorTopLeftPoint: CGPoint(x: 100, y: 700),
            geometry: ShadowDisplayGeometry(
                displayFrame: CGRect(x: 0, y: 0, width: 1440, height: 900),
                primaryDisplayHeight: 900,
                backingScaleFactor: 2),
            targetSource: SelectionSource(processID: 42, bundleID: "com.google.Chrome", appName: "Google Chrome"),
            hoveredElement: hovered,
            elements: [hovered])

        func deps(snapshot: ScreenAccessibilitySnapshot) -> ShadowCapturer.Dependencies {
            ShadowCapturer.Dependencies(
                isTrusted: { true },
                probePointer: { probe },
                readDocument: { _ in snapshot },
                screenCaptureGranted: { true },
                windows: { [] },
                captureDisplay: { _, _ in nil },
                captureWindow: { _ in throw CancellationError() },
                recognizeText: { _ in "" },
                ownProcessID: { 999 },
                bundleIdentifierForPID: { _ in nil })
        }

        let excludedApp = await ShadowCapturer.capture(
            excludedApps: ["Google Chrome"],
            excludedDomains: [],
            dependencies: deps(snapshot: ScreenAccessibilitySnapshot(text: "Hello", windowTitle: "Docs")))
        XCTAssertEqual(excludedApp.issue, .excludedApp)
        XCTAssertFalse(excludedApp.hasContent)
        XCTAssertNil(excludedApp.hoveredElement)
        XCTAssertTrue(excludedApp.elements.isEmpty)

        let privateWin = await ShadowCapturer.capture(
            excludedApps: [],
            excludedDomains: [],
            dependencies: deps(snapshot: ScreenAccessibilitySnapshot(
                text: "Secret", sourceURL: "https://example.com", windowTitle: "Tab — Incognito")))
        XCTAssertEqual(privateWin.issue, .privateWindow)
        XCTAssertNil(privateWin.hoveredElement)
        XCTAssertTrue(privateWin.elements.isEmpty)

        let excludedSite = await ShadowCapturer.capture(
            excludedApps: [],
            excludedDomains: ["bank.example.com"],
            dependencies: deps(snapshot: ScreenAccessibilitySnapshot(
                text: "Balance", sourceURL: "https://bank.example.com/home",
                focusedSecureField: false, windowTitle: "Bank", hasWebContent: true)))
        XCTAssertEqual(excludedSite.issue, .excludedSite)
        XCTAssertNil(excludedSite.hoveredElement)
        XCTAssertTrue(excludedSite.elements.isEmpty)

        let secureField = await ShadowCapturer.capture(
            excludedApps: [],
            excludedDomains: [],
            dependencies: deps(snapshot: ScreenAccessibilitySnapshot(
                text: "Login", sourceURL: "https://example.com",
                focusedSecureField: true, windowTitle: "Sign in", containsSecureField: true)))
        XCTAssertEqual(secureField.issue, .secureField)
        XCTAssertNil(secureField.hoveredElement)
        XCTAssertTrue(secureField.elements.isEmpty)
    }

    func testCaptureDropsPixelsWhenRedactionsOccurAndMasksExcludedNeighborsOtherwise() async throws {
        let displayImage = try makeSolidImage(width: 400, height: 300, red: 220, green: 220, blue: 220)
        let displayFrame = CGRect(x: 0, y: 0, width: 400, height: 300)
        let probe = ShadowPointerProbe(
            cursorAppKitPoint: CGPoint(x: 80, y: 220),
            cursorTopLeftPoint: CGPoint(x: 80, y: 80),
            geometry: ShadowDisplayGeometry(displayFrame: displayFrame, primaryDisplayHeight: 300, backingScaleFactor: 1),
            targetSource: SelectionSource(processID: 100, bundleID: "com.apple.dt.Xcode", appName: "Xcode"),
            hoveredElement: ShadowAXElement(
                id: "HOVER", role: "AXButton", title: "Build", value: nil,
                frame: CGRect(x: 60, y: 60, width: 60, height: 30), normalizedBox: nil),
            elements: [])
        let windows = [
            ScreenshotCaptureLayout.Window(
                id: 1, processID: 100, appName: "Xcode", title: "LokalBot",
                frame: CGRect(x: 0, y: 0, width: 200, height: 300)),
            ScreenshotCaptureLayout.Window(
                id: 2, processID: 200, appName: "Signal", title: "Chat",
                frame: CGRect(x: 200, y: 0, width: 200, height: 300)),
        ]

        let clean = await ShadowCapturer.capture(
            excludedApps: ["Signal"],
            excludedDomains: [],
            dependencies: ShadowCapturer.Dependencies(
                isTrusted: { true },
                probePointer: { probe },
                readDocument: { _ in
                    ScreenAccessibilitySnapshot(
                        text: String(repeating: "Swift code ", count: 30),
                        focusedSecureField: false,
                        windowTitle: "LokalBot",
                        windowFrame: CGRect(x: 0, y: 0, width: 200, height: 300))
                },
                screenCaptureGranted: { true },
                windows: { windows },
                captureDisplay: { _, _ in (displayImage, displayFrame) },
                captureWindow: { _ in displayImage },
                recognizeText: { _ in "" },
                ownProcessID: { 999 },
                bundleIdentifierForPID: { _ in nil }))
        XCTAssertNil(clean.issue)
        XCTAssertEqual(clean.maskedExcludedWindows, 1)
        XCTAssertNotNil(clean.displayImage)
        XCTAssertNotNil(clean.cursorCropImage)
        XCTAssertNotNil(clean.rawWindowPNG)

        let secret = await ShadowCapturer.capture(
            excludedApps: [],
            excludedDomains: [],
            dependencies: ShadowCapturer.Dependencies(
                isTrusted: { true },
                probePointer: { probe },
                readDocument: { _ in
                    ScreenAccessibilitySnapshot(
                        text: "api_key=sk-1234567890abcdefghijklmnop " + String(repeating: "x", count: 220),
                        focusedSecureField: false,
                        windowTitle: "LokalBot",
                        windowFrame: CGRect(x: 0, y: 0, width: 200, height: 300))
                },
                screenCaptureGranted: { true },
                windows: { windows },
                captureDisplay: { _, _ in (displayImage, displayFrame) },
                captureWindow: { _ in displayImage },
                recognizeText: { _ in "" },
                ownProcessID: { 999 },
                bundleIdentifierForPID: { _ in nil }))
        XCTAssertGreaterThan(secret.redactions, 0)
        XCTAssertNil(secret.displayImage)
        XCTAssertNil(secret.cursorCropImage)
        XCTAssertNil(secret.rawWindowPNG)
        XCTAssertFalse(secret.text.contains("sk-1234567890"))
    }
}
