import Foundation

enum DictationTextPreparation {
    struct Result {
        let text: String
        let compositionModel: String?
        var sourceTitles: [String] = []
        var contextIsCurrent: @MainActor () -> Bool = { true }
        var contextUse: DictationContextUse?
        var screenSource: DictationScreenContext?
    }

    static let composeOptions = TextGenerationOptions(maxTokens: 4_096, reasoning: .off, temperature: 0.2)

    @MainActor
    static func prepare(
        speech: String,
        settings: AppSettings,
        screenContext: () async -> DictationScreenContext?,
        optionalScreenContext: (() async -> DictationScreenContext?)? = nil,
        screenSeededASR: Bool = false,
        visibleContext: () async -> CotypingVisibleContext.Snapshot? = { nil },
        memoryContext: (CotypingField, AppSettings) async -> CotypingMemoryContextProvider.Snapshot = { _, _ in .empty },
        currentSettings: @escaping () -> AppSettings? = { nil },
        validateVisibleContext: (CotypingVisibleContext.Snapshot) async -> Bool = { _ in false },
        validateScreenContext: (DictationScreenContext) async -> Bool = { _ in false },
        windowTextPolicy: DictationWindowTextPolicy = .production,
        routing: DictationRequestRouting = .production,
        cleanupPrompt: DictationCleanupPrompt = .production,
        wordLock: DictationWordLock = .production,
        makeEngine: (AppSettings) async throws -> TextEngine
    ) async throws -> Result {
        try Task.checkCancellation()
        guard settings.dictationIntent == .compose else {
            return Result(text: speech, compositionModel: nil)
        }
        func permissionsCurrent() -> Bool {
            DictationGrounding.permissionsMatch(settings, currentSettings() ?? settings)
        }
        guard permissionsCurrent() else { throw DictationComposeError.contextChanged }
        let usesContext = DictationGrounding.requestsContext(speech, routing: routing)
        let cleansAsData = !usesContext && cleanupPrompt == .transcriptAsData
        var context: DictationScreenContext?
        if settings.dictationUseScreenContext {
            if usesContext || screenSeededASR {
                context = await screenContext()
            } else if cleansAsData {
                if let optionalScreenContext {
                    context = await optionalScreenContext()
                } else {
                    context = await screenContext()
                }
            }
        }
        try Task.checkCancellation()
        guard permissionsCurrent() else { throw DictationComposeError.contextChanged }
        var screenTerms = cleansAsData
            ? context.map { DictationScreenVocabulary.cleanupTerms(from: $0, spokenText: speech) } ?? []
            : []
        if screenSeededASR {
            guard let context, context.draftExcluded, await validateScreenContext(context),
                  permissionsCurrent() else { throw DictationComposeError.contextChanged }
        }
        let visible = usesContext && settings.dictationUseVisibleContext ? await visibleContext() : nil
        try Task.checkCancellation()
        guard permissionsCurrent() else { throw DictationComposeError.contextChanged }
        let selectedSettings = DictationGrounding.memorySettings(settings)
        let memory = usesContext && CotypingMemoryContext.Policy(settings: selectedSettings).enabled
            ? await memoryContext(DictationGrounding.field(speech: speech, screen: context, visible: visible), selectedSettings)
            : .empty
        let isCurrent = {
            permissionsCurrent() && memory.isCurrent(settings: DictationGrounding.memorySettings(currentSettings() ?? settings))
        }
        func usesScreenForGeneration() -> Bool {
            screenSeededASR || (usesContext ? (context != nil) : !screenTerms.isEmpty)
        }
        func validate(canDropOptionalScreen: Bool) async throws {
            try Task.checkCancellation()
            guard isCurrent() else { throw DictationComposeError.contextChanged }
            if let visible, !(await validateVisibleContext(visible)) { throw DictationComposeError.contextChanged }
            if usesScreenForGeneration(), let screen = context, !(await validateScreenContext(screen)) {
                if canDropOptionalScreen && !usesContext && !screenSeededASR {
                    context = nil
                    screenTerms = []
                } else {
                    throw DictationComposeError.contextChanged
                }
            }
            try Task.checkCancellation()
            guard isCurrent() else { throw DictationComposeError.contextChanged }
        }
        try await validate(canDropOptionalScreen: true)
        let engine = try await makeEngine(settings)
        try await validate(canDropOptionalScreen: true)
        let profile = DictationComposeProfile(personalization: settings.cotypingPersonalization)
        let system = cleansAsData
            ? DictationCleanupPromptText.system(profile: profile, screenTerms: screenTerms)
            : DictationComposePrompt.system
        let prompt = cleansAsData
            ? DictationCleanupPromptText.userPrompt(spokenText: speech)
            : DictationComposePrompt.userPrompt(
                spokenText: speech, context: usesContext ? context : nil, profile: profile,
                visibleContext: visible?.text, memoryContext: memory.selection.text,
                windowTextPolicy: windowTextPolicy)
        let output = try await engine.generate(system: system, prompt: prompt, context: [],
                                               options: Self.composeOptions)
        try await validate(canDropOptionalScreen: false)
        let written = cleansAsData
            ? DictationCleanupPromptText.normalizedOutput(output, spokenText: speech)
            : DictationComposePrompt.normalizedOutput(output)
        let screen = usesContext ? context : nil
        let text = !cleansAsData && DictationComposePrompt.isFencedCode(output)
            ? DictationComposePrompt.removingEchoedTitle(written, spokenText: speech, context: screen)
            : DictationComposePrompt.insertableText(written, spokenText: speech, context: screen)
        guard !text.isEmpty else { throw DictationComposeError.emptyOutput }
        let locked = cleansAsData
            ? wordLock.kept(spoken: speech, cleaned: text, glossary: profile.glossary, screenTerms: screenTerms)
            : (text: text, broken: [])
        if !locked.broken.isEmpty {
            lokalbotLog("dictation word lock kept the transcript reasons=\(locked.broken.map(\.rawValue).joined(separator: ","))")
        } else if locked.text != text {
            lokalbotLog("dictation word lock restored spoken digits")
        }
        let contextUse = DictationContextUse(
            wasWritingRequest: usesContext,
            focusedWindow: usesContext && !(context?.visibleText.isEmpty ?? true),
            visibleText: !(visible?.text?.isEmpty ?? true),
            savedFactSources: memory.selection.sourceTitles,
            screenTerms: screenSeededASR || (cleansAsData && !screenTerms.isEmpty))
        return Result(text: locked.text, compositionModel: engine.displayName,
                      sourceTitles: memory.selection.sourceTitles, contextIsCurrent: isCurrent,
                      contextUse: contextUse, screenSource: usesScreenForGeneration() ? context : nil)
    }
}

struct DictationContextUse: Equatable, Sendable {
    var wasWritingRequest: Bool
    var focusedWindow = false
    var visibleText = false
    var savedFactSources: [String] = []
    var screenTerms = false

    func summary(localized: (String) -> String = { $0 }) -> String {
        guard wasWritingRequest else {
            if screenTerms {
                return localized("Cleanup only, with spelling terms from the focused window.")
            }
            return localized("Cleanup only. Context is read only for writing requests such as “reply…” or “draft…”.")
        }
        var used: [String] = []
        if focusedWindow || screenTerms { used.append(localized("focused window")) }
        if visibleText { used.append(localized("visible text")) }
        if !savedFactSources.isEmpty {
            used.append(String(format: localized("saved facts from %@"),
                               savedFactSources.joined(separator: ", ")))
        }
        guard !used.isEmpty else { return localized("Writing request. No enabled context matched it.") }
        return String(format: localized("Used: %@"), used.joined(separator: "; "))
    }
}
