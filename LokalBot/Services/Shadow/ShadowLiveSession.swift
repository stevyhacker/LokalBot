import AppKit
import Foundation

@MainActor
final class ShadowLiveSession {
    typealias Answer = @MainActor (ShadowLiveScene, String, String?, ShadowLiveModel?) async throws -> String

    private struct Binding {
        let permit: ShadowPermit
        let task: Task<ShadowNativeTarget, Error>

        func revoke() {
            permit.cancel()
            task.cancel()
        }
    }

    private let overlay: ShadowLocalPanel
    private let requestMic: () async -> Bool
    private let makeInput: () throws -> MicrophoneInput
    private let model: ShadowLiveModel?
    private let makeDraft: ShadowLocalSession.Draft
    private let revise: ShadowLocalSession.Revision
    private let answer: Answer
    private let openMeeting: @MainActor (UUID) -> Void
    private let allowed: () -> Bool
    private let end: (ShadowLiveSession, Error) -> Void
    private var microphone: ShadowMicrophone?
    private var monitor: Task<Void, Never>?
    private var reader: Task<Void, Never>?
    private var warmup: Task<Void, Error>?
    private var speech: Task<String, Error>?
    private var work: Task<Void, Never>?
    private var activation: NSObjectProtocol?
    private var listener: Any?
    private var window: ShadowLiveWindow?
    private var native: ShadowDocument.Origin?
    private var scene: ShadowLiveScene?
    private var binding: Binding?
    private let input = ShadowInputSnapshot()
    private var draft: ShadowLocalDraft?
    private var last: ShadowControl?
    private var exchange: (question: String, answer: String, frame: ShadowLiveScene.Frame)?
    private var pages = ShadowLivePages()
    private var token = UUID()
    private var pageID = UUID()
    private var control = false
    private var meetings = false
    private var ended = false
    private var checked = ContinuousClock.now
    private var mayConfirm = false

    var listening: Bool { microphone != nil }

    init(
        model: ShadowLiveModel?, overlay: ShadowLocalPanel, requestMic: @escaping () async -> Bool,
        makeInput: @escaping () throws -> MicrophoneInput, makeDraft: @escaping ShadowLocalSession.Draft,
        revise: @escaping ShadowLocalSession.Revision, answer: @escaping Answer,
        openMeeting: @escaping @MainActor (UUID) -> Void, allowed: @escaping () -> Bool,
        end: @escaping (ShadowLiveSession, Error) -> Void
    ) {
        self.model = model
        self.overlay = overlay
        self.requestMic = requestMic
        self.makeInput = makeInput
        self.makeDraft = makeDraft
        self.revise = revise
        self.answer = answer
        self.openMeeting = openMeeting
        self.allowed = allowed
        self.end = end
    }

    func start(settings: AppSettings) {
        do {
            guard settings.shadowEnabled, settings.shadowLocalEnabled, settings.shadowLiveEnabled, allowed() else {
                throw ShadowControlError.restricted
            }
            let owner = try ShadowLiveWindow.Owner(settings: settings)
            let engine = try QwenASREngine.installedForCommands(preferred: settings.transcriptionModel)
            control = settings.shadowControlEnabled
            meetings = control && settings.shadowMeetingsEnabled
            native = try? ShadowDocument.Origin(settings: settings)
            observe(pid: owner.pid)
            show("Starting…")
            monitor = Task { [weak self] in
                guard let self else { return }
                do {
                    guard await requestMic() else { throw ShadowControlError.microphone }
                    try verify(pid: owner.pid)
                    warmup = Task { [weak self] in
                        do {
                            try await engine.prepareLocalCommand()
                        } catch {
                            self?.finish(error)
                            throw error
                        }
                    }
                    let bound = try await ShadowLiveWindow.bind(owner)
                    try verify(pid: owner.pid)
                    window = bound
                    scene = try await bound.capture(previous: nil)
                    try verify(pid: owner.pid)
                    try await bound.check()
                    try verify(pid: owner.pid)
                    checked = .now
                    microphone = try ShadowMicrophone(input: makeInput())
                    readWindow(bound)
                    show("Listening…", examples: true)
                    try await listen(engine, pid: owner.pid)
                    finish(ShadowControlError.cancelled)
                } catch {
                    finish(error)
                }
            }
        } catch {
            finish(error)
        }
    }

