import AppKit
import Foundation

@MainActor
final class ShadowLocalSession {
    typealias Draft = @MainActor (String, Bool, ShadowLiveModel?) async throws -> ShadowLocalDraft

    typealias Revision = @MainActor (
        ShadowLocalDraft, String, ShadowLiveModel?, @MainActor () -> Void
    ) async throws -> ShadowLocalDraft

    private let requestMic: () async -> Bool
    private let makeInput: () throws -> MicrophoneInput
    private let makeDraft: Draft
    private let revise: Revision
    private let openMeeting: @MainActor (UUID) -> Void
    private let answer: ShadowLiveSession.Answer
    private var live: ShadowLiveSession?
    private var editing: ShadowLocalDraft?
    private var shortcut = ""
    private let allowed: () -> Bool
    private let overlay = ShadowLocalPanel()
    private var permit: ShadowPermit?
    private var bound: Task<ShadowNativeTarget, Error>?
    private var work: Task<Void, Never>?
    private var warmup: Task<Void, Error>?
    private var monitor: Task<Void, Never>?
    private var interruption: Any?
    private var activation: NSObjectProtocol?
    private var microphone: ShadowMicrophone?
    private var engine: QwenASREngine?
    private var held = false
    private var meetings = false
    private var displaying = false

    var active: Bool { permit != nil || live != nil }
    var visible: Bool { active || displaying }
    var listening: Bool { microphone != nil || live?.listening == true }

    init(
        requestMic: @escaping () async -> Bool, makeInput: @escaping () throws -> MicrophoneInput,
        makeDraft: @escaping Draft, revise: @escaping Revision,
        openMeeting: @escaping @MainActor (UUID) -> Void,
        answer: @escaping ShadowLiveSession.Answer = { _, _, _, _ in throw ShadowControlError.restricted },
        allowed: @escaping () -> Bool
    ) {
        self.requestMic = requestMic
        self.makeInput = makeInput
        self.makeDraft = makeDraft
        self.revise = revise
        self.openMeeting = openMeeting
        self.answer = answer
        self.allowed = allowed
    }

    func press(settings: AppSettings, selectModel: @MainActor (ShadowLiveModel) -> ShadowLiveModel?) {
        if live != nil {
            cancel()
            return
        }
        if held { return }
        if let grant = permit {
            guard let editing, editing.source != nil, overlay.isKeyWindow,
                  let bound, meetings, allowed(), settings.shadowMeetingsEnabled,
                  ShadowCommand.validDraft(editing.text) else {
                cancel()
                return
            }
            overlay.hide()
            beginHold(settings: settings, grant: grant, binding: bound)
            return
        }
        cancel()
        guard settings.shadowEnabled, settings.shadowLocalEnabled, allowed() else { return }
        overlay.language = settings.appLanguage
        if settings.shadowLiveEnabled {
            let session = ShadowLiveSession(
                model: selectModel(settings.shadowLiveModel),
                overlay: overlay, requestMic: requestMic, makeInput: makeInput, makeDraft: makeDraft,
                revise: revise, answer: answer, openMeeting: openMeeting, allowed: allowed
            ) { [weak self] session, error in
                guard self?.live === session else { return }
                self?.finish(.failure(error))
            }
            live = session
            session.start(settings: settings)
            return
        }
        let origin: ShadowDocument.Origin
        do {
            origin = try ShadowDocument.Origin(settings: settings)
        } catch {
            finish(.failure(error))
            return
        }
        let grant = ShadowPermit(control: settings.shadowControlEnabled)
        permit = grant
        shortcut = settings.shadowShortcut.displayLabel
        meetings = grant.control && settings.shadowMeetingsEnabled
        let binding = Task.detached(priority: .userInitiated) {
            try ShadowNativeTarget(origin: origin, permit: grant)
        }
        bound = binding
        observe(origin: origin, grant: grant)
        beginHold(settings: settings, grant: grant, binding: binding)
    }

    private func beginHold(
        settings: AppSettings, grant: ShadowPermit, binding: Task<ShadowNativeTarget, Error>
    ) {
        held = true
        let threshold = ContinuousClock.now + .milliseconds(300)
        let preferred = settings.transcriptionModel
        run(grant) { session in
            _ = try await binding.value
            try await Task.sleep(until: threshold, clock: .continuous)
            try grant.check()
            guard session.held else { return }
            let engine = try QwenASREngine.installedForCommands(preferred: preferred)
            guard await session.requestMic() else { throw ShadowControlError.microphone }
            try grant.check()
            guard session.held && session.allowed() else { throw ShadowControlError.cancelled }
            session.engine = engine
            session.microphone = try ShadowMicrophone(input: session.makeInput())
            session.warmup = Task { try await engine.prepareLocalCommand() }
            session.status("Listening… Release to run", symbol: "waveform")
            let startedMic = ContinuousClock.now
            let deadline = startedMic + .seconds(15)
            while ContinuousClock.now < deadline {
                try await Task.sleep(for: .milliseconds(100))
                try grant.check()
                guard session.held && session.allowed() else { throw ShadowControlError.cancelled }
                if ContinuousClock.now >= startedMic + .milliseconds(2_500),
                   session.microphone?.hasAudio() != true {
                    throw ShadowControlError.microphone
                }
            }
            throw ShadowControlError.cancelled
        }
    }

