import AppKit
import Darwin
import Foundation
import os

enum MediaPlaybackController {
    struct PauseSession: Sendable {
        let targets: [PausedTarget]
        let excludedDomains: [String]

        init(targets: [PausedTarget], excludedDomains: [String] = []) {
            self.targets = targets
            self.excludedDomains = excludedDomains
        }

        static let empty = PauseSession(targets: [])
        var isEmpty: Bool { targets.isEmpty }
        var processNames: [String] {
            Array(Set(targets.flatMap(\.processNames))).sorted()
        }
    }

    struct BrowserHostPathRule: Equatable, Sendable {
        let host: String
        let path: String
    }

    struct BrowserURLRules: Equatable, Sendable {
        let hosts: [String]
        let hostPaths: [BrowserHostPathRule]
        let prefixes: [String]
    }

    static let conferenceDomains: [String] = [
        "meet.google.com", "teams.microsoft.com", "teams.live.com",
        "zoom.us", "webex.com", "app.slack.com", "discord.com",
    ]

    static let privateWindowMarkers: [String] = [
        "private browsing", "private window", "incognito", "inprivate",
        "— private", "- private", "(private)",
        "navigation privee", "navegacion privada", "privates fenster",
        "инкогнито", "приватный просмотр", "приватный режим", "приватное окно",
        "частный доступ",
    ]

    static func browserURLRules(excludedDomains: [String]) -> BrowserURLRules {
        var hosts = conferenceDomains
        var seenHosts = Set(hosts)
        var hostPaths: [BrowserHostPathRule] = []
        var seenHostPaths = Set<String>()
        var prefixes: [String] = []
        var seenPrefixes = Set<String>()
        for rawRule in excludedDomains {
            var rule = rawRule.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !rule.isEmpty else { continue }
            if rule.contains("://") {
                if seenPrefixes.insert(rule).inserted { prefixes.append(rule) }
                continue
            }
            if rule.hasPrefix("*.") { rule.removeFirst(2) }
            rule = rule.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
            guard !rule.isEmpty else { continue }
            if let slash = rule.firstIndex(of: "/") {
                let hostRule = String(rule[..<slash])
                let pathRule = String(rule[slash...])
                guard !hostRule.isEmpty, !pathRule.isEmpty else { continue }
                let key = "\(hostRule)\u{1f}\(pathRule)"
                if seenHostPaths.insert(key).inserted {
                    hostPaths.append(BrowserHostPathRule(host: hostRule, path: pathRule))
                }
            } else if seenHosts.insert(rule).inserted {
                hosts.append(rule)
            }
        }
        return BrowserURLRules(hosts: hosts, hostPaths: hostPaths, prefixes: prefixes)
    }

    private struct PauseTarget: Sendable {
        let controlBundleID: String
        var processNames: Set<String> = []
    }

    struct PausedTarget: Sendable, Equatable {
        let controlBundleID: String
        let processNames: [String]
        let resumeToken: String
    }

    enum ScriptOutcome: Sendable, Equatable {
        case output(String)
        case cutOff
        case failed
    }

    static let markerBrowserBundleIDs: Set<String> = [
        "com.google.Chrome", "com.microsoft.edgemac", "com.brave.Browser",
        "company.thebrowser.Browser", "com.apple.Safari",
    ]

    static func pausedTarget(controlBundleID: String, processNames: [String], outcome: ScriptOutcome,
                             token: String) -> PausedTarget? {
        switch outcome {
        case .cutOff:
            guard markerBrowserBundleIDs.contains(controlBundleID) else { return nil }
            return PausedTarget(controlBundleID: controlBundleID, processNames: processNames, resumeToken: token)
        case .failed:
            return nil
        case .output(let result):
            guard !result.isEmpty, result != "false", result != "0" else { return nil }
            return PausedTarget(controlBundleID: controlBundleID, processNames: processNames,
                                resumeToken: result == "browser" ? token : result)
        }
    }

