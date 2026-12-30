import Foundation

enum SettingCategory: String, CaseIterable, Codable {
    case overview, general
    case recording, dayMemory, files, email
    case ask, personalContext, daily
    case writing, dictation
    case models, agents, devices
    case privacy, advanced
}

enum SettingTier: String, Codable {
    case preference
    case consent
    case readOnly
}

enum SettingTextFormat: String, Codable {
    case plain, url, path, commaSeparated, languageCode, modelID
}

struct SettingChoice: Equatable, ExpressibleByStringLiteral {
    let token: String
    let stored: JSONValue

    init(_ token: String, stored: JSONValue) {
        self.token = token
        self.stored = stored
    }

    init(stringLiteral token: String) {
        self.init(token, stored: .string(token))
    }
}

enum SettingKind: Equatable {
    case bool
    case integer(ClosedRange<Int>?)
    case number(ClosedRange<Double>?)
    case text(SettingTextFormat)
    case textList
    case choice([SettingChoice])
    case choiceList([SettingChoice])
    case structured

    var typeName: String {
        switch self {
        case .bool: "boolean"
        case .integer: "integer"
        case .number: "number"
        case .text: "string"
        case .textList: "string-list"
        case .choice: "choice"
        case .choiceList: "choice-list"
        case .structured: "structured"
        }
    }

    var choices: [SettingChoice]? {
        switch self {
        case .choice(let choices), .choiceList(let choices): choices
        default: nil
        }
    }
}

struct SettingSpec: Equatable {
    let key: String
    let category: SettingCategory
    let title: String
    let kind: SettingKind
    let tier: SettingTier
    let aliases: String
    let summary: String

    func presented(_ stored: JSONValue) -> JSONValue {
        switch kind {
        case .choice(let choices):
            return choices.first { $0.stored == stored }.map { JSONValue.string($0.token) } ?? stored
        case .choiceList(let choices):
            guard case .array(let values) = stored else { return stored }
            return .array(values.map { value in
                choices.first { $0.stored == value }.map { JSONValue.string($0.token) } ?? value
            })
        default:
            return stored
        }
    }

    var descriptionJSON: JSONValue {
        var object: [String: JSONValue] = [
            "key": .string(key),
            "title": .string(title),
            "summary": .string(summary),
            "category": .string(category.rawValue),
            "tier": .string(tier.rawValue),
            "type": .string(kind.typeName),
        ]
        switch kind {
        case .integer(let range?):
            object["minimum"] = .number(Double(range.lowerBound))
            object["maximum"] = .number(Double(range.upperBound))
        case .number(let range?):
            object["minimum"] = .number(range.lowerBound)
            object["maximum"] = .number(range.upperBound)
        case .text(let format):
            object["format"] = .string(format.rawValue)
        case .choice(let choices), .choiceList(let choices):
            object["values"] = .array(choices.map { .string($0.token) })
        default:
            break
        }
        return .object(object)
    }

    var schemaProperty: JSONValue {
        var object: [String: JSONValue] = [
            "title": .string(title),
            "description": .string(summary),
            "x-lokalbot-category": .string(category.rawValue),
            "x-lokalbot-tier": .string(tier.rawValue),
        ]
        switch kind {
        case .bool:
            object["type"] = "boolean"
        case .integer(let range):
            object["type"] = "integer"
            if let range {
                object["minimum"] = .number(Double(range.lowerBound))
                object["maximum"] = .number(Double(range.upperBound))
            }
        case .number(let range):
            object["type"] = "number"
            if let range {
                object["minimum"] = .number(range.lowerBound)
                object["maximum"] = .number(range.upperBound)
            }
        case .text(let format):
            object["type"] = "string"
            if format == .url {
                object["format"] = "uri"
            } else if format != .plain {
                object["x-lokalbot-format"] = .string(format.rawValue)
            }
        case .textList:
            object["type"] = "array"
            object["items"] = ["type": "string"]
        case .choice(let choices):
            object["type"] = "string"
            object["enum"] = .array(choices.map { .string($0.token) })
        case .choiceList(let choices):
            object["type"] = "array"
            object["uniqueItems"] = true
            object["items"] = ["type": "string", "enum": .array(choices.map { .string($0.token) })]
        case .structured:
            break
        }
        return .object(object)
    }
}

enum SettingRegistry {
    struct SkippedImportSetting: Equatable {
        let key: String
        let reason: String
    }

    struct PreparedImport: Equatable {
        let changes: [String: JSONValue]
        let skipped: [SkippedImportSetting]
        let unknownKeys: [String]
    }

    static let startConfirmationSecondsRange = 3...30

    static let internalKeys: Set<String> = [
        "meetingSettingsVersion",
        "cotypingSettingsVersion",
        "languageHint",
        "dreamingFirstEligibleDayKey",
        "chatGPTPlanNoticeAcknowledged",
        "dismissedDefaultModelUpgradeKey",
    ]

    static let linuxWindowsOnlyKeys: Set<String> = [
        "calendarEvolutionEnabled",
        "calendarMyEmailAddresses",
        "checkForUpdates",
        "llamaBackend",
        "microphoneDevice",
        "recordSystemAudio",
    ]

    static let crossPlatformShortcutKeys: Set<String> = [
        "cotypingForceActivateShortcut",
        "dictationShortcut",
        "quickRecallShortcut",
        "selectionActionsShortcut",
    ]

    static func spec(for key: String) -> SettingSpec? {
        byKey[key]
    }

    static func prepareImport(_ object: [String: JSONValue]) -> PreparedImport {
        var changes: [String: JSONValue] = [:]
        var skipped: [SkippedImportSetting] = []
        var unknownKeys: [String] = []
        for key in object.keys.sorted() {
            guard let value = object[key] else { continue }
            if linuxWindowsOnlyKeys.contains(key) {
                skipped.append(SkippedImportSetting(key: key, reason: "only applies on Linux and Windows"))
                continue
            }
            guard spec(for: key) != nil else {
                unknownKeys.append(key)
                continue
            }
            if crossPlatformShortcutKeys.contains(key),
               case .string(let shortcut) = value,
               isLinuxWindowsShortcut(shortcut) {
                skipped.append(SkippedImportSetting(
                    key: key,
                    reason: "Linux/Windows shortcut format is not used on macOS"))
                continue
            }
            changes[key] = value
        }
        return PreparedImport(changes: changes, skipped: skipped, unknownKeys: unknownKeys)
    }

    static func isLinuxWindowsShortcut(_ text: String) -> Bool {
        let tokens = text
            .split { $0 == "+" || $0.isWhitespace }
            .map(String.init)
            .filter { !$0.isEmpty }
        guard !tokens.isEmpty else { return false }
        var hasKey = false
        for token in tokens {
            if isLinuxWindowsShortcutModifier(token) { continue }
            if token.allSatisfy({ "⌃⌥⇧⌘".contains($0) }) { continue }
            guard isLinuxWindowsShortcutKey(token), !hasKey else { return false }
            hasKey = true
        }
        return true
    }

    private static let linuxWindowsShortcutModifiers: Set<String> = [
        "ctrl", "control", "ctl", "⌃",
        "alt", "option", "opt", "altgr", "⌥",
        "shift", "⇧",
        "super", "win", "windows", "meta", "logo", "cmd", "command", "⌘",
    ]

