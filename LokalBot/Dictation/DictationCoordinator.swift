import AppKit
import AVFoundation
import Combine
import CoreGraphics
import Foundation

@MainActor
final class DictationCoordinator: ObservableObject {
    enum State: Equatable {
        case idle
        case recording(startedAt: Date)
        case transcribing(startedAt: Date)
        case composing(startedAt: Date)

        var isRecording: Bool {
            if case .recording = self { true } else { false }
        }

        var isWorking: Bool {
            switch self {
            case .idle: false
            case .recording, .transcribing, .composing: true
            }
        }

        var label: String {
            switch self {
            case .idle: "Ready"
            case .recording: "Recording"
            case .transcribing: "Transcribing"
            case .composing: "Composing"
            }
        }
    }

    @Published private(set) var state: State = .idle
    @Published private(set) var isStarting = false
    @Published private(set) var now = Date()
    @Published private(set) var isShortcutMonitoringActive = false
    @Published private(set) var lastTranscript: String?
    @Published private(set) var lastComposedText: String?
    @Published private(set) var lastEngine: String?
    @Published private(set) var lastContextUse: DictationContextUse?
    @Published private(set) var history = DictationHistory()
    @Published private(set) var deliveryNotice: DictationDeliveryNotice?
    private var insertionCheckTask: Task<Void, Never>?
    private var noticeDismissTask: Task<Void, Never>?
    @Published private(set) var problemNotice: DictationProblemNotice?
    private var problemDismissTask: Task<Void, Never>?
    @Published private(set) var liveTranscript = DictationLiveTranscript()
    @Published private(set) var livePreviewStatus = ""
    @Published private(set) var isLivePreviewWorking = false
    @Published private(set) var isLivePreviewEnabled = false
    @Published private(set) var captureStatus = ""
    @Published private(set) var isReceivingAudio = false
    @Published private(set) var hasMicrophoneAudio = false
    var audioLevelMeter: AudioLevelMeter { recorder.levelMeter }
    @Published private(set) var modelPreparationStatus: String?
    @Published private(set) var modelPreparationProgress: Double?
    @Published private(set) var modelPreparationError: String?
    private var modelPreparationOutlastedGrace = false
    private var modelPreparationGraceTask: Task<Void, Never>?
    private static let modelPreparationGracePeriod: Duration = .milliseconds(600)

    private let storageRoot: URL
    private let historyStore: DictationHistoryStore
    private let settingsProvider: () -> AppSettings
    private let makeTextEngine: (AppSettings) async throws -> TextEngine
    private let screenContextProvider:
        (DictationScreenTarget, DictationScreenCapturePolicy) async -> DictationScreenContext?
    private let memoryContextProvider: (CotypingField, AppSettings) async -> CotypingMemoryContextProvider.Snapshot
    private let canStart: () -> Bool
    private let onBusy: () -> Void
    private let onError: (String) -> Void
    private let onMicPermissionDenied: () -> Void
    private let onDictatedForLearning: (_ spokenText: String, _ appName: String) -> Void
    private var learningReadTask: Task<Void, Never>?
    private let focusSnapshotExecutor: DictationFocusSnapshotExecutor
    private let services: DictationCaptureServices
    private let recorder: MicRecorder
    private let inputMonitor = DictationInputMonitor()
    private let overlay: DictationOverlayController
    private let settingsStore: SettingsStore
    private lazy var inserter = services.makeInserter()
    private var tick: AnyCancellable?
    private var prewarmTask: Task<Void, Never>?
    private var startTask: Task<Void, Never>?
    private var startTaskGeneration: Int?
    private var livePreviewTask: Task<Void, Never>?
    private var asrHandoffTask: Task<Void, Never>?
    private var livePreviewTaskID = 0
    private var transcribeTask: Task<Void, Never>?
    private var screenContextTask: Task<DictationScreenContext?, Never>?
    private var mediaCleanupTask: Task<Void, Never>?
    private var mediaCleanupGeneration = 0
    private var resumingBundleIDs: Set<String> = []
    private struct PendingTranscriptionRetry {
        var audioURL: URL
        var startedAt: Date
        var source: String
        var generation: Int
    }
    private var pendingTranscriptionRetry: PendingTranscriptionRetry?
    private var pendingAudioHandoff: DictationAudioHandoff?
    private var activeAudioURL: URL?
    private var pausedMediaSession: MediaPlaybackController.PauseSession?
    private var deliveryTarget: DictationDeliveryTarget?
    private var deliveryTargetIssue: DictationDeliveryCheck?
    private var deliveryTargetRetryTask: Task<Void, Never>?
    private var contextTarget: DictationScreenTarget?
    private var pendingFinishSource: String?
    private var generation = 0
    private var shortcutStartedGeneration: Int?
    private var startPressedAt: Date?

    init(
        storageRoot: URL,
        settingsStore: SettingsStore,
        settingsProvider: @escaping () -> AppSettings,
        makeTextEngine: @escaping (AppSettings) async throws -> TextEngine,
        canStart: @escaping () -> Bool,
        onBusy: @escaping () -> Void,
        onError: @escaping (String) -> Void,
        onMicPermissionDenied: @escaping () -> Void = {},
        onDictatedForLearning: @escaping (_ spokenText: String, _ appName: String) -> Void = { _, _ in },
        focusSnapshotExecutor: DictationFocusSnapshotExecutor = .shared,
        memoryContextProvider: @escaping (CotypingField, AppSettings) async -> CotypingMemoryContextProvider.Snapshot = { _, _ in .empty },
        screenContextProvider: @escaping (
            DictationScreenTarget,
            DictationScreenCapturePolicy
        ) async -> DictationScreenContext? = { target, policy in
            await DictationScreenContextCapture.shared.capture(
                target: target, policy: policy)
        },
        historyStore: DictationHistoryStore? = nil,
        services: DictationCaptureServices = .live
    ) {
        self.services = services
        self.storageRoot = storageRoot
        self.historyStore = historyStore ?? DictationHistoryStore(root: storageRoot)
        self.settingsStore = settingsStore
        self.recorder = MicRecorder(
            makeInput: { [settingsStore] in
                try MicRecorder.dictationInputFactory(settingsStore.current.dictationMicrophoneID)
            },
            flapPolicy: .dictation)
        self.overlay = DictationOverlayController(settingsStore: settingsStore)
        self.settingsProvider = settingsProvider
        self.makeTextEngine = makeTextEngine
        self.screenContextProvider = screenContextProvider
        self.memoryContextProvider = memoryContextProvider
        self.canStart = canStart
        self.onBusy = onBusy
        self.onError = onError
        self.onMicPermissionDenied = onMicPermissionDenied
        self.onDictatedForLearning = onDictatedForLearning
        self.focusSnapshotExecutor = focusSnapshotExecutor
        inputMonitor.triggerModeProvider = { [weak self] in
            self?.settingsProvider().dictationTriggerMode ?? .pushToTalk
        }
        inputMonitor.shortcutProvider = { [settingsStore] in settingsStore.current.dictationShortcut }
        inputMonitor.onStart = { [weak self] in self?.startFromShortcut() }
        inputMonitor.onStop = { [weak self] in self?.finishRecordingAndTranscribe(source: "shortcut") }
        inputMonitor.onToggle = { [weak self] in self?.toggle(source: "shortcut") }
        inputMonitor.onCancel = { [weak self] in self?.cancelShortcutStart() }
        inputMonitor.onEscape = { [weak self] in
            lokalbotLog("dictation cancelled with Esc")
            self?.cancel()
        }
        inputMonitor.isDictationActive = { [weak self] in
            guard let self else { return false }
            return self.isStarting || self.state.isRecording
        }
        Self.sweepOrphanedPreviewFiles(storageRoot: storageRoot)
        if !settingsStore.current.dictationRetainAudio {
            Self.sweepOrphanedDictationFiles(storageRoot: storageRoot)
        }
        history = self.historyStore.load()
    }

    var elapsed: TimeInterval {
        switch state {
        case .idle: return 0
        case .recording(let startedAt),
             .transcribing(let startedAt),
             .composing(let startedAt):
            return max(0, now.timeIntervalSince(startedAt))
        }
    }

    var timerLabel: String {
        let total = Int(elapsed)
        return String(format: "%02d:%02d", total / 60, total % 60)
    }

    var menuBarLabel: String {
        switch state {
        case .idle: return ""
        case .recording: return timerLabel
        case .transcribing, .composing: return "..."
        }
    }

    var shouldShowLiveTranscriptPanel: Bool {
        if isStarting, !state.isWorking, let activeConfig {
            return activeConfig.dictationShowOverlay && activeConfig.dictationLivePreview
        }
        return isLivePreviewEnabled && state.isWorking
    }

    var shouldShowModelPreparation: Bool {
        Self.shouldShowModelPreparation(
            state: state,
            hasStatus: modelPreparationStatus != nil && modelPreparationOutlastedGrace,
            hasProgress: modelPreparationProgress != nil,
            hasError: modelPreparationError != nil)
    }

    static func shouldShowModelPreparation(
        state: State, hasStatus: Bool, hasProgress: Bool, hasError: Bool
    ) -> Bool {
        switch state {
        case .transcribing:
            return hasStatus || hasError
        case .recording:
            return hasProgress || hasError
        case .idle, .composing:
            return false
        }
    }