    func release() {
        guard held, let grant = permit, let binding = bound else { return }
        held = false
        work?.cancel()
        if let microphone, let engine {
            self.microphone = nil
            let input = ShadowInputSnapshot()
            let audio = Result { try microphone.finish() }
            status("Transcribing", symbol: "waveform")
            run(grant) { session in
                let samples = try audio.get()
                try await session.warmup?.value
                try grant.check()
                try input.check()
                let transcript = try await engine.transcribeLocalCommand(
                    samples: samples, vocabulary: session.editing?.revisionVocabulary)
                let target = try await binding.value
                if let draft = session.editing {
                    try await session.reviseDraft(draft, transcript, target: target, grant: grant, input: input)
                } else {
                    guard let command = ShadowCommand.parse(transcript) else { throw ShadowControlError.unsupported }
                    try await session.process(command, target: target, grant: grant, input: input)
                }
            }
        } else {
            run(grant) { session in
                let target = try await binding.value
                try grant.check()
                session.prompt(target, grant: grant, draft: session.editing)
            }
        }
    }

    func cancel() {
        live?.shutdown()
        live = nil
        permit?.cancel()
        permit = nil
        work?.cancel()
        monitor?.cancel()
        warmup?.cancel()
        bound?.cancel()
        microphone?.cancel()
        work = nil
        monitor = nil
        warmup = nil
        bound = nil
        engine = nil
        microphone = nil
        held = false
        editing = nil
        meetings = false
        displaying = false
        if let interruption { NSEvent.removeMonitor(interruption) }
        if let activation { NSWorkspace.shared.notificationCenter.removeObserver(activation) }
        interruption = nil
        activation = nil
        overlay.hide()
    }

    private func observe(origin: ShadowDocument.Origin, grant: ShadowPermit) {
        activation = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { [weak self] note in
            guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                  app.processIdentifier != origin.pid else { return }
            grant.cancel()
            Task { @MainActor in if self?.permit === grant { self?.cancel() } }
        }
        interruption = NSEvent.addGlobalMonitorForEvents(
            matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel, .mouseMoved]
        ) { [weak self] event in
            if event.type == .keyDown && event.isARepeat { return }
            if event.type == .mouseMoved && self?.overlay.isKeyWindow == true { return }
            grant.cancel()
            if self?.permit === grant { self?.cancel() }
        }
        monitor = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(100))
                guard let self, self.permit === grant else { return }
                do {
                    try grant.check()
                    try ShadowDocument.checkSession()
                    guard self.allowed(), NSWorkspace.shared.frontmostApplication?.processIdentifier == origin.pid else {
                        throw ShadowControlError.changed
                    }
                } catch {
                    self.cancel()
                    return
                }
            }
        }
    }

    private func run(
        _ grant: ShadowPermit, operation: @escaping @MainActor (ShadowLocalSession) async throws -> Void
    ) {
        work = Task { [weak self] in
            guard let self, self.permit === grant else { return }
            do {
                try grant.check()
                try await operation(self)
            } catch {
                guard self.permit === grant, !Task.isCancelled else { return }
                self.finish(.failure(error))
            }
        }
    }

    private func status(_ message: String, symbol: String) {
        overlay.status(message, symbol: symbol) { [weak self] in self?.cancel() }
    }

    private func finish(_ result: Result<ShadowReceipt, Error>) {
        cancel()
        switch result {
        case .success(let receipt): overlay.result(receipt)
        case .failure(let error):
            let issue = error as? ShadowControlError ?? .unavailable
            guard issue != .cancelled else { return }
            overlay.status(issue.message, symbol: "exclamationmark.circle")
        }
        displaying = true
        work = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(3)) } catch { return }
            self?.cancel()
        }
    }
}

