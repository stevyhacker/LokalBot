import AppKit
import Foundation
import os
import SystemConfiguration

@MainActor
final class CompanionHost: ObservableObject {
    enum Status: Equatable {
        case off
        case starting
        case listening(port: Int)
        case failed(String)
    }

    @Published private(set) var status: Status = .off
    @Published private(set) var devices: [CompanionPairedDevice] = []
    @Published private(set) var connectedDeviceIDs: Set<String> = []
    @Published private(set) var pairing: CompanionPairingOffer?
    @Published private(set) var actionError: String?

    private struct Running: Sendable {
        let server: CompanionServer
        let publisher: CompanionPublisher
        let fingerprint: String
        let sharing: CompanionSharing
    }

    struct BridgeTimeouts: Sendable {
        var promptLookup: TimeInterval = 5
        var opApply: TimeInterval = 15
        var upload: TimeInterval = 60

        static let standard = BridgeTimeouts()
    }

    private let root: URL
    private let activityDatabaseURL: URL
    private let factory: CompanionServerFactory?
    private let opApplier: CompanionOpApplier
    private let askResponder: CompanionAskResponder
    private let recordingReceiver: CompanionRecordingReceiver
    private let language: () -> AppLanguage
    private let keyLoader: @Sendable (CompanionServerFactory) throws -> CompanionStaticKey
    private let bridgeTimeouts: BridgeTimeouts
    private let serverQueue = DispatchQueue(label: "me.dotenv.LokalBot.companion-server", qos: .userInitiated)
    private let bonjour = CompanionBonjourAdvertiser()
    private var running: Running?
    private var activeEvents: EventsBridge?
    private var generation = 0
    private var tick: Timer?
    private var wakeObserver: NSObjectProtocol?
    private var reconciledDay: String?

    init(root: URL, activityDatabaseURL: URL, factory: CompanionServerFactory?,
         opApplier: CompanionOpApplier, askResponder: CompanionAskResponder,
         recordingReceiver: CompanionRecordingReceiver,
         language: @escaping () -> AppLanguage,
         keyLoader: @escaping @Sendable (CompanionServerFactory) throws -> CompanionStaticKey = {
             try CompanionKeyStore.loadOrCreate(factory: $0)
         },
         bridgeTimeouts: BridgeTimeouts = .standard) {
        self.root = root
        self.activityDatabaseURL = activityDatabaseURL
        self.factory = factory
        self.opApplier = opApplier
        self.askResponder = askResponder
        self.recordingReceiver = recordingReceiver
        self.language = language
        self.keyLoader = keyLoader
        self.bridgeTimeouts = bridgeTimeouts
    }

    var isListening: Bool {
        if case .listening = status { return true }
        return false
    }

    var databaseURL: URL {
        root.appendingPathComponent("companion", isDirectory: true).appendingPathComponent("companion.sqlite")
    }

    static func shouldCancelActiveQuestions(from old: CompanionSharing, to new: CompanionSharing) -> Bool {
        if !new.enabled { return true }
        if old.answersQuestions && !new.answersQuestions { return true }
        let oldClasses = old.dataClasses.effective
        let newClasses = new.dataClasses.effective
        let classRemoved =
            (oldClasses.meetings && !newClasses.meetings)
            || (oldClasses.transcripts && !newClasses.transcripts)
            || (oldClasses.digests && !newClasses.digests)
            || (oldClasses.timeline && !newClasses.timeline)
            || (oldClasses.windowTitles && !newClasses.windowTitles)
            || (oldClasses.people && !newClasses.people)
            || (oldClasses.projects && !newClasses.projects)
        if classRemoved { return true }
        let rank: (CompanionHistoryWindow) -> Int = { window in
            window == .all ? Int.max : window.rawValue
        }
        return rank(new.history) < rank(old.history)
    }

    func apply(_ sharing: CompanionSharing) {
        guard sharing.enabled else {
            stop()
            return
        }
        if let running {
            if running.sharing.port != sharing.port {
                stop()
                start(sharing)
                return
            }
            activeEvents?.setAcceptsQuestions(sharing.answersQuestions)
            if Self.shouldCancelActiveQuestions(from: running.sharing, to: sharing) {
                askResponder.cancelAll()
                running.server.clearAnswers()
            }
            running.publisher.update(context: context(for: sharing))
            activeEvents?.setAcceptsRecordings(sharing.acceptsRecordings)
            self.running = Running(server: running.server, publisher: running.publisher,
                                   fingerprint: running.fingerprint, sharing: sharing)
            updateBonjour()
            return
        }
        if status == .starting { stop() }
        start(sharing)
    }

