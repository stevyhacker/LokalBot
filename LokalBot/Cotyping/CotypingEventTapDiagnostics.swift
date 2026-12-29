import AppKit
import CoreGraphics
import Darwin
import Foundation

struct CotypingEventTapEntry: Equatable, Sendable {
    let tappingPID: pid_t
    let enabled: Bool
    let watchesKeyboard: Bool
}

struct CotypingEventTapCulprit: Equatable, Identifiable, Sendable {
    let pid: pid_t
    let appName: String
    let activeTapCount: Int

    var id: pid_t { pid }
}

struct CotypingEventTapReport: Equatable, Sendable {
    let totalExternalKeyboardTaps: Int
    let culprits: [CotypingEventTapCulprit]

    var hasLeakWarning: Bool {
        !culprits.isEmpty || totalExternalKeyboardTaps >= CotypingEventTapDiagnostics.totalWarningThreshold
    }

    var summaryMessage: String? {
        guard hasLeakWarning else { return nil }
        if !culprits.isEmpty {
            let names = culprits.map { "\($0.appName) (\($0.activeTapCount) taps)" }.joined(separator: ", ")
            return "Other apps have accumulated keyboard event taps (\(names)), which can make typing feel sluggish. Restarting those apps clears leaked taps."
        }
        return "\(totalExternalKeyboardTaps) active third-party keyboard event taps detected, which can slow down typing across macOS."
    }
}

enum CotypingEventTapDiagnostics {
    static let perProcessWarningThreshold = 3
    static let totalWarningThreshold = 6

    static func scan(selfPID: pid_t = ProcessInfo.processInfo.processIdentifier) -> CotypingEventTapReport {
        var count: UInt32 = 0
        guard CGGetEventTapList(0, nil, &count) == .success, count > 0 else {
            return CotypingEventTapReport(totalExternalKeyboardTaps: 0, culprits: [])
        }
        var list = Array(repeating: CGEventTapInformation(), count: Int(count))
        guard CGGetEventTapList(count, &list, &count) == .success else {
            return CotypingEventTapReport(totalExternalKeyboardTaps: 0, culprits: [])
        }
        let keyDownBit = CGEventMask(1) << CGEventType.keyDown.rawValue
        let entries = list.prefix(Int(count)).map { info in
            CotypingEventTapEntry(
                tappingPID: info.tappingProcess,
                enabled: info.enabled,
                watchesKeyboard: (info.eventsOfInterest & keyDownBit) != 0)
        }
        return evaluate(entries: entries, selfPID: selfPID, nameForPID: resolveProcessName(pid:))
    }

    static func evaluate(
        entries: [CotypingEventTapEntry],
        selfPID: pid_t,
        nameForPID: (pid_t) -> String
    ) -> CotypingEventTapReport {
        var countsByPID: [pid_t: Int] = [:]
        var totalExternal = 0
        for entry in entries where entry.enabled && entry.watchesKeyboard && entry.tappingPID != selfPID && entry.tappingPID > 0 {
            totalExternal += 1
            countsByPID[entry.tappingPID, default: 0] += 1
        }
        let culprits = countsByPID
            .filter { $0.value >= perProcessWarningThreshold }
            .map { pid, tapCount in
                CotypingEventTapCulprit(pid: pid, appName: nameForPID(pid), activeTapCount: tapCount)
            }
            .sorted {
                if $0.activeTapCount != $1.activeTapCount {
                    return $0.activeTapCount > $1.activeTapCount
                }
                return $0.appName.localizedCaseInsensitiveCompare($1.appName) == .orderedAscending
            }
        return CotypingEventTapReport(totalExternalKeyboardTaps: totalExternal, culprits: culprits)
    }

    private static func resolveProcessName(pid: pid_t) -> String {
        if let app = NSRunningApplication(processIdentifier: pid),
           let name = app.localizedName,
           !name.isEmpty {
            return name
        }
        var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
        let written = proc_pidpath(pid, &buffer, UInt32(buffer.count))
        if written > 0 {
            let path = String(cString: buffer)
            let last = URL(fileURLWithPath: path).lastPathComponent
            if !last.isEmpty { return last }
        }
        return "PID \(pid)"
    }
}
