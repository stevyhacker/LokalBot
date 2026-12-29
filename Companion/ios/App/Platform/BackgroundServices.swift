import BackgroundTasks
import LocalAuthentication
import LokalBotCompanionKit
import Observation
import SwiftUI
import UIKit
import UserNotifications

private final class BackgroundTaskCompletion: @unchecked Sendable {
    private let task: BGAppRefreshTask
    private let lock = NSLock()
    private var completed = false

    init(task: BGAppRefreshTask) {
        self.task = task
    }

    func finish(success: Bool) {
        let shouldComplete = lock.withLock {
            guard !completed else { return false }
            completed = true
            return true
        }
        if shouldComplete {
            task.setTaskCompleted(success: success)
        }
    }
}

enum BackgroundRefresh {
    static let identifier = "me.dotenv.LokalBot.companion.refresh"
    static let budget: Duration = BackgroundRefreshCoordinator.defaultBudget
    private static let queue = DispatchQueue(label: "me.dotenv.LokalBot.companion.refresh", qos: .utility)

    static func register(using environment: AppEnvironment) {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: queue) { task in
            guard let refreshTask = task as? BGAppRefreshTask else {
                task.setTaskCompleted(success: false)
                return
            }
            handle(refreshTask, environment: environment)
        }
    }

    private static func handle(_ task: BGAppRefreshTask, environment: AppEnvironment) {
        let coordinator = environment.makeBackgroundRefreshCoordinator()
        let completion = BackgroundTaskCompletion(task: task)
        let work = Task.detached(priority: .utility) {
            await coordinator.run()
        }
        task.expirationHandler = {
            work.cancel()
            Task.detached(priority: .utility) {
                _ = await work.value
                completion.finish(success: false)
            }
        }
        Task.detached(priority: .utility) {
            let outcome = await work.value
            completion.finish(success: outcome == .completed || outcome == .skippedUnpaired)
        }
    }

    static func schedule() {
        let request = BGAppRefreshTaskRequest(identifier: identifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    static func cancel() {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: identifier)
    }
}

enum QueuedAnswerNotification {
    static func requestPermission() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
    }

    static func post(question: String, result: AskResult, appLockOn: Bool) {
        let banner = QueuedAnswerBanner(question: question, answer: result.answer, appLockOn: appLockOn)
        let content = UNMutableNotificationContent()
        content.title = banner.title
        content.subtitle = banner.subtitle
        content.body = banner.body
        content.sound = .default
        content.threadIdentifier = result.requestId
        let request = UNNotificationRequest(identifier: result.requestId, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(request)
    }
}

enum RecordingPausedNotification {
    private static let identifier = "recording-paused"

    static func post() {
        guard UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = String(localized: "Recording paused")
        content.body = String(localized: "Another app is using the microphone. Open LokalBot to carry on. What's recorded so far is saved.")
        content.sound = .default
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: identifier, content: content, trigger: nil))
    }

    static func clear() {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [identifier])
    }
}

@MainActor @Observable
final class AppLock {
    private static let enabledKey = "companion.appLock"

    private var policy: AppLockPolicy {
        didSet {
            if policy.isEnabled != oldValue.isEnabled {
                UserDefaults.standard.set(policy.isEnabled, forKey: Self.enabledKey)
            }
            covers.refresh()
        }
    }

    var isEnabled: Bool {
        get { policy.isEnabled }
        set {
            policy.applyEnableChange(enabled: newValue, authenticated: true)
        }
    }
    var isLocked: Bool { policy.isLocked }
    var isObscured: Bool { policy.isObscured }
    private var authenticating = false
    @ObservationIgnored private let covers = LockCoverWindows()

    init() {
        policy = AppLockPolicy(isEnabled: UserDefaults.standard.bool(forKey: Self.enabledKey))
        covers.attach(to: self)
    }

    var biometryName: String {
        let context = LAContext()
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        switch context.biometryType {
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        case .opticID: return "Optic ID"
        default: return String(localized: "Passcode")
        }
    }

    var canLock: Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
    }

    func scenePhaseChanged(_ phase: ScenePhase) {
        let mapped: AppLockPolicy.Phase
        switch phase {
        case .background: mapped = .background
        case .inactive: mapped = .inactive
        case .active: mapped = .active
        @unknown default: return
        }
        if policy.transition(to: mapped) {
            Task { await unlock() }
        }
    }

    func unlock() async {
        guard isLocked, !authenticating else { return }
        authenticating = true
        defer { authenticating = false }
        let context = LAContext()
        let reason = String(localized: "Unlock your LokalBot library")
        let ok = (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) == true
        policy.finishUnlock(succeeded: ok)
    }

    func setEnabled(_ enabled: Bool) async {
        let context = LAContext()
        let reason = enabled ? String(localized: "Turn on App Lock") : String(localized: "Turn off App Lock")
        let ok = (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) == true
        policy.applyEnableChange(enabled: enabled, authenticated: ok)
    }
}
