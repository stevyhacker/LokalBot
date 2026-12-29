import JavaScriptCore
import XCTest
@testable import LokalBot

final class MediaPlaybackPauseTests: XCTestCase {
    private func target(_ bundleID: String, _ outcome: MediaPlaybackController.ScriptOutcome)
        -> MediaPlaybackController.PausedTarget? {
        MediaPlaybackController.pausedTarget(controlBundleID: bundleID, processNames: ["Player"],
                                             outcome: outcome, token: "token-1")
    }

    func testABrowserCutOffWhilePausingIsStillResumed() {
        for browser in ["com.google.Chrome", "com.apple.Safari", "company.thebrowser.Browser"] {
            XCTAssertEqual(target(browser, .cutOff),
                           .init(controlBundleID: browser, processNames: ["Player"], resumeToken: "token-1"), browser)
        }
        XCTAssertNil(target("com.spotify.client", .cutOff))
    }

    func testOnlyWhatWasPausedIsResumed() {
        XCTAssertEqual(target("com.google.Chrome", .output("browser"))?.resumeToken, "token-1")
        XCTAssertEqual(target("com.spotify.client", .output("player"))?.resumeToken, "player")
        XCTAssertEqual(target("com.apple.QuickTimePlayerX", .output("Demo.mov"))?.resumeToken, "Demo.mov")
        for nothing in ["", "false", "0"] {
            XCTAssertNil(target("com.google.Chrome", .output(nothing)), nothing)
        }
        XCTAssertNil(target("com.google.Chrome", .failed))
    }

    func testResumingMayTakeLongerThanPausing() {
        XCTAssertGreaterThan(MediaPlaybackController.resumeTimeoutSeconds, MediaPlaybackController.pauseTimeoutSeconds)
    }

    func testBrowserPauseAndResumeScriptsGuardPrivateWindowsAndExcludedSitesBeforeJS() {
        let excluded = ["*.bank.example", "portal.example/private", "https://mail.secret.example/inbox"]
        let chromePause = MediaPlaybackController.chromiumPauseScript(
            bundleID: "com.google.Chrome", marker: "m1", excludedDomains: excluded)
        XCTAssertTrue(chromePause.contains("mode of browserWindow"))
        XCTAssertTrue(chromePause.contains("winMode is \"normal\""))
        XCTAssertTrue(chromePause.contains("lokalbotIsPrivateTitle(winTitle)"))
        XCTAssertTrue(chromePause.contains("lokalbotIsExcludedURL(tabURL)"))
        XCTAssertTrue(chromePause.contains("\"bank.example\""))
        XCTAssertTrue(chromePause.contains("{\"portal.example\", \"/private\"}"))
        XCTAssertTrue(chromePause.contains("\"https://mail.secret.example/inbox\""))
        let urlCheckIndex = chromePause.range(of: "lokalbotIsExcludedURL(tabURL)")?.lowerBound
        let jsExecIndex = chromePause.range(of: "execute browserTab javascript")?.lowerBound
        XCTAssertNotNil(urlCheckIndex)
        XCTAssertNotNil(jsExecIndex)
        if let urlCheckIndex, let jsExecIndex {
            XCTAssertLessThan(urlCheckIndex, jsExecIndex)
        }

        let arcPause = MediaPlaybackController.chromiumPauseScript(
            bundleID: "company.thebrowser.Browser", marker: "m1", excludedDomains: excluded)
        XCTAssertTrue(arcPause.contains("incognito of browserWindow"))
        XCTAssertFalse(arcPause.contains("mode of browserWindow"))
        XCTAssertTrue(arcPause.contains("lokalbotIsExcludedURL(tabURL)"))

        let safariPause = MediaPlaybackController.safariPauseScript(marker: "m1", excludedDomains: excluded)
        XCTAssertTrue(safariPause.contains("lokalbotIsPrivateTitle(winTitle)"))
        XCTAssertTrue(safariPause.contains("lokalbotIsExcludedURL(tabURL)"))
        let safariURLCheck = safariPause.range(of: "lokalbotIsExcludedURL(tabURL)")?.lowerBound
        let safariJSExec = safariPause.range(of: "do JavaScript")?.lowerBound
        XCTAssertNotNil(safariURLCheck)
        XCTAssertNotNil(safariJSExec)
        if let safariURLCheck, let safariJSExec {
            XCTAssertLessThan(safariURLCheck, safariJSExec)
        }

        let chromeResume = MediaPlaybackController.chromiumResumeScript(
            bundleID: "com.google.Chrome", marker: "m1", excludedDomains: excluded)
        XCTAssertTrue(chromeResume.contains("lokalbotIsPrivateTitle(winTitle)"))
        XCTAssertTrue(chromeResume.contains("lokalbotIsExcludedURL(tabURL)"))

        let safariResume = MediaPlaybackController.safariResumeScript(marker: "m1", excludedDomains: excluded)
        XCTAssertTrue(safariResume.contains("lokalbotIsPrivateTitle(winTitle)"))
        XCTAssertTrue(safariResume.contains("lokalbotIsExcludedURL(tabURL)"))
    }