    private static let linuxWindowsShortcutNamedKeys: Set<String> = [
        "space", "spacebar", "enter", "return", "tab", "backspace", "delete", "del",
        "insert", "ins", "esc", "escape",
        "up", "arrowup", "↑", "down", "arrowdown", "↓",
        "left", "arrowleft", "←", "right", "arrowright", "→",
        "home", "end", "pageup", "pgup", "pagedown", "pgdn",
        "minus", "equal", "equals", "bracketleft", "leftbracket",
        "bracketright", "rightbracket", "backslash", "semicolon",
        "quote", "apostrophe", "comma", "period", "dot", "slash",
        "backquote", "grave", "backtick",
    ]

    private static let linuxWindowsShortcutPunctuation: Set<Character> = Set("-=[]\\;',./`")

    private static func isLinuxWindowsShortcutModifier(_ token: String) -> Bool {
        linuxWindowsShortcutModifiers.contains(token.lowercased())
    }

    private static func isLinuxWindowsShortcutKey(_ token: String) -> Bool {
        let lower = token.lowercased()
        if linuxWindowsShortcutNamedKeys.contains(lower) { return true }
        if lower.hasPrefix("f"), let number = Int(lower.dropFirst()), (1...24).contains(number) {
            return true
        }
        guard token.count == 1, let character = token.first else { return false }
        return (character.isASCII && (character.isLetter || character.isNumber))
            || linuxWindowsShortcutPunctuation.contains(character)
    }

    static func search(_ query: String) -> [SettingSpec] {
        let normalized = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return all
            .filter {
                SettingsSearchRanker.matches(query: query, haystack: [
                    $0.key, $0.title, $0.aliases, $0.summary, $0.category.rawValue,
                ])
            }
            .sorted { lhs, rhs in
                func score(_ spec: SettingSpec) -> Int {
                    let title = spec.title.lowercased()
                    if spec.key.lowercased() == normalized || title == normalized { return 3 }
                    if title.hasPrefix(normalized) { return 2 }
                    return 1
                }
                if score(lhs) != score(rhs) { return score(lhs) > score(rhs) }
                return lhs.key < rhs.key
            }
    }

    static var jsonSchema: JSONValue {
        [
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "LokalBot settings",
            "description": "Keys accepted by lokalbot-cli config. Values use the tokens listed here.",
            "type": "object",
            "properties": .object(Dictionary(uniqueKeysWithValues: all.map { ($0.key, $0.schemaProperty) })),
        ]
    }

    private static let byKey = Dictionary(uniqueKeysWithValues: all.map { ($0.key, $0) })

    private static func entry(
        _ key: String,
        _ category: SettingCategory,
        _ title: String,
        _ kind: SettingKind,
        _ tier: SettingTier = .preference,
        aliases: String = "",
        summary: String
    ) -> SettingSpec {
        SettingSpec(key: key, category: category, title: title, kind: kind,
                    tier: tier, aliases: aliases, summary: summary)
    }

    private static let hours: SettingKind = .integer(0...23)

    private static let reasoningLevels: SettingKind = .choice([
        "automatic", "off", "minimal", "low", "medium", "high", "xhigh", "max",
    ])

    static let all: [SettingSpec] = general + recording + dayMemory + privacy + devices + models + writing + dictation

    private static let general: [SettingSpec] = [
        entry("menuBarOnly", .general, "Menu bar only (hide Dock icon)", .bool,
              summary: "Run from the menu bar without a Dock icon or a window at launch."),
        entry("appTheme", .general, "Theme", .choice(["system", "light", "dark"]),
              aliases: "appearance dark mode light mode color scheme",
              summary: "Window appearance: match the system, light, or dark."),
        entry("appLanguage", .general, "App language",
              .choice([
                  "system", .init("english", stored: "en"), .init("simplifiedChinese", stored: "zh-Hans"),
                  .init("traditionalChinese", stored: "zh-Hant"),
                  .init("hindi", stored: "hi"), .init("spanish", stored: "es"), .init("arabic", stored: "ar"),
                  .init("french", stored: "fr"), .init("bengali", stored: "bn"), .init("portuguese", stored: "pt"),
                  .init("indonesian", stored: "id"), .init("urdu", stored: "ur"), .init("russian", stored: "ru"),
                  .init("german", stored: "de"), .init("japanese", stored: "ja"), .init("nigerianPidgin", stored: "pcm"),
                  .init("egyptianArabic", stored: "ar-EG"), .init("marathi", stored: "mr"), .init("vietnamese", stored: "vi"),
                  .init("telugu", stored: "te"), .init("swahili", stored: "sw"), .init("hausa", stored: "ha"),
                  .init("korean", stored: "ko"), .init("italian", stored: "it"), .init("serbianLatin", stored: "sr-Latn"),
              ]),
              aliases: "interface language English Chinese Hindi Spanish Arabic French Bengali Portuguese Indonesian "
                  + "Urdu Russian German Japanese Nigerian Pidgin Egyptian Arabic Marathi Vietnamese Telugu Swahili Hausa Korean "
                  + "Traditional Chinese Italian Serbian Montenegrin",
              summary: "Interface language: follow the system or choose one of the supported languages."),
        entry("textSize", .general, "Text size", .choice(["small", "standard", "large", "larger", "largest"]),
              aliases: "font size larger text smaller text zoom readability",
              summary: "App-wide text size."),
        entry("quickRecallEnabled", .ask, "Enable the Quick Recall shortcut", .bool, .consent,
              aliases: "system-wide ask anywhere global hotkey",
              summary: "Register a global shortcut that opens Quick Recall (search, commands and Ask) from any app."),
        entry("quickRecallShortcut", .ask, "Quick Recall shortcut", .structured,
              aliases: "ask hotkey keyboard key combination",
              summary: "Key combination that opens Quick Recall, as a key code and modifier flags."),
        entry("selectionActionsEnabled", .ask, "Enable the selection actions shortcut", .bool, .consent,
              aliases: "rewrite selected text global hotkey",
              summary: "Register a global shortcut that reads the text selected in the frontmost app and offers AI actions on it."),
        entry("selectionActionsShortcut", .ask, "Selection actions shortcut", .structured,
              aliases: "selection actions hotkey keyboard key combination",
              summary: "Key combination that opens selection actions, as a key code and modifier flags."),
        entry("windowHandoffEnabled", .ask, "Enable the Hand off shortcut", .bool, .consent,
              aliases: "hand off handoff window agent global hotkey",
              summary: "Register a global shortcut that reads the focused window and hands its task to Agent Mode, Claude Code, Codex, or the clipboard."),
        entry("windowHandoffShortcut", .ask, "Hand off shortcut", .structured,
              aliases: "hand off handoff hotkey keyboard key combination",
              summary: "Key combination that hands off the focused window, as a key code and modifier flags."),
        entry("shadowEnabled", .ask, "Enable Shadow Mode shortcut", .bool, .consent,
              aliases: "shadow mode cursor voice screen vision assistant pointer global hotkey",
              summary: "Register a global voice shortcut that inspects the cursor position, screen, and Accessibility labels on demand."),
        entry("shadowLocalEnabled", .ask, "Use Local Shadow", .bool, .consent,
              aliases: "local private commands guide",
              summary: "Use installed models and native controls. Turning this off restores conversational Shadow and its provider settings."),
        entry("shadowLiveEnabled", .ask, "Hands-free session", .bool, .consent,
              aliases: "local shadow live voice microphone window screen hands-free",
              summary: "Keep the microphone and focused window active during a local session. Say Stop to end."),
        entry("shadowLiveModel", .ask, "Local Shadow model",
              .choice(["automatic", "qwen3.5-2b", "qwen4-35b-a3b"]),
              aliases: "shadow hands free vision screen draft model automatic",
              summary: "Model for hands-free screen answers and drafts. No model is downloaded by this setting."),
        entry("shadowControlEnabled", .ask, "Allow document changes", .bool, .consent,
              aliases: "local shadow control",
              summary: "Allow one native document action per command. Text insertion always requires a separate review."),
        entry("shadowMeetingsEnabled", .ask, "Allow meeting drafts", .bool, .consent,
              aliases: "local shadow meeting notes",
              summary: "Allow a local draft from the notes of one named meeting when Local Shadow control is enabled."),
        entry("shadowShortcut", .ask, "Shadow Mode shortcut", .structured,
              aliases: "shadow mode hotkey keyboard key combination",
              summary: "Key combination that triggers Shadow Mode, as a key code and modifier flags."),
        entry("shadowTriggerMode", .ask, "Shadow Mode start and stop",
              .choice([
                  .init("pushToTalk", stored: "Push to talk"),
                  .init("toggle", stored: "Toggle"),
                  .init("tapOrHold", stored: "Tap or hold"),
              ]),
              aliases: "shadow mode push to talk toggle tap hold",
              summary: "How the Shadow Mode shortcut starts and stops listening."),
        entry("shadowSpeakReplies", .ask, "Speak Shadow Mode replies", .bool,
              aliases: "shadow mode kokoro voice speech read aloud",
              summary: "Read Shadow Mode answers aloud with Kokoro 82M on this Mac."),
        entry("shadowAllowMemoryTools", .ask, "Use LokalBot memory in Shadow Mode", .bool, .consent,
              aliases: "shadow mode memory meetings screen files agent notes personal context",
              summary: "Allow Shadow Mode to make narrow read-only queries into enabled LokalBot memory sources when asked."),
    ]

