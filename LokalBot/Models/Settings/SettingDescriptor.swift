import Foundation

struct SettingDescriptor: Identifiable {
    let id: String
    let title: String
    let category: AppState.SettingsTab
    let aliases: String
    var label: String?

    var displayTitle: String { label ?? title }

    func currentValue(in settings: AppSettings, language: AppLanguage = .english) -> String {
        if id == "settings.models" { return InferencePresentation(settings: settings).label }
        if id == "settings.effectiveScreenContextCaptureMode" { return settings.effectiveScreenContextCaptureMode.rawValue }
        if id == "settings.generationBudgetPreset" { return settings.generationBudgetPreset.displayName }
        if id == "settings.thinkReasoningLevel" { return settings.thinkReasoningLevel.displayName }
        if id == "settings.shadowLiveModel" {
            let model = settings.shadowLiveModel
            return model == .automatic ? language.localized(model.label) : model.label
        }
        if id == "settings.appTheme" { return language.localized(settings.appTheme.displayName) }
        if id == "settings.appLanguage" { return settings.appLanguage.pickerLabel(in: language) }
        if id == "settings.textSize" { return language.localized(settings.textSize.displayName) }
        if id == "settings.cotypingBackend" { return language.localized(settings.cotypingBackend.title) }
        if id == "settings.cotypingFullAcceptKey" { return language.localized(settings.cotypingFullAcceptKey.pickerLabel) }
        if id == "settings.modelDownloadSource" { return language.localized(settings.modelDownloadSource.displayName) }
        if id == "settings.companionHistory" { return language.localized(settings.companionHistory.displayName) }
        guard let data = try? JSONEncoder().encode(settings),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let value = object[String(id.dropFirst("settings.".count))] else { return language.localized("Open details") }
        if let number = value as? NSNumber {
            if CFGetTypeID(number) == CFBooleanGetTypeID() { return language.localized(number.boolValue ? "On" : "Off") }
            if id == "settings.retentionDays" {
                return String(format: language.localized("%lld days"), number.intValue)
            }
            return number.stringValue
        }
        if let string = value as? String { return string.isEmpty ? language.localized("Not set") : String(string.prefix(70)) }
        if let array = value as? [Any] { return String(format: language.localized("%lld selected"), array.count) }
        return language.localized("Configured")
    }

    func focusTarget(in settings: AppSettings) -> String {
        if !settings.calendarDetectionEnabled,
           ["settings.useCalendarTitles", "settings.requireCalendarForBrowser",
            "settings.useCalendarAgenda"].contains(id) { return "settings.calendarDetectionEnabled" }
        if !settings.dailyMemoryExportEnabled, id == "settings.dailyMemoryExportFormat" { return "settings.dailyMemoryExportEnabled" }
        if !settings.meetingNoteExportEnabled,
           ["settings.meetingNoteExportFormat", "settings.meetingNoteExportIncludesTranscript"].contains(id) {
            return "settings.meetingNoteExportEnabled"
        }
        if !settings.memoryRoutinesEnabled, id == "settings.memoryRoutineWeekday" { return "settings.memoryRoutinesEnabled" }
        if ["settings.openAIBaseURL", "settings.openAIModel"].contains(id), settings.summarizerBackend != .openAICompatible {
            return "settings.summarizerBackend"
        }
        if id == "settings.ollamaBaseURL", settings.summarizerBackend != .ollama { return "settings.summarizerBackend" }
        if id == "settings.screenshotIntervalMinutes", !settings.effectiveScreenContextCaptureMode.capturesText {
            return "settings.effectiveScreenContextCaptureMode"
        }
        if !settings.companionSharingEnabled, id.hasPrefix("settings.companion"),
           id != "settings.companionSharingEnabled" {
            return "settings.companionSharingEnabled"
        }
        return id
    }

    func prerequisite(in settings: AppSettings) -> String? {
        focusTarget(in: settings) == id ? nil : "Enable the parent feature to edit this setting. Opens that control."
    }

