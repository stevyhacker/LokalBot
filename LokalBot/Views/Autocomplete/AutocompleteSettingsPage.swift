import SwiftUI

struct AutocompleteSettingsSections: View {
    @EnvironmentObject private var app: AppState
    @ObservedObject var server: RemoteCotypingEngine
    @ObservedObject private var permissions = PermissionManager.shared
    @ObservedObject private var stats = CotypingStatsStore.shared
    let subpage: SettingsSubpage?
    let open: (SettingsSubpage) -> Void
    let changeModel: () -> Void

    @State private var forgettingLearning = false
    @State private var learningMessage: String?
    @State private var selectedAppOverrideID: String?
    @State private var newOverrideAppInput = ""

    private var localized: (String) -> String { app.settings.appLanguage.catalog }

    var body: some View {
        switch subpage {
        case .autocompleteProfile: profileSection
        case .autocompleteExclusions: exclusionsSection
        case .autocompleteUsage: usageSections
        case .autocompleteAdvanced: advancedSection
        default: mainSections
        }
    }

    @ViewBuilder private var mainSections: some View {
        AutocompleteNotices(server: server)
        suggestionsSection
        readingSection
        extrasSection
        moreSection
    }

    private var suggestionsSection: some View {
        Section("Suggestions") {
            LabeledContent("Length") {
                HStack(spacing: 8) {
                    Text(app.settings.cotypingCurrentWordOnly
                         ? "Current word only"
                         : "Up to \(app.settings.cotypingMaxWords) words")
                        .monospacedDigit()
                        .settingsSecondary()
                    Stepper("Length", value: $app.settings.cotypingMaxWords, in: 2...50)
                        .labelsHidden()
                        .disabled(app.settings.cotypingCurrentWordOnly)
                        .accessibilityLabel("Length")
                        .accessibilityValue(Text("Up to \(app.settings.cotypingMaxWords) words"))
                }
            }
            .settingTarget("settings.cotypingMaxWords", selected: app.focusedSettingID)
            SettingsSwitchRow("Current word only",
                              info: "Finish the word you are typing and never suggest the next word.",
                              isOn: $app.settings.cotypingCurrentWordOnly)
                .settingTarget("settings.cotypingCurrentWordOnly", selected: app.focusedSettingID)
            LabeledContent {
                HStack(spacing: 10) {
                    Slider(value: Binding(
                        get: { Double(app.settings.cotypingDebounceMs) },
                        set: { app.settings.cotypingDebounceMs = Int($0) }),
                        in: 20...1_000, step: 20)
                        .frame(maxWidth: 220)
                        .accessibilityLabel("Wait after you stop typing")
                        .accessibilityValue(Text(verbatim: "\(app.settings.cotypingDebounceMs) ms"))
                    Text(verbatim: "\(app.settings.cotypingDebounceMs) ms")
                        .monospacedDigit()
                        .settingsSecondary()
                        .frame(minWidth: 56, alignment: .trailing)
                }
            } label: {
                SettingsLabel("Wait after you stop typing", help: "Shorter shows suggestions sooner")
            }
            .settingTarget("settings.cotypingDebounceMs", selected: app.focusedSettingID)
            Picker("Accept with", selection: $app.settings.cotypingAcceptKey) {
                ForEach(CotypingAcceptKey.allCases) { Text(LocalizedStringKey($0.label)).tag($0) }
            }
            .settingTarget("settings.cotypingAcceptKey", selected: app.focusedSettingID)
            Picker("Accept the rest", selection: $app.settings.cotypingFullAcceptKey) {
                ForEach(CotypingFullAcceptKey.allCases) { Text(LocalizedStringKey($0.pickerLabel)).tag($0) }
            }
            .settingTarget("settings.cotypingFullAcceptKey", selected: app.focusedSettingID)
            Picker("Each press accepts", selection: $app.settings.cotypingAcceptGranularity) {
                ForEach(CotypingAcceptGranularity.allCases) { Text(LocalizedStringKey($0.label)).tag($0) }
            }
            .settingTarget("settings.cotypingAcceptGranularity", selected: app.focusedSettingID)
            SettingsSwitchRow("Tab moves to next field",
                              info: "In single-line fields outside chat apps and code editors, Tab dismisses the suggestion and moves to the next field instead of accepting.",
                              isOn: $app.settings.cotypingTabMovesToNextField)
                .disabled(app.settings.cotypingAcceptKey != .tab)
                .settingTarget("settings.cotypingTabMovesToNextField", selected: app.focusedSettingID)
            SettingsSwitchRow("Include trailing punctuation",
                              info: "When off, trailing punctuation is left out when accepting a word or a full completion, so you can end the sentence differently.",
                              isOn: $app.settings.cotypingAutoAcceptTrailingPunctuation)
                .settingTarget("settings.cotypingAutoAcceptTrailingPunctuation", selected: app.focusedSettingID)
            LabeledContent("Escape on a suggestion") {
                HStack(spacing: 8) {
                    SettingsInfoButton("Pausing keeps Escape from also reaching the app and holds suggestions in that field for a few seconds. Escape is never touched when no suggestion is showing.")
                    Picker("Escape on a suggestion", selection: $app.settings.cotypingEscapeBehavior) {
                        ForEach(CotypingEscapeBehavior.allCases) { Text(LocalizedStringKey($0.label)).tag($0) }
                    }
                    .labelsHidden()
                    .fixedSize()
                }
            }
            .settingTarget("settings.cotypingEscapeBehavior", selected: app.focusedSettingID)
            SettingsSwitchRow("Suggestions longer than one line", isOn: $app.settings.cotypingMultiLine)
                .disabled(app.settings.cotypingCurrentWordOnly)
                .settingTarget("settings.cotypingMultiLine", selected: app.focusedSettingID)
            SettingsSwitchRow("Enable force-activate shortcut",
                              info: "Trigger a suggestion on demand even while paused on battery or in an app where completions are off by default.",
                              isOn: $app.settings.cotypingForceActivateEnabled)
                .settingTarget("settings.cotypingForceActivateEnabled", selected: app.focusedSettingID)
            if app.settings.cotypingForceActivateEnabled {
                LabeledContent("Force-activate shortcut") {
                    ShortcutRecorder(
                        shortcut: $app.settings.cotypingForceActivateShortcut,
                        defaultShortcut: .cotypingForceActivateDefault,
                        accessibilityIdentifier: "settings.cotypingForceActivateShortcut",
                        changeHelp: "Change the force-activate autocomplete shortcut",
                        validate: { candidate in
                            QuickRecallHotKeyController.problem(
                                for: candidate,
                                dictationShortcut: app.settings.dictationShortcut,
                                askShortcut: app.settings.quickRecallShortcut,
                                selectionActionsShortcut: app.settings.selectionActionsShortcut,
                                windowHandoffShortcut: app.settings.windowHandoffShortcut,
                                shadowShortcut: app.settings.shadowShortcut)
                        },
                        onRecordingChanged: { app.setShortcutRecording($0) })
                }
                .settingTarget("settings.cotypingForceActivateShortcut", selected: app.focusedSettingID)
            }
        }
    }