    private static let recording: [SettingSpec] = [
        entry("autoRecordMode", .recording, "When a meeting is detected",
              .choice([
                  .init("automatic", stored: "Record automatically"),
                  .init("ask", stored: "Ask via notification"),
                  .init("manual", stored: "Never auto-record"),
              ]),
              .consent, aliases: "auto record detection notification",
              summary: "Record detected meetings automatically, ask with a notification, or never record automatically."),
        entry("detectOtherBrowserCalls", .recording, "Detect other browser calls", .bool, .consent,
              aliases: "browser microphone unspecified site corporate calls",
              summary: "Detect calls on other sites through sustained browser microphone use. The browser's audio can include other tabs. Turning this on widens detection."),
        entry("additionalCallApps", .recording, "Additional call apps", .structured, .readOnly,
              aliases: "native app bundle custom corporate eXpress",
              summary: "Additional native call apps as a JSON list of objects with an identifier and optional display name. Choose or remove apps in Settings → Meetings; this list is read-only from the terminal."),
        entry("startConfirmationSeconds", .recording, "Audio confirmation before starting",
              .integer(startConfirmationSecondsRange), .consent,
              aliases: "start delay detection seconds audio",
              summary: "Seconds of audio activity required before starting when a call needs audio confirmation."),
        entry("stopDebounceSeconds", .recording, "Wait before stopping", .number(5...120),
              aliases: "stop debounce delay seconds audio",
              summary: "Seconds the meeting app's audio must be gone before the recording stops."),
        entry("calendarDetectionEnabled", .recording, "Use calendar to improve detection", .bool, .consent,
              aliases: "calendar events detection",
              summary: "Read the Mac calendar to confirm meetings and title recordings."),
        entry("useCalendarTitles", .recording, "Use calendar titles for recordings", .bool,
              summary: "Name recordings after the matched calendar event."),
        entry("requireCalendarForBrowser", .recording, "Require a calendar match for browser auto-recording", .bool,
              .consent,
              summary: "Only auto-record a browser meeting when a calendar event with a meeting link backs it. Turning it off widens auto-recording."),
        entry("autoTranscribe", .recording, "Transcribe automatically after each meeting", .bool,
              summary: "Transcribe each meeting when it ends."),
        entry("autoSummarize", .recording, "Summarize automatically after transcription", .bool,
              summary: "Write meeting notes once transcription finishes."),
        entry("handOffActionsAfterSummary", .recording, "Hand off my actions to Agent Mode after each summary",
              .bool, .consent, aliases: "agent swarm handoff action items tasks automatic",
              summary: "After each summary, open one Agent Mode task per open action that is yours, with the meeting's notes attached."),
        entry("startHandoffsAutomatically", .recording, "Start handoffs automatically", .bool, .consent,
              aliases: "agent swarm handoff auto start send",
              summary: "Handed-off Agent Mode tasks start on their own instead of waiting in the composer for Send."),
        entry("echoCancellation", .recording, "Remove the other side from your microphone track", .bool,
              aliases: "echo cancellation headphones",
              summary: "Subtract the system-audio track from the microphone track before transcription."),
        entry("noteTemplate", .recording, "Notes template",
              .choice(["meeting", "lecture", "studyGuide", "podcast", "freeform"]),
              aliases: "summary sections headings",
              summary: "Section headings the notes use: meeting, lecture, study guide, podcast, or free-form."),
        entry("summaryLanguage", .recording, "Notes language", .text(.languageCode),
              aliases: "summary language translate",
              summary: "Language of meeting notes: \"match\" follows the transcript, a language code forces one, \"custom:<name>\" names another."),
        entry("meetingNotesUseCalendarContext", .recording, "Give notes the calendar title and invited names", .bool,
              .consent, aliases: "attendees participants names summary context",
              summary: "Let meeting notes use the calendar title and invited names as context."),
        entry("meetingNotesUseScreenTitles", .recording, "Give notes the titles of documents on screen", .bool,
              .consent, aliases: "screen documents slides summary context",
              summary: "Let meeting notes use the titles of documents on screen during the call."),
        entry("useCalendarAgenda", .recording, "Use invitation agendas", .bool, .consent,
              aliases: "agenda calendar invitation notes description",
              summary: "Read the invitation agenda and save it with calendar-matched recordings."),
        entry("meetingNoteExportEnabled", .recording, "Export a note for each meeting", .bool, .consent,
              aliases: "obsidian logseq markdown vault meeting notes export folder",
              summary: "Write one note per meeting to the meeting note export folder."),
        entry("meetingNoteExportFolder", .recording, "Meeting note export folder", .text(.path), .consent,
              aliases: "obsidian logseq markdown vault meeting notes export folder",
              summary: "Folder that receives one note per meeting."),
        entry("meetingNoteExportFormat", .recording, "Format",
              .choice([
                  .init("markdown", stored: "Markdown"),
                  .init("obsidian", stored: "Obsidian"),
                  .init("logseq", stored: "Logseq"),
              ]),
              aliases: "meeting note export format obsidian logseq markdown",
              summary: "Meeting note format: Markdown, Obsidian, or Logseq."),
        entry("meetingNoteExportIncludesTranscript", .recording, "Include the transcript", .bool, .consent,
              aliases: "meeting notes export transcript",
              summary: "Add the transcript to each exported meeting note."),
        entry("includeRecapAttribution", .recording, "Include 'Captured locally with LokalBot (no meeting bot)'", .bool,
              aliases: "recap attribution footer slack email follow up lokalbot no meeting bot",
              summary: "Append a short LokalBot attribution footer when copying recaps and follow-ups. Off by default."),
        entry("multiSpeakerDiarization", .recording, "Separate voices by speaker", .bool,
              aliases: "diarization speakers voices",
              summary: "Separate voices on the microphone and system tracks after recording."),
        entry("diarizationModel", .recording, "Speaker model", .choice(["community1", "nemotron3"]),
              aliases: "diarization pyannote nemotron",
              summary: "Model that separates speakers: Pyannote Community-1 or Nemotron 3."),
        entry("liveRadarEnabled", .recording, "Offer Live Radar during meetings", .bool, .consent,
              aliases: "live radar commitments decisions questions contradictions think model",
              summary: "Offer Live Radar while a meeting records. It reads the live transcript with your Think model and starts only when you press Start Radar."),
        entry("liveAnswersEnabled", .recording, "Answer questions from your work during calls", .bool, .consent,
              aliases: "live answers questions problems documents code github memory think model",
              summary: "When Live Radar catches a question or problem, your Think model looks for the answer in your work: projects, actions and memory first, then meetings, chosen folders, and screen text when screen memory is also enabled for Live Radar."),
        entry("liveAnswerFolders", .recording, "Folders and repositories it may read", .textList, .consent,
              aliases: "live answers folders repositories documents code github",
              summary: "Folders live answers may read: documents, sheets and PDFs, and in git repositories tracked code, commits, and pull requests and issues through the GitHub CLI."),
        entry("liveRadarPanelEnabled", .recording, "Show the floating Live Radar panel during meetings", .bool,
              aliases: "live radar floating panel overlay window always on top",
              summary: "Open the floating Live Radar panel when a recording starts (once Live Radar is on) and when the radar starts."),
        entry("liveRadarPanelHiddenFromCapture", .recording, "Hide the floating panel from screen sharing and recordings", .bool, .consent,
              aliases: "live radar panel screen share recording privacy hidden",
              summary: "Leave the floating Live Radar panel out of screen sharing and screen recordings. Turn off to record a demo of it."),
        entry("museScreenAnswersEnabled", .recording, "Include screen memory in live answers", .bool, .consent,
              aliases: "live radar screen memory answers questions screenshots think model",
              summary: "Let Live Radar search screen memory on this Mac and crop matching captures into thumbnails. Runs inside the live-answer lookup when both switches are on, or checks screen captures directly otherwise."),
        entry("turnByTurnLiveTextEnabled", .recording, "Turn-by-turn live text", .bool,
              aliases: "live transcript preview turns pauses realtime speech local radar",
              summary: "While the live transcript preview runs, cut the audio at pauses and transcribe each turn with the Transcribe model, for text about a second after a speaker stops. Live Radar then reads after each turn."),
        entry("museLiveTextEnabled", .recording, "Fast live text with Muse Voice Transcribe", .bool, .consent,
              aliases: "meta muse voice transcribe realtime live transcript speech cloud audio",
              summary: "Stream meeting audio to Muse Voice Transcribe while the live transcript preview runs, for text within a second of each turn. Needs the api.meta.ai approval."),
        entry("microphoneIsUser", .recording, "My microphone is me", .bool, .consent,
              aliases: "speaker attribution me shared microphone",
              summary: "Attribute microphone speech to you unless corrected. Turn off when several people share this Mac's microphone."),
        entry("rememberSpeakerVoices", .recording, "Remember speaker voices", .bool, .consent,
              aliases: "voice profiles biometrics speaker recognition auto name",
              summary: "Enroll encrypted local voice profiles when you name speakers and recognize returning voices on calls."),
    ]