    static func pauseActiveMediaPlayers(
        reason: String,
        excludedApps: [String]? = nil,
        excludedDomains: [String]? = nil
    ) async -> PauseSession {
        let targets = activePauseTargets()
        guard !targets.isEmpty else { return PauseSession(targets: []) }

        let loadedSettings = (excludedApps == nil || excludedDomains == nil) ? AppSettings.load() : nil
        let effectiveExcludedApps = excludedApps ?? loadedSettings?.excludedAppList ?? []
        let effectiveExcludedDomains = excludedDomains ?? loadedSettings?.excludedScreenDomainList ?? []

        let runningApps = await MainActor.run {
            CaptureEnvironment.current.workspace.runningApplications()
        }
        let runningByBundleID = Dictionary(
            runningApps.compactMap { app in app.bundleIdentifier.map { ($0, app) } },
            uniquingKeysWith: { first, _ in first })
        let token = UUID().uuidString
        let paused = await withTaskGroup(of: PausedTarget?.self) { group in
            for target in targets {
                guard let runningApp = runningByBundleID[target.controlBundleID] else { continue }
                let appName = runningApp.localizedName ?? target.processNames.sorted().first ?? ""
                guard !ScreenContextPrivacy.isExcluded(
                    appName: appName,
                    bundleIdentifier: target.controlBundleID,
                    rules: effectiveExcludedApps) else { continue }
                group.addTask {
                    guard let script = pauseScript(
                        for: target.controlBundleID,
                        browserMarker: token,
                        excludedDomains: effectiveExcludedDomains) else { return nil }
                    return pausedTarget(
                        controlBundleID: target.controlBundleID,
                        processNames: target.processNames.sorted(),
                        outcome: await runAppleScript(script, timeoutSeconds: pauseTimeoutSeconds),
                        token: token)
                }
            }
            var result: [PausedTarget] = []
            for await target in group {
                if let target { result.append(target) }
            }
            return result
        }

        let session = PauseSession(targets: paused, excludedDomains: effectiveExcludedDomains)
        if !session.isEmpty {
            lokalbotLog(
                "media paused for \(reason): \(session.processNames.joined(separator: ", "))")
        }
        return session
    }

    static func resume(
        _ session: PauseSession,
        reason: String,
        excludedDomains: [String]? = nil
    ) async {
        guard !session.isEmpty else { return }
        let currentExcluded = excludedDomains ?? AppSettings.load().excludedScreenDomainList
        let effectiveExcludedDomains = session.excludedDomains + currentExcluded
        await withTaskGroup(of: Void.self) { group in
            for target in session.targets {
                group.addTask {
                    guard let script = resumeScript(
                        for: target.controlBundleID,
                        token: target.resumeToken,
                        excludedDomains: effectiveExcludedDomains) else { return }
                    _ = await runAppleScript(script, timeoutSeconds: resumeTimeoutSeconds)
                }
            }
            await group.waitForAll()
        }
        lokalbotLog(
            "media resumed after \(reason): \(session.processNames.joined(separator: ", "))")
    }

    private static func activePauseTargets() -> [PauseTarget] {
        let processes = MeetingDetector.currentAudioProcesses()
        var targetsByBundleID: [String: PauseTarget] = [:]

        for process in processes {
            guard process.isRunningOutput,
                  let bundleID = process.bundleID,
                  let controlBundleID = controllableMediaBundleID(forAudioBundleID: bundleID),
                  pauseScript(for: controlBundleID, browserMarker: "probe") != nil
            else { continue }

            var target = targetsByBundleID[controlBundleID]
                ?? PauseTarget(controlBundleID: controlBundleID)
            target.processNames.insert(process.name)
            targetsByBundleID[controlBundleID] = target
        }

        return targetsByBundleID.values.sorted { $0.controlBundleID < $1.controlBundleID }
    }

    private static func controllableMediaBundleID(forAudioBundleID bundleID: String) -> String? {
        if let mediaBundleID = mediaHostBundleID(forAudioBundleID: bundleID) {
            return mediaBundleID
        }
        if let browserBundleID = MeetingDetector.hostBrowserBundleID(forAudioBundleID: bundleID) {
            return browserBundleID
        }
        return nil
    }

    private static func mediaHostBundleID(forAudioBundleID bundleID: String) -> String? {
        if AudioSourceMonitor.isMediaPlayer(bundleID) { return bundleID }
        let normalized = bundleID.lowercased()
        return AudioSourceMonitor.mediaBundleIDs.first {
            normalized.hasPrefix("\($0.lowercased()).")
        }
    }