    private var context: CotypingContextAvailability {
        app.cotypingContextAvailability(accessibilityGranted: permissions.granted[.accessibility] ?? false,
                                        screenRecordingGranted: permissions.granted[.screenRecording] ?? false)
    }

    private var readingSection: some View {
        Section {
            let context = context
            SettingsSwitchRow("App and window name", isOn: $app.settings.cotypingUseAppContext)
                .settingTarget("settings.cotypingUseAppContext", selected: app.focusedSettingID)
            SettingsSwitchRow("Clipboard", isOn: $app.settings.cotypingUseClipboard)
                .settingTarget("settings.cotypingUseClipboard", selected: app.focusedSettingID)
            SettingsSwitchRow(title: "Text above where you type",
                              info: "Use nearby messages and labels to suggest relevant replies. Processed locally, never saved; capture exclusions apply and private browser windows are skipped.",
                              isOn: $app.settings.cotypingUseVisibleContext) {
                CotypingContextStateLabel(state: context.visibleText)
            }
            .settingTarget("settings.cotypingUseVisibleContext", selected: app.focusedSettingID)
            SettingsSwitchRow(title: "The whole window", detail: "Needs Screen Recording",
                              info: "Read the whole window you are typing in with on-device text recognition, so suggestions follow the full conversation or page. Needs Screen Recording. The image and text stay on this Mac and are never saved; capture exclusions apply and private browser windows are skipped.",
                              isOn: $app.settings.cotypingUseWindowText) {
                CotypingContextStateLabel(state: context.windowText)
            }
            .settingTarget("settings.cotypingUseWindowText", selected: app.focusedSettingID)
            SettingsSwitchRow(title: "Facts from your meetings",
                              info: "Use up to two relevant facts from recent meeting notes, decisions, and work memory to help with names and details. Processed on this Mac.",
                              isOn: $app.settings.cotypingUseMeetingMemory) {
                CotypingContextStateLabel(state: context.meetingMemory)
            }
            .settingTarget("settings.cotypingUseMeetingMemory", selected: app.focusedSettingID)
            SettingsSwitchRow(title: "Facts from your screen history",
                              info: "Also allow relevant work memory derived from screen activity and daily journals. Reads what is already saved; it does not capture new screens or start an overnight review. Mixed meeting and screen memories require both settings.",
                              isOn: $app.settings.cotypingUseScreenMemory) {
                CotypingContextStateLabel(state: context.screenMemory)
            }
            .settingTarget("settings.cotypingUseScreenMemory", selected: app.focusedSettingID)
            if !app.cotyping.memoryContextSources.isEmpty {
                Text("Last suggestion used: \(app.cotyping.memoryContextSources.joined(separator: ", "))")
                    .settingsSecondary()
            } else if app.cotyping.memoryContextSearched {
                Text("Last suggestion: no relevant memory found.")
                    .settingsSecondary()
            }
        } header: {
            Text("What it can read")
        } footer: {
            if app.settings.cotypingLeavesThisMac, let host = app.settings.cotypingConfiguredServerURL?.host {
                Label("Context you turn on here is sent to \(host) with what you type.", systemImage: "network")
                    .font(AppFont.scaled(.callout))
                    .foregroundStyle(LBTokens.Palette.attentionText)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                SettingsHelp("Read only while you type, on this Mac. Nothing it reads is saved.")
            }
        }
    }