    private static let dayMemory: [SettingSpec] = [
        entry("trackingEnabled", .dayMemory, "Track app & window activity", .bool, .consent,
              aliases: "activity timeline apps windows",
              summary: "Record the active app and window title for the day timeline."),
        entry("screenContextCaptureMode", .dayMemory, "Screen context",
              .choice([
                  .init("activityOnly", stored: "Activity only"),
                  .init("accessibleText", stored: "Text context"),
                  .init("visualContext", stored: "Text + visual context"),
              ]),
              .consent, aliases: "screen capture text screenshots ocr",
              summary: "What screen memory keeps: activity only, visible text, or text with encrypted screenshots."),
        entry("screenshotsEnabled", .dayMemory, "Screenshots (legacy switch)", .bool, .readOnly,
              summary: "Kept for older builds and set from screenContextCaptureMode. Change that instead."),
        entry("screenshotIntervalMinutes", .dayMemory, "Idle capture interval", .number(nil),
              aliases: "screenshot frequency fallback minutes",
              summary: "Minutes between fallback captures while you stay active in one place."),
        entry("meetingVisualContextEnabled", .dayMemory, "Capture low-frequency visual context during meetings", .bool,
              .consent, summary: "Capture change-driven screen context while a meeting is recording."),
        entry("suggestActionCompletion", .dayMemory, "Suggest actions that look done", .bool,
              aliases: "completed actions done mark done screen evidence",
              summary: "Offer \"Looks done?\" on open actions when retained screen text shows them finished."),
        entry("dayDigestAutoEnabled", .daily, "Generate the day digest automatically", .bool, .consent,
              aliases: "journal daily summary",
              summary: "Write the day digest automatically after the digest hour."),
        entry("dayDigestHour", .daily, "Day digest hour", hours,
              aliases: "journal daily summary time",
              summary: "Local hour (0–23) after which today's digest is generated."),
        entry("dayDigestCustomPrompt", .daily, "Digest instructions", .text(.plain), .consent,
              aliases: "prompt daily journal",
              summary: "Extra guidance for the digest prompt. Empty keeps the built-in prompt."),
        entry("codingAgentEvidenceEnabled", .dayMemory, "Read coding agent sessions", .bool, .consent,
              aliases: "claude code codex antigravity t3 code agent transcripts sessions digest pull requests commits",
              summary: "Read local Claude Code, Codex, Antigravity, and T3 Code sessions into day evidence."),
        entry("codingAgentReadsClaudeCode", .dayMemory, "Read Claude Code sessions", .bool, .consent,
              summary: "Include Claude Code sessions when coding-agent sessions are read."),
        entry("codingAgentReadsCodex", .dayMemory, "Read Codex sessions", .bool, .consent,
              summary: "Include Codex sessions when coding-agent sessions are read."),
        entry("codingAgentReadsAntigravity", .dayMemory, "Read Antigravity sessions", .bool, .consent,
              summary: "Include Antigravity sessions when coding-agent sessions are read."),
        entry("codingAgentReadsT3Code", .dayMemory, "Read T3 Code sessions", .bool, .consent,
              summary: "Include T3 Code sessions when coding-agent sessions are read."),
        entry("codingAgentExcludedFolders", .dayMemory, "Never read sessions in these folders",
              .text(.commaSeparated), .consent,
              aliases: "coding agent exclude folders projects repositories",
              summary: "Comma-separated folders whose coding-agent sessions are never read."),
        entry("codingAgentNotesEnabled", .dayMemory, "Read coding agent notes", .bool, .consent,
              aliases: "claude code codex agent memory notes memories search",
              summary: "Read the notes Claude Code and Codex keep for themselves into a searchable index."),
        entry("dailyMemoryExportEnabled", .daily, "Export a daily memory note", .bool, .consent,
              aliases: "markdown obsidian logseq export",
              summary: "Write a daily memory note to the export folder."),
        entry("dailyMemoryExportFolder", .daily, "Daily memory export folder", .text(.path), .consent,
              aliases: "markdown obsidian logseq export folder",
              summary: "Folder that receives the daily memory note."),
        entry("dailyMemoryExportFormat", .daily, "Format",
              .choice([
                  .init("markdown", stored: "Markdown"),
                  .init("obsidian", stored: "Obsidian"),
                  .init("logseq", stored: "Logseq"),
              ]),
              aliases: "daily memory export format",
              summary: "Daily memory note format: Markdown, Obsidian, or Logseq."),
        entry("dailyMemoryExportHour", .daily, "Daily memory export hour", hours,
              summary: "Local hour (0–23) at which the daily memory note is refreshed."),
        entry("dreamingEnabled", .daily, "Review the day overnight", .bool, .consent,
              aliases: "dream morning brief projects goals pins",
              summary: "Compile the previous day into a morning brief and project memory overnight."),
        entry("dreamingHour", .daily, "Overnight review hour", hours,
              aliases: "dream time",
              summary: "Local hour (0–23) after which the overnight review may run."),
        entry("askMemoryEnabled", .personalContext, "Remember what I tell Ask", .bool, .consent,
              aliases: "about you remember memory facts preferences goals principles",
              summary: "Save \"Remember …\" statements from Ask and give the selected ones to the Think model."),
        entry("fileSearchEnabled", .files, "Search my files", .bool, .consent,
              aliases: "files folders documents pdf photos pictures screenshots digup search by meaning",
              summary: "Index the chosen folders on this Mac so Ask can search them by what they show or say."),
        entry("fileSearchFolders", .files, "Folders to search", .textList, .consent,
              aliases: "files folders documents downloads desktop pictures",
              summary: "Absolute paths of the folders Files reads. Adding one widens what LokalBot reads."),
        entry("fileSearchIncludesMedia", .files, "Include recordings and video", .bool, .consent,
              aliases: "files audio video recordings podcasts movies sound moments",
              summary: "Files also reads recordings and video: sound 30 seconds at a time and a frame per shot."),
        entry("fileSearchReadsOnBattery", .files, "Read big folders on battery", .bool, .preference,
              aliases: "files battery charger power plugged in first pass indexing",
              summary: "Read a folder's first pass on battery too. Off, it waits for a charger; new files are read right away."),
        entry("personalLearningEnabled", .personalContext, "Learn about me from my meetings and work", .bool, .consent,
              aliases: "learn about me automatic facts goals profile overnight",
              summary: "After the overnight review, learn facts and goals about you from your own lines in that day's meetings, coding-agent requests, Ask questions, and work memory."),
        entry("personalLearningFromDictation", .personalContext, "Learn from my dictation", .bool, .consent,
              aliases: "about you learn dictation dictated speech",
              summary: "Also learn from what you dictate; the dictated words are kept, encrypted, for at most two days."),
        entry("memoryRoutinesEnabled", .daily, "Enable safe local routines", .bool, .consent,
              aliases: "routines standup work log journal",
              summary: "Run the curated local routines that write into the routine folder."),
        entry("memoryRoutineFolder", .daily, "Routine folder", .text(.path), .consent,
              summary: "The only folder routines write to."),
        entry("enabledMemoryRoutines", .daily, "Enabled routines",
              .choiceList(["postMeetingFollowUp", "dailyStandup", "weeklyWorkLog", "unfinishedActions", "localJournal"]), .consent,
              aliases: "routines standup work log journal follow-up",
              summary: "Which routines run."),
        entry("memoryRoutineHour", .daily, "Routine hour", hours,
              summary: "Local hour (0–23) at which daily routines run."),
        entry("memoryRoutineWeekday", .daily, "Weekly log day", .integer(1...7),
              summary: "Weekday of the weekly work log: 1 is Sunday, 7 is Saturday."),
    ]

