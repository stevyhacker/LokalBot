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
                        VStack(alignment: .leading, spacing: 8) {
                            ForEach(model.failedOps) { failure in
                                HStack(alignment: .center, spacing: 8) {
                                    Image(systemName: "exclamationmark.triangle.fill")
                                        .foregroundStyle(.orange)
                                    Text(failure.displayMessage)
                                        .font(LBTokens.Typography.caption)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Button("Retry") {
                                        Task { await model.retryFailedOp(failure, session: session) }
                                    }
                                    .buttonStyle(.bordered)
                                    Button("Discard", role: .destructive) {
                                        Task { await model.discardFailedOp(failure, session: session) }
                                    }
                                    .buttonStyle(.bordered)
                                }
                            }
                        }
                        .padding(10)
                        .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
                    }
                    WorkspaceSection("Why It Was Flagged", icon: "exclamationmark.bubble") {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(item.reason)
                                .font(LBTokens.Typography.body)
                            if !item.excerpt.isEmpty {
                                Text(item.excerpt)
                                    .font(.callout.monospaced())
                                    .padding(10)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(LBTokens.Palette.chipFill, in: RoundedRectangle(cornerRadius: 8))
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
                                .foregroundStyle(LBTokens.Palette.supporting)
                            HStack(spacing: 10) {
                                Button("Send to Claude Code") {
                                    Task { await model.queueHandoff(agent: "claudeCode", session: session) }
                                }
                                .buttonStyle(.borderedProminent)
                                .tint(Brand.tealFill)
                                Button("Send to Codex") {
                                    Task { await model.queueHandoff(agent: "codex", session: session) }
                                }
                                .buttonStyle(.bordered)
                            }
                            if let agent = item.handedOffTo {
                                Label(
                                    "Queued for \(agent == "codex" ? "Codex" : "Claude Code")",
                                    systemImage: "checkmark.circle.fill"
                                )
                                .font(LBTokens.Typography.secondary)
                                .foregroundStyle(Brand.teal)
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
                            .foregroundStyle(.red)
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

    private func header(_ item: ReviewFollowUp) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(item.kindLabel)
                    .font(.caption.weight(.semibold))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Color.orange.opacity(0.16), in: Capsule())
                    .foregroundStyle(.orange)
                Text("Confidence \(Int((item.confidence * 100).rounded()))%")
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.supporting)
                Spacer()
                Text(item.status.capitalized)
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.supporting)
            }
            Text(item.title)
                .font(LBTokens.Typography.pageTitle)
            Text(item.sourceLabel)
                .font(LBTokens.Typography.secondary)
                .foregroundStyle(LBTokens.Palette.supporting)
        }
    }

    @ViewBuilder
    private func sourceLinks(_ item: ReviewFollowUp) -> some View {
        if item.sourceDocumentId != nil || item.sourceMeetingId != nil || item.sourceProjectId != nil {
            HStack(spacing: 12) {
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
}