    private var extrasSection: some View {
        Section("Extras") {
            SettingsSwitchRow("Fix typos in the current word", isOn: $app.settings.cotypingAutocorrect)
                .settingTarget("settings.cotypingAutocorrect", selected: app.focusedSettingID)
            SettingsSwitchRow("Suggest emoji", isOn: $app.settings.cotypingEmoji)
                .settingTarget("settings.cotypingEmoji", selected: app.focusedSettingID)
            SettingsSwitchRow("Macros", isOn: $app.settings.cotypingMacros)
                .settingTarget("settings.cotypingMacros", selected: app.focusedSettingID)
            SettingsSwitchRow("Synonyms for selected words",
                              info: "Select a word or short phrase and hold still to see contextual synonyms right below it. Press 1–5 to replace your selection.",
                              isOn: $app.settings.cotypingSelectionSynonyms)
                .settingTarget("settings.cotypingSelectionSynonyms", selected: app.focusedSettingID)
            if app.settings.cotypingSelectionSynonyms {
                LabeledContent {
                    HStack(spacing: 10) {
                        Slider(value: Binding(
                            get: { Double(app.settings.cotypingSelectionSynonymsDelayMs) },
                            set: { app.settings.cotypingSelectionSynonymsDelayMs = Int($0) }),
                            in: Double(CotypingSynonyms.minimumDelayMs)...Double(CotypingSynonyms.maximumDelayMs),
                            step: 50)
                            .frame(maxWidth: 220)
                            .accessibilityLabel("Synonyms delay")
                            .accessibilityValue(Text(verbatim: "\(app.settings.cotypingSelectionSynonymsDelayMs) ms"))
                        Text(verbatim: "\(app.settings.cotypingSelectionSynonymsDelayMs) ms")
                            .monospacedDigit()
                            .settingsSecondary()
                            .frame(minWidth: 56, alignment: .trailing)
                    }
                } label: {
                    SettingsLabel("Synonyms delay", help: "How long a selection stays put before showing synonyms")
                }
                .settingTarget("settings.cotypingSelectionSynonymsDelayMs", selected: app.focusedSettingID)
            }
            SettingsSwitchRow("Match the app’s font and text color", isOn: $app.settings.cotypingMatchHostStyle)
                .settingTarget("settings.cotypingMatchHostStyle", selected: app.focusedSettingID)
        }
    }