    private static let devices: [SettingSpec] = [
        entry("companionSharingEnabled", .devices, "Share with my phones and tablets", .bool, .consent,
              aliases: "companion iphone ipad android phone tablet sync pair devices tailscale local network",
              summary: "Listen for paired phones and tablets on the local network and Tailscale, and send them an encrypted copy of the shared data classes."),
        entry("companionShareMeetings", .devices, "Share meetings", .bool, .consent,
              aliases: "companion meetings summaries notes actions decisions",
              summary: "Meeting titles, times, people's display names, projects, summaries, your notes, actions, decisions, and open questions."),
        entry("companionShareTranscripts", .devices, "Share transcripts", .bool, .consent,
              aliases: "companion transcript speakers",
              summary: "Transcript text with times and speaker display names; never speaker evidence or voice profiles."),
        entry("companionShareDigests", .devices, "Share Day Digests", .bool, .consent,
              aliases: "companion digest journal daily",
              summary: "Each day's digest, with screen citations reduced to their time."),
        entry("companionShareTimeline", .devices, "Share the Timeline", .bool, .consent,
              aliases: "companion timeline activity apps sessions coding agents saved moments",
              summary: "Work sessions, apps, time per project, coding-agent sessions, and saved moments."),
        entry("companionShareWindowTitles", .devices, "Include window titles", .bool, .consent,
              aliases: "companion timeline window titles",
              summary: "Window titles in the shared Timeline."),
        entry("companionSharePeople", .devices, "Share people", .bool, .consent,
              aliases: "companion people names",
              summary: "Display names, open work, decisions, and meetings together; never email addresses."),
        entry("companionShareProjects", .devices, "Share projects", .bool, .consent,
              aliases: "companion projects tracked where it stands",
              summary: "Tracked projects with where they stand, actions, decisions, time, and meetings."),
        entry("companionHistory", .devices, "Shared history",
              .choice([
                  .init("days30", stored: 30), .init("days90", stored: 90),
                  .init("days365", stored: 365), .init("all", stored: 0),
              ]),
              .consent, aliases: "companion history days window how far back",
              summary: "How far back the copy on your devices reaches: 30, 90 or 365 days, or all history."),
        entry("companionAnswersQuestions", .devices, "Answer questions from my devices", .bool, .consent,
              aliases: "companion ask questions phone",
              summary: "Answer questions from paired devices with the Think model and its existing approvals."),
        entry("companionAcceptsRecordings", .devices, "Accept recordings from my devices", .bool, .consent,
              aliases: "companion record recording phone audio upload",
              summary: "Make meetings from recordings sent by paired devices, processed like any recording on this Mac."),
        entry("companionPort", .devices, "Port", .integer(1024...65535),
              aliases: "companion port tcp listener",
              summary: "TCP port the listener uses while sharing is on."),
        entry("companionAdvertisesOnBonjour", .devices, "Advertise on the local network", .bool, .consent,
              aliases: "companion bonjour mdns discovery",
              summary: "Announce the Mac with Bonjour so devices find it on the same network. Off leaves the addresses saved at pairing, such as Tailscale."),
    ]

    private static let privacy: [SettingSpec] = [
        entry("retentionDays", .dayMemory, "Screen context retention", .integer(nil), .consent,
              aliases: "delete cleanup days images",
              summary: "Days screen context is kept. Shortening it deletes older captures, so it goes through the retention review."),
        entry("keepOCRTextForever", .dayMemory, "Keep screen text forever", .bool, .consent,
              aliases: "retention text OCR vectors",
              summary: "Keep captured screen text after the retention period."),
        entry("excludedApps", .dayMemory, "Never capture these apps", .text(.commaSeparated), .consent,
              aliases: "exclude applications",
              summary: "Comma-separated app names never captured; their time shows as Private."),
        entry("excludedScreenDomains", .dayMemory, "Never capture these sites", .text(.commaSeparated), .consent,
              aliases: "domain exclusions",
              summary: "Comma-separated hosts or URL prefixes excluded from screen text and pixels."),
    ]