    private func observe(pid: pid_t) {
        activation = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { [weak self] note in
            guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                  app.processIdentifier != pid else { return }
            Task { @MainActor in self?.finish(ShadowControlError.cancelled) }
        }
        let origin = NSEvent.mouseLocation
        listener = NSEvent.addGlobalMonitorForEvents(
            matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel, .mouseMoved]
        ) { [weak self] event in
            if event.type == .mouseMoved {
                let current = NSEvent.mouseLocation
                let dx = current.x - origin.x
                let dy = current.y - origin.y
                guard dx * dx + dy * dy > 24 * 24 else { return }
            }
            self?.finish(ShadowControlError.cancelled)
        }
    }

    private func finish(_ error: Error) {
        guard !ended else { return }
        shutdown()
        end(self, error)
    }

    func shutdown() {
        guard !ended else { return }
        ended = true
        token = UUID()
        binding?.revoke()
        binding = nil
        reader?.cancel()
        warmup?.cancel()
        warmup = nil
        speech?.cancel()
        speech = nil
        work?.cancel()
        monitor?.cancel()
        microphone?.cancel()
        microphone = nil
        work = nil
        monitor = nil
        reader = nil
        scene = nil
        exchange = nil
        draft = nil
        pages = ShadowLivePages()
        window = nil
        if let activation { NSWorkspace.shared.notificationCenter.removeObserver(activation) }
        if let listener { NSEvent.removeMonitor(listener) }
        activation = nil
        listener = nil
        overlay.hide()
    }

    private func verify(pid: pid_t) throws {
        try Task.checkCancellation()
        try input.check()
        try ShadowDocument.checkSession()
        guard !ended, allowed(), NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            throw ShadowControlError.cancelled
        }
        guard CGPreflightScreenCaptureAccess() else { throw ShadowControlError.missingScreen }
    }

    private func readWindow(_ bound: ShadowLiveWindow) {
        reader = Task { [weak self] in
            while let self, !ended, !Task.isCancelled {
                do {
                    let next = ContinuousClock.now + .milliseconds(160)
                    let update = try await bound.capture(previous: scene)
                    try verify(pid: bound.owner.pid)
                    scene = update
                    checked = .now
                    try await Task.sleep(until: next, clock: .continuous)
                } catch {
                    finish(error)
                    return
                }
            }
        }
    }

    private func listen(_ engine: QwenASREngine, pid: pid_t) async throws {
        let started = ContinuousClock.now
        var activity = started
        var received = started
        var verified = started
        var endpoint = ShadowSpeechEndpoint()
        while !ended, let microphone, ContinuousClock.now < started + .seconds(900),
              ContinuousClock.now < activity + .seconds(90) {
            let now = ContinuousClock.now
            if now >= verified + .milliseconds(70) {
                try verify(pid: pid)
                verified = now
            }
            guard now < received + .seconds(2) else {
                throw ShadowControlError.microphone
            }
            guard now < checked + .seconds(2), overlay.isVisible else {
                throw ShadowControlError.unavailable
            }
            let audio = try microphone.takePending()
            if !audio.isEmpty { received = now }
            for event in endpoint.feed(audio) {
                activity = now
                switch event {
                case .began:
                    begin(earliest: now - .seconds(Double(audio.count) / 16_000) - .milliseconds(60))
                case .candidate(let samples):
                    speech?.cancel()
                    let sourceDraft = draft?.source == nil ? nil : draft
                    speech = Task { [warmup] in
                        try await warmup?.value
                        try Task.checkCancellation()
                        let text = try await engine.transcribeLocalCommand(samples: samples)
                        guard let sourceDraft, ShadowLiveIntent.parse(text, reviewing: true) == .edit,
                              sourceDraft.sentenceEdit(text) == nil else { return text }
                        let names = sourceDraft.revisionVocabulary
                        guard !names.isEmpty else { return text }
                        let candidate = try? await engine.transcribeLocalCommand(samples: samples, vocabulary: names)
                        try Task.checkCancellation()
                        guard let candidate, ShadowLiveIntent.nameCorrection(text, candidate, names) else { return text }
                        return candidate
                    }
                case .resumed:
                    speech?.cancel()
                    speech = nil
                case .rejected:
                    speech?.cancel()
                    speech = nil
                    retry(.unsupported)
                case .utterance:
                    guard let speech else { throw ShadowControlError.microphone }
                    transcribe(speech)
                }
            }
            try await Task.sleep(for: .milliseconds(12))
        }
    }

    private func begin(earliest: ContinuousClock.Instant) {
        token = UUID()
        speech?.cancel()
        speech = nil
        work?.cancel()
        mayConfirm = draft != nil && pages.confirmable(at: earliest)
        pages.present(nil)
        if draft == nil {
            binding?.revoke()
            binding = nil
            if let native {
                let permit = ShadowPermit(control: control)
                let task = Task.detached(priority: .userInitiated) {
                    try ShadowNativeTarget(origin: native, permit: permit)
                }
                binding = Binding(permit: permit, task: task)
            }
        }
        show("Listening to you…")
    }

    private func validate(_ id: UUID) async throws {
        guard id == token, let window, !ended else { throw ShadowControlError.cancelled }
        try verify(pid: window.owner.pid)
        try await window.check()
        guard id == token, !ended else { throw ShadowControlError.cancelled }
        try verify(pid: window.owner.pid)
    }

    private func transcribe(_ candidate: Task<String, Error>) {
        show("Transcribing")
        let id = token
        work = Task { [weak self] in
            guard let self, !ended else { return }
            do {
                let text = try await candidate.value
                guard id == token, !ended else { return }
                speech = nil
                let intent = ShadowLiveIntent.parse(text, reviewing: draft != nil, last: last)
                last = nil
                if intent == .end { return finish(ShadowControlError.cancelled) }
                try await validate(id)
                try await handle(intent, text: text, id: id)
            } catch {
                guard id == token, !ended, !Task.isCancelled else { return }
                let issue = error as? ShadowControlError ?? .unavailable
                switch issue {
                case .unsupported, .noMeeting, .ambiguous, .missingWriter, .unavailable:
                    retry(issue)
                default:
                    finish(error)
                }
            }
        }
    }

    private func retry(_ issue: ShadowControlError) {
        last = nil
        exchange = nil
        if draft != nil {
            show("Still waiting for confirmation.", reading: true)
        } else {
            binding?.revoke()
            binding = nil
            pages = ShadowLivePages()
            show(issue.message, examples: true)
        }
    }
}