    var modelPreparationPresentation: ModelPreparationPresentation {
        if let modelPreparationError {
            return .init(
                state: .failed,
                title: "Dictation model needs attention",
                status: modelPreparationError,
                actionTitle: "Retry")
        }
        return .init(
            state: .preparing,
            title: "Preparing the dictation model",
            status: modelPreparationStatus ?? "Checking the selected speech model…",
            progress: modelPreparationProgress)
    }

    func applySettings() {
        let config = settingsProvider()
        if let activeConfig, !DictationGrounding.permissionsMatch(activeConfig, config) {
            discardScreenContext()
        }
        if config.dictationEnabled {
            isShortcutMonitoringActive = inputMonitor.start()
            if !isShortcutMonitoringActive {
                lokalbotLog("dictation shortcut monitor unavailable; Input Monitoring access may be missing")
            }
        } else {
            inputMonitor.stop(releasingHeldShortcut: true)
            isShortcutMonitoringActive = false
        }
        if case .recording = state, let activeAudioURL {
            if config.dictationShowOverlay, config.dictationLivePreview {
                if livePreviewTask == nil {
                    isLivePreviewEnabled = true
                    livePreviewStatus = "Listening"
                    startLivePreviewIfNeeded(
                        audioURL: activeAudioURL,
                        config: config,
                        generation: generation)
                }
            } else {
                cancelLivePreview(reset: true)
            }
        }
        refreshOverlay()
    }

    func setShortcutRecording(_ recording: Bool) {
        inputMonitor.isSuspended = recording
    }

    func stop() {
        inputMonitor.stop()
        isShortcutMonitoringActive = false
        cancel()
        prewarmTask?.cancel()
        prewarmTask = nil
    }

    private var activeConfig: AppSettings?

    var presentedConfiguration: AppSettings {
        if isStarting || state.isWorking, let activeConfig { return activeConfig }
        return settingsProvider()
    }

    enum ToggleAction: Equatable {
        case start
        case finish
        case cancelStart
        case cancel
        case retryModelPreparation
        case ignore
    }

    static func toggleAction(
        state: State,
        isStarting: Bool,
        hasPendingModelRetry: Bool,
        fromShortcut: Bool
    ) -> ToggleAction {
        if isStarting { return .cancelStart }
        switch state {
        case .idle:
            return .start
        case .recording:
            return .finish
        case .transcribing, .composing:
            guard fromShortcut else { return .cancel }
            return hasPendingModelRetry ? .retryModelPreparation : .ignore
        }
    }

    func toggle(source: String = "ui") {
        switch Self.toggleAction(
            state: state,
            isStarting: isStarting,
            hasPendingModelRetry: pendingTranscriptionRetry != nil,
            fromShortcut: source == "shortcut"
        ) {
        case .start:
            start(source: source)
        case .finish:
            finishRecordingAndTranscribe(source: source)
        case .cancelStart:
            invalidateStartingSession()
        case .cancel:
            cancel()
        case .retryModelPreparation:
            retryModelPreparation()
        case .ignore:
            lokalbotLog("dictation shortcut ignored while \(state.label.lowercased())")
        }
    }

    private func startFromShortcut() {
        let before = generation
        start(source: "shortcut")
        shortcutStartedGeneration = generation != before ? generation : nil
    }

    private func cancelShortcutStart() {
        guard Self.shouldCancelShortcutStart(
            startedGeneration: shortcutStartedGeneration,
            currentGeneration: generation,
            isStarting: isStarting,
            isRecording: state.isRecording) else { return }
        shortcutStartedGeneration = nil
        cancel()
    }

    nonisolated static func shouldCancelShortcutStart(
        startedGeneration: Int?,
        currentGeneration: Int,
        isStarting: Bool,
        isRecording: Bool
    ) -> Bool {
        guard let startedGeneration, startedGeneration == currentGeneration else { return false }
        return isStarting || isRecording
    }

    func start(source: String = "ui") {
        guard case .idle = state, !isStarting else { return }
        guard canStart() else {
            onBusy()
            return
        }
        insertionCheckTask?.cancel()
        insertionCheckTask = nil
        dismissDeliveryNotice()
        dismissProblemNotice()
        let startedAt = Date()
        startPressedAt = startedAt
        generation += 1
        let session = generation
        startTaskGeneration = session
        isStarting = true
        var initialConfig = settingsProvider()
        if source == "rehearsal" { initialConfig.dictationOutputMode = .showInLokalBot }
        activeConfig = initialConfig
        let outputMode = initialConfig.dictationOutputMode
        let resumingAtPress = resumingBundleIDs
        let screenTarget = DictationScreenTarget.frontmost()
        let fullFocusCapture = Task { [focusSnapshotExecutor] in
            await focusSnapshotExecutor.capture(
                deadlineMilliseconds: Self.deliveryCheckDeadlineMilliseconds)
        }
        let focusCaptureTask = Task {
            await Self.focusCapture(
                fullFocusCapture,
                within: .milliseconds(DictationFocusSnapshotExecutor.defaultDeadlineMilliseconds))
        }
        discardScreenContext()
        if initialConfig.dictationIntent == .compose, initialConfig.dictationUseScreenContext, let screenTarget {
            let policy = DictationScreenCapturePolicy(
                excludedApps: initialConfig.excludedAppList,
                excludedDomains: initialConfig.excludedScreenDomainList)
            screenContextTask = Task { [screenContextProvider] in
                let capture = await focusCaptureTask.value
                guard DictationScreenPrivacy.allowsCapture(
                        focus: capture, target: screenTarget),
                      !Task.isCancelled else { return nil }
                var boundTarget = screenTarget
                boundTarget.focusIdentityKey = capture.snapshot?.focusIdentityKey
                return await screenContextProvider(boundTarget, policy)
            }
        }
        deliveryTarget = nil
        deliveryTargetIssue = nil
        deliveryTargetRetryTask?.cancel()
        deliveryTargetRetryTask = nil
        contextTarget = nil
        pendingFinishSource = nil
        captureStatus = ""
        isReceivingAudio = false
        hasMicrophoneAudio = false
        lastTranscript = nil
        lastComposedText = nil
        lastEngine = nil
        lastContextUse = nil
        resetModelPreparation()
        resetLivePreview()
        refreshOverlay()
        let pendingMediaCleanup = mediaCleanupTask
        let cancelledStartTask = startTask
        startTask = Task { [weak self] in
            if let cancelledStartTask { await cancelledStartTask.value }
            guard let self else { return }
            var keepScreenContext = false
            defer {
                focusCaptureTask.cancel()
                if !keepScreenContext, self.startTaskGeneration == session {
                    self.discardScreenContext()
                }
                if self.startTaskGeneration == session {
                    self.startTask = nil
                    self.startTaskGeneration = nil
                    if self.isStarting {
                        self.isStarting = false
                        self.refreshOverlay()
                    }
                }
            }
            guard await self.services.requestMicrophone() else {
                guard self.generation == session, !Task.isCancelled else { return }
                self.onMicPermissionDenied()
                return
            }
            if let pendingMediaCleanup { await pendingMediaCleanup.value }
            guard self.generation == session, !Task.isCancelled else { return }
            var localMediaSession: MediaPlaybackController.PauseSession?
            var candidateAudioURL: URL?
            do {
                let audioURL = try self.nextAudioURL(startedAt: startedAt)
                candidateAudioURL = audioURL
                let pausedMedia: MediaPlaybackController.PauseSession
                if self.settingsProvider().dictationPauseMedia {
                    pausedMedia = await self.services.pauseMedia("dictation")
                } else {
                    pausedMedia = .empty
                }
                localMediaSession = pausedMedia
                if !pausedMedia.isEmpty {
                    try await Task.sleep(for: .milliseconds(250))
                }
                guard self.generation == session, !Task.isCancelled else {
                    await self.services.resumeMedia(pausedMedia, "cancelled dictation start")
                    return
                }
                self.recorder.onFirstAudio = { [weak self] in
                    self?.microphoneDidDeliverFirstAudio(generation: session)
                }
                try await self.startRecorder(writingTo: audioURL)
                let focusCapture = await focusCaptureTask.value
                try Task.checkCancellation()
                guard self.generation == session else { throw CancellationError() }
                self.deliveryTarget = Self.deliveryTarget(
                    for: outputMode, capture: focusCapture, resumingAtPress: resumingAtPress)
                self.deliveryTargetIssue = Self.initialDeliveryTargetIssue(
                    for: focusCapture, outputMode: outputMode)
                if let screenTarget,
                   DictationScreenPrivacy.allowsCapture(focus: focusCapture, target: screenTarget) {
                    self.contextTarget = screenTarget
                    self.contextTarget?.focusIdentityKey = focusCapture.snapshot?.focusIdentityKey
                }
                self.pausedMediaSession = pausedMedia
                localMediaSession = nil
                self.activeAudioURL = audioURL
                self.state = .recording(startedAt: startedAt)
                keepScreenContext = true
                self.startTick()
                let config = self.settingsProvider()
                self.isLivePreviewEnabled = config.dictationShowOverlay && config.dictationLivePreview
                self.livePreviewStatus = self.isLivePreviewEnabled ? "Listening" : ""
                self.refreshOverlay()
                self.prewarmSelectedModel(reason: source)
                self.startLivePreviewIfNeeded(audioURL: audioURL, config: config, generation: session)
                if focusCapture.timedOut {
                    self.bindLateDeliveryTarget(
                        fullFocusCapture,
                        outputMode: outputMode,
                        pressedProcessID: screenTarget?.processID,
                        resumingAtPress: resumingAtPress,
                        generation: session)
                }
                lokalbotLog("dictation recording started source=\(source)")
                if let pendingFinishSource = self.pendingFinishSource {
                    self.pendingFinishSource = nil
                    self.isStarting = false
                    self.finishRecordingAndTranscribe(source: pendingFinishSource)
                }
            } catch where error is CancellationError || self.generation != session {
                if let localMediaSession {
                    await self.services.resumeMedia(
                        localMediaSession, "cancelled dictation start")
                } else {
                    await self.resumePausedMedia(reason: "cancelled dictation start")
                }
                self.recorder.stop()
                if let candidateAudioURL {
                    try? FileManager.default.removeItem(at: candidateAudioURL)
                }
                self.activeAudioURL = nil
            } catch {
                if let localMediaSession {
                    await self.services.resumeMedia(
                        localMediaSession, "failed dictation start")
                } else {
                    await self.resumePausedMedia(reason: "failed dictation start")
                }
                let message = "Could not start dictation: \(error.localizedDescription)"
                self.onError(message)
                lokalbotLog("dictation start FAILED source=\(source): \(error.localizedDescription)")
                if let candidateAudioURL {
                    try? FileManager.default.removeItem(at: candidateAudioURL)
                }
                self.activeAudioURL = nil
                self.state = .idle
                self.stopTick()
                self.resetLivePreview()
                self.refreshOverlay()
            }
        }
    }