    private static let models: [SettingSpec] = [
        entry("transcriptionModel", .models, "Transcribe model",
              .choice([
                  .init("qwenASR17BLokalBotV5", stored: "qwen3-asr-1.7b-lokalbot-v5"),
                  .init("qwenASR06BLokalBotV1", stored: "qwen3-asr-0.6b-lokalbot-v1"),
                  .init("parakeetUltra", stored: "parakeet-ultra"),
                  .init("cohere2Nano", stored: "cohere-transcribe-2.0-nano"),
                  .init("peelListen1", stored: "peel-listen-1"),
                  .init("whisperLarge", stored: "whisper-large-v3-turbo"),
                  .init("tinyASR", stored: "tinyasr"),
                  .init("appleSpeech", stored: "apple-speech"),
                  .init("qwenASR17BLokalBotV3", stored: "qwen3-asr-1.7b-lokalbot-v3"),
                  .init("qwenASR17B", stored: "qwen3-asr-1.7b"),
                  .init("qwenASR06B", stored: "qwen3-asr-0.6b"),
                  .init("parakeetV3", stored: "parakeet-v3"),
                  .init("parakeetV2", stored: "parakeet-v2"),
                  .init("graniteSpeech5", stored: "granite-speech-5.0-2b"),
                  .init("graniteSpeech", stored: "granite-speech"),
                  .init("senseVoice", stored: "sense-voice"),
                  .init("gigaamRussian", stored: "gigaam-russian"),
                  .init("funASRNano", stored: "fun-asr-nano-2512"),
                  .init("cohere", stored: "cohere-transcribe"),
                  .init("remoteServer", stored: "remote-server"),
              ]),
              .consent, aliases: "ASR speech whisper qwen parakeet tinyasr apple speech speechanalyzer",
              summary: "Speech model for meetings and dictation. remoteServer uses the transcription server."),
        entry("graniteSpeechModel", .models, "Granite Speech model", .structured,
              summary: "Model and projector files used when Granite Speech is selected."),
        entry("funASRNanoModelDirectory", .models, "Fun-ASR-Nano model folder", .text(.path),
              summary: "Your sherpa-onnx model folder for Fun-ASR-Nano; never copied or deleted."),
        entry("remoteTranscriptionBaseURL", .models, "Transcription server URL", .text(.url), .consent,
              aliases: "speech to text server openai groq whisper.cpp",
              summary: "OpenAI-style speech-to-text server. Audio is sent only to an approved origin."),
        entry("remoteTranscriptionModel", .models, "Transcription server model", .text(.modelID),
              summary: "Model sent to the transcription server. Empty sends none."),
        entry("approvedRemoteTranscriptionOrigins", .models, "Origins approved for audio", .textList, .consent,
              aliases: "approval transcription server audio",
              summary: "Origins allowed to receive meeting, dictation, and live-preview audio."),
        entry("transcriptionLanguage", .models, "Transcription language", .text(.languageCode),
              aliases: "ASR spoken language",
              summary: "Spoken language: \"auto\" detects it, or a language code such as en or de."),
        entry("transcriptionPrompt", .models, "Transcription vocabulary", .text(.plain),
              aliases: "names acronyms spelling",
              summary: "Names and terms passed to prompt-capable speech models."),
        entry("autoTranscriptionVocabulary", .models, "Add known names to transcription", .bool, .consent,
              aliases: "names attendees calendar vocabulary spelling",
              summary: "Add names LokalBot already knows to prompt-capable speech models."),
        entry("semanticSearchEnabled", .ask, "Enable search by meaning", .bool, .consent,
              aliases: "embeddings embeddinggemma meaning search",
              summary: "Search by meaning with a local embedding model, downloaded on first use."),
        entry("speechVoice", .models, "Read-aloud voice",
              .choice([
                  .init("heart", stored: "af_heart"),
                  .init("bella", stored: "af_bella"),
                  .init("sarah", stored: "af_sarah"),
                  .init("sky", stored: "af_sky"),
                  .init("adam", stored: "am_adam"),
                  .init("puck", stored: "am_puck"),
                  .init("emma", stored: "bf_emma"),
                  .init("fable", stored: "bm_fable"),
                  .init("george", stored: "bm_george"),
              ]),
              aliases: "kokoro tts text to speech",
              summary: "Kokoro voice used to read text aloud."),
        entry("speechSpeed", .models, "Read-aloud speed", .number(0.5...2.0),
              aliases: "kokoro tts rate",
              summary: "Playback speed for read-aloud."),
        entry("summarizerBackend", .models, "Think model backend",
              .choice([
                  .init("builtIn", stored: "Built-in (no setup)"),
                  .init("appleIntelligence", stored: "Apple Intelligence"),
                  .init("ollama", stored: "Ollama"),
                  .init("openAICompatible", stored: "OpenAI-compatible server"),
                  .init("chatGPTPlan", stored: "ChatGPT plan"),
                  .init("claudePlan", stored: "Claude plan"),
                  .init("antigravityPlan", stored: "Antigravity plan"),
                  .init("geminiPlan", stored: "Gemini plan"),
              ]),
              .consent, aliases: "main llm remote processing destination inference think summarization apple ollama openai chatgpt claude antigravity gemini subscription plan",
              summary: "Where the Think model runs. Remote servers receive content only after their origin is approved."),
        entry("builtInModelID", .models, "Built-in Think model", .text(.modelID),
              aliases: "gguf llama model",
              summary: "Catalog id of the on-device Think model."),
        entry("unifiedInferenceEnabled", .models, "Use unified inference engine (experimental)", .bool,
              aliases: "lokalbot-inferd unified inference daemon llama-server llguidance experimental",
              summary: "Run built-in Think, embedding, and autocomplete models on lokalbot-inferd instead of legacy llama-server. Multimodal and speech models stay on llama-server."),
        entry("customBuiltInModels", .models, "Imported Think models", .structured, .readOnly,
              summary: "Models added from Hugging Face or a file. Managed in Settings → Models."),
        entry("ollamaBaseURL", .models, "Ollama server URL", .text(.url), .consent,
              aliases: "local remote endpoint host",
              summary: "Ollama server used when Think runs on Ollama."),
        entry("ollamaModel", .models, "Ollama model", .text(.modelID),
              summary: "Ollama model name for Think."),
        entry("openAIBaseURL", .models, "OpenAI-compatible server URL", .text(.url), .consent,
              aliases: "remote processing endpoint host base URL",
              summary: "OpenAI-compatible server used when Think runs on one."),
        entry("openAIModel", .models, "OpenAI-compatible model", .text(.modelID),
              aliases: "remote inference model name",
              summary: "Model name sent to the OpenAI-compatible server."),
        entry("openRouterDataPolicy", .models, "OpenRouter data policy", .choice(["privateOnly", "accountPolicy"]),
              .consent, aliases: "openrouter provider data collection",
              summary: "privateOnly asks OpenRouter for providers that don't collect data; accountPolicy follows your account settings."),
        entry("modelDownloadSource", .models, "Download models from",
              .choice(["huggingFace", "hfMirror", "modelScope"]), .consent,
              aliases: "model download source mirror hf-mirror modelscope china",
              summary: "huggingFace downloads model files from huggingface.co; hfMirror and modelScope use hf-mirror.com or modelscope.cn for mainland China. Every file is still checked against its pinned SHA-256."),
        entry("approvedRemoteInferenceOrigins", .models, "Origins approved for Think", .textList, .consent,
              aliases: "approval remote server",
              summary: "Origins allowed to receive transcript, screen text, and agent context, including scheduled runs."),
        entry("chatGPTPlanModel", .models, "ChatGPT plan model", .text(.modelID),
              summary: "Model slug for the ChatGPT plan."),
        entry("claudePlanModel", .models, "Claude plan model", .text(.modelID),
              summary: "Model for the Claude plan: an alias such as sonnet or a full model id. Empty uses Claude Code's default."),
        entry("antigravityPlanModel", .models, "Antigravity plan model", .text(.modelID),
              summary: "Model slug for the Antigravity plan (agy models). Empty uses Antigravity CLI's default."),
        entry("geminiPlanModel", .models, "Gemini plan model", .text(.modelID),
              summary: "Model slug for the Gemini plan (gemini models). Empty uses Gemini CLI's default."),
        entry("generationBudgetPreset", .models, "Think processing budget",
              .choice(["conservative", "standard", "generous", "unlimited"]),
              aliases: "generation budget limit tokens time requests unlimited conservative generous summary meeting notes",
              summary: "Time and token budget for meeting notes."),
        entry("thinkReasoningLevel", .models, "Think reasoning level", reasoningLevels,
              aliases: "reasoning effort thinking budget think off low medium high",
              summary: "How much the Think model reasons. automatic uses the model's own default."),
        entry("agentReasoningLevel", .models, "Agent reasoning level", reasoningLevels,
              aliases: "agent mode reasoning effort",
              summary: "Agent Mode's reasoning level. Absent follows the Think reasoning level."),
        entry("cotypingBuiltInModelID", .models, "Autocomplete model", .text(.modelID),
              aliases: "writing code suggestions weights",
              summary: "Catalog id of the on-device autocomplete model."),
        entry("cotypingBackend", .models, "Autocomplete server", .choice(["onDevice", "thinkServer", "server"]), .consent,
              aliases: "run autocomplete remote cloud api key url openrouter ollama lm studio llama-server tailscale network another computer think's server request type",
              summary: "Where autocomplete runs: this Mac, Think's server, or another server."),
        entry("cotypingServerBaseURL", .models, "Autocomplete server URL", .text(.url), .consent,
              summary: "OpenAI-compatible server for autocomplete. Typing is sent only to an approved origin."),
        entry("cotypingServerModel", .models, "Autocomplete server model", .text(.modelID),
              summary: "Model id on the autocomplete server."),
        entry("cotypingThinkServerModel", .models, "Autocomplete model on Think's server", .text(.modelID),
              summary: "Model id on Think's server. Empty uses Think's model."),
        entry("cotypingServerRequestStyle", .models, "Autocomplete request type",
              .choice(["automatic", "textCompletion", "chat"]),
              summary: "Request format for the autocomplete server."),
        entry("approvedRemoteAutocompleteOrigins", .models, "Origins approved for autocomplete", .textList, .consent,
              aliases: "approval autocomplete server typing",
              summary: "Origins allowed to receive what you type for autocomplete."),
    ]

