import LokalBotCompanionKit
import SwiftUI
import UIKit

@MainActor
final class CompanionAppDelegate: NSObject, UIApplicationDelegate {
    let environment = AppEnvironment.make()

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        BackgroundRefresh.register(using: environment)
        return true
    }
}

@main
struct LokalBotCompanionApp: App {
    @UIApplicationDelegateAdaptor(CompanionAppDelegate.self) private var appDelegate
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        let environment = appDelegate.environment
        WindowGroup {
            DemoLaunch.Frame { RootView() }
                .environment(environment.session)
                .environment(environment.navigator)
                .environment(environment.appLock)
                .environment(environment.recording)
                .environment(\.locale, .companion)
                .task { await environment.start() }
        }
        .commands { CompanionCommands() }
        .onChange(of: scenePhase) { _, phase in
            environment.scenePhaseChanged(phase)
        }

        WindowGroup("Meeting", id: MeetingWindow.id, for: String.self) { $meetingID in
            MeetingWindow(meetingID: meetingID)
                .environment(environment.session)
                .environment(environment.navigator)
                .environment(environment.appLock)
                .environment(environment.recording)
                .environment(\.locale, .companion)
        }
    }
}

@MainActor
private final class BackgroundHold {
    var task = UIBackgroundTaskIdentifier.invalid

    nonisolated func end() {
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                guard self.task != .invalid else { return }
                UIApplication.shared.endBackgroundTask(self.task)
                self.task = .invalid
            }
        }
    }
}

@MainActor
final class AppEnvironment {
    let session: CompanionSession
    let navigator = AppNavigator()
    let appLock = AppLock()
    let recording: RecordingModel
    let discovery = MacDiscovery()
    private var started = false
    private var foregroundSync: Task<Void, Never>?

    init(session: CompanionSession) {
        self.session = session
        recording = RecordingModel(session: session, capture: DemoLaunch.capture())
        session.holdWhileUploading = {
            let application = UIApplication.shared
            let hold = BackgroundHold()
            hold.task = application.beginBackgroundTask(withName: "Send recording") { hold.end() }
            return { hold.end() }
        }
        recording.onInterrupted = { RecordingPausedNotification.post() }
        recording.onResumed = { RecordingPausedNotification.clear() }
        session.discoverAddresses = { [discovery, weak session] in
            let fingerprint = session?.pairedMac.flatMap { KeyFingerprint.fingerprint(base64Key: $0.macKeyB64) }
            return await discovery.addresses(preferringFingerprint: fingerprint)
        }
        session.onQueuedAnswer = { [appLock] request, result in
            QueuedAnswerNotification.post(question: request.question, result: result, appLockOn: appLock.isEnabled)
        }
    }

    static func make() -> AppEnvironment {
        AppEnvironment(session: CompanionSession(store: StoreFactory.makeStore()))
    }

    func start() async {
        guard !started else { return }
        started = true
        await StoreFactory.prepare(session)
        await session.start()
        DemoLaunch.apply(to: self)
        await DemoLaunch.exercise(self)
        await session.syncNow()
    }

    func scenePhaseChanged(_ phase: ScenePhase) {
        appLock.scenePhaseChanged(phase)
        switch phase {
        case .active:
            recording.resume()
            foregroundSync?.cancel()
            foregroundSync = Task { [session] in
                while !Task.isCancelled {
                    await session.syncNow()
                    try? await Task.sleep(for: .seconds(180))
                }
            }
        case .background:
            foregroundSync?.cancel()
            if session.mode == .paired {
                BackgroundRefresh.schedule()
            } else {
                BackgroundRefresh.cancel()
            }
        default:
            break
        }
    }

    nonisolated func makeBackgroundRefreshCoordinator() -> BackgroundRefreshCoordinator {
        let session = session
        let discovery = discovery
        return BackgroundRefreshCoordinator(
            storeProvider: { session.backgroundStore },
            discoverAddresses: { fingerprint in
                await discovery.addresses(preferringFingerprint: fingerprint)
            },
            scheduleNext: { BackgroundRefresh.schedule() },
            cancelScheduled: { BackgroundRefresh.cancel() },
            onSynced: { report, hadPendingOps, startingRevision in
                await session.refresh(after: report, hadPendingOps: hadPendingOps, startingRevision: startingRevision)
            },
            canUploadRecordings: {
                await MainActor.run { !session.isUploading }
            },
            onRecordingsChanged: {
                await session.recordingsDidChange()
            },
            onQueuedAnswer: { request, result in
                await session.didAnswerQueuedQuestion(request, result: result)
            },
            inFlightQuestionIDs: {
                await MainActor.run { session.activeQuestionIDs }
            },
            currentRevision: { await session.revision },
            onInterrupted: {
                await session.reloadAfterNextSync()
            },
            onRevoked: {
                await MainActor.run {
                    session.notice = CompanionStoreError.revoked.errorDescription
                }
                await session.refresh()
            },
            budget: BackgroundRefresh.budget
        )
    }
}
