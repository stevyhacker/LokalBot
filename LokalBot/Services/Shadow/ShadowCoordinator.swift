import AppKit
import AVFoundation
import Combine
import Foundation

@MainActor
final class ShadowCoordinator: ObservableObject {
    struct Dependencies {
        var settings: @MainActor () -> AppSettings
        var canStart: @MainActor () -> Bool
        var capture: @MainActor ([String], [String]) async -> ShadowCapture
        var makeEngine: @MainActor (AppSettings) async throws -> TextEngine
        var tools: @MainActor () -> ShadowToolRunner?
        var transcribe: @MainActor (URL, AppSettings) async throws -> String
        var synthesizeSpeech: @MainActor (String, AppSettings) async throws -> URL
        var writeHandoffPackage: @MainActor (WindowHandoffCapture, String) throws -> WindowHandoffPackage
        var deliverHandoff: @MainActor (WindowHandoffPackage, WindowHandoffTarget) -> String?
        var openMeeting: @MainActor (UUID) -> Void
        var onError: @MainActor (String) -> Void
    }

    @Published private(set) var phase: ShadowPhase = .idle
    @Published private(set) var activeCapture: ShadowCapture?
    @Published private(set) var lastTranscript: String?
    @Published private(set) var isSpeaking = false
    @Published private(set) var isShortcutMonitoringActive = false
    @Published private(set) var handoffNotice: String?

    var audioLevelMeter: AudioLevelMeter { recorder.levelMeter }

    private let storageRoot: URL
    private let settingsStore: SettingsStore
    private let dependencies: Dependencies
    private let recorder: MicRecorder
    private let inputMonitor = DictationInputMonitor()
    private var speechPlayer: AVAudioPlayer?
    private var activeSpeechURL: URL?
    private var speechTask: Task<Void, Never>?
    private var startTask: Task<Void, Never>?
    private var captureTask: Task<ShadowCapture, Never>?
    private var processTask: Task<Void, Never>?
    private var activeAudioURL: URL?
    private var generation = 0
    private var shortcutSuspended = false
    private var overlayController: ShadowOverlayController?

    init(
        storageRoot: URL,
        settingsStore: SettingsStore,
        dependencies: Dependencies
    ) {
        self.storageRoot = storageRoot
        self.settingsStore = settingsStore
        self.dependencies = dependencies
        self.recorder = MicRecorder(
            makeInput: { [settingsStore] in
                try MicRecorder.dictationInputFactory(settingsStore.current.dictationMicrophoneID)
            },
            flapPolicy: .dictation)

        inputMonitor.triggerModeProvider = { [settingsStore] in settingsStore.current.shadowTriggerMode }
        inputMonitor.shortcutProvider = { [settingsStore] in settingsStore.current.shadowShortcut }
        inputMonitor.onStart = { [weak self] in self?.startFromShortcut() }
        inputMonitor.onStop = { [weak self] in self?.finishRecording() }
        inputMonitor.onToggle = { [weak self] in self?.toggle() }
        inputMonitor.onCancel = { [weak self] in self?.cancel() }
        inputMonitor.onEscape = { [weak self] in self?.dismiss() }
        inputMonitor.isDictationActive = { [weak self] in
            guard let self else { return false }
            return self.phase.isVisible || self.isSpeaking
        }
    }

    func attachOverlay(_ controller: ShadowOverlayController) {
        overlayController = controller
        controller.bind(to: self)
    }

    func applySettings() {
        let settings = dependencies.settings()
        guard settings.shadowEnabled, !shortcutSuspended else {
            inputMonitor.stop()
            isShortcutMonitoringActive = false
            return
        }
        isShortcutMonitoringActive = inputMonitor.start()
    }

    func setShortcutRecording(_ recording: Bool) {
        shortcutSuspended = recording
        inputMonitor.isSuspended = recording
        if !recording { applySettings() }
    }