    private static let writing: [SettingSpec] = [
        entry("cotypingEnabled", .writing, "Enable autocomplete", .bool, .consent,
              aliases: "ghost text suggestions cotyping",
              summary: "Show inline suggestions as you type in other apps."),
        entry("cotypingUserName", .writing, "Your name (optional)", .text(.plain),
              summary: "Author name used as a voice cue."),
        entry("cotypingStyleNote", .writing, "Writing style (optional)", .text(.plain), .consent,
              summary: "Free-form style guidance such as concise or British spelling."),
        entry("cotypingLanguages", .writing, "Languages (optional)", .text(.commaSeparated),
              summary: "Languages you usually write in."),
        entry("cotypingExtendedContext", .writing, "Notes for autocomplete", .text(.plain), .consent,
              aliases: "glossary jargon context",
              summary: "Notes, glossary, or jargon added to the autocomplete prompt."),
        entry("cotypingMultiLine", .writing, "Allow multi-line suggestions", .bool,
              summary: "Allow suggestions that span lines."),
        entry("cotypingMaxWords", .writing, "Suggestion length", .integer(nil),
              aliases: "words length",
              summary: "Target suggestion length in words."),
        entry("cotypingCurrentWordOnly", .writing, "Current word only", .bool,
              aliases: "spelling finish word single word completion length",
              summary: "Finish the word you are typing and never suggest the next word."),
        entry("cotypingDebounceMs", .writing, "Pause before suggesting", .integer(20...1_000),
              aliases: "autocomplete delay latency milliseconds",
              summary: "Milliseconds of idle typing before the first suggestion request."),
        entry("cotypingAcceptGranularity", .writing, "Each accept takes", .choice(["word", "phrase"]),
              summary: "How much the accept key takes: one word or one phrase."),
        entry("cotypingAcceptKey", .writing, "Accept next",
              .choice([.init("tab", stored: 48), .init("rightArrow", stored: 124)]),
              summary: "Key that accepts the next word or phrase."),
        entry("cotypingFullAcceptKey", .writing, "Accept the rest",
              .choice([
                  .init("backtick", stored: 50),
                  .init("rightArrow", stored: 124),
                  .init("doubleTap", stored: -2),
                  .init("off", stored: -1),
              ]),
              summary: "Key or double-tap gesture that accepts the whole suggestion."),
        entry("cotypingTabMovesToNextField", .writing, "Tab moves to next field", .bool,
              aliases: "autocomplete tab form focus next field single line",
              summary: "In single-line fields outside chat apps and code editors, pass Tab to the app instead of accepting."),
        entry("cotypingAutoAcceptTrailingPunctuation", .writing, "Include trailing punctuation", .bool,
              aliases: "autocomplete accept tab full stop comma period",
              summary: "Take punctuation attached to a word or full completion in the same press."),
        entry("cotypingEscapeBehavior", .writing, "Escape on a suggestion", .choice(["pause", "passThrough"]),
              aliases: "autocomplete esc dismiss pause suggestion",
              summary: "Escape dismisses and pauses briefly, or dismisses and passes Escape to the app."),
        entry("cotypingAddSpaceAfterAccept", .writing, "Add a space after accepting a word", .bool,
              summary: "Add or consume a space after accepting a completed word."),
        entry("cotypingExcludedApps", .writing, "Never suggest in these apps", .text(.commaSeparated), .consent,
              aliases: "exclude autocomplete applications",
              summary: "Comma-separated app names or bundle ids where autocomplete never runs."),
        entry("cotypingExcludedDomains", .writing, "Never suggest on these sites", .text(.commaSeparated), .consent,
              aliases: "exclude autocomplete websites",
              summary: "Comma-separated sites where autocomplete never runs."),
        entry("cotypingAppOverrides", .writing, "Per-app autocomplete settings", .structured, .readOnly,
              aliases: "app settings code editors terminals per app override",
              summary: "Per-app rules for enabling, disabling, code editors, and terminals. Managed in Settings → Autocomplete; read-only from the terminal."),
        entry("cotypingSuggestInIntegratedTerminals", .writing, "Suggest in integrated terminals", .bool, .consent,
              summary: "Allow suggestions in editor and browser terminals."),
        entry("cotypingSelectionSynonyms", .writing, "Synonyms for selected words", .bool, .consent,
              aliases: "labs thesaurus alternatives selected word replace",
              summary: "Show contextual synonyms below a selected word or short phrase."),
        entry("cotypingSelectionSynonymsDelayMs", .writing, "Synonyms delay",
              .integer(200...2_000),
              aliases: "synonyms pause slider delay milliseconds",
              summary: "Milliseconds a selection stays put before showing synonyms."),
        entry("cotypingForceActivateEnabled", .writing, "Enable force-activate shortcut", .bool,
              aliases: "trigger manual shortcut battery paused",
              summary: "Allow triggering an autocomplete suggestion on demand via shortcut."),
        entry("cotypingForceActivateShortcut", .writing, "Force-activate shortcut", .structured,
              aliases: "trigger manual hotkey autocomplete",
              summary: "Keyboard shortcut that requests a suggestion immediately, even when paused."),
        entry("cotypingUseAppContext", .writing, "Use app and window context", .bool, .consent,
              summary: "Use the focused app, window title, and field label as context."),
        entry("cotypingUseClipboard", .writing, "Use clipboard as temporary context", .bool, .consent,
              summary: "Use the current clipboard as context; never stored."),
        entry("cotypingUseVisibleContext", .writing, "Use visible text above the field", .bool, .consent,
              aliases: "autocomplete screen context reply message email",
              summary: "Use visible text above the field as context."),
        entry("cotypingUseWindowText", .writing, "Use the focused window as context", .bool, .consent,
              aliases: "autocomplete window screen recording ocr text recognition whole screen conversation",
              summary: "Read the focused window with on-device text recognition; held in memory only."),
        entry("cotypingUseMeetingMemory", .writing, "Use meeting and work memory", .bool, .consent,
              aliases: "autocomplete context notes decisions projects people",
              summary: "Use relevant meeting notes and work memory as context."),
        entry("cotypingUseScreenMemory", .writing, "Use screen-derived work memory", .bool, .consent,
              aliases: "autocomplete saved context screen activity",
              summary: "Use facts derived from screen memory as context."),
        entry("cotypingUseLocalLearning", .writing, "Learn locally from accepted completions", .bool, .consent,
              summary: "Keep accepted completions, encrypted on this Mac, to improve later suggestions."),
        entry("cotypingLearningExamplesInPrompt", .writing, "Learned examples per suggestion", .integer(1...5),
              summary: "Similar accepted completions added to each request."),
        entry("cotypingMatchHostStyle", .writing, "Match the app font and text color", .bool,
              summary: "Draw suggestions in the field's font and color."),
        entry("cotypingChromiumEnhancedAccessibility", .writing, "Use enhanced accessibility in Chrome-based browsers", .bool, .consent,
              aliases: "chrome arc brave edge accessibility caret font",
              summary: "Turn on the full accessibility mode of Chrome, Arc, Brave and Edge, as screen readers do, "
                + "so suggestions sit at the caret in the page's font size. The browser may run a little slower."),
        entry("cotypingMirrorPreference", .writing, "Suggestion display",
              .choice(["auto", "alwaysInline", "alwaysMirror"]),
              summary: "Show suggestions inline at the caret, in a popup, or choose automatically."),
        entry("cotypingAutocorrect", .writing, "Autocorrect the current word", .bool,
              summary: "Offer a one-key correction for the word you are typing."),
        entry("cotypingEmoji", .writing, "Emoji autocomplete", .bool,
              summary: "Complete :shortcode: emoji."),
        entry("cotypingMacros", .writing, "Macros", .bool,
              summary: "Complete /macros such as math, dates, units, and currency."),
        entry("cotypingInProcessRuntime", .writing, "Use fast in-process runtime", .bool,
              summary: "Run the on-device autocomplete model in process instead of through llama-server."),
        entry("cotypingPauseInLowPowerMode", .writing, "Pause in Low Power Mode", .bool,
              aliases: "battery power saver low power mode",
              summary: "Pause autocomplete while macOS Low Power Mode is active."),
    ]