    func finishRecordingAndTranscribe(source: String = "ui") {
        if isStarting {
            pendingFinishSource = source
            return
        }
        guard case .recording(let startedAt) = state, let audioURL = activeAudioURL else { return }
        let captureDuration = recorder.captureHealth().duration
        cancelLivePreview(reset: false)
        let mediaSession = pausedMediaSession
        pausedMediaSession = nil
        recorder.stop()
        activeAudioURL = nil
        stopTick()
        state = .transcribing(startedAt: startedAt)
        lokalbotLog(
            "dictation recording stopped source=\(source) duration="
                + String(format: "%.2f", captureDuration))
        if isLivePreviewEnabled {
            livePreviewStatus = "Finalizing"
        }
        refreshOverlay()
        generation += 1
        let session = generation
        if let mediaSession {
            scheduleMediaResume(mediaSession, reason: "dictation capture finished")
        }
        transcribeTask?.cancel()
        pendingAudioHandoff?.discard()
        let handoff = DictationAudioHandoff(audioURL: audioURL)
        pendingAudioHandoff = handoff
        transcribeTask = Task { [weak self] in
            guard !Task.isCancelled, let self, self.generation == session else {
                handoff.discard()
                return
            }
            guard let ownedURL = handoff.take() else { return }
            if self.pendingAudioHandoff === handoff { self.pendingAudioHandoff = nil }
            await self.transcribeAndDeliver(audioURL: ownedURL, startedAt: startedAt,
                                           source: source, generation: session)
        }
    }

    func cancel() {
        if isStarting {
            invalidateStartingSession()
            prewarmTask?.cancel()
            prewarmTask = nil
            return
        }
        generation += 1
        transcribeTask?.cancel()
        transcribeTask = nil
        pendingAudioHandoff?.discard()
        pendingAudioHandoff = nil
        prewarmTask?.cancel()
        prewarmTask = nil
        discardPendingTranscriptionRetry()
        resetModelPreparation()
        discardScreenContext()
        cancelLivePreview(reset: true)
        if case .recording = state {
            recorder.stop()
        }
        if let activeAudioURL {
            try? FileManager.default.removeItem(at: activeAudioURL)
        }
        activeAudioURL = nil
        state = .idle
        stopTick()
        clearDeliveryTarget()
        pendingFinishSource = nil
        captureStatus = ""
        let mediaSession = pausedMediaSession
        pausedMediaSession = nil
        refreshOverlay()
        if let mediaSession {
            scheduleMediaResume(mediaSession, reason: "cancelled dictation")
        }
        lokalbotLog("dictation cancelled")
    }

    private func transcribeAndDeliver(
        audioURL: URL,
        startedAt: Date,
        source: String,
        generation session: Int
    ) async {
        var preserveAudioForRetry = false
        defer {
            if !preserveAudioForRetry, !settingsProvider().dictationRetainAudio {
                try? FileManager.default.removeItem(at: audioURL)
            }
        }
        let config = activeConfig ?? settingsProvider()
        let choice = config.transcriptionModel
        let engine = services.transcriptionEngine(config)
        if !choice.isRemote {
            beginModelPreparation()
            do {
                try await engine.prepare { [weak self] update in
                    self?.receiveModelPreparation(update, generation: session)
                }
                try Task.checkCancellation()
                guard generation == session else { return }
                resetModelPreparation()
            } catch is CancellationError {
                guard generation == session else { return }
                complete()
                return
            } catch {
                guard generation == session else { return }
                preserveAudioForRetry = true
                pendingTranscriptionRetry = .init(
                    audioURL: audioURL,
                    startedAt: startedAt,
                    source: source,
                    generation: session)
                modelPreparationStatus = nil
                modelPreparationProgress = nil
                modelPreparationError = Self.modelPreparationFailureMessage
                onError(
                    "Dictation is paused while its speech model needs attention. "
                        + "Choose Retry in the dictation panel or press "
                        + "\(settingsStore.current.dictationShortcut.displayLabel).")
                lokalbotLog(
                    "dictation model preparation FAILED model=\(choice.rawValue): "
                        + error.localizedDescription)
                refreshOverlay()
                return
            }
        }
        let contextTask = screenContextTask
        var usedScreenPrompt = false
        func screenGrantIsCurrent() -> Bool {
            screenContextTask == contextTask && DictationGrounding.permissionsMatch(config, settingsProvider())
        }
        defer {
            contextTask?.cancel()
            if let contextTask, screenContextTask == contextTask {
                screenContextTask = nil
            }
        }
        do {
            var asrConfig = config
            if config.dictationIntent == .compose,
               config.dictationUseScreenContext,
               deliveryTargetIssue != .secureField,
               !config.transcriptionModel.isRemote,
               let captured = await Self.screenContextForASR(contextTask),
               captured.draftExcluded,
               await screenSourceIsCurrent(captured, frozen: config),
               screenGrantIsCurrent() {
                let terms = DictationScreenVocabulary.asrTerms(from: captured)
                asrConfig.transcriptionPrompt = DictationScreenVocabulary.mergingIntoASRPrompt(
                    config.transcriptionPrompt, screenTerms: terms)
            }
            var usedVocabularyPrompt = false
            let spoken = try await DictationTranscriptionFallback.transcribe(
                settings: asrConfig,
                selected: {
                    if choice.isRemote {
                        try await engine.prepare(progress: nil)
                    }
                    let outcome = try await transcribeSerialized(
                        audioURL, config: asrConfig, retriesWithoutVocabulary: true)
                    usedVocabularyPrompt = outcome.usedVocabularyPrompt
                    return outcome.transcript
                },
                onThisMac: { local in
                    try await prepareStandInModel(local, generation: session)
                    let outcome = try await transcribeSerialized(
                        audioURL, config: local, retriesWithoutVocabulary: true)
                    usedVocabularyPrompt = outcome.usedVocabularyPrompt
                    return outcome.transcript
                })
            let transcript = spoken.transcript
            try Task.checkCancellation()
            guard generation == session else { return }

            usedScreenPrompt = usedVocabularyPrompt && asrConfig.transcriptionPrompt != config.transcriptionPrompt
            guard !usedScreenPrompt || screenGrantIsCurrent() else { throw DictationComposeError.contextChanged }
            let spokenText = Self.spokenText(transcript)
            guard !spokenText.isEmpty else {
                completeWithMessage("No speech detected.", notice: .noSpeech)
                return
            }

            if deliveryTargetIssue != .secureField, !usedScreenPrompt {
                lastTranscript = spokenText
                if isLivePreviewEnabled {
                    liveTranscript = .init(committed: spokenText, tentative: "")
                }
            } else {
                lastTranscript = nil
                liveTranscript = DictationLiveTranscript()
            }
            if config.dictationIntent == .compose {
                state = .composing(startedAt: startedAt)
                if isLivePreviewEnabled { livePreviewStatus = "Composing" }
                refreshOverlay()
            }
            if config.dictationIntent == .transcribe { contextTask?.cancel() }
            let prepared = try await DictationTextPreparation.prepare(
                speech: spokenText, settings: config,
                screenContext: { await contextTask?.value },
                optionalScreenContext: {
                    let context = await Self.screenContextForASR(contextTask)
                    if context == nil { contextTask?.cancel() }
                    return context
                },
                screenSeededASR: usedScreenPrompt,
                visibleContext: { [self] in
                    guard let contextTarget else { return nil }
                    return await DictationVisibleContextCapture.shared.capture(
                        target: contextTarget, policy: DictationGrounding.visiblePolicy(config))
                }, memoryContext: memoryContextProvider, currentSettings: settingsProvider,
                validateVisibleContext: { [self] expected in
                    guard let contextTarget else { return false }
                    return await DictationVisibleContextCapture.shared.capture(
                        target: contextTarget, policy: DictationGrounding.visiblePolicy(settingsProvider())) == expected
                }, validateScreenContext: { [self] context in
                    guard screenGrantIsCurrent() else { return false }
                    let valid = await screenSourceIsCurrent(context, frozen: config)
                    return valid && screenGrantIsCurrent()
                }, makeEngine: makeTextEngine)
            guard generation == session else { return }
            let screenSource = prepared.screenSource
            let requiresRecording = screenSource.map { $0.draftExcluded || !$0.visibleText.isEmpty } ?? false
            var sourceValid = true
            let contextIsCurrent: @MainActor () -> Bool = { [weak self, current = prepared.contextIsCurrent] in
                guard let self, self.generation == session, sourceValid else { return false }
                sourceValid = self.screenContextTask == contextTask && current()
                    && (screenSource == nil || self.contextTarget?.stillOwnsFocus == true)
                    && (!requiresRecording || CGPreflightScreenCaptureAccess())
                return sourceValid
            }
            let validateSource: @MainActor () async -> Bool = { [weak self] in
                guard let self, contextIsCurrent() else { return false }
                if let screenSource, !(await self.screenSourceIsCurrent(screenSource, frozen: config)) {
                    sourceValid = false
                }
                return contextIsCurrent()
            }
            guard contextIsCurrent() else { throw DictationComposeError.contextChanged }
            let text = prepared.text
            let delivery = await deliver(
                text,
                mode: config.dictationOutputMode,
                settings: config,
                generation: session,
                contextIsCurrent: contextIsCurrent,
                validateSource: validateSource)
            guard generation == session, !Task.isCancelled else { return }
            let mayRetain = await validateSource()
            guard generation == session, !Task.isCancelled else { return }
            if !mayRetain || !contextIsCurrent() {
                if delivery == .failed || delivery == .cancelled || delivery == .displayed {
                    throw DictationComposeError.contextChanged
                }
                clearTransientDictatedText()
                complete()
                return
            }
            lastEngine = prepared.compositionModel.map { "\(transcript.engine) → \($0)" } ?? transcript.engine
            lastContextUse = prepared.contextUse
            if usedScreenPrompt, deliveryTargetIssue != .secureField {
                lastTranscript = spokenText
            }
            let insertedInto = deliveryTarget
            switch delivery {
            case .inserted:
                recordDeliveredText(text, delivery: delivery, targetIssue: deliveryTargetIssue)
                if let insertedInto {
                    let fromScreen = screenSource != nil
                    let mayRead: @MainActor () -> Bool = { [weak self] in
                        guard let current = self?.settingsProvider() else { return false }
                        return Self.permitsDeferredRead(frozen: config, current: current, fromScreen: fromScreen)
                            && (!requiresRecording || CGPreflightScreenCaptureAccess())
                    }
                    checkInsertion(of: text, into: insertedInto, excludedApps: config.excludedAppList, mayRead: mayRead)
                    keepForLearning(spokenText, into: insertedInto, mayRead: mayRead)
                }
            case .copied, .displayed:
                recordDeliveredText(text, delivery: delivery, targetIssue: deliveryTargetIssue)
            case .notDelivered(let check):
                recordDeliveredText(text, delivery: delivery, targetIssue: deliveryTargetIssue)
                onError(check.clipboardMessage ?? "")
            case .unconfirmed:
                recordDeliveredText(text, delivery: delivery, targetIssue: deliveryTargetIssue)
                onError("LokalBot could not confirm that the app accepted the paste, so the text was left on the clipboard.")
            case .failed:
                guard !Task.isCancelled else { return }
                _ = services.copyText(text)
                recordDeliveredText(text, delivery: delivery, targetIssue: deliveryTargetIssue)
                onError("Dictation finished, but LokalBot could not insert the text. It was copied to the clipboard.")
            case .cancelled:
                return
            }
            complete()
            lokalbotLog(
                "dictation composed source=\(source) chars=\(text.count) "
                    + "asr=\(transcript.engine) intent=\(config.dictationIntent.rawValue)")
            if let fallback = spoken.fallback {
                switch delivery {
                case .inserted, .copied, .displayed:
                    onError("Dictation was transcribed on this Mac with \(fallback.choice.displayName). "
                            + fallback.reason)
                case .notDelivered, .unconfirmed, .failed, .cancelled:
                    break
                }
                showProblemNotice(.transcribedOnThisMac(fallback))
            }
        } catch is CancellationError {
            guard generation == session else { return }
            complete()
        } catch {
            guard generation == session else { return }
            if usedScreenPrompt {
                clearTransientDictatedText()
                let recovered = await Self.recoverWithoutScreenTerms(
                    settings: config, targetIssue: deliveryTargetIssue
                ) { settings in
                    let outcome = try await self.transcribeSerialized(
                        audioURL, config: settings, retriesWithoutVocabulary: true)
                    return Self.spokenText(outcome.transcript)
                }
                guard generation == session, !Task.isCancelled else { return }
                guard let recovered else {
                    let message = "Dictation failed and the transcript could not be recovered without screen terms."
                    completeWithMessage(message, notice: .failed(message))
                    return
                }
                lastTranscript = recovered
            }
            recordFailedDictationText(lastTranscript, targetIssue: deliveryTargetIssue)
            if case .composing = state {
                let message = "Could not compose dictation: \(error.localizedDescription)"
                completeWithMessage(message, notice: .failed(message))
            } else if case DictationError.noSpeech = error {
                completeWithMessage("Dictation failed: \(error.localizedDescription)", notice: .noSpeech)
            } else {
                var detail = error.localizedDescription
                if error is RemoteTranscriptionError, DictationTranscriptionFallback.localChoice(for: config) == nil {
                    detail += " " + DictationTranscriptionFallback.nothingDownloadedHint
                }
                completeWithMessage("Dictation failed: \(detail)", notice: .failed(detail))
            }
        }
    }