    func remoteApprovalsDidChange() {
        guard case .thinking = phase else { return }
        let settings = dependencies.settings()
        let allowed: Bool
        switch settings.summarizerBackend {
        case .builtIn, .appleIntelligence:
            allowed = true
        case .ollama:
            allowed = URL(string: settings.ollamaBaseURL).map {
                (try? InferenceEndpointPolicy.validate($0, approvedOrigins: settings.approvedRemoteInferenceOrigins)) != nil
            } ?? false
        case .openAICompatible:
            allowed = URL(string: settings.openAIBaseURL).map {
                (try? InferenceEndpointPolicy.validate($0, approvedOrigins: settings.approvedRemoteInferenceOrigins)) != nil
            } ?? false
        case .chatGPTPlan, .claudePlan, .antigravityPlan, .geminiPlan:
            allowed = SubscriptionPlan(backend: settings.summarizerBackend)?.isApproved(in: settings) ?? false
        }
        guard !allowed else { return }
        cancel()
        phase = .failed("Remote Think approval was revoked, so Shadow Mode stopped.")
        overlayController?.sync()
    }

    func toggle() {
        if phase.isListening {
            finishRecording()
        } else if phase.isBusy {
            cancel()
        } else {
            startFromShortcut()
        }
    }

    func startFromShortcut() {
        guard dependencies.canStart() else {
            dependencies.onError("Shadow Mode is paused while another recording or dictation is active.")
            return
        }
        stopSpeech()
        cancelActiveTasks()
        handoffNotice = nil
        generation += 1
        let session = generation
        let startedAt = Date()
        let config = dependencies.settings()
        phase = .listening(startedAt: startedAt)
        overlayController?.sync()

        captureTask = Task { [dependencies] in
            await dependencies.capture(config.excludedAppList, config.excludedScreenDomainList)
        }
        startTask = Task { [weak self] in
            guard let self else { return }
            guard await MicRecorder.requestPermission() else {
                guard self.generation == session, !Task.isCancelled else { return }
                self.phase = .failed("Grant Microphone access in System Settings to use Shadow Mode.")
                self.overlayController?.sync()
                return
            }
            guard self.generation == session, !Task.isCancelled else { return }
            do {
                let url = try self.nextScratchAudioURL()
                self.activeAudioURL = url
                try self.recorder.start(writingTo: url)
            } catch {
                guard self.generation == session, !Task.isCancelled else { return }
                self.cleanupAudioFile()
                self.phase = .failed("Could not start the microphone: \(error.localizedDescription)")
                self.overlayController?.sync()
            }
        }
    }

    func finishRecording() {
        guard phase.isListening else { return }
        let session = generation
        let config = dependencies.settings()
        phase = .transcribing
        overlayController?.sync()

        let pendingStart = startTask
        let pendingCapture = captureTask
        processTask = Task { [weak self] in
            if let pendingStart { await pendingStart.value }
            guard let self, self.generation == session, !Task.isCancelled else { return }
            self.recorder.stop()
            let audioURL = self.activeAudioURL
            defer { self.cleanupAudioFile() }

            guard let audioURL, FileManager.default.fileExists(atPath: audioURL.path) else {
                self.phase = .failed("No audio was captured.")
                self.overlayController?.sync()
                return
            }

            let captured = await pendingCapture?.value ?? ShadowCapture(issue: .unreadable)
            guard self.generation == session, !Task.isCancelled else { return }
            self.activeCapture = captured
            if let issue = captured.issue {
                self.phase = .failed(issue.userMessage)
                self.overlayController?.sync()
                return
            }

            let spokenPrompt: String
            do {
                spokenPrompt = try await self.dependencies.transcribe(audioURL, config)
            } catch is CancellationError {
                return
            } catch {
                guard self.generation == session else { return }
                self.phase = .failed(error.localizedDescription)
                self.overlayController?.sync()
                return
            }
            guard self.generation == session, !Task.isCancelled else { return }
            let trimmedPrompt = spokenPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedPrompt.isEmpty else {
                self.phase = .failed("No speech detected.")
                self.overlayController?.sync()
                return
            }
            self.lastTranscript = trimmedPrompt
            self.phase = .thinking(status: "Looking at screen…")
            self.overlayController?.sync()

            do {
                let engine = try await self.dependencies.makeEngine(config)
                guard self.generation == session, !Task.isCancelled else { return }
                let response = try await ShadowSession.run(
                    spokenPrompt: trimmedPrompt,
                    capture: captured,
                    engine: engine,
                    tools: self.dependencies.tools(),
                    onStatus: { [weak self] status in
                        guard let self, self.generation == session else { return }
                        self.phase = .thinking(status: status)
                        self.overlayController?.sync()
                    })
                guard self.generation == session, !Task.isCancelled else { return }
                self.phase = .answered(response)
                self.overlayController?.sync()
                if config.shadowSpeakReplies, !response.spoken.isEmpty {
                    self.speak(response.spoken, config: config, session: session)
                }
            } catch is CancellationError {
                return
            } catch {
                guard self.generation == session else { return }
                self.phase = .failed(error.localizedDescription)
                self.overlayController?.sync()
            }
        }
    }

