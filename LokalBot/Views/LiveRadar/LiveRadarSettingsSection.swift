import SwiftUI

struct LiveRadarSettingsSection: View {
    @EnvironmentObject var app: AppState
    @State private var showCloudLiveText = false

    static let radarHelp = "Live Radar catches commitments, decisions, open questions, and conflicts with earlier "
        + "meetings while you record. It starts only when you press Start Radar. Your Think model (Settings → Models) "
        + "then reads new live transcript lines, the meeting title, invited names, and passages from your earlier "
        + "meetings that local search found. With a Think model on this Mac, none of that leaves it. Audio stays on "
        + "this Mac unless you turn on cloud fast live text, and voices and calendar email addresses always do."

    static let liveAnswersHelp = "When Live Radar catches a question or a problem, your Think model looks for the "
        + "answer in your work: first what LokalBot remembers (your projects and where they stand, your open actions, "
        + "what you told it about yourself), then your meetings and the folders below (plus screen memory when the "
        + "switch below is on). An answer is shown only when its sources contain the words it quotes."

    static let foldersHelp = "Documents, sheets, and PDFs in these folders can be read. In a git repository it also "
        + "reads tracked code, recent commits, and pull requests and issues through the GitHub CLI. Hidden files, "
        + "untracked files, and secrets such as .env files and keys are never read."

    static let panelHelp = "A small window over your meeting app with what Live Radar catches. It opens when a "
        + "recording starts, with Start Radar in it, and never takes focus from the call."

    static let captureHelp = "Others in the call don't see the panel when you share your screen. Turn this off to "
        + "include it in a screen recording."

    static let screenAnswersHelp = "Lets Live Radar search your screen memory on this Mac and crop matching captures "
        + "to the relevant rows for a thumbnail. When live work answers are also on, screen search runs inside the "
        + "same lookup; otherwise it checks screen captures directly. Only the matched text is given to your Think "
        + "model, and screenshots stay on this Mac."

    private static let cloudSettingIDs: Set<String> = [
        "settings.metaMuseApproval", "settings.museLiveTextEnabled", "settings.metaModelAPIKey",
    ]

    var body: some View {
        Section {
            Toggle(isOn: $app.settings.liveRadarEnabled) {
                SettingsLabel("Offer Live Radar during meetings", help: Self.radarHelp)
            }
            .accessibilityIdentifier("settings.liveRadar.enabled")
            .settingTarget("settings.liveRadarEnabled", selected: app.focusedSettingID)

            Toggle(isOn: $app.settings.liveAnswersEnabled) {
                SettingsLabel("Answer questions from your work during calls", help: Self.liveAnswersHelp)
            }
            .disabled(!app.settings.liveRadarEnabled)
            .accessibilityIdentifier("settings.liveRadar.liveAnswers")
            .settingTarget("settings.liveAnswersEnabled", selected: app.focusedSettingID)

            if app.settings.liveAnswersEnabled {
                LabeledContent {
                    LiveAnswerFolderList(folders: $app.settings.liveAnswerFolders)
                } label: {
                    SettingsLabel("Folders and repositories it may read", help: Self.foldersHelp)
                }
                .settingTarget("settings.liveAnswerFolders", selected: app.focusedSettingID)
            }

            Toggle(isOn: $app.settings.museScreenAnswersEnabled) {
                SettingsLabel("Include screen memory in live answers", help: Self.screenAnswersHelp)
            }
            .disabled(!app.settings.liveRadarEnabled)
            .accessibilityIdentifier("settings.liveRadar.screenAnswers")
            .settingTarget("settings.museScreenAnswersEnabled", selected: app.focusedSettingID)

            Toggle(isOn: $app.settings.liveRadarPanelEnabled) {
                SettingsLabel("Show the floating Live Radar panel during meetings", help: Self.panelHelp)
            }
            .disabled(!app.settings.liveRadarEnabled)
            .accessibilityIdentifier("settings.liveRadar.panel")
            .settingTarget("settings.liveRadarPanelEnabled", selected: app.focusedSettingID)

            Toggle(isOn: $app.settings.liveRadarPanelHiddenFromCapture) {
                SettingsLabel("Hide the floating panel from screen sharing and recordings", help: Self.captureHelp)
            }
            .disabled(!app.settings.liveRadarEnabled || !app.settings.liveRadarPanelEnabled)
            .settingTarget("settings.liveRadarPanelHiddenFromCapture", selected: app.focusedSettingID)

            if app.settings.liveRadarEnabled, !app.settings.turnByTurnLiveTextEnabled, !app.settings.museLiveTextEnabled {
                HStack(alignment: .center, spacing: 8) {
                    SettingsHelp("Turn-by-turn live text cuts Live Radar delay from about 20 s to a few seconds locally.")
                    Spacer(minLength: 8)
                    Button("Turn On") { app.settings.turnByTurnLiveTextEnabled = true }
                        .controlSize(.small)
                }
            }

            if app.settings.liveRadarEnabled, app.settings.summarizerBackend == .builtIn {
                SettingsHelp("Live Radar uses your Think model. On a small built-in model, live passes and multi-step work lookups can lag behind fast calls.")
            }

            DisclosureGroup("Cloud fast live text (Meta Muse)", isExpanded: $showCloudLiveText) {
                MetaMuseSettingsControls()
            }
        } header: {
            Text("Live Radar")
        }
        .onAppear { syncCloudDisclosure() }
        .onChange(of: app.focusedSettingID) { syncCloudDisclosure() }
        .onChange(of: app.settings.museLiveTextEnabled) {
            if app.settings.museLiveTextEnabled { showCloudLiveText = true }
        }
    }

    private func syncCloudDisclosure() {
        if app.settings.museLiveTextEnabled || Self.cloudSettingIDs.contains(app.focusedSettingID ?? "") {
            showCloudLiveText = true
        }
    }
}

private struct LiveAnswerFolderList: View {
    @Binding var folders: [String]

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            ForEach(folders, id: \.self) { path in
                HStack(spacing: 8) {
                    Image(systemName: Self.isRepository(path) ? "chevron.left.forwardslash.chevron.right" : "folder")
                        .foregroundStyle(.secondary)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(verbatim: (path as NSString).lastPathComponent).font(.scaled(.callout))
                        Text(verbatim: (path as NSString).abbreviatingWithTildeInPath)
                            .font(.scaled(.caption)).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle)
                    }
                    Spacer(minLength: 8)
                    Button("Remove") { folders.removeAll { $0 == path } }
                        .controlSize(.small)
                }
            }
            Button("Add Folder…", action: add)
                .accessibilityIdentifier("settings.liveRadar.addFolder")
        }
    }

    private func add() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = true
        panel.prompt = String(localized: "Add")
        guard panel.runModal() == .OK else { return }
        let added = panel.urls.map(\.path).filter { !folders.contains($0) }
        folders += added
    }

    private static func isRepository(_ path: String) -> Bool {
        FileManager.default.fileExists(atPath: (path as NSString).appendingPathComponent(".git"))
    }
}