    private static func spokenText(_ transcript: Transcript) -> String {
        Transcript.normalizedText(transcript.segments.map(\.displayText).joined(separator: " "))
    }

    static func recoverWithoutScreenTerms(
        settings: AppSettings, targetIssue: DictationDeliveryCheck?,
        transcribe: (AppSettings) async throws -> String
    ) async -> String? {
        guard !Task.isCancelled, targetIssue != .secureField, !settings.transcriptionModel.isRemote,
              let text = try? await transcribe(settings), !text.isEmpty else { return nil }
        return text
    }

    private func prepareStandInModel(_ local: AppSettings, generation session: Int) async throws {
        beginModelPreparation()
        try await local.transcriptionEngine().prepare { [weak self] update in
            self?.receiveModelPreparation(update, generation: session)
        }
        try Task.checkCancellation()
        guard generation == session else { throw CancellationError() }
        resetModelPreparation()
    }

    static func pasteDeliveryResult(
        _ outcome: CotypingInserter.PasteOutcome,
        sessionIsCurrent: Bool,
        contextIsCurrent: Bool = true,
        typeFallback: () -> Bool
    ) -> DeliveryResult {
        guard sessionIsCurrent else { return .cancelled }
        guard outcome == .pasted || contextIsCurrent else { return .cancelled }
        switch outcome {
        case .pasted:
            return .inserted
        case .unconfirmed:
            return .unconfirmed
        case .failed:
            return typeFallback() ? .inserted : .failed
        case .skipped:
            return .failed
        }
    }

    enum DeliveryResult: Equatable {
        case displayed
        case inserted
        case copied
        case notDelivered(DictationDeliveryCheck)
        case unconfirmed
        case failed
        case cancelled
    }

    private func deliver(
        _ text: String,
        mode: DictationOutputMode,
        settings: AppSettings,
        generation session: Int,
        contextIsCurrent: @escaping @MainActor () -> Bool,
        validateSource: @escaping @MainActor () async -> Bool
    ) async -> DeliveryResult {
        guard !Task.isCancelled, generation == session, contextIsCurrent() else { return .cancelled }
        switch mode {
        case .showInLokalBot:
            return .displayed
        case .pasteIntoFocusedApp:
            let check = await deliveryTargetCheck()
            guard !Task.isCancelled, generation == session else { return .cancelled }
            if check == .secureField { deliveryTargetIssue = .secureField }
            guard contextIsCurrent() else { return .cancelled }
            guard check == .deliverable else {
                guard await validateSource(), !Task.isCancelled, contextIsCurrent() else { return .cancelled }
                return services.copyText(text)
                    ? .notDelivered(check) : .failed
            }
            guard !Task.isCancelled, generation == session else { return .cancelled }
            var queuedCheck: DictationDeliveryCheck?
            var pastedText = text
            let outcome = await inserter.insertViaPaste(text, fitToField: { [weak self] text in
                guard let self, self.generation == session, contextIsCurrent() else { return text }
                pastedText = await self.fittedToField(text, settings: settings)
                return pastedText
            }, validateSource: validateSource, canPublish: contextIsCurrent) { [weak self] in
                guard let self, self.generation == session, contextIsCurrent() else { return false }
                let check = await self.deliveryTargetCheck()
                queuedCheck = check
                return check == .deliverable && self.generation == session && contextIsCurrent()
            }
            if outcome == .failed || outcome == .skipped {
                _ = await validateSource()
            }
            let sessionIsCurrent = !Task.isCancelled && generation == session
            let authorized = sessionIsCurrent && contextIsCurrent()
            if sessionIsCurrent, queuedCheck == .secureField { deliveryTargetIssue = .secureField }
            if outcome == .skipped, authorized, let queuedCheck, queuedCheck != .deliverable {
                return services.copyText(text)
                    ? .notDelivered(queuedCheck) : .failed
            }
            return Self.pasteDeliveryResult(
                outcome,
                sessionIsCurrent: sessionIsCurrent,
                contextIsCurrent: authorized,
                typeFallback: { inserter.typeInChunks(pastedText) })
        case .copyToClipboard:
            guard await validateSource(), !Task.isCancelled, contextIsCurrent() else { return .cancelled }
            return services.copyText(text) ? .copied : .failed
        }
    }

