import AppKit
import AVFoundation
import Combine
import Foundation
import NaturalLanguage

enum ShadowSpeechChunker {
    static let minimumMergedFragmentCharacters = 12
    static let maximumChunkCharacters = 260

    static func sentences(from text: String) -> [String] {
        let plain = SpeechTextSanitizer.plainText(fromMarkdown: text)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !plain.isEmpty else { return [] }

        let tokenizer = NLTokenizer(unit: .sentence)
        tokenizer.string = plain
        var raw: [String] = []
        tokenizer.enumerateTokens(in: plain.startIndex..<plain.endIndex) { range, _ in
            let piece = plain[range].trimmingCharacters(in: .whitespacesAndNewlines)
            if !piece.isEmpty { raw.append(piece) }
            return true
        }
        if raw.isEmpty { raw = [plain] }

        var splitLong: [String] = []
        for sentence in raw {
            splitLong.append(contentsOf: splitIfLong(sentence))
        }

        var merged: [String] = []
        for piece in splitLong {
            if let last = merged.last,
               last.count < minimumMergedFragmentCharacters,
               last.count + 1 + piece.count <= maximumChunkCharacters {
                merged[merged.count - 1] = "\(last) \(piece)"
            } else {
                merged.append(piece)
            }
        }
        if merged.count > 1,
           let last = merged.last,
           last.count < minimumMergedFragmentCharacters,
           merged[merged.count - 2].count + 1 + last.count <= maximumChunkCharacters {
            merged.removeLast()
            merged[merged.count - 1] = "\(merged[merged.count - 1]) \(last)"
        }
        return merged
    }