    private static func pauseScript(
        for bundleID: String,
        browserMarker: String,
        excludedDomains: [String] = []
    ) -> String? {
        switch bundleID {
        case "com.spotify.client":
            return playerPauseScript(bundleID: bundleID, stateExpression: "player state is playing")
        case "com.apple.Music", "com.apple.iTunes", "com.apple.podcasts", "com.apple.TV":
            return playerPauseScript(bundleID: bundleID, stateExpression: "player state is playing")
        case "org.videolan.vlc":
            return playerPauseScript(bundleID: bundleID, stateExpression: "playing")
        case "com.apple.QuickTimePlayerX":
            return """
            tell application id "com.apple.QuickTimePlayerX"
                set pausedNames to {}
                repeat with openMovie in documents
                    try
                        if playing of openMovie then
                            set end of pausedNames to name of openMovie
                            pause openMovie
                        end if
                    end try
                end repeat
                set AppleScript's text item delimiters to ASCII character 30
                return pausedNames as text
            end tell
            """
        case "com.google.Chrome", "com.microsoft.edgemac", "com.brave.Browser",
             "company.thebrowser.Browser":
            return chromiumPauseScript(bundleID: bundleID, marker: browserMarker, excludedDomains: excludedDomains)
        case "com.apple.Safari":
            return safariPauseScript(marker: browserMarker, excludedDomains: excludedDomains)
        default:
            return nil
        }
    }

    private static func resumeScript(
        for bundleID: String,
        token: String,
        excludedDomains: [String] = []
    ) -> String? {
        switch bundleID {
        case "com.spotify.client", "com.apple.Music", "com.apple.iTunes",
             "com.apple.podcasts", "com.apple.TV", "org.videolan.vlc":
            return "tell application id \"\(bundleID)\" to play"
        case "com.apple.QuickTimePlayerX":
            let names = token.split(separator: Character(UnicodeScalar(30)))
                .map { "\"\(appleScriptEscaped(String($0)))\"" }
                .joined(separator: ", ")
            guard !names.isEmpty else { return nil }
            return """
            tell application id "com.apple.QuickTimePlayerX"
                set targetNames to {\(names)}
                repeat with openMovie in documents
                    try
                        if targetNames contains (name of openMovie) then play openMovie
                    end try
                end repeat
            end tell
            """
        case "com.google.Chrome", "com.microsoft.edgemac", "com.brave.Browser",
             "company.thebrowser.Browser":
            return chromiumResumeScript(bundleID: bundleID, marker: token, excludedDomains: excludedDomains)
        case "com.apple.Safari":
            return safariResumeScript(marker: token, excludedDomains: excludedDomains)
        default:
            return nil
        }
    }

    private static func playerPauseScript(bundleID: String, stateExpression: String) -> String {
        """
        tell application id "\(bundleID)"
            if \(stateExpression) then
                pause
                return "player"
            end if
        end tell
        return ""
        """
    }

    static func chromiumPauseScript(
        bundleID: String,
        marker: String,
        excludedDomains: [String] = []
    ) -> String {
        let javaScript = pauseHTMLMediaJavaScript(marker: marker, excludedDomains: excludedDomains)
        let windowCheck = chromiumNormalWindowCheck(for: bundleID)
        let handlers = browserPrivacyHandlers(excludedDomains: excludedDomains)
        return """
        tell application id "\(bundleID)"
            set didPause to false
            repeat with browserWindow in windows
                \(windowCheck)
                if isNormalWindow then
                    repeat with browserTab in tabs of browserWindow
                        try
                            set tabURL to (URL of browserTab) as text
                            if not (my lokalbotIsExcludedURL(tabURL)) then
                                set changedCount to execute browserTab javascript "\(javaScript)"
                                if (changedCount as integer) > 0 then set didPause to true
                            end if
                        end try
                    end repeat
                end if
            end repeat
            if didPause then return "browser"
        end tell
        return ""
        \(handlers)
        """
    }

