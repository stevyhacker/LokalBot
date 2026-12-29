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

    func testBrowserScriptsSurviveSingleQuotesBackslashesAndDoubleQuotesInLiveOsascript() throws {
        let excluded = [
            "o'reilly.example",
            #"portal.example/user's\vault"#,
            #"https://secret.example/a"b'c\d"#,
        ]
        let marker = #"m'1\x"2"#
        let chromePause = MediaPlaybackController.chromiumPauseScript(
            bundleID: "com.google.Chrome", marker: marker, excludedDomains: excluded)
        let safariPause = MediaPlaybackController.safariPauseScript(marker: marker, excludedDomains: excluded)
        let chromeResume = MediaPlaybackController.chromiumResumeScript(
            bundleID: "com.google.Chrome", marker: marker, excludedDomains: excluded)
        let safariResume = MediaPlaybackController.safariResumeScript(marker: marker, excludedDomains: excluded)

        func extractAppleScriptQuotedLiteral(from source: String, after markerText: String, before suffix: String? = nil) throws -> String {
            let startRange = try XCTUnwrap(source.range(of: markerText))
            let tail = source[startRange.upperBound...]
            let lineEnd = tail.firstIndex(of: "\n") ?? tail.endIndex
            var segment = String(tail[..<lineEnd])
            if let suffix, let suffixRange = segment.range(of: suffix, options: .backwards) {
                segment = String(segment[..<suffixRange.lowerBound])
            }
            return segment.trimmingCharacters(in: .whitespaces)
        }

        func evalAppleScript(_ script: String) throws -> String {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            process.arguments = ["-e", script]
            let output = Pipe()
            let err = Pipe()
            process.standardOutput = output
            process.standardError = err
            try process.run()
            let data = output.fileHandleForReading.readDataToEndOfFile()
            let errData = err.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            XCTAssertEqual(process.terminationStatus, 0, String(decoding: errData, as: UTF8.self))
            return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
        }

        let handlers = MediaPlaybackController.browserPrivacyHandlers(excludedDomains: excluded)
        let handlerResult = try evalAppleScript("""
        set results to {}
        set end of results to (my lokalbotIsExcludedURL("https://o'reilly.example/watch")) as text
        set end of results to (my lokalbotIsExcludedURL("https://portal.example/user's\\\\vault/1")) as text
        set end of results to (my lokalbotIsExcludedURL("https://secret.example/a\\"b'c\\\\d/9")) as text
        set end of results to (my lokalbotIsExcludedURL("https://allowed.example/watch")) as text
        set AppleScript's text item delimiters to ","
        return results as text
        \(handlers)
        """)
        XCTAssertEqual(handlerResult, "true,true,true,false")

        let pauseLiterals = [
            try extractAppleScriptQuotedLiteral(from: chromePause, after: "execute browserTab javascript "),
            try extractAppleScriptQuotedLiteral(from: safariPause, after: "do JavaScript ", before: " in browserTab"),
        ]
        let resumeLiterals = [
            try extractAppleScriptQuotedLiteral(from: chromeResume, after: "execute browserTab javascript "),
            try extractAppleScriptQuotedLiteral(from: safariResume, after: "do JavaScript ", before: " in browserTab"),
        ]

        for (pauseLiteral, resumeLiteral) in zip(pauseLiterals, resumeLiterals) {
            let pauseJS = try evalAppleScript("return \(pauseLiteral)")
            let resumeJS = try evalAppleScript("return \(resumeLiteral)")
            let context = try XCTUnwrap(JSContext())
            context.evaluateScript("""
                var location = {hostname: "o'reilly.example", href: "https://o'reilly.example/watch"};
                var node = {paused: false, srcObject: null, duration: 120, dataset: {},
                            pause: function() { this.paused = true; },
                            play: function() { this.paused = false; }};
                var document = {querySelectorAll: function() { return [node]; }};
                """)
            XCTAssertEqual(context.evaluateScript(pauseJS)?.toInt32(), 0)
            XCTAssertNil(context.exception)

            context.evaluateScript(#"location = {hostname: "portal.example", href: "https://portal.example/user's\\vault/1"};"#)
            XCTAssertEqual(context.evaluateScript(pauseJS)?.toInt32(), 0)
            XCTAssertNil(context.exception)

            context.evaluateScript(#"location = {hostname: "secret.example", href: "https://secret.example/a\"b'c\\d/9"};"#)
            XCTAssertEqual(context.evaluateScript(pauseJS)?.toInt32(), 0)
            XCTAssertNil(context.exception)

            context.evaluateScript(#"location = {hostname: "allowed.example", href: "https://allowed.example/watch"};"#)
            XCTAssertEqual(context.evaluateScript(pauseJS)?.toInt32(), 1)
            XCTAssertEqual(context.evaluateScript("node.paused")?.toBool(), true)
            XCTAssertEqual(context.evaluateScript("node.dataset.lokalbotDictationPaused")?.toString(), marker)
            XCTAssertNil(context.exception)

            context.evaluateScript(resumeJS)
            XCTAssertEqual(context.evaluateScript("node.paused")?.toBool(), false)
            XCTAssertNil(context.exception)
        }
    }
}