    private static func splitIfLong(_ text: String) -> [String] {
        guard text.count > maximumChunkCharacters else { return [text] }
        var remaining = text[...]
        var chunks: [String] = []
        while remaining.count > maximumChunkCharacters {
            let limitIndex = remaining.index(remaining.startIndex, offsetBy: maximumChunkCharacters)
            let window = remaining[..<limitIndex]
            let splitIndex = window.lastIndex(where: { $0 == ";" || $0 == "," || $0 == ":" })
                .map { remaining.index(after: $0) }
                ?? window.lastIndex(where: \.isWhitespace)
                ?? limitIndex
            let head = remaining[..<splitIndex].trimmingCharacters(in: .whitespacesAndNewlines)
            if !head.isEmpty { chunks.append(head) }
            remaining = remaining[splitIndex...].drop(while: \.isWhitespace)
        }
        let tail = remaining.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tail.isEmpty { chunks.append(tail) }
        return chunks
    }
}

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
        var playSpeechFile: (@MainActor (URL) async throws -> Void)?
        var requestMicPermission: @MainActor () async -> Bool = { await MicRecorder.requestPermission() }
        var makeMicInput: (() throws -> MicrophoneInput)?
        var writeHandoffPackage: @MainActor (WindowHandoffCapture, String) throws -> WindowHandoffPackage
        var deliverHandoff: @MainActor (WindowHandoffPackage, WindowHandoffTarget) -> String?
        var openMeeting: @MainActor (UUID) -> Void
        var onError: @MainActor (String) -> Void
        var localAllowed: @MainActor () -> Bool = { true }
        var localOpenNotes: @MainActor (UUID) -> Void = { _ in }
        var localModel: @MainActor (ShadowLiveModel) -> ShadowLiveModel? = { _ in nil }
        var localScreen: ShadowLiveSession.Answer = { _, _, _, _ in throw ShadowControlError.restricted }
        var localDraft: ShadowLocalSession.Draft = { _, _, _ in throw ShadowControlError.restricted }
        var localRevision: ShadowLocalSession.Revision = { _, _, _, _ in throw ShadowControlError.restricted }
    }

    @Published private(set) var phase: ShadowPhase = .idle
    @Published private(set) var activeCapture: ShadowCapture?
    @Published private(set) var lastTranscript: String?
    @Published private(set) var conversationTurns: [ShadowTurn] = []
    @Published private(set) var isSpeaking = false
    @Published private(set) var isShortcutMonitoringActive = false
    @Published private(set) var handoffNotice: String?
    @Published private(set) var hasMicrophoneAudio = false
    @Published private(set) var captureStatus = ""

    var hasConversationHistory: Bool { !conversationTurns.isEmpty }
    var shortcutDisplayLabel: String { dependencies.settings().shadowShortcut.displayLabel }
    var audioLevelMeter: AudioLevelMeter { recorder.levelMeter }

    private var local: ShadowLocalSession?
    var isBusy: Bool { phase.isBusy || local?.active == true }
    var blocksDictation: Bool { phase.isListening || local?.active == true }

    private let storageRoot: URL
    private let settingsStore: SettingsStore
    private let dependencies: Dependencies
    private let recorder: MicRecorder
    private let inputMonitor = DictationInputMonitor()
    private var speechPlayer: AVAudioPlayer?
    private var activeSpeechURL: URL?
    private var prefetchedSpeechTask: Task<URL, Error>?
    private var speechTask: Task<Void, Never>?
    private var startTask: Task<Void, Never>?
    private var startTaskGeneration: Int?
    private var captureTask: Task<ShadowCapture, Never>?
    private var processTask: Task<Void, Never>?
    private var listeningMonitorTask: Task<Void, Never>?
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
        let makeInput = dependencies.makeMicInput ?? { [settingsStore] in
            try MicRecorder.dictationInputFactory(settingsStore.current.dictationMicrophoneID)
        }
        self.recorder = MicRecorder(
            makeInput: makeInput,
            flapPolicy: .dictation)

        inputMonitor.triggerModeProvider = { [settingsStore] in
            let settings = settingsStore.current
            return settings.shadowLocalEnabled ? .pushToTalk : settings.shadowTriggerMode
        }
        inputMonitor.shortcutProvider = { [settingsStore] in settingsStore.current.shadowShortcut }
        inputMonitor.onStart = { [weak self] in self?.startFromShortcut() }
        inputMonitor.onStop = { [weak self] in self?.finishRecording() }
        inputMonitor.onToggle = { [weak self] in self?.toggle() }
        inputMonitor.onCancel = { [weak self] in self?.cancel() }
        inputMonitor.onEscape = { [weak self] in self?.dismiss() }
        inputMonitor.isDictationActive = { [weak self] in
            self?.phase.isListening == true || self?.local?.listening == true
        }
        inputMonitor.isEscapeActive = { [weak self] in
            guard let self else { return false }
            return self.phase.isVisible || self.isSpeaking || self.local?.visible == true
        }
    }

    func attachOverlay(_ controller: ShadowOverlayController) {
        overlayController = controller
        controller.bind(to: self)
    }

    func applySettings() {
        let settings = dependencies.settings()
        local?.cancel()
        if settings.shadowLocalEnabled && (phase.isVisible || isSpeaking) { cancel() }
        if !settings.shadowEnabled {
            inputMonitor.stop()
            isShortcutMonitoringActive = false
            if phase.isVisible || isSpeaking {
                cancel()
            }
            return
        }
        guard !shortcutSuspended else {
            inputMonitor.stop(releasingHeldShortcut: true)
            isShortcutMonitoringActive = false
            return
        }
        isShortcutMonitoringActive = inputMonitor.start()
        if !isShortcutMonitoringActive {
            lokalbotLog("shadow shortcut monitor unavailable; Input Monitoring access may be missing")
        }
    }

    func setShortcutRecording(_ recording: Bool) {
        if recording { local?.cancel() }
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

    func cancelLocal() {
        local?.cancel()
    }

    func toggle() {
        if dependencies.settings().shadowLocalEnabled {
            startFromShortcut()
            local?.release()
            return
        }
        if phase.isListening {
            finishRecording()
        } else if phase.isBusy {
            cancel()
        } else {
            startFromShortcut()
        }
    }

    func startFromShortcut() {
        let settings = dependencies.settings()
        if settings.shadowLocalEnabled {
            guard !shortcutSuspended, settings.shadowEnabled else { return }
            if local == nil {
                let canStart = dependencies.canStart
                let allowed = dependencies.localAllowed
                let input = dependencies.makeMicInput ?? { [settingsStore] in
                    try MicRecorder.dictationInputFactory(settingsStore.current.dictationMicrophoneID)
                }
                local = ShadowLocalSession(
                    requestMic: dependencies.requestMicPermission, makeInput: input, makeDraft: dependencies.localDraft,
                    revise: dependencies.localRevision, openMeeting: dependencies.localOpenNotes,
                    answer: dependencies.localScreen,
                    allowed: { canStart() && allowed() })
            }
            local?.press(settings: settings, selectModel: dependencies.localModel)
            return
        }
        guard dependencies.canStart() else {
            let message = "Shadow Mode is paused while another recording or dictation is active."
            dependencies.onError(message)
            if !phase.isVisible {
                phase = .failed(message)
                overlayController?.sync()
            }
            return
        }
        let keepConversation: Bool
        if case .answered = phase {
            keepConversation = true
        } else {
            keepConversation = false
        }
        let previousStart = startTask
        stopSpeech()
        stopListeningMonitor()
        cancelActiveTasks()
        recorder.onFirstAudio = nil
        recorder.stop()
        cleanupAudioFile()
        if !keepConversation {
            conversationTurns = []
        }
        handoffNotice = nil
        hasMicrophoneAudio = false
        captureStatus = ""
        generation += 1
        let session = generation
        startTaskGeneration = session
        let startedAt = Date()
        let config = dependencies.settings()
        phase = .listening(startedAt: startedAt)
        overlayController?.sync()

        captureTask = Task { [dependencies] in
            await dependencies.capture(config.excludedAppList, config.excludedScreenDomainList)
        }
        startTask = Task { [weak self] in
            if let previousStart { await previousStart.value }
            guard let self else { return }
            defer {
                if self.startTaskGeneration == session {
                    self.startTask = nil
                    self.startTaskGeneration = nil
                }
            }
            guard self.generation == session, !Task.isCancelled else { return }
            guard await self.dependencies.requestMicPermission() else {
                guard self.generation == session, !Task.isCancelled else { return }
                self.stopListeningMonitor()
                lokalbotLog("shadow start FAILED: microphone permission denied")
                self.phase = .failed("Grant Microphone access in System Settings to use Shadow Mode.")
                self.overlayController?.sync()
                return
            }
            guard self.generation == session, !Task.isCancelled else { return }
            var candidateAudioURL: URL?
            do {
                let url = try self.nextScratchAudioURL()
                candidateAudioURL = url
                self.recorder.onFirstAudio = { [weak self] in
                    self?.microphoneDidDeliverFirstAudio(generation: session, startedAt: startedAt)
                }
                try await self.startRecorder(writingTo: url)
                try Task.checkCancellation()
                guard self.generation == session else { throw CancellationError() }
                self.activeAudioURL = url
                candidateAudioURL = nil
                if self.phase.isListening {
                    self.startListeningMonitor(startedAt: startedAt, session: session)
                }
                lokalbotLog("shadow recording started")
            } catch where error is CancellationError || self.generation != session {
                self.recorder.onFirstAudio = nil
                self.recorder.stop()
                if let candidateAudioURL {
                    try? FileManager.default.removeItem(at: candidateAudioURL)
                }
            } catch {
                self.recorder.onFirstAudio = nil
                self.recorder.stop()
                if let candidateAudioURL {
                    try? FileManager.default.removeItem(at: candidateAudioURL)
                }
                guard self.generation == session, !Task.isCancelled else { return }
                self.stopListeningMonitor()
                lokalbotLog("shadow start FAILED: \(error.localizedDescription)")
                self.phase = .failed("Could not start the microphone: \(error.localizedDescription)")
                self.overlayController?.sync()
            }
        }
    }

    func finishRecording() {
        if dependencies.settings().shadowLocalEnabled {
            local?.release()
            return
        }
        guard phase.isListening else { return }
        let session = generation
        let config = dependencies.settings()
        stopListeningMonitor()
        phase = .transcribing
        overlayController?.sync()

        let pendingStart = startTask
        let pendingCapture = captureTask
        processTask = Task { [weak self] in
            if let pendingStart { await pendingStart.value }
            guard let self, self.generation == session, !Task.isCancelled else { return }
            guard case .transcribing = self.phase else { return }
            self.stopListeningMonitor()
            let captureDuration = self.recorder.captureHealth().duration
            self.recorder.onFirstAudio = nil
            self.recorder.stop()
            let audioURL = self.activeAudioURL
            self.activeAudioURL = nil
            defer {
                if let audioURL { try? FileManager.default.removeItem(at: audioURL) }
            }
            lokalbotLog(
                "shadow recording stopped duration="
                    + String(format: "%.2f", captureDuration))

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
            await self.runTurn(spokenPrompt: spokenPrompt, capture: captured, config: config, session: session)
        }
    }

    func submitPrompt(_ spokenPrompt: String, capture: ShadowCapture? = nil) async {
        let keepConversation: Bool
        if case .answered = phase {
            keepConversation = true
        } else {
            keepConversation = false
        }
        stopSpeech()
        stopListeningMonitor()
        cancelActiveTasks()
        recorder.onFirstAudio = nil
        recorder.stop()
        cleanupAudioFile()
        if !keepConversation {
            conversationTurns = []
        }
        handoffNotice = nil
        hasMicrophoneAudio = false
        captureStatus = ""
        generation += 1
        let session = generation
        let config = dependencies.settings()
        let captured: ShadowCapture
        if let capture {
            captured = capture
        } else {
            captured = await dependencies.capture(config.excludedAppList, config.excludedScreenDomainList)
        }
        guard generation == session, !Task.isCancelled else { return }
        activeCapture = captured
        if let issue = captured.issue {
            phase = .failed(issue.userMessage)
            overlayController?.sync()
            return
        }
        await runTurn(spokenPrompt: spokenPrompt, capture: captured, config: config, session: session)
    }

    private func runTurn(
        spokenPrompt: String,
        capture: ShadowCapture,
        config: AppSettings,
        session: Int
    ) async {
        let trimmedPrompt = spokenPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedPrompt.isEmpty else {
            phase = .failed("No speech detected.")
            overlayController?.sync()
            return
        }
        lastTranscript = trimmedPrompt
        phase = .thinking(status: "Looking at screen…")
        overlayController?.sync()

        do {
            let engine = try await dependencies.makeEngine(config)
            guard generation == session, !Task.isCancelled else { return }
            let history = conversationTurns
            let response = try await ShadowSession.run(
                spokenPrompt: trimmedPrompt,
                capture: capture,
                engine: engine,
                tools: dependencies.tools(),
                history: history,
                onStatus: { [weak self] status in
                    guard let self, self.generation == session else { return }
                    self.phase = .thinking(status: status)
                    self.overlayController?.sync()
                })
            guard generation == session, !Task.isCancelled else { return }
            let turn = ShadowTurn(
                prompt: trimmedPrompt,
                spoken: response.spoken,
                display: response.display,
                appName: capture.source?.appName,
                windowTitle: capture.windowTitle)
            conversationTurns = Array((conversationTurns + [turn]).suffix(ShadowSession.maximumHistoryTurns))
            phase = .answered(response)
            overlayController?.sync()
            if config.shadowSpeakReplies, !response.spoken.isEmpty {
                speak(response.spoken, config: config, session: session)
            }
        } catch is CancellationError {
            return
        } catch {
            guard generation == session else { return }
            phase = .failed(error.localizedDescription)
            overlayController?.sync()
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
        if let pending = prefetchedSpeechTask {
            prefetchedSpeechTask = nil
            pending.cancel()
            Task {
                if let orphanedURL = try? await pending.value {
                    SpeechTemporaryOutputCleanup.cleanup(orphanedURL) {}
                }
            }
        }
        SpeechTemporaryOutputCleanup.cleanup(activeSpeechURL) {
            speechPlayer?.stop()
            speechPlayer = nil
        }
        activeSpeechURL = nil
        isSpeaking = false
    }

    func resetConversation() {
        cancel()
    }

    func cancel() {
        local?.cancel()
        generation += 1
        stopSpeech()
        stopListeningMonitor()
        cancelActiveTasks()
        recorder.onFirstAudio = nil
        recorder.stop()
        cleanupAudioFile()
        phase = .idle
        activeCapture = nil
        conversationTurns = []
        handoffNotice = nil
        hasMicrophoneAudio = false
        captureStatus = ""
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
        let chunks = ShadowSpeechChunker.sentences(from: text)
        guard !chunks.isEmpty else { return }
        isSpeaking = true
        let synthesize = dependencies.synthesizeSpeech
        let customPlay = dependencies.playSpeechFile
        speechTask = Task { [weak self] in
            guard let self else { return }
            defer {
                if self.generation == session {
                    self.finishSpeechCleanup()
                }
            }
            var pendingTask: Task<URL, Error>? = Task {
                try await synthesize(chunks[0], config)
            }
            self.prefetchedSpeechTask = pendingTask

            for index in chunks.indices {
                guard self.generation == session, !Task.isCancelled, let currentTask = pendingTask else {
                    pendingTask?.cancel()
                    break
                }
                let audioURL: URL
                do {
                    audioURL = try await currentTask.value
                } catch {
                    pendingTask = nil
                    break
                }
                guard self.generation == session, !Task.isCancelled else {
                    SpeechTemporaryOutputCleanup.cleanup(audioURL) {}
                    pendingTask = nil
                    break
                }
                self.activeSpeechURL = audioURL

                if index + 1 < chunks.count {
                    let nextSentence = chunks[index + 1]
                    let prefetch = Task {
                        try await synthesize(nextSentence, config)
                    }
                    pendingTask = prefetch
                    self.prefetchedSpeechTask = prefetch
                } else {
                    pendingTask = nil
                    self.prefetchedSpeechTask = nil
                }

                do {
                    if let customPlay {
                        try await customPlay(audioURL)
                    } else {
                        try await self.playAudioFile(audioURL, session: session)
                    }
                } catch {
                    SpeechTemporaryOutputCleanup.cleanup(audioURL) {
                        self.speechPlayer?.stop()
                        self.speechPlayer = nil
                    }
                    self.activeSpeechURL = nil
                    break
                }

                SpeechTemporaryOutputCleanup.cleanup(audioURL) {
                    self.speechPlayer?.stop()
                    self.speechPlayer = nil
                }
                self.activeSpeechURL = nil
            }

            if let remaining = pendingTask {
                remaining.cancel()
                if let orphanedURL = try? await remaining.value {
                    SpeechTemporaryOutputCleanup.cleanup(orphanedURL) {}
                }
            }
        }
    }

    private func playAudioFile(_ audioURL: URL, session: Int) async throws {
        let player = try AVAudioPlayer(contentsOf: audioURL)
        speechPlayer = player
        player.play()
        while player.isPlaying {
            try await Task.sleep(for: .milliseconds(60))
            if generation != session || Task.isCancelled {
                player.stop()
                throw CancellationError()
            }
        }
    }

    private func finishSpeechCleanup() {
        speechTask = nil
        prefetchedSpeechTask = nil
        SpeechTemporaryOutputCleanup.cleanup(activeSpeechURL) {
            speechPlayer?.stop()
            speechPlayer = nil
        }
        activeSpeechURL = nil
        isSpeaking = false
    }

    private func cancelActiveTasks() {
        startTask?.cancel()
        captureTask?.cancel()
        captureTask = nil
        processTask?.cancel()
        processTask = nil
    }

    private func startRecorder(writingTo audioURL: URL) async throws {
        recorder.stop()
        try? FileManager.default.removeItem(at: audioURL)
        do {
            try recorder.start(writingTo: audioURL)
        } catch {
            lokalbotLog("shadow recorder start retrying after: \(error.localizedDescription)")
            recorder.stop()
            try? FileManager.default.removeItem(at: audioURL)
            try await Task.sleep(for: .milliseconds(150))
            try Task.checkCancellation()
            try recorder.start(writingTo: audioURL)
        }
    }

    private func startListeningMonitor(startedAt: Date, session: Int) {
        stopListeningMonitor()
        listeningMonitorTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                guard !Task.isCancelled, let self, self.generation == session, self.phase.isListening else { return }
                self.refreshCaptureHealth(startedAt: startedAt)
            }
        }
    }

    private func stopListeningMonitor() {
        listeningMonitorTask?.cancel()
        listeningMonitorTask = nil
        captureStatus = ""
        hasMicrophoneAudio = false
    }

    private func refreshCaptureHealth(startedAt: Date) {
        guard phase.isListening else { return }
        let health = recorder.captureHealth()
        let current = Date()
        let previousStatus = captureStatus
        defer {
            if captureStatus != previousStatus, phase.isListening {
                overlayController?.sync()
            }
        }
        switch health.recoveryState {
        case .healthy:
            if health.isEngineRunning,
               current.timeIntervalSince(health.lastAudioWriteAt ?? startedAt) < 6 {
                captureStatus = DictationCoordinator.idleMicrophoneStatus(
                    lastAudioWriteAt: health.lastAudioWriteAt,
                    startedAt: startedAt,
                    now: current)
            } else {
                captureStatus = "Reconnecting microphone"
                recorder.recoverCapture(
                    reason: health.isEngineRunning
                        ? "No audio arrived from the microphone."
                        : "The microphone stopped.")
            }
        case .recovering(let attempt):
            captureStatus = attempt == 0
                ? "Reconnecting microphone"
                : "Reconnecting microphone (\(attempt)/\(MicRecorder.maximumReconfigurationAttempts))"
        case .degraded(let errorDescription):
            stopListeningMonitor()
            lokalbotLog("shadow microphone recovery FAILED: \(errorDescription)")
            if DictationCoordinator.shouldTranscribeAfterMicrophoneFailure(capturedDuration: health.duration) {
                finishRecording()
            } else {
                recorder.onFirstAudio = nil
                recorder.stop()
                cleanupAudioFile()
                phase = .failed("Could not start the microphone: \(errorDescription)")
                overlayController?.sync()
            }
        }
    }

    private func microphoneDidDeliverFirstAudio(generation session: Int, startedAt: Date) {
        guard generation == session, phase.isListening, !hasMicrophoneAudio else { return }
        hasMicrophoneAudio = true
        captureStatus = ""
        overlayController?.sync()
        let sincePress = Int(Date().timeIntervalSince(startedAt) * 1_000)
        lokalbotLog("shadow microphone delivered first audio press_to_audio=\(sincePress)ms")
    }

    func nextScratchAudioURL() throws -> URL {
        let dir = storageRoot.appendingPathComponent("tmp/shadow", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("shadow-\(UUID().uuidString).caf")
    }

    private func cleanupAudioFile() {
        if let url = activeAudioURL {
            try? FileManager.default.removeItem(at: url)
            activeAudioURL = nil
        }
    }
}