    static func chromiumResumeScript(
        bundleID: String,
        marker: String,
        excludedDomains: [String] = []
    ) -> String {
        let javaScript = resumeHTMLMediaJavaScript(marker: marker)
        let windowCheck = chromiumNormalWindowCheck(for: bundleID)
        let handlers = browserPrivacyHandlers(excludedDomains: excludedDomains)
        return """
        tell application id "\(bundleID)"
            repeat with browserWindow in windows
                \(windowCheck)
                if isNormalWindow then
                    repeat with browserTab in tabs of browserWindow
                        try
                            set tabURL to (URL of browserTab) as text
                            if not (my lokalbotIsExcludedURL(tabURL)) then
                                execute browserTab javascript "\(javaScript)"
                            end if
                        end try
                    end repeat
                end if
            end repeat
        end tell
        \(handlers)
        """
    }

    static func safariPauseScript(
        marker: String,
        excludedDomains: [String] = []
    ) -> String {
        let javaScript = pauseHTMLMediaJavaScript(marker: marker, excludedDomains: excludedDomains)
        let handlers = browserPrivacyHandlers(excludedDomains: excludedDomains)
        return """
        tell application id "com.apple.Safari"
            set didPause to false
            repeat with browserWindow in windows
                set isNormalWindow to false
                try
                    set winTitle to (name of browserWindow) as text
                    if not (my lokalbotIsPrivateTitle(winTitle)) then set isNormalWindow to true
                end try
                if isNormalWindow then
                    repeat with browserTab in tabs of browserWindow
                        try
                            set tabURL to (URL of browserTab) as text
                            if not (my lokalbotIsExcludedURL(tabURL)) then
                                set changedCount to do JavaScript "\(javaScript)" in browserTab
                                if (changedCount as integer) > 0 then set didPause to true
                            end if
                        end try
                    end repeat
                end if
            end repeat
            if didPause then return "browser"
        end tell
        return ""
        \(handlers)
        """
    }

    static func safariResumeScript(
        marker: String,
        excludedDomains: [String] = []
    ) -> String {
        let javaScript = resumeHTMLMediaJavaScript(marker: marker)
        let handlers = browserPrivacyHandlers(excludedDomains: excludedDomains)
        return """
        tell application id "com.apple.Safari"
            repeat with browserWindow in windows
                set isNormalWindow to false
                try
                    set winTitle to (name of browserWindow) as text
                    if not (my lokalbotIsPrivateTitle(winTitle)) then set isNormalWindow to true
                end try
                if isNormalWindow then
                    repeat with browserTab in tabs of browserWindow
                        try
                            set tabURL to (URL of browserTab) as text
                            if not (my lokalbotIsExcludedURL(tabURL)) then
                                do JavaScript "\(javaScript)" in browserTab
                            end if
                        end try
                    end repeat
                end if
            end repeat
        end tell
        \(handlers)
        """
    }

    private static func chromiumNormalWindowCheck(for bundleID: String) -> String {
        if bundleID == "company.thebrowser.Browser" {
            return """
            set isNormalWindow to false
            try
                set winTitle to (name of browserWindow) as text
                if (incognito of browserWindow) is false and not (my lokalbotIsPrivateTitle(winTitle)) then set isNormalWindow to true
            end try
            """
        }
        return """
        set isNormalWindow to false
        try
            set winMode to (mode of browserWindow) as text
            set winTitle to (name of browserWindow) as text
            if winMode is "normal" and not (my lokalbotIsPrivateTitle(winTitle)) then set isNormalWindow to true
        end try
        """
    }