    private static let dictation: [SettingSpec] = [
        entry("dictationEnabled", .dictation, "Enable dictation shortcut", .bool, .consent,
              aliases: "speech voice global",
              summary: "Register the global dictation shortcut."),
        entry("dictationIntent", .dictation, "Dictation mode",
              .choice([.init("transcribe", stored: "Transcribe"), .init("compose", stored: "Compose")]), .consent,
              aliases: "compose rewrite transcribe",
              summary: "Paste what you said, or compose a message from it with the Think model."),
        entry("dictationTriggerMode", .dictation, "Dictation trigger",
              .choice([
                  .init("pushToTalk", stored: "Push to talk"),
                  .init("toggle", stored: "Toggle"),
                  .init("tapOrHold", stored: "Tap or hold"),
              ]),
              aliases: "push to talk toggle",
              summary: "Hold to talk, press to start and stop, or either."),
        entry("dictationShortcut", .dictation, "Dictation shortcut", .structured,
              aliases: "hotkey keyboard key combination change",
              summary: "Key combination for dictation, as a key code and modifier flags."),
        entry("dictationOutputMode", .dictation, "Dictation output",
              .choice([
                  .init("pasteIntoFocusedApp", stored: "Paste into focused app"),
                  .init("copyToClipboard", stored: "Copy to clipboard"),
                  .init("showInLokalBot", stored: "Show in LokalBot"),
              ]),
              aliases: "clipboard paste focused app",
              summary: "Where dictated text goes."),
        entry("dictationShowOverlay", .dictation, "Show floating dictation status", .bool,
              aliases: "overlay pill",
              summary: "Show the floating status pill while dictating."),
        entry("dictationPlaysStartSound", .dictation, "Play a sound when the microphone is ready", .bool,
              aliases: "dictation start cue chime beep tone",
              summary: "Play a short sound once the microphone delivers audio."),
        entry("dictationMicrophoneID", .dictation, "Microphone", .text(.plain),
              aliases: "dictation input device airpods headset bluetooth built-in macbook mic",
              summary: "Capture device id for dictation. Empty follows the macOS default input."),
        entry("dictationLivePreview", .dictation, "Show live transcript", .bool,
              aliases: "speech preview",
              summary: "Show a live transcript while you speak."),
        entry("dictationRetainAudio", .dictation, "Keep dictation audio files", .bool, .consent,
              aliases: "speech recording retention",
              summary: "Keep the audio of each dictation."),
        entry("dictationPauseMedia", .dictation, "Pause media while dictating", .bool,
              aliases: "media pause music playback dictation",
              summary: "Pause audible media players while dictation listens and resume when it stops."),
        entry("dictationUseScreenContext", .dictation, "Use the focused window as context", .bool, .consent,
              aliases: "dictation compose screenshot screen recording ocr window",
              summary: "Let Compose read the focused window."),
        entry("dictationUseVisibleContext", .dictation, "Use visible text above the field", .bool, .consent,
              aliases: "dictation compose screen context messages accessibility",
              summary: "Let Compose use visible text above the field."),
        entry("dictationUseMeetingMemory", .dictation, "Use meeting and work memory", .bool, .consent,
              aliases: "dictation compose saved facts notes context",
              summary: "Let Compose use meeting notes and work memory."),
        entry("dictationUseScreenMemory", .dictation, "Use screen-derived work memory", .bool, .consent,
              aliases: "dictation compose saved screen facts context",
              summary: "Let Compose use facts derived from screen memory."),
        entry("dictationCompositionBuiltInModelID", .dictation, "Compose model", .text(.modelID),
              summary: "On-device model used only for Compose. Empty uses the Think model."),
    ]
}
