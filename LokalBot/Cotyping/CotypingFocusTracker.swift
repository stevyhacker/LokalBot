// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

import AppKit
import ApplicationServices
import Combine
import Foundation

@MainActor
final class CotypingFocusTracker: ObservableObject {
    @Published private(set) var focus: CotypingFocus = .none

    var onChange: ((CotypingFocus) -> Void)?

    private var timer: Timer?
    private var isTracking = false
    private var baseIntervalMs: Int
    private var scheduledIntervalMs: Int?
    private var pollBackoff = CotypingFocusPollBackoff()
    private var capabilityFlickerGate = CotypingFocusCapabilityFlickerGate()
    private var lastCaptureUptimeNanoseconds: UInt64?
    private let snapshotExecutor: CotypingAXSnapshotExecutor
    private var timerCaptureTask: Task<Void, Never>?
    private var timerCaptureRequested = false
    private var timerCaptureGeneration: UInt64 = 0
    private var captureLifecycleGeneration: UInt64 = 0
    private var axObserver: AXObserver?
    private var observedPID: pid_t?
    private var axObserverWakeTask: Task<Void, Never>?

    nonisolated static let defaultIntervalMs = 200

    init(
        intervalMs: Int = defaultIntervalMs,
        snapshotExecutor: CotypingAXSnapshotExecutor = .shared
    ) {
        self.baseIntervalMs = intervalMs
        self.snapshotExecutor = snapshotExecutor
    }

    func start() {
        guard !isTracking else { return }
        isTracking = true
        pollBackoff.reset()
        attachAXObserverIfNeeded()
        scheduleTimer()
        requestTimerCapture()
    }

    func wakeFromActivity() {
        guard isTracking else { return }
        attachAXObserverIfNeeded()
        let wasSuspended = timer == nil
        pollBackoff.reset()
        if wasSuspended {
            scheduleTimer()
            requestTimerCapture()
        } else {
            rescheduleTimerIfNeeded()
        }
    }

    private var effectiveIntervalMs: Int {
        max(1, baseIntervalMs) * pollBackoff.captureStride
    }

    private func scheduleTimer() {
        timer?.invalidate()
        scheduledIntervalMs = effectiveIntervalMs
        let timer = Timer(timeInterval: Double(effectiveIntervalMs) / 1000.0, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.handleTimerTick() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func suspendPollingTimer() {
        timer?.invalidate()
        timer = nil
        scheduledIntervalMs = nil
    }

    private func rescheduleTimerIfNeeded() {
        guard isTracking else { return }
        if pollBackoff.shouldSuspendPolling {
            suspendPollingTimer()
            return
        }
        guard timer == nil || scheduledIntervalMs != effectiveIntervalMs else { return }
        scheduleTimer()
    }

    func stop() {
        isTracking = false
        suspendPollingTimer()
        detachAXObserver()
        axObserverWakeTask?.cancel()
        axObserverWakeTask = nil
        captureLifecycleGeneration &+= 1
        timerCaptureGeneration &+= 1
        timerCaptureTask?.cancel()
        timerCaptureTask = nil
        timerCaptureRequested = false
        lastCaptureUptimeNanoseconds = nil
        pollBackoff.reset()
        capabilityFlickerGate = CotypingFocusCapabilityFlickerGate()
        if focus != .none {
            focus = .none
            onChange?(.none)
        }
    }

    private func attachAXObserverIfNeeded() {
        guard isTracking, CotypingAXHelper.isTrusted,
              let frontmost = NSWorkspace.shared.frontmostApplication else { return }
        let pid = frontmost.processIdentifier
        guard pid > 0, pid != ProcessInfo.processInfo.processIdentifier else { return }
        guard observedPID != pid || axObserver == nil else { return }
        detachAXObserver()
        var observer: AXObserver?
        let callback: AXObserverCallback = { _, _, _, refcon in
            guard let refcon else { return }
            let tracker = Unmanaged<CotypingFocusTracker>.fromOpaque(refcon).takeUnretainedValue()
            Task { @MainActor [weak tracker] in
                tracker?.handleAXObserverNotification()
            }
        }
        guard AXObserverCreate(pid, callback, &observer) == .success, let observer else { return }
        let appElement = AXUIElementCreateApplication(pid)
        let refcon = Unmanaged.passUnretained(self).toOpaque()
        let notifications = [
            kAXFocusedUIElementChangedNotification,
            kAXSelectedTextChangedNotification,
            kAXFocusedWindowChangedNotification,
        ]
        var addedAny = false
        for notification in notifications {
            if AXObserverAddNotification(observer, appElement, notification as CFString, refcon) == .success {
                addedAny = true
            }
        }
        guard addedAny else { return }
        CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
        axObserver = observer
        observedPID = pid
    }

    private func detachAXObserver() {
        guard let observer = axObserver else {
            observedPID = nil
            return
        }
        CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), .commonModes)
        axObserver = nil
        observedPID = nil
    }