    static func browserPrivacyHandlers(excludedDomains: [String]) -> String {
        let rules = browserURLRules(excludedDomains: excludedDomains)
        let markerLiterals = privateWindowMarkers
            .map { "\"\(appleScriptEscaped($0))\"" }
            .joined(separator: ", ")
        let hostLiterals = rules.hosts
            .map { "\"\(appleScriptEscaped($0))\"" }
            .joined(separator: ", ")
        let prefixLiterals = rules.prefixes
            .map { "\"\(appleScriptEscaped($0))\"" }
            .joined(separator: ", ")
        let hostPathLiterals = rules.hostPaths
            .map { "{\"\(appleScriptEscaped($0.host))\", \"\(appleScriptEscaped($0.path))\"}" }
            .joined(separator: ", ")
        return """
        on lokalbotIsPrivateTitle(windowTitle)
            ignoring case and diacriticals
                repeat with markerRef in {\(markerLiterals)}
                    set markerText to markerRef as text
                    if windowTitle contains markerText then return true
                end repeat
            end ignoring
            return false
        end lokalbotIsPrivateTitle

        on lokalbotURLHost(tabURL)
            set savedDelims to AppleScript's text item delimiters
            set authority to ""
            try
                set restText to ""
                ignoring case
                    if (length of tabURL) > 8 and tabURL starts with "https://" then
                        set restText to text 9 thru -1 of tabURL
                    else if (length of tabURL) > 7 and tabURL starts with "http://" then
                        set restText to text 8 thru -1 of tabURL
                    else
                        return ""
                    end if
                end ignoring
                set authority to restText
                repeat with sepRef in {"/", "?", "#"}
                    set AppleScript's text item delimiters to (sepRef as text)
                    if (count of text items of authority) > 1 then
                        set authority to text item 1 of authority
                    end if
                end repeat
                set AppleScript's text item delimiters to "@"
                if (count of text items of authority) > 1 then
                    set authority to text item -1 of authority
                end if
                if not (authority starts with "[") then
                    set AppleScript's text item delimiters to ":"
                    if (count of text items of authority) > 1 then
                        set authority to text item 1 of authority
                    end if
                end if
            end try
            set AppleScript's text item delimiters to savedDelims
            return authority
        end lokalbotURLHost

        on lokalbotIsExcludedURL(tabURL)
            set tabHost to my lokalbotURLHost(tabURL)
            if tabHost is "" then return true
            ignoring case
                repeat with prefixRef in {\(prefixLiterals)}
                    set blockedPrefix to prefixRef as text
                    if tabURL starts with blockedPrefix then return true
                end repeat
                repeat with hostRef in {\(hostLiterals)}
                    set blockedHost to hostRef as text
                    if tabHost is blockedHost or tabHost ends with ("." & blockedHost) then return true
                end repeat
                repeat with pairRef in {\(hostPathLiterals)}
                    set pairItem to contents of pairRef
                    set ruleHost to (item 1 of pairItem) as text
                    set rulePath to (item 2 of pairItem) as text
                    if (tabHost is ruleHost or tabHost ends with ("." & ruleHost)) and (tabURL contains rulePath) then return true
                end repeat
            end ignoring
            return false
        end lokalbotIsExcludedURL
        """
    }

    static func pauseHTMLMediaJavaScript(marker: String, excludedDomains: [String] = []) -> String {
        let marker = javaScriptEscaped(marker)
        let rules = browserURLRules(excludedDomains: excludedDomains)
        let hostList = rules.hosts.map { "'\(javaScriptEscaped($0))'" }.joined(separator: ", ")
        let prefixList = rules.prefixes.map { "'\(javaScriptEscaped($0))'" }.joined(separator: ", ")
        let hostPathList = rules.hostPaths
            .map { "['\(javaScriptEscaped($0.host))', '\(javaScriptEscaped($0.path))']" }
            .joined(separator: ", ")
        return """
        (() => {
          const host = (location.hostname || '').toLowerCase();
          const href = (location.href || '').toLowerCase();
          const blockedHosts = [\(hostList)];
          const blockedPrefixes = [\(prefixList)];
          const blockedHostPaths = [\(hostPathList)];
          if (blockedHosts.some(domain => host === domain || host.endsWith('.' + domain))) return 0;
          if (blockedPrefixes.some(prefix => href.startsWith(prefix))) return 0;
          if (blockedHostPaths.some(([domain, path]) => (host === domain || host.endsWith('.' + domain)) && href.includes(path))) return 0;
          let n = 0;
          for (const node of document.querySelectorAll('audio, video')) {
            try {
              if (!node.paused && !node.srcObject && Number.isFinite(node.duration)) {
                node.dataset.lokalbotDictationPaused = '\(marker)'; node.pause(); n++;
              }
            } catch (_) {}
          }
          return n;
        })()
        """
        .replacingOccurrences(of: "\n", with: " ")
        .replacingOccurrences(of: "\"", with: "\\\"")
    }

    private static func resumeHTMLMediaJavaScript(marker: String) -> String {
        let marker = javaScriptEscaped(marker)
        return """
        (() => { for (const node of document.querySelectorAll('audio, video')) { try { if (node.dataset.lokalbotDictationPaused === '\(marker)') { delete node.dataset.lokalbotDictationPaused; node.play(); } } catch (_) {} } })()
        """
        .replacingOccurrences(of: "\n", with: " ")
        .replacingOccurrences(of: "\"", with: "\\\"")
    }