extension ShadowLiveSession {
    private func handle(_ intent: ShadowLiveIntent, text: String, id: UUID) async throws {
        if ![.ask, .insertAnswer, .next, .previous].contains(intent) {
            exchange = nil
        }
        switch intent {
        case .end: finish(ShadowControlError.cancelled)
        case .discard:
            draft = nil
            binding?.revoke()
            binding = nil
            pages = ShadowLivePages()
            show("Listening…", examples: true)
        case .source:
            guard meetings, let source = draft?.source else { throw ShadowControlError.unsupported }
            finish(ShadowControlError.cancelled)
            openMeeting(source.id)
        case .next, .previous:
            guard !pages.pages.isEmpty else { throw ShadowControlError.unsupported }
            pages.navigate(forward: intent == .next)
            readPage()
        case .select(let motion):
            guard control, let binding else { throw ShadowControlError.unsupported }
            pages = ShadowLivePages()
            let target = try await binding.task.value
            try await validate(id)
            try await execute(.select(motion), bound: binding, target: target, id: id)
        case .point(let label):
            binding?.revoke()
            binding = nil
            pages = ShadowLivePages()
            guard let scene, let window else { throw ShadowControlError.unavailable }
            let location = try scene.locate(label, in: window.inspection.rect)
            show("Found in this window", marker: location)
        case .insertAnswer:
            guard let binding, let exchange else { throw ShadowControlError.unsupported }
            self.exchange = nil
            let target = try await binding.task.value
            try await validate(id)
            let plan = try ShadowPlan(
                command: .insert(exchange.answer), control: control, canInsert: target.canInsert, meetings: meetings)
            try await act(plan, bound: binding, target: target, id: id)
        case .ask:
            guard let scene else { throw ShadowControlError.unavailable }
            binding?.revoke()
            binding = nil
            pages = ShadowLivePages()
            show("Reading the window…")
            let prior = exchange.map { "\($0.question)\n\($0.answer)" }
            let context = scene.since(exchange?.frame)
            exchange = nil
            let response = try await answer(context, text, prior, model)
            try await validate(id)
            guard ShadowCommand.validDraft(response) else { throw ShadowControlError.unavailable }
            exchange = (text, response, scene.current)
            pages = ShadowLivePages(response)
            readPage()
        case .command(let command):
            pages = ShadowLivePages()
            guard let binding else { throw ShadowControlError.unsupported }
            let target = try await binding.task.value
            try await validate(id)
            let plan = try ShadowPlan(command: command, control: control, canInsert: target.canInsert, meetings: meetings)
            try await act(plan, bound: binding, target: target, id: id)
        case .confirm:
            guard mayConfirm, let draft, let binding else { throw ShadowControlError.unsupported }
            let target = try await binding.task.value
            try await validate(id)
            self.draft = nil
            pages = ShadowLivePages()
            try await execute(.insert(draft.text), bound: binding, target: target, id: id)
        case .edit:
            guard let draft, let binding else { throw ShadowControlError.unsupported }
            let target = try await binding.task.value
            try await check(target, bound: binding, id: id)
            show("Revising…")
            let updated = try await revise(draft, text, model) {}
            try await check(target, bound: binding, id: id)
            review(updated)
        case .unknown: throw ShadowControlError.unsupported
        }
    }