    @MainActor
    static func search(_ query: String, language: AppLanguage = .system) -> [Self] {
        let normalized = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return all.filter {
            SettingsSearchRanker.matches(query: query, haystack: [
                $0.title, $0.aliases, $0.category.displayName,
                language.localized($0.title), language.localized($0.category.displayName)
            ] + ($0.label.map { [$0, language.localized($0)] } ?? [])
                + $0.category.formerNames.flatMap { [$0, language.localized($0)] })
        }
            .sorted { lhs, rhs in
                func score(_ entry: Self) -> Int {
                    let names = [entry.title.lowercased(), entry.displayTitle.lowercased()]
                    if names.contains(normalized) { return 3 }
                    if names.contains(where: { $0.hasPrefix(normalized) }) { return 2 }
                    return 1
                }
                if score(lhs) != score(rhs) { return score(lhs) > score(rhs) }
                return lhs.displayTitle.localizedStandardCompare(rhs.displayTitle) == .orderedAscending
            }
    }

    static let all: [Self] = [
        .init(id: "settings.startConfirmationSeconds", title: "Audio confirmation before starting", category: .recording, aliases: "start delay detection seconds audio"),
        .init(id: "settings.stopDebounceSeconds", title: "Wait before stopping", category: .recording, aliases: "stop debounce delay seconds audio"),
        .init(id: "settings.cotypingDebounceMs", title: "Pause before suggesting", category: .writing, aliases: "autocomplete delay latency milliseconds", label: "Wait after you stop typing"),
        .init(id: "settings.screenshotIntervalMinutes", title: "Idle capture interval", category: .dayMemory, aliases: "screenshot frequency fallback minutes"),
        .init(id: "settings.personalLearningEnabled", title: "Learn about me from my meetings and work", category: .personalContext, aliases: "learn about me automatic facts goals profile overnight typing coding agents work memory"),
        .init(id: "settings.personalLearningFromDictation", title: "Learn from my dictation", category: .personalContext, aliases: "about you learn dictation dictated speech voice typing messages review"),
        .init(id: "settings.askMemoryEnabled", title: "Remember what I tell Ask", category: .personalContext, aliases: "about you remember memory facts preferences goals principles values personal profile"),
        .init(id: "settings.summarizerBackend", title: "Think model backend", category: .models, aliases: "main llm remote processing destination inference think summarization apple ollama openai chatgpt claude subscription plan"),
        .init(id: "settings.openAIBaseURL", title: "OpenAI-compatible server URL", category: .models, aliases: "remote processing endpoint host base URL"),
        .init(id: "settings.openAIModel", title: "OpenAI-compatible model", category: .models, aliases: "remote inference model name"),
        .init(id: "settings.ollamaBaseURL", title: "Ollama server URL", category: .models, aliases: "local remote endpoint host"),
        .init(id: "settings.generationBudgetPreset", title: "Think processing budget", category: .models,
              aliases: "generation budget limit tokens time requests unlimited conservative generous summary meeting notes", label: "Effort on long meetings"),
        .init(id: "settings.thinkReasoningLevel", title: "Think reasoning level", category: .models,
              aliases: "reasoning effort thinking budget think off low medium high", label: "How long Think reasons"),
        .init(id: "settings.transcriptionModel", title: "Transcribe model", category: .models, aliases: "ASR speech whisper qwen"),
        .init(id: "settings.modelDownloadSource", title: "Download models from", category: .models,
              aliases: "model download source mirror hf-mirror modelscope hugging face china mainland blocked 下载 模型下载 下载源 镜像 魔搭 中国 大陆"),
        .init(id: "settings.transcriptionLanguage", title: "Transcription language", category: .models, aliases: "ASR spoken language"),
        .init(id: "settings.transcriptionPrompt", title: "Transcription vocabulary", category: .models, aliases: "names acronyms spelling"),
        .init(id: "settings.autoTranscriptionVocabulary", title: "Add known names to transcription", category: .models, aliases: "names attendees calendar vocabulary spelling"),
        .init(id: "settings.cotypingBuiltInModelID", title: "Autocomplete model", category: .models, aliases: "writing code suggestions weights"),
        .init(id: "settings.cotypingBackend", title: "Autocomplete server", category: .models,
              aliases: "run autocomplete remote cloud api key url openrouter ollama lm studio llama-server tailscale network another computer think's server request type"),
        .init(id: "settings.menuBarOnly", title: "Menu bar only (hide Dock icon)", category: .general, aliases: "menuBarOnly"),
        .init(id: "settings.appTheme", title: "Theme", category: .general, aliases: "appearance dark mode light mode color scheme"),
        .init(id: "settings.appLanguage", title: "App language", category: .general, aliases: "interface language 中文 语言 界面 "
                + AppLanguage.allCases.flatMap { [$0.englishName, $0.displayName] }.joined(separator: " ")),
        .init(id: "settings.textSize", title: "Text size", category: .general, aliases: "font size larger text smaller text zoom readability"),
        .init(id: "settings.quickRecallEnabled", title: "Enable the Quick Recall shortcut", category: .ask, aliases: "quickRecallEnabled system-wide ask anywhere global"),
        .init(id: "settings.quickRecallShortcut", title: "Quick Recall shortcut", category: .ask, aliases: "ask hotkey keyboard key combination change"),
        .init(id: "settings.selectionActionsEnabled", title: "Enable the selection actions shortcut", category: .ask,
              aliases: "selectionActionsEnabled rewrite selected text fix grammar translate summarize reply raycast ai commands"),
        .init(id: "settings.selectionActionsShortcut", title: "Selection actions shortcut", category: .ask,
              aliases: "selection actions hotkey keyboard key combination change rewrite"),
        .init(id: "settings.windowHandoffEnabled", title: "Enable the Hand off shortcut", category: .ask,
              aliases: "windowHandoffEnabled hand off handoff window screen agent codex claude code continue task"),
        .init(id: "settings.windowHandoffShortcut", title: "Hand off shortcut", category: .ask,
              aliases: "hand off handoff hotkey keyboard key combination change"),
        .init(id: "settings.shadowLocalEnabled", title: "Use Local Shadow", category: .ask,
              aliases: "local guide offline commands private shortcut"),
        .init(id: "settings.shadowLiveEnabled", title: "Hands-free session", category: .ask,
              aliases: "local shadow live voice microphone window screen hands-free"),
        .init(id: "settings.shadowLiveModel", title: "Local Shadow model", category: .ask,
              aliases: "local shadow hands free vision screen draft model automatic qwen3.5 2b qwen4 35b", label: "Model"),
        .init(id: "settings.shadowControlEnabled", title: "Allow document changes", category: .ask,
              aliases: "local shadow control formatting bold zoom insert"),
        .init(id: "settings.shadowMeetingsEnabled", title: "Allow meeting drafts", category: .ask,
              aliases: "local shadow meeting notes draft"),
        .init(id: "settings.shadowEnabled", title: "Enable Shadow Mode shortcut", category: .ask,
              aliases: "shadowEnabled shadow mode cursor voice screen vision assistant pointer clicky"),
        .init(id: "settings.shadowShortcut", title: "Shadow Mode shortcut", category: .ask,
              aliases: "shadow mode hotkey keyboard key combination change"),
        .init(id: "settings.shadowTriggerMode", title: "Shadow Mode start and stop", category: .ask,
              aliases: "shadow mode push to talk toggle tap hold"),
        .init(id: "settings.shadowSpeakReplies", title: "Speak Shadow Mode replies", category: .ask,
              aliases: "shadow mode kokoro voice speech audio read aloud"),
        .init(id: "settings.shadowAllowMemoryTools", title: "Use LokalBot memory in Shadow Mode", category: .ask,
              aliases: "shadow mode memory meetings screen files agent notes personal context"),
        .init(id: "settings.cotypingEnabled", title: "Enable autocomplete", category: .writing, aliases: "cotypingEnabled"),
        .init(id: "settings.cotypingMaxWords", title: "Suggestion length", category: .writing, aliases: "autocomplete words up to cotypingMaxWords"),
        .init(id: "settings.cotypingCurrentWordOnly", title: "Current word only", category: .writing, aliases: "spelling finish word single word cotypingCurrentWordOnly"),
        .init(id: "settings.autocompleteStatistics", title: "Autocomplete statistics", category: .writing,
              aliases: "stats usage acceptance accepted words saved time typing speed wpm chart"),
        .init(id: "settings.cotypingMultiLine", title: "Allow multi-line suggestions", category: .writing, aliases: "cotypingMultiLine", label: "Suggestions longer than one line"),
        .init(id: "settings.cotypingAcceptKey", title: "Accept next", category: .writing, aliases: "cotypingAcceptKey", label: "Accept with"),
        .init(id: "settings.cotypingFullAcceptKey", title: "Accept the rest", category: .writing, aliases: "cotypingFullAcceptKey double tap whole entire suggestion backtick right arrow"),
        .init(id: "settings.cotypingAcceptGranularity", title: "Each accept takes", category: .writing, aliases: "cotypingAcceptGranularity", label: "Each press accepts"),
        .init(id: "settings.cotypingTabMovesToNextField", title: "Tab moves to next field", category: .writing, aliases: "autocomplete tab form focus next field single line"),
        .init(id: "settings.cotypingAutoAcceptTrailingPunctuation", title: "Include trailing punctuation", category: .writing, aliases: "autocomplete accept tab full stop comma period", label: "Include trailing punctuation"),
        .init(id: "settings.cotypingEscapeBehavior", title: "Escape on a suggestion", category: .writing, aliases: "autocomplete esc dismiss pause suggestion"),
        .init(id: "settings.cotypingUseAppContext", title: "Use app and window context", category: .writing, aliases: "cotypingUseAppContext", label: "App and window name"),
        .init(id: "settings.cotypingUseClipboard", title: "Use clipboard as temporary context", category: .writing, aliases: "cotypingUseClipboard", label: "Clipboard"),
        .init(id: "settings.cotypingUseVisibleContext", title: "Use visible text above the field", category: .writing, aliases: "autocomplete screen context reply message email", label: "Text above where you type"),
        .init(id: "settings.cotypingUseWindowText", title: "Use the focused window as context", category: .writing, aliases: "autocomplete window screen recording ocr text recognition whole screen conversation", label: "The whole window"),
        .init(id: "settings.cotypingUseMeetingMemory", title: "Use meeting and work memory", category: .writing, aliases: "autocomplete context notes decisions projects people", label: "Facts from your meetings"),
        .init(id: "settings.cotypingUseScreenMemory", title: "Use screen-derived work memory", category: .writing, aliases: "autocomplete saved context screen activity", label: "Facts from your screen history"),
        .init(id: "settings.cotypingUseLocalLearning", title: "Learn locally from accepted completions", category: .writing, aliases: "cotypingUseLocalLearning"),
        .init(id: "settings.cotypingUserName", title: "Your name (optional)", category: .writing, aliases: "cotypingUserName"),
        .init(id: "settings.cotypingStyleNote", title: "Writing style (optional)", category: .writing, aliases: "cotypingStyleNote"),
        .init(id: "settings.cotypingLanguages", title: "Languages (optional)", category: .writing, aliases: "cotypingLanguages"),
        .init(id: "settings.cotypingSuggestInIntegratedTerminals", title: "Suggest in integrated terminals", category: .writing, aliases: "cotypingSuggestInIntegratedTerminals"),
        .init(id: "settings.cotypingAppOverrides", title: "Per-app autocomplete settings", category: .writing, aliases: "app settings code editors terminals per app override"),
        .init(id: "settings.cotypingSelectionSynonyms", title: "Synonyms for selected words", category: .writing, aliases: "labs thesaurus alternatives selected word replace"),
        .init(id: "settings.cotypingSelectionSynonymsDelayMs", title: "Synonyms delay", category: .writing, aliases: "synonyms pause slider delay milliseconds"),
        .init(id: "settings.cotypingForceActivateEnabled", title: "Enable force-activate shortcut", category: .writing, aliases: "trigger manual shortcut battery paused"),
        .init(id: "settings.cotypingForceActivateShortcut", title: "Force-activate shortcut", category: .writing, aliases: "trigger manual hotkey autocomplete"),
        .init(id: "settings.cotypingInProcessRuntime", title: "Use fast in-process runtime", category: .writing, aliases: "cotypingInProcessRuntime"),
        .init(id: "settings.cotypingPauseInLowPowerMode", title: "Pause in Low Power Mode", category: .writing, aliases: "cotypingPauseInLowPowerMode battery power saver low power mode"),
        .init(id: "settings.cotypingMatchHostStyle", title: "Match the app font and text color", category: .writing, aliases: "cotypingMatchHostStyle", label: "Match the app’s font and text color"),
        .init(id: "settings.cotypingChromiumEnhancedAccessibility", title: "Use enhanced accessibility in Chrome-based browsers", category: .writing, aliases: "cotypingChromiumEnhancedAccessibility"),
        .init(id: "settings.cotypingAutocorrect", title: "Autocorrect the current word", category: .writing, aliases: "cotypingAutocorrect", label: "Fix typos in the current word"),
        .init(id: "settings.cotypingEmoji", title: "Emoji autocomplete", category: .writing, aliases: "cotypingEmoji", label: "Suggest emoji"),
        .init(id: "settings.cotypingMacros", title: "Macros", category: .writing, aliases: "cotypingMacros"),
        .init(id: "settings.autoRecordMode", title: "When a meeting is detected", category: .recording, aliases: "autoRecordMode"),
        .init(id: "settings.detectOtherBrowserCalls", title: "Detect other browser calls", category: .recording,
              aliases: "browser microphone corporate calls"),
        .init(id: "settings.additionalCallApps", title: "Additional call apps", category: .recording,
              aliases: "native bundle identifier corporate eXpress"),
        .init(id: "settings.calendarDetectionEnabled", title: "Use calendar to improve detection", category: .recording, aliases: "calendarDetectionEnabled"),
        .init(id: "settings.useCalendarTitles", title: "Use calendar titles for recordings", category: .recording, aliases: "useCalendarTitles"),
        .init(id: "settings.requireCalendarForBrowser", title: "Require a calendar match for browser auto-recording", category: .recording, aliases: "requireCalendarForBrowser"),
        .init(id: "settings.autoTranscribe", title: "Transcribe automatically after each meeting", category: .recording, aliases: "autoTranscribe"),
        .init(id: "settings.autoSummarize", title: "Summarize automatically after transcription", category: .recording, aliases: "autoSummarize"),
        .init(id: "settings.handOffActionsAfterSummary", title: "Hand off my actions to Agent Mode after each summary", category: .recording,
              aliases: "handOffActionsAfterSummary agent swarm handoff action items tasks"),
        .init(id: "settings.startHandoffsAutomatically", title: "Start handoffs automatically", category: .recording,
              aliases: "startHandoffsAutomatically agent swarm handoff auto start send"),
        .init(id: "settings.echoCancellation", title: "Remove the other side from your microphone track", category: .recording, aliases: "echoCancellation"),
        .init(id: "settings.noteTemplate", title: "Notes template", category: .recording, aliases: "noteTemplate"),
        .init(id: "settings.meetingNoteExportEnabled", title: "Export a note for each meeting", category: .recording, aliases: "meetingNoteExportEnabled obsidian logseq markdown vault meeting notes export folder"),
        .init(id: "settings.meetingNoteExportFormat", title: "Format", category: .recording, aliases: "meetingNoteExportFormat obsidian logseq markdown meeting notes"),
        .init(id: "settings.meetingNoteExportIncludesTranscript", title: "Include the transcript", category: .recording, aliases: "meetingNoteExportIncludesTranscript meeting notes export transcript"),
        .init(id: "settings.includeRecapAttribution", title: MeetingRecapExporter.attributionToggleLabel, category: .recording, aliases: "includeRecapAttribution recap attribution footer slack email follow up no meeting bot"),
        .init(id: "settings.summaryLanguage", title: "Notes language", category: .recording, aliases: "summaryLanguage"),
        .init(id: "settings.trackingEnabled", title: "Track app & window activity", category: .dayMemory, aliases: "trackingEnabled"),
        .init(id: "settings.effectiveScreenContextCaptureMode", title: "Screen context", category: .dayMemory, aliases: "effectiveScreenContextCaptureMode"),
        .init(id: "settings.suggestActionCompletion", title: "Suggest actions that look done", category: .dayMemory, aliases: "completed actions done mark done screen evidence"),
        .init(id: "settings.meetingNotesUseCalendarContext", title: "Give notes the calendar title and invited names", category: .recording, aliases: "attendees participants names summary context"),
        .init(id: "settings.meetingNotesUseScreenTitles", title: "Give notes the titles of documents on screen", category: .recording, aliases: "screen documents slides summary context"),
        .init(id: "settings.useCalendarAgenda", title: "Use invitation agendas", category: .recording, aliases: "agenda calendar invitation notes description"),
        .init(id: "settings.rememberSpeakerVoices", title: "Remember speaker voices", category: .recording, aliases: "speaker voiceprint profile recognition biometrics remember people"),
        .init(id: "settings.liveRadarEnabled", title: "Offer Live Radar during meetings", category: .recording, aliases: "live radar commitments decisions questions contradictions think model"),
        .init(id: "settings.museScreenAnswersEnabled", title: "Include screen memory in live answers", category: .recording, aliases: "live radar screen memory answers questions screenshots think model"),
        .init(id: "settings.liveAnswersEnabled", title: "Answer questions from your work during calls", category: .recording, aliases: "live answers questions problems documents code github memory think model"),
        .init(id: "settings.liveAnswerFolders", title: "Folders and repositories it may read", category: .recording, aliases: "live answers folders repositories documents code github"),
        .init(id: "settings.liveRadarPanelEnabled", title: "Show the floating Live Radar panel during meetings", category: .recording, aliases: "live radar floating panel overlay window always on top"),
        .init(id: "settings.liveRadarPanelHiddenFromCapture", title: "Hide the floating panel from screen sharing and recordings", category: .recording, aliases: "live radar panel screen share recording privacy hidden"),
        .init(id: "settings.turnByTurnLiveTextEnabled", title: "Turn-by-turn live text", category: .recording, aliases: "live transcript preview turns pauses realtime speech local radar"),
        .init(id: "settings.museLiveTextEnabled", title: "Fast live text with Muse Voice Transcribe", category: .recording, aliases: "meta muse voice transcribe realtime live transcript speech cloud audio"),
        .init(id: "settings.meetingVisualContextEnabled", title: "Capture low-frequency visual context during meetings", category: .dayMemory, aliases: "meetingVisualContextEnabled"),
        .init(id: "settings.dayDigestAutoEnabled", title: "Generate the day digest automatically", category: .daily, aliases: "dayDigestAutoEnabled"),
        .init(id: "settings.codingAgentEvidenceEnabled", title: "Read coding agent sessions", category: .dayMemory, aliases: "claude code codex antigravity t3 code agent transcripts sessions digest pull requests commits"),
        .init(id: "settings.codingAgentExcludedFolders", title: "Never read sessions in these folders", category: .dayMemory, aliases: "coding agent exclude folders projects repositories"),
        .init(id: "settings.codingAgentNotesEnabled", title: "Read coding agent notes", category: .dayMemory, aliases: "claude code codex agent memory notes memories search"),
        .init(id: "settings.dailyMemoryExportEnabled", title: "Export a daily memory note", category: .daily, aliases: "dailyMemoryExportEnabled"),
        .init(id: "settings.dailyMemoryExportFormat", title: "Format", category: .daily, aliases: "dailyMemoryExportFormat"),
        .init(id: "settings.fileSearchEnabled", title: "Search my files", category: .files,
              aliases: "files folders documents pdf photos pictures screenshots search by meaning digup"),
        .init(id: "settings.fileSearchFolders", title: "Folders to search", category: .files,
              aliases: "files folders documents downloads desktop pictures add folder"),
        .init(id: "settings.fileSearchIncludesMedia", title: "Include recordings and video", category: .files,
              aliases: "files audio video recordings podcasts movies sound moments"),
        .init(id: "settings.fileSearchReadsOnBattery", title: "Read big folders on battery", category: .files,
              aliases: "files battery charger power plugged in first pass indexing"),
        .init(id: "settings.email", title: "Email accounts", category: .email, aliases: "email gmail mail inbox google account read-only meeting brief"),
        .init(id: "settings.memoryRoutinesEnabled", title: "Enable safe local routines", category: .daily, aliases: "memoryRoutinesEnabled"),
        .init(id: "settings.memoryRoutineWeekday", title: "Weekly log day", category: .daily, aliases: "memoryRoutineWeekday"),
        .init(id: "settings.dreamingEnabled", title: "Review the day overnight", category: .daily, aliases: "dreamingEnabled dream morning brief projects goals pins"),
        .init(id: "settings.retentionDays", title: "Screen context retention", category: .dayMemory, aliases: "delete cleanup days images"),
        .init(id: "settings.keepOCRTextForever", title: "Keep screen text forever", category: .dayMemory, aliases: "retention text OCR vectors"),
        .init(id: "settings.excludedApps", title: "Never capture these apps", category: .dayMemory, aliases: "exclude applications"),
        .init(id: "settings.excludedScreenDomains", title: "Never capture these sites", category: .dayMemory, aliases: "domain exclusions"),
        .init(id: "settings.companionSharingEnabled", title: "Share with my phones and tablets", category: .devices,
              aliases: "companion iphone ipad android phone tablet sync pair devices tailscale local network qr code"),
        .init(id: "settings.companionDevices", title: "Paired devices", category: .devices,
              aliases: "companion add a device pair qr code remove device iphone ipad android"),
        .init(id: "settings.companionShareMeetings", title: "Share meetings", category: .devices, aliases: "companion meetings summaries notes actions"),
        .init(id: "settings.companionShareTranscripts", title: "Share transcripts", category: .devices, aliases: "companion transcript speakers"),
        .init(id: "settings.companionShareDigests", title: "Share Day Digests", category: .devices, aliases: "companion digest journal"),
        .init(id: "settings.companionShareTimeline", title: "Share the Timeline", category: .devices, aliases: "companion timeline activity sessions"),
        .init(id: "settings.companionShareWindowTitles", title: "Include window titles", category: .devices, aliases: "companion window titles"),
        .init(id: "settings.companionSharePeople", title: "Share people", category: .devices, aliases: "companion people"),
        .init(id: "settings.companionShareProjects", title: "Share projects", category: .devices, aliases: "companion projects"),
        .init(id: "settings.companionHistory", title: "Shared history", category: .devices, aliases: "companion history days how far back"),
        .init(id: "settings.companionAnswersQuestions", title: "Answer questions from my devices", category: .devices, aliases: "companion ask questions phone"),
        .init(id: "settings.companionAcceptsRecordings", title: "Accept recordings from my devices", category: .devices, aliases: "companion record recording phone audio upload"),
        .init(id: "settings.companionPort", title: "Port", category: .devices, aliases: "companion port tcp listener"),
        .init(id: "settings.companionAdvertisesOnBonjour", title: "Advertise on the local network", category: .devices, aliases: "companion bonjour mdns discovery"),
        .init(id: "settings.cotypingExcludedApps", title: "Never suggest in these apps", category: .writing, aliases: "exclude autocomplete applications"),
        .init(id: "settings.cotypingExcludedDomains", title: "Never suggest on these sites", category: .writing, aliases: "exclude autocomplete websites"),
        .init(id: "settings.dayDigestCustomPrompt", title: "Digest instructions", category: .daily, aliases: "prompt daily journal"),
        .init(id: "settings.dictationEnabled", title: "Enable dictation shortcut", category: .dictation, aliases: "speech voice global"),
        .init(id: "settings.dictationIntent", title: "Dictation mode", category: .dictation, aliases: "intent transcribe compose rewrite"),
        .init(id: "settings.dictationShortcut", title: "Dictation shortcut", category: .dictation, aliases: "hotkey keyboard key combination change"),
        .init(id: "settings.dictationTriggerMode", title: "Dictation trigger", category: .dictation, aliases: "push to talk toggle", label: "Start and stop"),
        .init(id: "settings.dictationOutputMode", title: "Dictation output", category: .dictation, aliases: "clipboard paste focused app", label: "When you finish"),
        .init(id: "settings.dictationMicrophoneID", title: "Microphone", category: .dictation, aliases: "dictation input device airpods headset bluetooth built-in macbook mic"),
        .init(id: "settings.dictationPlaysStartSound", title: "Play a sound when the microphone is ready", category: .dictation, aliases: "dictation start cue chime beep tone"),
        .init(id: "settings.dictationPauseMedia", title: "Pause media while dictating", category: .dictation, aliases: "dictation pause music audio spotify playback"),
        .init(id: "settings.dictationShowOverlay", title: "Show floating dictation status", category: .dictation, aliases: "overlay pill", label: "Show a small status window"),
        .init(id: "settings.dictationLivePreview", title: "Show live transcript", category: .dictation, aliases: "speech preview", label: "Show the words as you speak"),
        .init(id: "settings.dictationRetainAudio", title: "Keep dictation audio files", category: .dictation, aliases: "speech recording retention", label: "Keep the audio files"),
        .init(id: "settings.dictationUseScreenContext", title: "Use the focused window as context", category: .dictation, aliases: "dictation compose screenshot screen recording ocr window", label: "The focused window"),
        .init(id: "settings.dictationWritingProfile", title: "Writing profile", category: .dictation, aliases: "dictation compose tone name style terminology"),
        .init(id: "settings.dictationUseVisibleContext", title: "Use visible text above the field", category: .dictation, aliases: "dictation compose screen context messages accessibility", label: "Text above where you type"),
        .init(id: "settings.dictationUseMeetingMemory", title: "Use meeting and work memory", category: .dictation, aliases: "dictation compose saved facts notes context", label: "Facts from your meetings"),
        .init(id: "settings.dictationUseScreenMemory", title: "Use screen-derived work memory", category: .dictation, aliases: "dictation compose saved screen facts context", label: "Facts from your screen history"),
        .init(id: "settings.models", title: "Configured models", category: .models, aliases: "transcribe think autocomplete LLM backend download ollama openai"),
        .init(id: "settings.permissions", title: "Permissions", category: .privacy, aliases: "microphone screen recording accessibility input monitoring"),
        .init(id: "settings.memoryHealth", title: "Memory health", category: .advanced, aliases: "diagnostics capture recovery"),
        .init(id: "settings.resourceMonitor", title: "Resource monitor", category: .advanced, aliases: "cpu ram memory footprint"),
        .init(id: "settings.unifiedInferenceEnabled", title: "Use unified inference engine (experimental)", category: .models,
              aliases: "lokalbot-inferd unified inference daemon llama-server llguidance experimental"),
        .init(id: "settings.agentAccess", title: "Allow external agents to read your LokalBot data", category: .agents, aliases: "mcp claude coding agent CLI meetings external access"),
        .init(id: "settings.screenMemoryAccess", title: "External screen access", category: .agents, aliases: "mcp screen memory agent"),
        .init(id: "settings.personalContextAccess", title: "External personal context access", category: .agents, aliases: "mcp agent about you personal context share facts preferences goals principles"),
        .init(id: "settings.filesAccess", title: "External file access", category: .agents, aliases: "mcp agent files folders documents search_files search-files"),
        .init(id: "settings.agentNotesAccess", title: "External agent notes access", category: .agents, aliases: "mcp agent notes memory claude code codex search_agent_notes search-notes"),
        .init(id: "settings.settingsControlAccess", title: "External settings access", category: .agents, aliases: "cli terminal agent configure settings control"),
        .init(id: "settings.agentCLI", title: "Agent CLI", category: .agents,
              aliases: "lokalbot-cli command line terminal install skill coding agent claude code codex cursor path"),
        .init(id: "settings.launchAtLogin", title: "Launch LokalBot at login", category: .general,
              aliases: "startup open at login auto start boot"),
        .init(id: "settings.updates", title: "Check for updates automatically", category: .general,
              aliases: "update upgrade version sparkle release"),
        .init(id: "settings.multiSpeakerDiarization", title: "Separate voices by speaker", category: .recording,
              aliases: "speakers diarization who said what voices pyannote nemotron"),
        .init(id: "settings.diarizationModel", title: "Speaker model", category: .recording,
              aliases: "speaker separation diarization model pyannote nemotron"),
        .init(id: "settings.microphoneIsUser", title: "My microphone is me", category: .recording,
              aliases: "my voice me action items owner commitments shared microphone meeting room"),
        .init(id: "settings.rememberedPeople", title: "Remembered people", category: .recording,
              aliases: "speakers voices voice profiles names identify forget"),
        .init(id: "settings.semanticSearchEnabled", title: "Enable search by meaning", category: .ask,
              aliases: "semantic search embeddings embeddinggemma vectors meaning"),
        .init(id: "settings.speechVoice", title: "Read-aloud voice", category: .models,
              aliases: "read aloud speech voice kokoro text to speech tts"),
        .init(id: "settings.libraryLocation", title: "Library location", category: .privacy,
              aliases: "storage folder data finder application support path"),
        .init(id: "settings.exportDiagnostics", title: "Export diagnostics…", category: .advanced,
              aliases: "diagnostics logs support bug report health check zip"),
    ]
}