    nonisolated static func discardUploads(root: URL) {
        let uploads = root.appendingPathComponent("companion", isDirectory: true)
            .appendingPathComponent("uploads", isDirectory: true)
        DispatchQueue.global(qos: .utility).async { try? FileManager.default.removeItem(at: uploads) }
    }

    func cancelActiveQuestions() {
        askResponder.cancelAll()
        running?.server.clearAnswers()
    }

    func stop() {
        generation &+= 1
        activeEvents?.invalidate()
        activeEvents = nil
        tick?.invalidate()
        tick = nil
        if let wakeObserver { NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver) }
        wakeObserver = nil
        bonjour.stop()
        askResponder.cancelAll()
        pairing = nil
        devices = []
        connectedDeviceIDs = []
        status = .off
        guard let stopping = running else { return }
        running = nil
        stopping.server.clearAnswers()
        stopping.publisher.stop()
        serverQueue.async { stopping.server.stop() }
    }

    private func start(_ sharing: CompanionSharing) {
        guard let factory else {
            status = .failed(CompanionServerError.unavailable.localizedDescription)
            return
        }
        generation &+= 1
        let attempt = generation
        status = .starting
        actionError = nil
        activeEvents?.invalidate()
        let events = EventsBridge(host: self, timeouts: bridgeTimeouts)
        events.setAcceptsQuestions(sharing.answersQuestions)
        events.setAcceptsRecordings(sharing.acceptsRecordings)
        activeEvents = events
        let configuration = (databaseURL: databaseURL, macName: Self.macName, port: sharing.port)
        let queue = serverQueue
        let keyLoader = self.keyLoader
        queue.async { [weak self] in
            let result = Result { () -> (CompanionServer, String, Int) in
                let key = try keyLoader(factory)
                let folder = configuration.databaseURL.deletingLastPathComponent()
                try FileManager.default.createDirectory(
                    at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                let server = try factory.makeServer(
                    .init(databasePath: configuration.databaseURL.path, macName: configuration.macName,
                          staticPrivateKey: key.privateKey, port: configuration.port),
                    events)
                try server.start()
                return (server, factory.keyFingerprint(key.publicKey), server.boundPort())
            }
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self, attempt == self.generation else {
                        events.invalidate()
                        if case .success(let started) = result { queue.async { started.0.stop() } }
                        return
                    }
                    switch result {
                    case .success(let (server, fingerprint, port)):
                        self.didStart(server: server, fingerprint: fingerprint, port: port, sharing: sharing)
                    case .failure(let error):
                        events.invalidate()
                        if self.activeEvents === events { self.activeEvents = nil }
                        lokalbotLog("companion host failed to start: \(error.localizedDescription)")
                        self.status = .failed(error.localizedDescription)
                    }
                }
            }
        }
    }

    private func didStart(server: CompanionServer, fingerprint: String, port: Int, sharing: CompanionSharing) {
        let publisher = CompanionPublisher(sink: server, context: context(for: sharing))
        running = Running(server: server, publisher: publisher, fingerprint: fingerprint, sharing: sharing)
        status = .listening(port: port)
        lokalbotLog("companion host listening port=\(port)")
        publisher.reconcileAll()
        reconciledDay = CompanionJSON.day(Date())
        updateBonjour()
        refreshDevices()
        tick = Timer.scheduledTimer(withTimeInterval: 15 * 60, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.periodicRefresh() }
        }
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.periodicRefresh() }
        }
    }

    private func context(for sharing: CompanionSharing) -> CompanionPublisher.Context {
        CompanionPublisher.Context(root: root, activityDatabaseURL: activityDatabaseURL,
                                   sharing: sharing, macName: Self.macName)
    }

    private func periodicRefresh() {
        guard let running else { return }
        let today = CompanionJSON.day(Date())
        if today != reconciledDay {
            reconciledDay = today
            running.publisher.reconcileAll()
        } else {
            running.publisher.refreshTodayIfActive()
        }
    }

    private func updateBonjour() {
        guard let running, case .listening(let port) = status, running.sharing.advertisesOnBonjour else {
            bonjour.stop()
            return
        }
        bonjour.start(port: port, fingerprint: running.fingerprint)
    }

    static var macName: String {
        let name = (SCDynamicStoreCopyComputerName(nil, nil) as String?)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return name?.isEmpty == false ? name! : "Mac"
    }

    func evidenceChanged(days: [Date], meetingIDs: Set<UUID>) {
        guard let publisher = running?.publisher else { return }
        if meetingIDs.isEmpty {
            publisher.daysChanged(days)
        } else {
            publisher.meetingsChanged(meetingIDs, days: days)
        }
    }

    func dayDigestChanged(_ day: Date) {
        running?.publisher.daysChanged([day])
    }

    func connectionsChanged() {
        running?.publisher.connectionsChanged()
    }

    func refreshDevices() {
        guard let server = running?.server else { return }
        serverQueue.async { [weak self] in
            let devices = (try? server.pairedDevices()) ?? []
            let connected = server.connectedDeviceIDs()
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self, self.running?.server === server else { return }
                    let paired = devices.count > self.devices.count
                    self.devices = devices.sorted { ($0.pairedAt ?? .distantPast) > ($1.pairedAt ?? .distantPast) }
                    self.connectedDeviceIDs = connected
                    if paired { self.pairing = nil }
                }
            }
        }
    }

    func beginPairing() {
        guard let server = running?.server, let factory else { return }
        actionError = nil
        serverQueue.async { [weak self] in
            let result = Result { try server.beginPairing(addresses: factory.localAddresses()) }
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self, self.running?.server === server else { return }
                    switch result {
                    case .success(let offer): self.pairing = offer
                    case .failure(let error): self.actionError = error.localizedDescription
                    }
                }
            }
        }
    }

    func cancelPairing() {
        pairing = nil
        guard let server = running?.server else { return }
        serverQueue.async { server.cancelPairing() }
    }

    func removeDevice(_ device: CompanionPairedDevice) {
        guard let server = running?.server else { return }
        actionError = nil
        serverQueue.async { [weak self] in
            let failure: Error?
            do { try server.removeDevice(id: device.id); failure = nil } catch { failure = error }
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    if let failure { self.actionError = failure.localizedDescription }
                    self.refreshDevices()
                }
            }
        }
    }

    fileprivate func applyOp(_ json: String) -> (CompanionOpApplier.Outcome, CompanionPublisher?) {
        let outcome = opApplier.apply(json, sharing: running?.sharing)
        return (outcome, outcome.result.status == .applied ? running?.publisher : nil)
    }

    fileprivate func answer(_ json: String, output: CompanionAskOutput) {
        guard running != nil else {
            output.failed("Sharing with phones and tablets is turned off on your Mac.")
            return
        }
        askResponder.answer(json, output: output)
    }

    fileprivate var acceptsRecordings: Bool { running?.sharing.acceptsRecordings == true }

    fileprivate func receiveRecording(_ json: String, fileURL: URL) async -> CompanionUploadOutcome {
        guard acceptsRecordings else {
            return .deferred("This Mac isn't accepting recordings. Turn on \"Accept recordings from my devices\" in its settings.")
        }
        return await recordingReceiver.receive(json, fileURL: fileURL)
    }

    fileprivate var promptLanguage: AppLanguage { language() }

    private final class EventsBridge: CompanionServerEvents, @unchecked Sendable {
        private struct BridgeState {
            var stopped = false
            var acceptsQuestions = false
            var acceptsRecordings = false
            var waiters: [UUID: (semaphore: DispatchSemaphore, cancel: () -> Void)] = [:]
        }

        private weak var host: CompanionHost?
        private let timeouts: BridgeTimeouts
        private let state = OSAllocatedUnfairLock(initialState: BridgeState())

        init(host: CompanionHost, timeouts: BridgeTimeouts) {
            self.host = host
            self.timeouts = timeouts
        }

        deinit {
            invalidate()
        }

        func setAcceptsQuestions(_ enabled: Bool) {
            state.withLock { $0.acceptsQuestions = enabled }
        }

        func setAcceptsRecordings(_ enabled: Bool) {
            state.withLock { $0.acceptsRecordings = enabled }
        }

        func invalidate() {
            let pending = state.withLock { current -> [(semaphore: DispatchSemaphore, cancel: () -> Void)] in
                current.stopped = true
                current.acceptsQuestions = false
                current.acceptsRecordings = false
                let waiters = Array(current.waiters.values)
                current.waiters.removeAll()
                return waiters
            }
            for waiter in pending {
                waiter.cancel()
                waiter.semaphore.signal()
            }
        }

        func approvePairing(deviceName: String, platform: String) -> Bool {
            guard let language = runOnMain(timeout: timeouts.promptLookup, work: { $0.promptLanguage }) else {
                return false
            }
            return CompanionPairingPrompt.ask(deviceName: deviceName, platform: platform, language: language)
        }

        func applyOp(_ json: String) -> CompanionOpResult {
            let applied = runOnMain(timeout: timeouts.opApply) { $0.applyOp(json) }
            guard let (outcome, publisher) = applied else {
                return CompanionOpResult(status: .deferred)
            }
            if let publisher, let meetingID = outcome.meetingID {
                publisher.republishNow(meetingID: meetingID)
            }
            return outcome.result
        }

        func acceptsQuestions() -> Bool {
            state.withLock { !$0.stopped && $0.acceptsQuestions }
        }

        func ask(_ requestJSON: String, output: CompanionAskOutput) {
            guard !state.withLock({ $0.stopped }) else {
                output.failed("Sharing with phones and tablets is turned off on your Mac.")
                return
            }
            DispatchQueue.main.async { [weak host] in
                MainActor.assumeIsolated {
                    guard let host else {
                        output.failed("Sharing with phones and tablets is turned off on your Mac.")
                        return
                    }
                    host.answer(requestJSON, output: output)
                }
            }
        }

        func devicesChanged() {
            guard !state.withLock({ $0.stopped }) else { return }
            DispatchQueue.main.async { [weak host] in
                MainActor.assumeIsolated { host?.refreshDevices() }
            }
        }

        func acceptsRecordings() -> Bool {
            state.withLock { !$0.stopped && $0.acceptsRecordings }
        }

        func receiveRecording(_ json: String, fileURL: URL) -> CompanionUploadOutcome {
            guard !Thread.isMainThread else {
                return .deferred("Sharing with phones and tablets is busy on your Mac.")
            }
            let finished = DispatchSemaphore(value: 0)
            let outcome = OSAllocatedUnfairLock<CompanionUploadOutcome?>(initialState: nil)
            let token = UUID()
            let taskBox = OSAllocatedUnfairLock<Task<Void, Never>?>(initialState: nil)
            let registered = state.withLock { current -> Bool in
                guard !current.stopped else { return false }
                current.waiters[token] = (finished, { taskBox.withLock { $0 }?.cancel() })
                return true
            }
            guard registered else {
                return .deferred("Sharing with phones and tablets is turned off on your Mac.")
            }

            let task = Task { @MainActor [weak host, weak self] in
                let result = await host?.receiveRecording(json, fileURL: fileURL)
                outcome.withLock { $0 = result }
                _ = self?.state.withLock { $0.waiters.removeValue(forKey: token) }
                finished.signal()
            }
            let alreadyInvalidated = state.withLock { current -> Bool in
                taskBox.withLock { $0 = task }
                return current.stopped
            }
            if alreadyInvalidated {
                task.cancel()
                finished.signal()
            }

            let waited = finished.wait(timeout: .now() + timeouts.upload)
            _ = state.withLock { $0.waiters.removeValue(forKey: token) }
            if waited == .timedOut {
                task.cancel()
                return .deferred("This Mac timed out while importing the recording. Try again.")
            }
            return outcome.withLock { $0 } ?? .deferred("Sharing with phones and tablets is turned off on your Mac.")
        }

        private func runOnMain<T: Sendable>(
            timeout: TimeInterval,
            work: @escaping @MainActor (CompanionHost) -> T
        ) -> T? {
            if Thread.isMainThread {
                guard !state.withLock({ $0.stopped }), let host else { return nil }
                return MainActor.assumeIsolated { work(host) }
            }
            let finished = DispatchSemaphore(value: 0)
            let result = OSAllocatedUnfairLock<T?>(initialState: nil)
            let token = UUID()
            let item = DispatchWorkItem { [weak host, weak self] in
                if let host, self?.state.withLock({ !$0.stopped }) == true {
                    let value = MainActor.assumeIsolated { work(host) }
                    result.withLock { $0 = value }
                }
                _ = self?.state.withLock { $0.waiters.removeValue(forKey: token) }
                finished.signal()
            }
            let registered = state.withLock { current -> Bool in
                guard !current.stopped else { return false }
                current.waiters[token] = (finished, { item.cancel() })
                return true
            }
            guard registered else { return nil }
            DispatchQueue.main.async(execute: item)
            let waited = finished.wait(timeout: .now() + timeout)
            _ = state.withLock { $0.waiters.removeValue(forKey: token) }
            if waited == .timedOut {
                item.cancel()
                return nil
            }
            return result.withLock { $0 }
        }
    }
}