    private func check(_ target: ShadowNativeTarget, bound: Binding, id: UUID) async throws {
        try await Task.detached(priority: .userInitiated) { [input] in
            try target.check(permit: bound.permit, input: input)
        }.value
        try await validate(id)
    }

    private func act(_ plan: ShadowPlan, bound: Binding, target: ShadowNativeTarget, id: UUID) async throws {
        switch plan {
        case .ready(let action):
            try await execute(action, bound: bound, target: target, id: id)
        case .review(let text):
            try await check(target, bound: bound, id: id)
            review(ShadowLocalDraft(text: text, source: nil))
        case .draft(let query, let yesterday):
            try await check(target, bound: bound, id: id)
            show("Drafting from local notes…")
            let content = try await makeDraft(query, yesterday, model)
            try await check(target, bound: bound, id: id)
            review(content)
        }
    }

    private func execute(_ action: ShadowAction, bound: Binding, target: ShadowNativeTarget, id: UUID) async throws {
        let result = try await Task.detached(priority: .userInitiated) { [input] in
            try target.perform(action, permit: bound.permit, input: input)
        }.value
        guard id == token, !ended else { return }
        binding = nil
        switch action {
        case .locate(let control), .change(let control, _): last = control
        case .insert, .select: last = nil
        }
        switch result {
        case .verified(let label): show(label, examples: true)
        case .located(let label, let rect): show(label, marker: rect, examples: true)
        }
    }

    private func review(_ content: ShadowLocalDraft) {
        draft = content
        pages = ShadowLivePages(content.text)
        readPage()
    }

    private func readPage() {
        show(draft == nil ? "On screen" : "Check the text and destination.", reading: true)
    }

    private func show(_ title: String, marker: CGRect? = nil, examples: Bool = false, reading: Bool = false) {
        guard !ended else { return }
        let page = UUID()
        pageID = page
        if reading { pages.present(page) }
        let frame = ShadowLiveDisplay(
            title: title, control: control, destination: window?.inspection.title ?? "",
            content: reading ? pages.current : "", source: draft?.source?.label, marker: marker,
            reviewing: reading && draft != nil, examples: examples,
            index: reading ? pages.index : 0, count: reading ? pages.pages.count : 0)
        overlay.live(frame, stop: { [weak self] in self?.finish(ShadowControlError.cancelled) }) { [weak self] in
            guard let self, !ended, pageID == page, reading else { return }
            pages.rendered(page)
        }
    }
}