    private static func appleScriptEscaped(_ value: String) -> String {
        value.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
    }

    private static func javaScriptEscaped(_ value: String) -> String {
        value.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "'", with: "\\'")
            .replacingOccurrences(of: "\r", with: " ")
            .replacingOccurrences(of: "\n", with: " ")
            .replacingOccurrences(of: "\u{2028}", with: " ")
            .replacingOccurrences(of: "\u{2029}", with: " ")
    }

    static let pauseTimeoutSeconds = 1.5
    static let resumeTimeoutSeconds = 5.0

    private static func runAppleScript(_ source: String, timeoutSeconds: Double) async -> ScriptOutcome {
        let controller = ScriptProcessController()
        let execution = Task.detached(priority: .utility) { () -> String? in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            process.arguments = ["-e", source]
            let output = Pipe()
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            guard controller.attach(process) else { return nil }
            defer { controller.detach(process) }
            do { try process.run() } catch { return nil }
            controller.processDidStart(process)
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { return nil }
            return String(decoding: data, as: UTF8.self)
                .trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let cutOff = OSAllocatedUnfairLock(initialState: false)
        let timeout = Task.detached {
            try? await Task.sleep(for: .seconds(timeoutSeconds))
            guard !Task.isCancelled else { return }
            cutOff.withLock { $0 = true }
            controller.cancel()
        }
        defer { timeout.cancel() }
        return await withTaskCancellationHandler {
            let value = await execution.value
            if Task.isCancelled { return .failed }
            if let value { return .output(value) }
            return cutOff.withLock { $0 } ? .cutOff : .failed
        } onCancel: {
            controller.cancel()
            execution.cancel()
        }
    }
}

final class ScriptProcessController: @unchecked Sendable {
    typealias ProcessStartTime = @Sendable (pid_t) -> UInt64?
    typealias SignalSender = @Sendable (pid_t, Int32) -> Void

    private let lock = NSLock()
    private let terminationGraceSeconds: TimeInterval
    private let processStartTime: ProcessStartTime
    private let sendSignal: SignalSender
    private var process: Process?
    private var cancelled = false

    init(
        terminationGraceSeconds: TimeInterval = 0.25,
        processStartTime: @escaping ProcessStartTime = {
            SystemResourceSampler.processUsage(for: $0)?.startTime
        },
        sendSignal: @escaping SignalSender = { pid, signal in
            _ = kill(pid, signal)
        }
    ) {
        self.terminationGraceSeconds = terminationGraceSeconds
        self.processStartTime = processStartTime
        self.sendSignal = sendSignal
    }

    func attach(_ process: Process) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !cancelled else { return false }
        self.process = process
        return true
    }

    func detach(_ process: Process) {
        lock.lock()
        if self.process === process { self.process = nil }
        lock.unlock()
    }

    func processDidStart(_ process: Process) {
        lock.lock()
        let shouldTerminate = cancelled && self.process === process
        lock.unlock()
        if shouldTerminate, process.isRunning { terminate(process) }
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let process = self.process
        lock.unlock()
        guard let process, process.isRunning else { return }
        terminate(process)
    }

    private func terminate(_ process: Process) {
        let pid = process.processIdentifier
        let expectedStartTime = processStartTime(pid)
        process.terminate()
        DispatchQueue.global(qos: .utility).asyncAfter(
            deadline: .now() + terminationGraceSeconds
        ) { [weak self, weak process] in
            guard let self, let process else { return }
            self.killIfStillAttached(
                process, pid: pid, expectedStartTime: expectedStartTime)
        }
    }

    private func killIfStillAttached(
        _ process: Process,
        pid: pid_t,
        expectedStartTime: UInt64?
    ) {
        lock.lock()
        let isSameCancelledProcess = cancelled && self.process === process
        lock.unlock()
        guard isSameCancelledProcess,
              process.isRunning,
              process.processIdentifier == pid,
              let expectedStartTime,
              processStartTime(pid) == expectedStartTime
        else { return }
        sendSignal(pid, SIGKILL)
    }
}