    private var moreSection: some View {
        Section("More") {
            LabeledContent {
                HStack(spacing: 10) {
                    Text(verbatim: app.settings.cotypingModelDisplayName)
                        .settingsSecondary()
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Button("Change…", action: changeModel)
                        .accessibilityIdentifier("settings.model.change.autocomplete")
                }
            } label: {
                Text("Autocomplete model")
            }
            SettingsDrillRow(title: "Writing profile",
                             detail: "Your name, style and languages. Dictation uses it too.",
                             value: DictationView.writingProfileSummary(app.settings, localized: localized),
                             identifier: "settings.autocomplete.profile") { open(.autocompleteProfile) }
            SettingsDrillRow(title: "App settings and exclusions", value: skippedSummary,
                             identifier: "settings.autocomplete.exclusions") { open(.autocompleteExclusions) }
            SettingsDrillRow(title: "Usage", detail: "Words accepted and time saved, counted on this Mac",
                             value: stats.usage.isEmpty ? localized("None yet") : nil,
                             identifier: "settings.autocomplete.usage") { open(.autocompleteUsage) }
            SettingsDrillRow(title: "Advanced", detail: "Faster runtime, Chrome-based browsers",
                             identifier: "settings.autocomplete.advanced") { open(.autocompleteAdvanced) }
        }
    }

    private var skippedSummary: String {
        let count = ExclusionRuleCount.count(app.settings.cotypingExcludedApps, app.settings.cotypingExcludedDomains)
            + app.settings.cotypingAppOverrides.count
        return count == 0 ? localized("None") : String(count)
    }

    private var profileSection: some View {
        Section {
            WritingProfileFields()
            SettingsSwitchRow("Learn locally from accepted completions",
                              detail: "Kept for 30 days and reused only in the same identified document. Mail, chat, unknown documents, and preview runs are excluded.",
                              isOn: $app.settings.cotypingUseLocalLearning)
                .settingTarget("settings.cotypingUseLocalLearning", selected: app.focusedSettingID)
            Button(LocalizedStringKey(forgettingLearning ? "Forgetting…" : "Forget learned text")) {
                forgettingLearning = true
                learningMessage = nil
                Task {
                    defer { forgettingLearning = false }
                    do {
                        try await app.cotyping.forgetLearnedText()
                        learningMessage = "Learned text deleted."
                    } catch {
                        learningMessage = "Could not delete learned text. Please try again."
                    }
                }
            }
            .disabled(forgettingLearning)
            if let learningMessage {
                Text(LocalizedStringKey(learningMessage)).settingsSecondary()
            }
        } footer: {
            SettingsHelp("Dictation’s Compose uses the same profile.")
        }
    }