    func handOffProposal(_ proposal: ShadowHandoffProposal, target: WindowHandoffTarget? = nil) {
        guard let capture = activeCapture else { return }
        let chosen = target ?? proposal.suggestedTarget
        let brief = "# \(proposal.title)\n\n\(proposal.brief)"
        do {
            let package = try dependencies.writeHandoffPackage(capture.toWindowHandoffCapture(), brief)
            if let error = dependencies.deliverHandoff(package, chosen) {
                handoffNotice = error
            } else {
                dismiss()
            }
        } catch {
            handoffNotice = "Could not create handoff: \(error.localizedDescription)"
        }
    }

    func openCitation(_ citation: ShadowSourceCitation) {
        if let meetingID = citation.meetingID {
            dependencies.openMeeting(meetingID)
            dismiss()
        } else if let urlString = citation.url, let url = URL(string: urlString) {
            NSWorkspace.shared.open(url)
        }
    }

    func stopSpeech() {
        speechTask?.cancel()
        speechTask = nil
        SpeechTemporaryOutputCleanup.cleanup(activeSpeechURL) {
            speechPlayer?.stop()
            speechPlayer = nil
        }
        activeSpeechURL = nil
        isSpeaking = false
    }

    func cancel() {
        generation += 1
        stopSpeech()
        cancelActiveTasks()
        recorder.stop()
        cleanupAudioFile()
        phase = .idle
        activeCapture = nil
        handoffNotice = nil
        overlayController?.sync()
    }

    func dismiss() {
        cancel()
    }

    func stop() {
        inputMonitor.stop()
        isShortcutMonitoringActive = false
        cancel()
    }

    private func speak(_ text: String, config: AppSettings, session: Int) {
        stopSpeech()
        isSpeaking = true
        speechTask = Task { [weak self] in
            guard let self else { return }
            do {
                let audioURL = try await self.dependencies.synthesizeSpeech(text, config)
                guard self.generation == session, !Task.isCancelled else {
                    try? FileManager.default.removeItem(at: audioURL)
                    return
                }
                self.activeSpeechURL = audioURL
                let player = try AVAudioPlayer(contentsOf: audioURL)
                self.speechPlayer = player
                player.play()
                while player.isPlaying {
                    try await Task.sleep(for: .milliseconds(120))
                    if self.generation != session || Task.isCancelled { break }
                }
                if self.generation == session {
                    self.stopSpeech()
                }
            } catch {
                if self.generation == session {
                    self.stopSpeech()
                }
            }
        }
    }

    private func cancelActiveTasks() {
        startTask?.cancel()
        startTask = nil
        captureTask?.cancel()
        captureTask = nil
        processTask?.cancel()
        processTask = nil
    }

    private func nextScratchAudioURL() throws -> URL {
        let dir = storageRoot.appendingPathComponent("tmp/shadow", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("shadow-\(UUID().uuidString).wav")
    }

    private func cleanupAudioFile() {
        if let url = activeAudioURL {
            try? FileManager.default.removeItem(at: url)
            activeAudioURL = nil
        }
    }
}