extension ShadowLocalSession {
    private func prompt(
        _ target: ShadowNativeTarget, grant: ShadowPermit, draft: ShadowLocalDraft? = nil, retry: Bool = false
    ) {
        let hint: String
        editing = draft?.source == nil ? nil : draft
        if draft != nil {
            hint = overlay.language.localized("Check the text and destination.")
        } else {
            let examples = target.examples(control: grant.control, meetings: meetings)
            if examples.isEmpty {
                hint = overlay.language.localized("No supported controls here.")
            } else if retry {
                hint = overlay.language.localized("Use a supported document command.") + "  “\(examples[0])”"
            } else {
                hint = examples.map { "“\($0)”" }.joined(separator: "   ·   ")
            }
        }
        overlay.prompt(
            destination: target.destination, control: grant.control, hint: hint, draft: draft, shortcut: shortcut
        ) { [weak self] in
            guard let self, self.permit === grant, self.meetings, self.allowed(), self.overlay.isKeyWindow,
                  (try? grant.check()) != nil, let id = draft?.source?.id else { return }
            self.cancel()
            self.openMeeting(id)
        } edit: { [weak self] value in
            guard let self, self.permit === grant else { return }
            self.editing?.text = value
        } send: { [weak self] text, direction in
            guard let self, self.permit === grant else { return }
            self.editing = nil
            let input = ShadowInputSnapshot()
            self.overlay.hide()
            self.run(grant) { session in
                if let direction {
                    guard var original = draft, original.source != nil else { throw ShadowControlError.restricted }
                    original.text = text
                    try await session.reviseDraft(original, direction, target: target, grant: grant, input: input)
                } else if draft != nil {
                    try await session.execute(.insert(text), target: target, grant: grant, input: input)
                } else if let command = ShadowCommand.parse(text) {
                    try await session.process(command, target: target, grant: grant, input: input)
                } else {
                    try await session.check(target, grant: grant, input: input)
                    session.prompt(target, grant: grant, retry: true)
                }
            }
        } stop: { [weak self] in self?.cancel() }
    }

    private func reviseDraft(
        _ draft: ShadowLocalDraft, _ instruction: String, target: ShadowNativeTarget,
        grant: ShadowPermit, input: ShadowInputSnapshot
    ) async throws {
        try await check(target, grant: grant, input: input)
        let revised = try await revise(draft, instruction, nil) {
            self.status("Revising…", symbol: "pencil")
        }
        try await check(target, grant: grant, input: input)
        prompt(target, grant: grant, draft: revised)
    }

    private func check(_ target: ShadowNativeTarget, grant: ShadowPermit, input: ShadowInputSnapshot) async throws {
        try await Task.detached(priority: .userInitiated) {
            try target.check(permit: grant, input: input)
        }.value
        try grant.check()
        try input.check()
    }

    private func process(
        _ command: ShadowCommand, target: ShadowNativeTarget, grant: ShadowPermit, input: ShadowInputSnapshot
    ) async throws {
        let plan = try ShadowPlan(
            command: command, control: grant.control, canInsert: target.canInsert, meetings: meetings)
        switch plan {
        case .ready(let action):
            try await execute(action, target: target, grant: grant, input: input)
        case .review(let text):
            try await check(target, grant: grant, input: input)
            prompt(target, grant: grant, draft: ShadowLocalDraft(
                text: text, source: nil))
        case .draft(let query, let yesterday):
            try await check(target, grant: grant, input: input)
            status("Drafting from local notes…", symbol: "text.badge.plus")
            let draft = try await makeDraft(query, yesterday, nil)
            try await check(target, grant: grant, input: input)
            prompt(target, grant: grant, draft: draft)
        }
    }

    private func execute(
        _ action: ShadowAction, target: ShadowNativeTarget, grant: ShadowPermit, input: ShadowInputSnapshot
    ) async throws {
        try grant.check()
        guard allowed() else { throw ShadowControlError.cancelled }
        let receipt = try await Task.detached(priority: .userInitiated) {
            try target.perform(action, permit: grant, input: input)
        }.value
        try grant.check()
        finish(.success(receipt))
    }
}

extension ShadowControlError {
    var message: String {
        switch self {
        case .cancelled: "Stopped"
        case .restricted: "This window or source is private."
        case .unavailable: "Check accessibility and installed models."
        case .changed: "The target or input changed. Try again."
        case .unsupported: "Use an exact command in TextEdit or Preview with a supported native control."
        case .ambiguous: "More than one match."
        case .unverified: "Change unconfirmed. Check the document before trying again."
        case .missingScreen: "Allow Screen Recording for hands-free sessions."
        case .missingSpeech: "Install a Qwen3-ASR model in Settings to use voice, or tap the shortcut to type."
        case .missingWriter: "Install a built-in writing model in Settings to draft from a meeting."
        case .noMeeting: "No completed meeting with notes matched that title."
        case .missingAccessibility: "Allow Accessibility for LokalBot in System Settings to use Local Shadow."
        case .microphone: "No usable speech. Check microphone access and hold until Listening appears."
        }
    }
}
