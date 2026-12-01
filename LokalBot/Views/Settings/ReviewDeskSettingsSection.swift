import AppKit
import SwiftUI

struct ExperimentalSettingsSection: View {
    @EnvironmentObject private var app: AppState

    var body: some View {
        Section("Experimental") {
            Toggle(isOn: $app.settings.reviewDeskEnabled) {
                SettingsLabel(
                    "Review Desk (Experimental)",
                    help: "Master operator queue for plans awaiting sign-off, results to check, PDF/e-ink export, follow-up detection, and Pencil review on iPad. Off by default.")
            }
            .accessibilityIdentifier("settings.reviewDeskEnabled")
            .settingTarget("settings.reviewDeskEnabled", selected: app.focusedSettingID)

            if app.settings.reviewDeskEnabled {
                Picker(selection: $app.settings.reviewDeskExportPreset) {
                    ForEach(ReviewPagePreset.allCases) { preset in
                        Text(verbatim: preset.displayName).tag(preset)
                    }
                } label: {
                    SettingsLabel(
                        "Review Desk page preset",
                        help: "Default typographic page layout for the reader and PDF export.")
                }
                .settingTarget("settings.reviewDeskExportPreset", selected: app.focusedSettingID)

                LabeledContent {
                    HStack(spacing: 8) {
                        if !app.settings.reviewDeskExportFolder.isEmpty {
                            Text(verbatim: app.settings.reviewDeskExportFolder)
                                .font(.scaled(.caption))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                            Button("Clear") {
                                app.settings.reviewDeskExportFolder = ""
                            }
                            .buttonStyle(.borderless)
                        }
                        Button("Choose Folder…") {
                            chooseExportFolder()
                        }
                    }
                } label: {
                    SettingsLabel(
                        "Review Desk export folder",
                        help: "Optional folder where Review Desk writes PDFs when you export to folder (for example a SuperNote or reMarkable inbox).")
                }
                .settingTarget("settings.reviewDeskExportFolder", selected: app.focusedSettingID)
            }
        }
    }

    private func chooseExportFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            app.settings.reviewDeskExportFolder = url.path
        }
    }
}

struct ReviewDeskSubmitSettingsSection: View {
    @EnvironmentObject private var app: AppState
    @ObservedObject var submitAccess: ReviewDeskSubmitAccessManager
    let focusedSettingID: String?
    @State private var newAgentID: String = ""
    @State private var newAgentLabel: String = ""

    var body: some View {
        Toggle(isOn: Binding(
            get: { submitAccess.isEnabled },
            set: { submitAccess.setEnabled($0) })) {
            SettingsLabel(
                "Allow agents to submit to Review Desk",
                help: "Lets explicitly granted agents submit one-page plans and results via submit_review_doc or lokalbot-cli review submit. Separate from read access and settings control. Every submission is logged locally. Off by default.")
        }
        .accessibilityIdentifier("settings.reviewDeskSubmitAccess")
        .settingTarget("settings.reviewDeskSubmitAccess", selected: focusedSettingID)

        if submitAccess.isEnabled {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Button("Allow Claude Code") {
                        submitAccess.setAgentGrant(id: "claude-code", label: "Claude Code", allowed: true)
                    }
                    .controlSize(.small)
                    Button("Allow Codex") {
                        submitAccess.setAgentGrant(id: "codex", label: "Codex", allowed: true)
                    }
                    .controlSize(.small)
                }

                ForEach(submitAccess.agents) { agent in
                    HStack(spacing: 8) {
                        Toggle(isOn: Binding(
                            get: { agent.allowed },
                            set: { submitAccess.setAgentGrant(id: agent.id, label: agent.label, allowed: $0) })) {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(verbatim: agent.label)
                                Text(verbatim: agent.id)
                                    .font(.scaled(.caption))
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 0)
                        Button("Remove", role: .destructive) {
                            submitAccess.removeAgent(id: agent.id)
                        }
                        .buttonStyle(.borderless)
                        .controlSize(.small)
                    }
                }

                HStack(spacing: 6) {
                    TextField("Client ID", text: $newAgentID)
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 160)
                    TextField("Label", text: $newAgentLabel)
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 160)
                    Button("Add") {
                        let id = newAgentID.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !id.isEmpty else { return }
                        submitAccess.setAgentGrant(
                            id: id,
                            label: newAgentLabel.isEmpty ? nil : newAgentLabel,
                            allowed: true)
                        newAgentID = ""
                        newAgentLabel = ""
                    }
                    .controlSize(.small)
                }
            }
            .padding(.leading, 20)
        }
    }
}