    func testPauseJavaScriptSkipsExcludedDomainsPathsAndPrefixes() throws {
        let context = try XCTUnwrap(JSContext())
        context.evaluateScript("""
            var location = {hostname: 'app.bank.example', href: 'https://app.bank.example/watch'};
            var node = {paused: false, srcObject: null, duration: 120, dataset: {},
                        pause: function() { this.paused = true; }};
            var document = {querySelectorAll: function() { return [node]; }};
            """)
        let script = MediaPlaybackController.pauseHTMLMediaJavaScript(
            marker: "m1",
            excludedDomains: ["*.bank.example", "portal.example/account", "https://secret.example/video"])

        XCTAssertEqual(context.evaluateScript(script)?.toInt32(), 0)
        XCTAssertEqual(context.evaluateScript("node.paused")?.toBool(), false)

        context.evaluateScript("location = {hostname: 'portal.example', href: 'https://portal.example/account/1'};")
        XCTAssertEqual(context.evaluateScript(script)?.toInt32(), 0)

        context.evaluateScript("location = {hostname: 'secret.example', href: 'https://secret.example/video/9'};")
        XCTAssertEqual(context.evaluateScript(script)?.toInt32(), 0)

        context.evaluateScript("location = {hostname: 'allowed.example', href: 'https://allowed.example/video/9'};")
        XCTAssertEqual(context.evaluateScript(script)?.toInt32(), 1)
        XCTAssertEqual(context.evaluateScript("node.paused")?.toBool(), true)
        XCTAssertNil(context.exception)
    }

    func testAppleScriptPrivacyHandlersEvaluateExactSubdomainPathPrefixAndPrivateTitles() throws {
        let handlers = MediaPlaybackController.browserPrivacyHandlers(
            excludedDomains: ["*.bank.example", "portal.example/private", "https://mail.secret.example/inbox"])
        let script = """
        set results to {}
        set end of results to (my lokalbotIsPrivateTitle("Bank — Incognito")) as text
        set end of results to (my lokalbotIsPrivateTitle("Safari — Private")) as text
        set end of results to (my lokalbotIsPrivateTitle("Navigation privée")) as text
        set end of results to (my lokalbotIsPrivateTitle("Quarterly Plan")) as text
        set end of results to (my lokalbotIsExcludedURL("https://bank.example/watch")) as text
        set end of results to (my lokalbotIsExcludedURL("https://app.bank.example/watch")) as text
        set end of results to (my lokalbotIsExcludedURL("https://evilbank.example/watch")) as text
        set end of results to (my lokalbotIsExcludedURL("https://portal.example/private/1")) as text
        set end of results to (my lokalbotIsExcludedURL("https://portal.example/public/1")) as text
        set end of results to (my lokalbotIsExcludedURL("https://mail.secret.example/inbox/2")) as text
        set end of results to (my lokalbotIsExcludedURL("https://meet.google.com/abc")) as text
        set end of results to (my lokalbotIsExcludedURL("chrome://settings")) as text
        set end of results to (my lokalbotIsExcludedURL("https://")) as text
        set end of results to (my lokalbotIsExcludedURL("https://video.example:8443/watch")) as text
        set AppleScript's text item delimiters to ","
        return results as text
        \(handlers)
        """
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = ["-e", script]
        let output = Pipe()
        process.standardOutput = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        let stdout = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        XCTAssertEqual(stdout, "true,true,true,false,true,true,false,true,false,true,true,true,true,false")
    }
}
