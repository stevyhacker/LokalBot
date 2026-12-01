import LokalBotCompanionKit
import SwiftUI

struct ReviewDeskFollowUpScreen: View {
    let followUpID: String

    @Environment(CompanionSession.self) private var session
    @State private var model: ReviewFollowUpModel

    init(followUpID: String) {
        self.followUpID = followUpID
        _model = State(initialValue: ReviewFollowUpModel(followUpID: followUpID))
    }

    var body: some View {
        @Bindable var model = model
        ScrollView {
            if let item = model.item {
                VStack(alignment: .leading, spacing: LBTokens.Spacing.sectionSpacing) {
                    header(item)
                    if !model.failedOps.isEmpty {
                        failedOpsCard
                    }
                    WorkspaceSection("Why It Was Flagged", icon: "exclamationmark.bubble") {
                        VStack(alignment: .leading, spacing: 10) {
                            Text(item.reason)
                                .font(LBTokens.Typography.body)
                            if !item.excerpt.isEmpty {
                                HStack(alignment: .top, spacing: 10) {
                                    RoundedRectangle(cornerRadius: 1.5)
                                        .fill(kindTint(item.kind).opacity(0.6))
                                        .frame(width: 3)
                                    Text(item.excerpt)
                                        .font(.callout.monospaced())
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .padding(12)
                                .lbGroupedSurface(radius: LBTokens.Radius.row)
                            }
                        }
                        .padding(.vertical, 6)
                    }
                    sourceLinks(item)
                    WorkspaceSection("Your Note", icon: "note.text") {
                        VStack(alignment: .leading, spacing: 10) {
                            TextField("Add context before handing off or dismissing...", text: $model.noteDraft, axis: .vertical)
                                .lineLimit(3...8)
                                .textFieldStyle(.roundedBorder)
                            Button("Save Note") {
                                Task { await model.saveNote(session: session) }
                            }
                            .buttonStyle(.bordered)
                        }
                        .padding(.vertical, 6)
                    }
                    WorkspaceSection("Send to Agent", icon: "paperplane") {
                        VStack(alignment: .leading, spacing: 10) {
                            Text("Queued on this device until the next sync with your Mac, which prepares the handoff.")
                                .font(LBTokens.Typography.caption)
                                .workspaceSupportingForeground()
                            HStack(spacing: 10) {
                                Button("Send to Claude Code") {
                                    Task { await model.queueHandoff(agent: "claudeCode", session: session) }
                                }
                                .primaryActionButton()
                                Button("Send to Codex") {
                                    Task { await model.queueHandoff(agent: "codex", session: session) }
                                }
                                .buttonStyle(.bordered)
                            }
                            if let agent = item.handedOffTo {
                                BrandChip(
                                    icon: "checkmark.circle.fill",
                                    "Queued for \(agent == "codex" ? "Codex" : "Claude Code")",
                                    tint: LBTokens.Palette.successText
                                )
                            }
                        }
                        .padding(.vertical, 6)
                    }
                    HStack {
                        if item.status == "dismissed" {
                            Button("Reopen Follow-up") {
                                Task { await model.reopen(session: session) }
                            }
                            .buttonStyle(.bordered)
                        } else {
                            Button("Dismiss Follow-up", role: .destructive) {
                                Task { await model.dismiss(session: session) }
                            }
                            .buttonStyle(.bordered)
                        }
                    }
                    if let error = model.errorMessage {
                        Text(error)
                            .font(LBTokens.Typography.caption)
                            .foregroundStyle(LBTokens.Palette.recordingText)
                    }
                }
                .pageColumn(maxWidth: 760)
            } else if model.loaded {
                ContentUnavailableView("Follow-up not on this device", systemImage: "exclamationmark.bubble")
                    .padding(.top, 80)
            } else {
                ProgressView()
                    .padding(.top, 80)
            }
        }
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await session.syncNow() }
        .task(id: session.revision) { await model.load(session) }
    }

    private var failedOpsCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(model.failedOps) { failure in
                HStack(alignment: .center, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(LBTokens.Palette.attentionText)
                    Text(failure.displayMessage)
                        .font(LBTokens.Typography.caption)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Retry") {
                        Task { await model.retryFailedOp(failure, session: session) }
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    Button("Discard", role: .destructive) {
                        Task { await model.discardFailedOp(failure, session: session) }
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
        }
        .padding(12)
        .lbStatusSurface(LBTokens.Palette.attention, radius: LBTokens.Radius.panel)
    }

    private func header(_ item: ReviewFollowUp) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                BrandChip(item.kindLabel, size: .compact, tint: kindTint(item.kind))
                BrandChip("\(Int((item.confidence * 100).rounded()))% confidence", size: .compact)
                Spacer()
                BrandChip(item.status.capitalized, size: .compact)
            }
            Text(item.title)
                .font(LBTokens.Typography.pageTitle)
            Text(item.sourceLabel)
                .font(LBTokens.Typography.secondary)
                .workspaceSupportingForeground()
        }
    }

    @ViewBuilder
    private func sourceLinks(_ item: ReviewFollowUp) -> some View {
        if item.sourceDocumentId != nil || item.sourceMeetingId != nil || item.sourceProjectId != nil {
            HStack(spacing: 10) {
                if let docID = item.sourceDocumentId {
                    NavigationLink(value: ReviewDocRoute(id: docID, revisionHash: nil)) {
                        Label("Open in Review Desk", systemImage: "doc.text.magnifyingglass")
                    }
                    .buttonStyle(.bordered)
                }
                if let meetingID = item.sourceMeetingId {
                    NavigationLink(value: MeetingRoute(id: meetingID)) {
                        Label("Open Meeting", systemImage: "waveform.circle")
                    }
                    .buttonStyle(.bordered)
                }
                if let projectID = item.sourceProjectId {
                    NavigationLink(value: ProjectRoute(id: projectID)) {
                        Label("Open Project", systemImage: "folder")
                    }
                    .buttonStyle(.bordered)
                }
            }
        }
    }

    private func kindTint(_ kind: String) -> Color {
        switch kind {
        case "contradiction": LBTokens.Palette.recordingText
        case "missed": Brand.teal
        default: LBTokens.Palette.attentionText
        }
    }
}