    private func complete() {
        pendingTranscriptionRetry = nil
        resetModelPreparation()
        discardScreenContext()
        state = .idle
        stopTick()
        resetLivePreview()
        captureStatus = ""
        clearDeliveryTarget()
        refreshOverlay()
    }

    static func permitsDeferredRead(frozen: AppSettings, current: AppSettings, fromScreen: Bool) -> Bool {
        guard current.excludedApps == frozen.excludedApps,
              current.excludedScreenDomains == frozen.excludedScreenDomains else { return false }
        return !fromScreen || (current.dictationUseScreenContext && DictationGrounding.permissionsMatch(frozen, current))
    }

    private func checkInsertion(
        of text: String, into target: DictationDeliveryTarget, excludedApps: [String],
        mayRead: @escaping @MainActor () -> Bool
    ) {
        insertionCheckTask?.cancel()
        guard target.focusIdentityKey?.isEmpty == false else { return }
        let appName = NSRunningApplication(processIdentifier: target.processID)?.localizedName ?? ""
        guard !DictationScreenPrivacy.isExcluded(
            target: DictationScreenTarget(processID: target.processID, appName: appName, bundleID: target.bundleID),
            excludedApps: excludedApps) else { return }
        insertionCheckTask = Task { [weak self] in
            var waited = 0
            for delay in DictationInsertionCheck.readDelaysMilliseconds {
                try? await Task.sleep(for: .milliseconds(delay - waited))
                waited = delay
                guard !Task.isCancelled, mayRead() else { return }
                let before = await Self.readTextBeforeCaret(in: target)
                switch DictationInsertionCheck.verdict(textBeforeCaret: before, inserted: text) {
                case .landed, .unknown:
                    return
                case .missing:
                    continue
                }
            }
            guard !Task.isCancelled, let self, mayRead() else { return }
            lokalbotLog("dictation paste was not found in the target field")
            self.showDeliveryNotice(text)
        }
    }

    private func keepForLearning(
        _ spokenText: String, into target: DictationDeliveryTarget, mayRead: @escaping @MainActor () -> Bool
    ) {
        learningReadTask?.cancel()
        guard settingsStore.current.learnsFromDictation, target.focusIdentityKey?.isEmpty == false else { return }
        let appName = NSRunningApplication(processIdentifier: target.processID)?.localizedName ?? ""
        learningReadTask = Task { [weak self] in
            guard !Task.isCancelled, mayRead() else { return }
            let surface = await Self.readLearningSurface(in: target)
            guard !Task.isCancelled, let self, let surface, mayRead() else { return }
            let settings = self.settingsStore.current
            guard settings.learnsFromDictation, DictationLearningPolicy.permits(
                appName: appName, bundleID: target.bundleID, surface: surface,
                excludedApps: settings.excludedAppList,
                excludedDomains: settings.excludedScreenDomainList) else { return }
            self.onDictatedForLearning(spokenText, appName)
        }
    }