    @ViewBuilder private var exclusionsSection: some View {
        Section("Per-app settings") {
            HStack(spacing: 8) {
                TextField("App name or bundle ID (e.g. Code, Terminal)", text: $newOverrideAppInput)
                    .textFieldStyle(.roundedBorder)
                Button("Add app") {
                    addAppOverride(identifier: newOverrideAppInput, displayName: newOverrideAppInput)
                    newOverrideAppInput = ""
                }
                .disabled(newOverrideAppInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            .settingTarget("settings.cotypingAppOverrides", selected: app.focusedSettingID)
            let quickApps = availableRunningAppsForOverride
            if !quickApps.isEmpty {
                Menu("Add running app…") {
                    ForEach(quickApps, id: \.id) { running in
                        Button(running.name) {
                            addAppOverride(identifier: running.id, displayName: running.name)
                        }
                    }
                }
            }
            if !app.settings.cotypingAppOverrides.isEmpty {
                HStack(alignment: .top, spacing: 14) {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(app.settings.cotypingAppOverrides) { entry in
                            Button {
                                selectedAppOverrideID = entry.id
                            } label: {
                                HStack {
                                    Text(entry.displayName).lineLimit(1)
                                    Spacer()
                                    Text(entry.mode.label).settingsSecondary()
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 5)
                                .background(
                                    (selectedAppOverrideID ?? app.settings.cotypingAppOverrides.first?.id) == entry.id
                                        ? Color.accentColor.opacity(0.14)
                                        : Color.clear,
                                    in: RoundedRectangle(cornerRadius: 6))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .frame(minWidth: 160, maxWidth: 210, alignment: .topLeading)

                    if let activeID = selectedAppOverrideID ?? app.settings.cotypingAppOverrides.first?.id,
                       let index = app.settings.cotypingAppOverrides.firstIndex(where: { $0.id == activeID }) {
                        let binding = $app.settings.cotypingAppOverrides[index]
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(binding.wrappedValue.displayName).fontWeight(.semibold)
                                    Text(binding.wrappedValue.appIdentifier).font(.caption).settingsSecondary()
                                }
                                Spacer()
                                Button("Remove", role: .destructive) {
                                    app.settings.cotypingAppOverrides.remove(at: index)
                                    selectedAppOverrideID = app.settings.cotypingAppOverrides.first?.id
                                }
                            }
                            Picker("Completions", selection: binding.mode) {
                                ForEach(CotypingAppMode.allCases) { mode in
                                    Text(mode.label).tag(mode)
                                }
                            }
                            Toggle("Complete in code editors", isOn: binding.completeInCodeEditors)
                            Toggle("Complete in terminals", isOn: binding.completeInTerminal)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        Section("Legacy app and site exclusions") {
            ExclusionRulesEditor(title: "Never suggest in these apps", value: $app.settings.cotypingExcludedApps,
                                 kind: .applications)
                .settingTarget("settings.cotypingExcludedApps", selected: app.focusedSettingID)
            ExclusionRulesEditor(title: "Never suggest on these sites", value: $app.settings.cotypingExcludedDomains,
                                 kind: .writingDomains)
                .settingTarget("settings.cotypingExcludedDomains", selected: app.focusedSettingID)
            SettingsSwitchRow("Suggest in integrated terminals",
                              isOn: $app.settings.cotypingSuggestInIntegratedTerminals)
                .settingTarget("settings.cotypingSuggestInIntegratedTerminals", selected: app.focusedSettingID)
        }
    }

    private var availableRunningAppsForOverride: [(id: String, name: String)] {
        let existing = Set(app.settings.cotypingAppOverrides.map(\.id))
        let selfBundle = Bundle.main.bundleIdentifier?.lowercased()
        return NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular }
            .compactMap { running -> (id: String, name: String)? in
                guard let name = running.localizedName, !name.isEmpty else { return nil }
                let identifier = running.bundleIdentifier ?? name
                let lowered = identifier.lowercased()
                guard lowered != selfBundle,
                      !ScreenContextPrivacy.passwordManagerBundleIdentifiers.contains(lowered),
                      !existing.contains(lowered) else { return nil }
                return (id: identifier, name: name)
            }
            .sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    private func addAppOverride(identifier: String, displayName: String) {
        let trimmedID = identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedID.isEmpty else { return }
        let lowered = trimmedID.lowercased()
        guard !ScreenContextPrivacy.passwordManagerBundleIdentifiers.contains(lowered) else { return }
        if let existing = app.settings.cotypingAppOverrides.first(where: { $0.id == lowered }) {
            selectedAppOverrideID = existing.id
            return
        }
        let name = displayName.trimmingCharacters(in: .whitespacesAndNewlines)
        let entry = CotypingAppOverride(
            appIdentifier: trimmedID,
            displayName: name.isEmpty ? trimmedID : name,
            mode: .default,
            completeInCodeEditors: false,
            completeInTerminal: false)
        app.settings.cotypingAppOverrides.append(entry)
        selectedAppOverrideID = entry.id
    }

    @ViewBuilder private var usageSections: some View {
        AutocompleteStatisticsView()
        Section("How quickly suggestions arrive") {
            AutocompleteMeasurements(server: server)
        }
    }

    private var advancedSection: some View {
        Section {
            SettingsSwitchRow("Pause in Low Power Mode",
                              info: "Pause suggestions while Low Power Mode is on to save battery.",
                              isOn: $app.settings.cotypingPauseInLowPowerMode)
                .settingTarget("settings.cotypingPauseInLowPowerMode", selected: app.focusedSettingID)
            SettingsSwitchRow("Use fast in-process runtime", isOn: $app.settings.cotypingInProcessRuntime)
                .disabled(app.settings.cotypingBackend != .onDevice
                          || (UnifiedInferMode.bundledRuntimeAvailable
                              && UnifiedInferMode.isUnifiedEnabled(settingEnabled: app.settings.unifiedInferenceEnabled)))
                .settingTarget("settings.cotypingInProcessRuntime", selected: app.focusedSettingID)
            SettingsSwitchRow("Use enhanced accessibility in Chrome-based browsers",
                              isOn: $app.settings.cotypingChromiumEnhancedAccessibility)
                .settingTarget("settings.cotypingChromiumEnhancedAccessibility", selected: app.focusedSettingID)
        }
    }
}