    private func handleAXObserverNotification() {
        guard isTracking else { return }
        axObserverWakeTask?.cancel()
        axObserverWakeTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(35))
            guard let self, !Task.isCancelled, self.isTracking else { return }
            self.wakeFromActivity()
        }
    }

    private func handleTimerTick() {
        requestTimerCapture()
    }

    private func requestTimerCapture() {
        guard isTracking, timer != nil else { return }
        if timerCaptureTask != nil {
            timerCaptureRequested = true
            return
        }
        timerCaptureGeneration &+= 1
        let captureGeneration = timerCaptureGeneration
        timerCaptureTask = Task { [weak self] in
            guard let self else { return }
            repeat {
                self.timerCaptureRequested = false
                let previous = self.focus
                let capture = await self.captureFocus(
                    includeSurface: false,
                    includeURL: false,
                    includeStyle: false)
                guard !Task.isCancelled,
                      self.isTracking,
                      self.timerCaptureGeneration == captureGeneration else { break }
                if capture.completed {
                    self.pollBackoff.recordCapture(didChange: capture.focus != previous)
                    self.rescheduleTimerIfNeeded()
                }
            } while self.timerCaptureRequested && self.timer != nil
            if self.timerCaptureGeneration == captureGeneration {
                self.timerCaptureTask = nil
            }
        }
    }

    @discardableResult
    func refreshNow(
        includeSurface: Bool = false,
        includeURL: Bool = false,
        includeStyle: Bool = false,
        includeLearningScope: Bool = false,
        includeVisibleContext: Bool = false
    ) async -> CotypingFocus {
        attachAXObserverIfNeeded()
        pollBackoff.reset()
        let latest = await captureFocus(
            includeSurface: includeSurface,
            includeURL: includeURL,
            includeStyle: includeStyle,
            includeLearningScope: includeLearningScope,
            includeVisibleContext: includeVisibleContext).focus
        rescheduleTimerIfNeeded()
        return latest
    }

    @discardableResult
    func refreshIfStale(
        maxAgeMilliseconds: Int,
        includeSurface: Bool = false,
        includeURL: Bool = false,
        includeStyle: Bool = false,
        includeLearningScope: Bool = false,
        includeVisibleContext: Bool = false
    ) async -> CotypingFocus {
        guard Self.shouldRefreshCapture(
            lastCaptureUptimeNanoseconds: lastCaptureUptimeNanoseconds,
            nowUptimeNanoseconds: DispatchTime.now().uptimeNanoseconds,
            maxAgeMilliseconds: maxAgeMilliseconds) else {
            return focus
        }
        return await refreshNow(
            includeSurface: includeSurface,
            includeURL: includeURL,
            includeStyle: includeStyle,
            includeLearningScope: includeLearningScope,
            includeVisibleContext: includeVisibleContext)
    }

    func refreshForValidation(
        includeSurface: Bool = false,
        includeURL: Bool = false,
        includeStyle: Bool = false,
        includeLearningScope: Bool = false,
        includeVisibleContext: Bool = false
    ) async -> CotypingFocus? {
        let capture = await captureFocus(
            includeSurface: includeSurface,
            includeURL: includeURL,
            includeStyle: includeStyle,
            includeLearningScope: includeLearningScope,
            includeVisibleContext: includeVisibleContext)
        return capture.completed ? capture.focus : nil
    }

    func probeForValidation(
        includeSurface: Bool = false,
        includeURL: Bool = false,
        includeStyle: Bool = false,
        includeLearningScope: Bool = false,
        includeVisibleContext: Bool = false
    ) async -> CotypingFocus? {
        let capture = await captureFocus(
            includeSurface: includeSurface,
            includeURL: includeURL,
            includeStyle: includeStyle,
            includeLearningScope: includeLearningScope,
            includeVisibleContext: includeVisibleContext,
            publishChange: false)
        return capture.completed ? capture.focus : nil
    }

    private func captureFocus(
        includeSurface: Bool,
        includeURL: Bool,
        includeStyle: Bool,
        includeLearningScope: Bool = false,
        includeVisibleContext: Bool = false,
        publishChange: Bool = true
    ) async -> (focus: CotypingFocus, completed: Bool) {
        var options: CotypingAXCaptureOptions = []
        if includeSurface { options.insert(.surface) }
        if includeURL { options.insert(.url) }
        if includeStyle { options.insert(.style) }
        if includeLearningScope { options.insert(.learningScope) }
        if includeVisibleContext { options.insert(.visibleContext) }
        let lifecycleGeneration = captureLifecycleGeneration
        let capture = await snapshotExecutor.capture(options: options)
        guard lifecycleGeneration == captureLifecycleGeneration,
              !capture.timedOut,
              let latestRaw = capture.focus else {
            return (focus, false)
        }
        guard publishChange else {
            return (latestRaw, true)
        }
        lastCaptureUptimeNanoseconds = DispatchTime.now().uptimeNanoseconds
        let latest: CotypingFocus
        switch capabilityFlickerGate.evaluate(latestRaw) {
        case .apply:
            latest = latestRaw
        case .suppress:
            latest = focus
        }
        if latest != focus {
            focus = latest
            onChange?(latest)
        }
        return (latest, true)
    }

    nonisolated static func millisecondsSinceCapture(
        lastCaptureUptimeNanoseconds: UInt64?,
        nowUptimeNanoseconds: UInt64
    ) -> Int? {
        guard let lastCaptureUptimeNanoseconds else { return nil }
        guard nowUptimeNanoseconds >= lastCaptureUptimeNanoseconds else { return 0 }
        return Int((nowUptimeNanoseconds - lastCaptureUptimeNanoseconds) / 1_000_000)
    }

    nonisolated static func shouldRefreshCapture(
        lastCaptureUptimeNanoseconds: UInt64?,
        nowUptimeNanoseconds: UInt64,
        maxAgeMilliseconds: Int
    ) -> Bool {
        guard let age = millisecondsSinceCapture(
            lastCaptureUptimeNanoseconds: lastCaptureUptimeNanoseconds,
            nowUptimeNanoseconds: nowUptimeNanoseconds) else {
            return true
        }
        return age > maxAgeMilliseconds
    }
}