    nonisolated private static func readLearningSurface(in target: DictationDeliveryTarget) async
        -> DictationLearningSurface? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                continuation.resume(returning: CotypingAXHelper.dictationLearningSurface(
                    processID: target.processID, focusIdentityKey: target.focusIdentityKey))
            }
        }
    }

    private func fittedToField(_ text: String, settings: AppSettings) async -> String {
        guard let target = deliveryTarget, target.focusIdentityKey?.isEmpty == false else { return text }
        let appName = NSRunningApplication(processIdentifier: target.processID)?.localizedName ?? ""
        guard !DictationScreenPrivacy.isExcluded(
            target: DictationScreenTarget(processID: target.processID, appName: appName, bundleID: target.bundleID),
            excludedApps: settings.excludedAppList) else { return text }
        let before = await Self.readTextBeforeCaret(in: target)
        let sample = String((before ?? "").suffix(200)) + " " + text
        let lowers = DictationPasteSeam.lowersSentenceCapital(language: settings.transcriptionLanguage, text: sample)
        return DictationPasteSeam.fit(
            text, textBeforeCaret: before, lowersSentenceCapital: lowers,
            isEverydayWord: DictationPasteSeam.isEverydayEnglishWord).text
    }

    nonisolated private static func readTextBeforeCaret(in target: DictationDeliveryTarget) async -> String? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(returning: CotypingAXHelper.dictationTextBeforeCaret(
                    processID: target.processID, focusIdentityKey: target.focusIdentityKey))
            }
        }
    }

    private func showDeliveryNotice(_ text: String) {
        guard !state.isWorking, !isStarting else { return }
        deliveryNotice = DictationDeliveryNotice(text: text)
        refreshOverlay()
        scheduleNoticeDismissal(after: .seconds(12))
    }

    func copyDeliveryNoticeText() {
        guard let notice = deliveryNotice else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(notice.text, forType: .string)
        deliveryNotice?.copied = true
        scheduleNoticeDismissal(after: .seconds(2))
    }

    @discardableResult
    func copyFromHistory(_ id: DictationHistoryEntry.ID? = nil) -> Bool {
        let entry = id == nil ? history.entries.first : history.entries.first { $0.id == id }
        guard let entry else { return false }
        NSPasteboard.general.clearContents()
        return NSPasteboard.general.setString(entry.text, forType: .string)
    }

    func clearHistory() {
        history.removeAll()
        historyStore.deleteAll()
        guard state == .idle, !isStarting else { return }
        lastTranscript = nil
        lastComposedText = nil
        lastEngine = nil
        lastContextUse = nil
    }

    func recordDeliveredText(
        _ text: String,
        delivery: DeliveryResult,
        targetIssue: DictationDeliveryCheck? = nil
    ) {
        let issue = targetIssue ?? deliveryTargetIssue
        if let outcome = DictationHistory.outcome(for: delivery, targetIssue: issue) {
            keepInHistory(text, outcome: outcome)
        }
        if issue == .secureField {
            clearTransientDictatedText()
        } else if case .notDelivered(.secureField) = delivery {
            clearTransientDictatedText()
        } else if case .cancelled = delivery {
            return
        } else {
            lastComposedText = text
        }
    }

    func recordFailedDictationText(_ text: String?, targetIssue: DictationDeliveryCheck?) {
        if let text,
           let outcome = DictationHistory.outcomeAfterFailure(targetIssue: targetIssue) {
            keepInHistory(text, outcome: outcome)
        } else if targetIssue == .secureField {
            clearTransientDictatedText()
        }
    }

    private func clearTransientDictatedText() {
        lastTranscript = nil
        lastComposedText = nil
        lastEngine = nil
        lastContextUse = nil
        liveTranscript = DictationLiveTranscript()
    }

    private func keepInHistory(_ text: String, outcome: DictationHistoryEntry.Outcome) {
        history.record(text, outcome: outcome, appName: dictatedAppName)
        do {
            try historyStore.save(history.entries)
        } catch {
            lokalbotLog("recent dictations save FAILED: \(error.localizedDescription)")
        }
    }

    private var dictatedAppName: String? {
        guard let processID = deliveryTarget?.processID ?? contextTarget?.processID,
              processID != ProcessInfo.processInfo.processIdentifier else { return nil }
        return NSRunningApplication(processIdentifier: processID)?.localizedName ?? contextTarget?.appName
    }

    func dismissDeliveryNotice() {
        noticeDismissTask?.cancel()
        noticeDismissTask = nil
        guard deliveryNotice != nil else { return }
        deliveryNotice = nil
        refreshOverlay()
    }

    private func scheduleNoticeDismissal(after delay: Duration) {
        noticeDismissTask?.cancel()
        noticeDismissTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            self?.dismissDeliveryNotice()
        }
    }

    private func clearDeliveryTarget() {
        deliveryTarget = nil
        deliveryTargetIssue = nil
        deliveryTargetRetryTask?.cancel()
        deliveryTargetRetryTask = nil
    }

    nonisolated private static func deliveryTarget(
        for mode: DictationOutputMode,
        capture: DictationFocusCaptureResult,
        resumingAtPress: Set<String>
    ) -> DictationDeliveryTarget? {
        guard mode == .pasteIntoFocusedApp else { return nil }
        guard !capture.timedOut, let snapshot = capture.snapshot else { return nil }
        return DictationDeliveryTarget.captured(
            from: snapshot, requiresFieldIdentity: snapshot.bundleID.map(resumingAtPress.contains) ?? false)
    }

    nonisolated static func deliveryTargetIssue(
        for capture: DictationFocusCaptureResult
    ) -> DictationDeliveryCheck? {
        guard !capture.timedOut, let snapshot = capture.snapshot else { return .fieldUnreadable }
        return snapshot.isSecureOrBlocked ? .secureField : nil
    }

    nonisolated static func initialDeliveryTargetIssue(
        for capture: DictationFocusCaptureResult,
        outputMode: DictationOutputMode
    ) -> DictationDeliveryCheck? {
        let issue = deliveryTargetIssue(for: capture)
        if outputMode == .pasteIntoFocusedApp {
            return issue
        }
        return issue == .secureField ? .secureField : nil
    }

    nonisolated static let deliveryCheckDeadlineMilliseconds = 600

    private func deliveryTargetCheck() async -> DictationDeliveryCheck {
        guard let deliveryTarget else { return deliveryTargetIssue ?? .fieldUnreadable }
        let session = generation
        let pendingMediaCleanup = mediaCleanupTask
        let resumingTheTargetApp = deliveryTarget.bundleID.map(resumingBundleIDs.contains) ?? false
        let capture = await focusSnapshotExecutor.capture(
            deadlineMilliseconds: Self.deliveryCheckDeadlineMilliseconds)
        guard let pendingMediaCleanup,
              capture.timedOut || (resumingTheTargetApp && deliveryTarget.isAppWithoutField(capture.snapshot))
        else { return Self.deliveryVerdict(for: capture, target: deliveryTarget) }
        await pendingMediaCleanup.value
        guard !Task.isCancelled, generation == session else { return .fieldUnreadable }
        let recheck = await focusSnapshotExecutor.capture(
            deadlineMilliseconds: Self.deliveryCheckDeadlineMilliseconds)
        return Self.deliveryVerdict(for: recheck, target: deliveryTarget)
    }

    nonisolated private static func deliveryVerdict(
        for capture: DictationFocusCaptureResult, target: DictationDeliveryTarget
    ) -> DictationDeliveryCheck {
        guard !capture.timedOut, let snapshot = capture.snapshot else { return .fieldUnreadable }
        return target.check(snapshot)
    }

    private func bindLateDeliveryTarget(
        _ fullCapture: Task<DictationFocusCaptureResult, Never>,
        outputMode: DictationOutputMode,
        pressedProcessID: pid_t?,
        resumingAtPress: Set<String>,
        generation session: Int
    ) {
        deliveryTargetRetryTask?.cancel()
        deliveryTargetRetryTask = Task { [weak self] in
            let capture = await fullCapture.value
            guard let self, !Task.isCancelled, self.generation == session,
                  self.state.isRecording, self.deliveryTarget == nil else { return }
            let binding = Self.lateDeliveryBinding(
                capture: capture, pressedProcessID: pressedProcessID, resumingAtPress: resumingAtPress)
            if outputMode == .pasteIntoFocusedApp {
                self.deliveryTarget = binding.target
                self.deliveryTargetIssue = binding.issue
            } else if binding.issue == .secureField {
                self.deliveryTargetIssue = .secureField
            }
            if binding.issue == .secureField {
                self.liveTranscript = DictationLiveTranscript()
            }
            self.deliveryTargetRetryTask = nil
        }
    }

    nonisolated static func lateDeliveryBinding(
        capture: DictationFocusCaptureResult,
        pressedProcessID: pid_t?,
        resumingAtPress: Set<String> = []
    ) -> (target: DictationDeliveryTarget?, issue: DictationDeliveryCheck?) {
        if let snapshot = capture.snapshot, !capture.timedOut,
           let pressedProcessID, snapshot.processID != pressedProcessID {
            return (nil, .focusMoved)
        }
        if pressedProcessID == nil { return (nil, .fieldUnreadable) }
        let target = deliveryTarget(for: .pasteIntoFocusedApp, capture: capture, resumingAtPress: resumingAtPress)
        return (target, target == nil ? deliveryTargetIssue(for: capture) ?? .fieldUnreadable : nil)
    }

    nonisolated static func focusCapture(
        _ capture: Task<DictationFocusCaptureResult, Never>,
        within deadline: Duration
    ) async -> DictationFocusCaptureResult {
        await withCheckedContinuation { continuation in
            let once = ResumeOnce(continuation)
            Task { once.resume(await capture.value) }
            Task {
                try? await Task.sleep(for: deadline)
                once.resume(.timeout)
            }
        }
    }

    private func invalidateStartingSession() {
        generation += 1
        isStarting = false
        state = .idle
        stopTick()
        clearDeliveryTarget()
        pendingFinishSource = nil
        captureStatus = ""
        discardScreenContext()
        resetLivePreview()
        refreshOverlay()
        lokalbotLog("dictation start cancelled before capture")
    }

    private func discardScreenContext() {
        screenContextTask?.cancel()
        screenContextTask = nil
    }

    private func resumePausedMedia(reason: String) async {
        guard let pausedMediaSession else { return }
        self.pausedMediaSession = nil
        await services.resumeMedia(pausedMediaSession, reason)
    }

    private func scheduleMediaResume(
        _ session: MediaPlaybackController.PauseSession,
        reason: String
    ) {
        guard !session.isEmpty else { return }
        mediaCleanupGeneration += 1
        let cleanupGeneration = mediaCleanupGeneration
        let precedingCleanup = mediaCleanupTask
        resumingBundleIDs.formUnion(session.targets.map(\.controlBundleID))
        let task = Task { [weak self, services] in
            if let precedingCleanup { await precedingCleanup.value }
            await services.resumeMedia(session, reason)
            guard let self, self.mediaCleanupGeneration == cleanupGeneration else { return }
            self.mediaCleanupTask = nil
            self.resumingBundleIDs = []
        }
        mediaCleanupTask = task
    }

    private func completeWithMessage(_ message: String, notice: DictationProblemNotice) {
        lokalbotLog("dictation ended without delivery: \(message)")
        onError(message)
        complete()
        showProblemNotice(notice)
    }

    private func showProblemNotice(_ notice: DictationProblemNotice) {
        guard !state.isWorking, !isStarting else { return }
        problemNotice = notice
        refreshOverlay()
        problemDismissTask?.cancel()
        problemDismissTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(10))
            guard !Task.isCancelled else { return }
            self?.dismissProblemNotice()
        }
    }

    func dismissProblemNotice() {
        problemDismissTask?.cancel()
        problemDismissTask = nil
        guard problemNotice != nil else { return }
        problemNotice = nil
        refreshOverlay()
    }

    func retryModelPreparation() {
        if let pending = pendingTranscriptionRetry {
            pendingTranscriptionRetry = nil
            beginModelPreparation()
            transcribeTask?.cancel()
            transcribeTask = Task { [weak self] in
                await self?.transcribeAndDeliver(
                    audioURL: pending.audioURL,
                    startedAt: pending.startedAt,
                    source: pending.source,
                    generation: pending.generation)
            }
        } else {
            prewarmSelectedModel(reason: "retry")
        }
        refreshOverlay()
    }

    struct TranscriptionOutcome {
        let transcript: Transcript
        let usedVocabularyPrompt: Bool
    }

    static func transcribe(
        _ audioURL: URL,
        config: AppSettings,
        retriesWithoutVocabulary: Bool
    ) async throws -> Transcript {
        try await transcribeOutcome(
            audioURL,
            config: config,
            retriesWithoutVocabulary: retriesWithoutVocabulary
        ).transcript
    }

    static func transcribeOutcome(
        _ audioURL: URL,
        config: AppSettings,
        retriesWithoutVocabulary: Bool,
        audioDuration: (URL) -> TimeInterval? = { AudioFileInspector.duration(at: $0) },
        speechSeconds: (URL) async -> TimeInterval? = { await SpeechActivity.shared.speechSeconds(in: $0) },
        decode: ((URL, String?, String?) async throws -> Transcript)? = nil
    ) async throws -> TranscriptionOutcome {
        guard let duration = audioDuration(audioURL),
              duration >= AudioFileInspector.minimumTranscribableDuration else {
            throw DictationError.noAudio
        }
        let speech = await speechSeconds(audioURL)
        if let speech, speech < 0.5 {
            throw DictationError.noSpeech
        }
        let runDecode: (URL, String?, String?) async throws -> Transcript = decode ?? { url, language, prompt in
            try await config.transcriptionEngine().transcribe(audio: url, language: language, prompt: prompt)
        }
        let language = config.transcriptionLanguage.code
        let prompt = config.transcriptionPrompt
        let transcript = try await runDecode(audioURL, language, prompt)
        guard retriesWithoutVocabulary,
              shouldRetryWithoutVocabulary(
                transcript: transcript, prompt: prompt, speechSeconds: speech)
        else {
            return TranscriptionOutcome(
                transcript: transcript,
                usedVocabularyPrompt: TranscriptionPrompt.normalized(prompt) != nil)
        }
        try Task.checkCancellation()
        lokalbotLog("dictation transcript was empty with a vocabulary hint; retrying without it")
        let retried = try await runDecode(audioURL, language, nil)
        return TranscriptionOutcome(transcript: retried, usedVocabularyPrompt: false)
    }

    static func shouldRetryWithoutVocabulary(
        transcript: Transcript,
        prompt: String?,
        speechSeconds: TimeInterval?
    ) -> Bool {
        guard TranscriptionPrompt.normalized(prompt) != nil,
              let speechSeconds, speechSeconds >= 1 else { return false }
        return Transcript.normalizedText(
            transcript.segments.map(\.displayText).joined(separator: " ")).isEmpty
    }

    static let asrScreenContextWait: Duration = .milliseconds(150)

    static func screenContextForASR(
        _ task: Task<DictationScreenContext?, Never>?,
        timeout: Duration = asrScreenContextWait
    ) async -> DictationScreenContext? {
        guard let task else { return nil }
        let box = BoundedContextWaitBox()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (continuation: CheckedContinuation<DictationScreenContext?, Never>) in
                box.install(continuation)
                let timer = Task {
                    try? await Task.sleep(for: timeout)
                    box.resume(with: nil)
                }
                box.attachTimer(timer)
                Task {
                    let context = await task.value
                    box.resume(with: context)
                }
            }
        } onCancel: {
            box.resume(with: nil)
        }
    }

    private func screenSourceIsCurrent(
        _ context: DictationScreenContext,
        frozen: AppSettings
    ) async -> Bool {
        let current = settingsProvider()
        guard !Task.isCancelled, DictationGrounding.permissionsMatch(frozen, current),
              (!context.draftExcluded && context.visibleText.isEmpty) || CGPreflightScreenCaptureAccess(),
              let contextTarget,
              let identity = context.identity else { return false }
        let valid = await DictationScreenContextCapture.shared.contextStillMatches(
            contextTarget,
            identity: identity,
            policy: .init(
                excludedApps: current.excludedAppList,
                excludedDomains: current.excludedScreenDomainList))
        return valid && !Task.isCancelled
            && ((!context.draftExcluded && context.visibleText.isEmpty) || CGPreflightScreenCaptureAccess())
    }

    private func transcribeSerialized(
        _ audioURL: URL,
        config: AppSettings,
        retriesWithoutVocabulary: Bool = false
    ) async throws -> TranscriptionOutcome {
        let precedingTask = asrHandoffTask
        let result = DictationASRResultBox()
        let task = Task { [services] in
            if let precedingTask { await precedingTask.value }
            do {
                try Task.checkCancellation()
                result.store(.success(try await services.transcribe(
                    audioURL, config, retriesWithoutVocabulary)))
            } catch {
                result.store(.failure(error))
            }
        }
        asrHandoffTask = task
        await withTaskCancellationHandler {
            await task.value
        } onCancel: {
            task.cancel()
        }
        return try result.resolve()
    }

    private func startLivePreviewIfNeeded(
        audioURL: URL,
        config: AppSettings,
        generation session: Int
    ) {
        guard config.dictationShowOverlay,
              config.dictationLivePreview,
              !config.transcriptionModel.isRemote else { return }
        livePreviewTaskID += 1
        let taskID = livePreviewTaskID
        livePreviewTask?.cancel()
        let task = Task { [weak self] in
            guard !Task.isCancelled else { return }
            await self?.runLivePreviewLoop(
                audioURL: audioURL,
                config: config,
                generation: session,
                taskID: taskID)
        }
        livePreviewTask = task
    }

    private func runLivePreviewLoop(
        audioURL: URL,
        config: AppSettings,
        generation session: Int,
        taskID: Int
    ) async {
        defer {
            if generation == session, livePreviewTaskID == taskID {
                livePreviewTask = nil
                isLivePreviewWorking = false
            }
        }
        var lastPreviewedDuration: TimeInterval = 0
        var accumulatedPreviewText = ""
        do {
            try await Task.sleep(for: .milliseconds(1_200))
            while !Task.isCancelled {
                guard generation == session,
                      livePreviewTaskID == taskID,
                      state.isRecording else { return }
                let duration = recorder.captureHealth().duration
                let minimumAdvance = duration < 10 ? 1.25 : 2.0
                guard duration >= 1.25,
                      duration - lastPreviewedDuration >= minimumAdvance else {
                    try await Task.sleep(for: .milliseconds(450))
                    continue
                }

                do {
                    let window = try await Self.makeIncrementalLivePreviewWindow(
                        from: audioURL,
                        storageRoot: storageRoot,
                        previousEnd: lastPreviewedDuration)
                    defer { try? FileManager.default.removeItem(at: window.url) }
                    try Task.checkCancellation()
                    guard generation == session,
                          livePreviewTaskID == taskID,
                          state.isRecording else { return }

                    isLivePreviewWorking = true
                    livePreviewStatus = liveTranscript.isEmpty ? "Listening" : "Updating"
                    refreshOverlay()

                    do {
                        let transcript = try await transcribeSerialized(window.url, config: config).transcript
                        try Task.checkCancellation()
                        guard generation == session, livePreviewTaskID == taskID else { return }
                        let text = Transcript.normalizedText(
                            transcript.segments.map(\.displayText).joined(separator: " "))
                        lastPreviewedDuration = window.endTime
                        if !text.isEmpty, deliveryTargetIssue != .secureField {
                            accumulatedPreviewText = window.startTime == 0
                                ? text
                                : DictationPreviewTextStitcher.stitch(
                                    previous: accumulatedPreviewText,
                                    incoming: text)
                            liveTranscript = DictationLiveTranscript.preview(
                                from: accumulatedPreviewText)
                            livePreviewStatus = "Live"
                            refreshOverlay()
                        }
                    } catch DictationError.noAudio {
                        lastPreviewedDuration = window.endTime
                    } catch DictationError.noSpeech {
                        lastPreviewedDuration = window.endTime
                    }
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    if generation == session, livePreviewTaskID == taskID {
                        livePreviewStatus = liveTranscript.isEmpty ? "Listening" : "Live"
                        lokalbotLog("dictation live preview skipped: \(error.localizedDescription)")
                    }
                }
                guard generation == session,
                      livePreviewTaskID == taskID,
                      state.isRecording else { return }
                isLivePreviewWorking = false
                refreshOverlay()
                try await Task.sleep(
                    for: .milliseconds(Int(Self.livePreviewInterval(after: duration) * 1_000)))
            }
        } catch is CancellationError {
            if generation == session, livePreviewTaskID == taskID {
                isLivePreviewWorking = false
            }
        } catch {
            if generation == session, livePreviewTaskID == taskID {
                isLivePreviewWorking = false
                lokalbotLog("dictation live preview stopped: \(error.localizedDescription)")
            }
        }
    }

    private func cancelLivePreview(reset: Bool) {
        livePreviewTaskID += 1
        livePreviewTask?.cancel()
        livePreviewTask = nil
        isLivePreviewWorking = false
        if reset {
            resetLivePreview()
        }
    }

    private func resetLivePreview() {
        liveTranscript = DictationLiveTranscript()
        livePreviewStatus = ""
        isLivePreviewWorking = false
        isLivePreviewEnabled = false
    }

    private static func livePreviewInterval(after duration: TimeInterval) -> TimeInterval {
        min(4.0, max(1.4, duration / 8.0))
    }

    nonisolated static let previewScratchDirectoryName = "dictation-previews"

    nonisolated static func sweepOrphanedPreviewFiles(storageRoot: URL) {
        try? FileManager.default.removeItem(at: storageRoot.appendingPathComponent(
            previewScratchDirectoryName, isDirectory: true))
    }

    private struct IncrementalLivePreviewWindow: Sendable {
        let url: URL
        let startTime: TimeInterval
        let endTime: TimeInterval
    }

    private static func makeIncrementalLivePreviewWindow(
        from audioURL: URL,
        storageRoot: URL,
        previousEnd: TimeInterval
    ) async throws -> IncrementalLivePreviewWindow {
        try await Task.detached(priority: .userInitiated) {
            try makeIncrementalLivePreviewWindowSynchronously(
                from: audioURL,
                storageRoot: storageRoot,
                previousEnd: previousEnd)
        }.value
    }

    private nonisolated static func makeIncrementalLivePreviewWindowSynchronously(
        from audioURL: URL,
        storageRoot: URL,
        previousEnd: TimeInterval
    ) throws -> IncrementalLivePreviewWindow {
        let reader = try AVAudioFile(forReading: audioURL)
        let format = reader.processingFormat
        guard format.sampleRate > 0 else { throw DictationError.noAudio }
        let currentEnd = Double(reader.length) / format.sampleRate
        guard let range = DictationPreviewWindowPlanner.range(
            previousEnd: previousEnd,
            currentEnd: currentEnd) else {
            throw DictationError.noAudio
        }

        guard let frameBounds = DictationPreviewWindowPlanner.frameBounds(
            for: range,
            sampleRate: format.sampleRate,
            totalFrameCount: Int64(reader.length)) else {
            throw DictationError.noAudio
        }
        let startFrame = AVAudioFramePosition(frameBounds.lowerBound)
        let endFrame = AVAudioFramePosition(frameBounds.upperBound)

        let scratch = storageRoot.appendingPathComponent(
            previewScratchDirectoryName, isDirectory: true)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        let ext = audioURL.pathExtension.isEmpty ? "caf" : audioURL.pathExtension
        let windowURL = scratch.appendingPathComponent(
            "dictation-live-window-\(UUID().uuidString).\(ext)")
        var keepWindow = false
        defer {
            if !keepWindow { try? FileManager.default.removeItem(at: windowURL) }
        }

        reader.framePosition = startFrame
        do {
            let writer = try AVAudioFile(
                forWriting: windowURL,
                settings: reader.fileFormat.settings,
                commonFormat: format.commonFormat,
                interleaved: format.isInterleaved)
            let bufferCapacity: AVAudioFrameCount = 16_384
            guard let buffer = AVAudioPCMBuffer(
                pcmFormat: format,
                frameCapacity: bufferCapacity) else {
                throw DictationError.noAudio
            }
            var remaining = endFrame - startFrame
            var written: AVAudioFramePosition = 0
            while remaining > 0 {
                let requested = AVAudioFrameCount(min(
                    remaining,
                    AVAudioFramePosition(bufferCapacity)))
                try reader.read(into: buffer, frameCount: requested)
                guard buffer.frameLength > 0 else { break }
                try writer.write(from: buffer)
                let count = AVAudioFramePosition(buffer.frameLength)
                remaining -= count
                written += count
            }
            guard written > 0 else { throw DictationError.noAudio }
        }

        keepWindow = true
        return .init(url: windowURL, startTime: range.start, endTime: range.end)
    }

    private func startRecorder(writingTo audioURL: URL) async throws {
        recorder.stop()
        try? FileManager.default.removeItem(at: audioURL)
        do {
            try recorder.start(writingTo: audioURL)
        } catch {
            lokalbotLog("dictation recorder start retrying after: \(error.localizedDescription)")
            recorder.stop()
            try? FileManager.default.removeItem(at: audioURL)
            try await Task.sleep(for: .milliseconds(150))
            try recorder.start(writingTo: audioURL)
        }
    }

    private func prewarmSelectedModel(reason: String) {
        prewarmTask?.cancel()
        let config = settingsProvider()
        let choice = config.transcriptionModel
        let engine = services.transcriptionEngine(config)
        let session = generation
        beginModelPreparation()
        prewarmTask = Task { [weak self, choice, engine, reason, session] in
            guard let self else { return }
            do {
                try await engine.prepare { [weak self] update in
                    self?.receiveModelPreparation(update, generation: session)
                }
                guard self.generation == session, !Task.isCancelled else { return }
                self.resetModelPreparation()
                lokalbotLog("dictation prewarm ready model=\(choice.rawValue) reason=\(reason)")
            } catch is CancellationError {
            } catch {
                guard self.generation == session, !Task.isCancelled else { return }
                self.modelPreparationStatus = nil
                self.modelPreparationProgress = nil
                self.modelPreparationError = Self.modelPreparationFailureMessage
                self.onError(
                    "Could not prepare the dictation model. It will retry when recording ends.")
                self.refreshOverlay()
                lokalbotLog("dictation prewarm FAILED model=\(choice.rawValue): \(error.localizedDescription)")
            }
        }
    }

    private static let modelPreparationFailureMessage =
        "Check your connection and free disk space, then try again."

    private func beginModelPreparation() {
        let alreadyShown = shouldShowModelPreparation
        modelPreparationError = nil
        modelPreparationProgress = nil
        modelPreparationStatus = "Checking the selected speech model…"
        modelPreparationOutlastedGrace = alreadyShown
        modelPreparationGraceTask?.cancel()
        modelPreparationGraceTask = alreadyShown ? nil : Task { [weak self] in
            try? await Task.sleep(for: Self.modelPreparationGracePeriod)
            guard let self, !Task.isCancelled, self.modelPreparationStatus != nil else { return }
            self.modelPreparationOutlastedGrace = true
            self.refreshOverlay()
        }
        refreshOverlay()
    }

    private func receiveModelPreparation(
        _ update: ModelPreparationUpdate,
        generation session: Int
    ) {
        guard generation == session else { return }
        if update.status == "Ready" {
            resetModelPreparation()
            return
        }
        modelPreparationError = nil
        modelPreparationProgress = update.fractionCompleted
        modelPreparationStatus = update.status
        refreshOverlay()
    }

    private func resetModelPreparation() {
        modelPreparationStatus = nil
        modelPreparationProgress = nil
        modelPreparationError = nil
        modelPreparationOutlastedGrace = false
        modelPreparationGraceTask?.cancel()
        modelPreparationGraceTask = nil
    }

    private func discardPendingTranscriptionRetry() {
        guard let pending = pendingTranscriptionRetry else { return }
        pendingTranscriptionRetry = nil
        if !settingsProvider().dictationRetainAudio {
            try? FileManager.default.removeItem(at: pending.audioURL)
        }
    }

    private func nextAudioURL(startedAt: Date) throws -> URL {
        let dir = storageRoot.appendingPathComponent("dictations", isDirectory: true)
        try FileManager.default.createDirectory(
            at: dir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: dir.path)
        let seconds = Int(startedAt.timeIntervalSince1970)
        return dir.appendingPathComponent("dictation-\(seconds)-\(UUID().uuidString).caf")
    }

    static func sweepOrphanedDictationFiles(storageRoot: URL) {
        let dir = storageRoot.appendingPathComponent("dictations", isDirectory: true)
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: dir, includingPropertiesForKeys: nil) else { return }
        for item in items where item.lastPathComponent.hasPrefix("dictation-") && item.pathExtension == "caf" {
            try? FileManager.default.removeItem(at: item)
        }
    }

    private func startTick() {
        now = Date()
        isReceivingAudio = false
        tick = Timer.publish(every: 0.5, on: .main, in: .common)
            .autoconnect()
            .sink { [weak self] date in
                self?.now = date
                self?.refreshCaptureHealth()
            }
    }

    private func stopTick() {
        tick?.cancel()
        tick = nil
        isReceivingAudio = false
        hasMicrophoneAudio = false
    }

    private func refreshCaptureHealth() {
        guard case .recording(let startedAt) = state else {
            captureStatus = ""
            isReceivingAudio = false
            return
        }
        let health = recorder.captureHealth()
        let current = Date()
        isReceivingAudio = Self.isReceivingAudio(lastAudioWriteAt: health.lastAudioWriteAt, now: current)
        let previousStatus = captureStatus
        defer {
            if captureStatus != previousStatus, state.isRecording { refreshOverlay() }
        }
        switch health.recoveryState {
        case .healthy:
            if health.isEngineRunning,
               current.timeIntervalSince(health.lastAudioWriteAt ?? startedAt) < 6 {
                captureStatus = Self.idleMicrophoneStatus(
                    lastAudioWriteAt: health.lastAudioWriteAt, startedAt: startedAt, now: current)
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
            captureStatus = ""
            lokalbotLog("dictation microphone recovery FAILED: \(errorDescription)")
            if Self.shouldTranscribeAfterMicrophoneFailure(capturedDuration: health.duration) {
                onError("The microphone stopped, so dictation ended early. \(errorDescription)")
                finishRecordingAndTranscribe(source: "microphone-failure")
            } else {
                cancel()
                onError("Dictation stopped because the microphone could not recover: \(errorDescription)")
            }
        }
    }

    private func microphoneDidDeliverFirstAudio(generation session: Int) {
        guard generation == session, state.isRecording || isStarting, !hasMicrophoneAudio else { return }
        hasMicrophoneAudio = true
        isReceivingAudio = true
        if settingsProvider().dictationPlaysStartSound {
            Self.startSound?.play()
        }
        let sincePress = startPressedAt.map { Int(Date().timeIntervalSince($0) * 1_000) }
        lokalbotLog("dictation microphone delivered first audio press_to_audio=\(sincePress.map(String.init) ?? "?")ms")
    }

    private static let startSound: NSSound? = {
        let sound = NSSound(named: "Tink")
        sound?.volume = 0.35
        return sound
    }()

    nonisolated static func isReceivingAudio(lastAudioWriteAt: Date?, now: Date) -> Bool {
        guard let lastAudioWriteAt else { return false }
        return now.timeIntervalSince(lastAudioWriteAt) < 1
    }

    nonisolated static func idleMicrophoneStatus(
        lastAudioWriteAt: Date?, startedAt: Date, now: Date
    ) -> String {
        if let lastAudioWriteAt {
            return now.timeIntervalSince(lastAudioWriteAt) >= 2 ? "No audio from the microphone" : ""
        }
        return now.timeIntervalSince(startedAt) >= 2 ? "Waiting for the microphone" : ""
    }

    nonisolated static func shouldTranscribeAfterMicrophoneFailure(capturedDuration: TimeInterval) -> Bool {
        capturedDuration >= 1
    }

    private func refreshOverlay() {
        overlay.update(
            for: self,
            visible: settingsProvider().dictationShowOverlay || modelPreparationError != nil
                || deliveryNotice != nil || problemNotice != nil)
    }
}

