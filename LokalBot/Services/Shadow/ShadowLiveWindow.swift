import AppKit
import ApplicationServices
import Foundation

struct ShadowLiveWindow: Sendable {
    struct Owner: Sendable {
        let pid: pid_t
        let name: String
        let bundle: String
        let excluded: [String]
        let domains: [String]

        @MainActor
        init(settings: AppSettings) throws {
            try ShadowDocument.checkSession()
            guard let app = NSWorkspace.shared.frontmostApplication, !app.isTerminated,
                  app.processIdentifier > 0, app.processIdentifier != getpid(),
                  let name = app.localizedName, let bundle = app.bundleIdentifier,
                  !ScreenContextPrivacy.isExcluded(appName: name, bundleIdentifier: bundle, rules: settings.excludedAppList)
            else { throw ShadowControlError.restricted }
            pid = app.processIdentifier
            self.name = name
            self.bundle = bundle
            excluded = settings.excludedAppList
            domains = settings.excludedScreenDomainList
        }

        func inspect() async throws -> Inspection {
            try Task.checkCancellation()
            try ShadowDocument.checkSession()
            guard CGPreflightScreenCaptureAccess() else { throw ShadowControlError.missingScreen }
            let result = await ScreenAccessibilityReader.metadataOnly.capture(processID: pid)
            guard !result.timedOut, let snapshot = result.snapshot,
                  let title = snapshot.windowTitle, !title.isEmpty,
                  let rect = snapshot.windowFrame, rect.width > 0, rect.height > 0 else {
                throw ShadowControlError.unavailable
            }
            let observation = snapshot.privacyObservation(appName: name, bundleIdentifier: bundle)
            guard ShadowLiveWindow.permits(observation, excluded: excluded, domains: domains) else {
                throw ShadowControlError.restricted
            }
            let app = try ShadowAXNode(AXUIElementCreateApplication(pid), pid: pid)
            guard app.bool(kAXFrontmostAttribute) == true,
                  let window = app.element(kAXFocusedWindowAttribute),
                  window.role == kAXWindowRole, window.bool(kAXMinimizedAttribute) == false,
                  window.string(kAXTitleAttribute) == title,
                  let focused = app.element(kAXFocusedUIElementAttribute),
                  focused == window || focused.element(kAXWindowAttribute) == window,
                  ScreenAccessibilityReader.secureFieldStatus(focused.raw) == false else {
                throw ShadowControlError.changed
            }
            return Inspection(window: window, title: title, rect: rect, document: window.string(kAXDocumentAttribute))
        }
    }

    struct Inspection: Sendable, Equatable {
        let window: ShadowAXNode
        let title: String
        let rect: CGRect
        let document: String?
    }

    let owner: Owner
    let inspection: Inspection
    let windowID: CGWindowID
    private let source: LiveWindowSource

    static func permits(_ observation: ScreenContextPrivacy.Observation, excluded: [String], domains: [String]) -> Bool {
        guard let title = observation.windowTitle,
              !ScreenContextPrivacy.isBrowser(observation), !observation.containsSecureField,
              !observation.hasUnattributedWebContent,
              ScreenContextPrivacy.redact(title).count == 0,
              ScreenContextPrivacy.permitsContent(observation, excludedApps: excluded, excludedDomains: domains)
        else { return false }
        return true
    }

    static func bind(_ owner: Owner) async throws -> Self {
        let first = try await owner.inspect()
        let source = LiveWindowSource()
        let windows = try await source.onScreenWindows()
        guard let selection = ScreenshotCaptureLayout.selection(
            windows: windows, frontmostProcessID: owner.pid, focusedWindowTitle: first.title,
            focusedWindowFrame: first.rect, excludedApps: owner.excluded),
            let selected = windows.first(where: { $0.id == selection.windowID }),
            selected.title.isEmpty || selected.title == first.title,
            try await owner.inspect() == first else { throw ShadowControlError.changed }
        return Self(owner: owner, inspection: first, windowID: selection.windowID, source: source)
    }

    func check() async throws {
        guard try await owner.inspect() == inspection else { throw ShadowControlError.changed }
        try Task.checkCancellation()
    }

    func capture(previous: ShadowLiveScene?) async throws -> ShadowLiveScene {
        try await check()
        let pixels = try await source.captureImage(windowID: windowID)
        try await check()
        return try ShadowLiveScene.observe(pixels, previous: previous)
    }
}