private final class BoundedContextWaitBox: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<DictationScreenContext?, Never>?
    private var timer: Task<Void, Never>?
    private var resumed = false
    private var pendingResult: DictationScreenContext??

    func attachTimer(_ timer: Task<Void, Never>) {
        let cancelNow: Bool = lock.withLock {
            if resumed { return true }
            self.timer = timer
            return false
        }
        if cancelNow { timer.cancel() }
    }

    func install(_ continuation: CheckedContinuation<DictationScreenContext?, Never>) {
        let ready: DictationScreenContext?? = lock.withLock {
            if let pending = pendingResult {
                resumed = true
                return pending
            }
            self.continuation = continuation
            return nil
        }
        if let ready {
            continuation.resume(returning: ready)
        }
    }

    func resume(with value: DictationScreenContext?) {
        let (target, timerToCancel): (CheckedContinuation<DictationScreenContext?, Never>?, Task<Void, Never>?) = lock.withLock {
            guard !resumed else { return (nil, nil) }
            resumed = true
            let timerToCancel = timer
            timer = nil
            if let continuation {
                self.continuation = nil
                return (continuation, timerToCancel)
            }
            pendingResult = .some(value)
            return (nil, timerToCancel)
        }
        timerToCancel?.cancel()
        target?.resume(returning: value)
    }
}

private final class DictationASRResultBox: @unchecked Sendable {
    private let lock = NSLock()
    private var result: Result<DictationCoordinator.TranscriptionOutcome, Error>?

    func store(_ result: Result<DictationCoordinator.TranscriptionOutcome, Error>) {
        lock.lock()
        self.result = result
        lock.unlock()
    }

    func resolve() throws -> DictationCoordinator.TranscriptionOutcome {
        lock.lock()
        let result = self.result
        lock.unlock()
        guard let result else { throw CancellationError() }
        return try result.get()
    }
}

private enum DictationError: LocalizedError {
    case noAudio
    case noSpeech

    var errorDescription: String? {
        switch self {
        case .noAudio: "Recording was too short to transcribe."
        case .noSpeech: "No speech detected."
        }
    }
}

private final class ResumeOnce<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Value, Never>?

    init(_ continuation: CheckedContinuation<Value, Never>) {
        self.continuation = continuation
    }

    func resume(_ value: Value) {
        lock.lock()
        let continuation = self.continuation
        self.continuation = nil
        lock.unlock()
        continuation?.resume(returning: value)
    }
}
