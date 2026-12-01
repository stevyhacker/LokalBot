import SwiftUI

struct ReviewDeskFollowUpDetailView: View {
    @EnvironmentObject private var app: AppState
    let item: ReviewFollowUp
    @State private var noteDraft: String = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                header
                excerptBox
                sourceRow
                noteSection
                actionBar
            }
            .padding(24)
            .frame(maxWidth: 720, alignment: .leading)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear { noteDraft = item.note ?? "" }
        .onChange(of: item.id) { noteDraft = item.note ?? "" }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text(verbatim: item.kind.displayName.uppercased())
                    .font(.scaled(.caption2).weight(.bold))
                    .foregroundStyle(kindColor)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(kindColor.opacity(0.14), in: Capsule())
                Text(verbatim: "\(Int((item.confidence * 100).rounded()))%")
                    .font(.scaled(.caption).monospacedDigit().weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.secondary.opacity(0.12), in: Capsule())
                Text(verbatim: item.status.displayName)
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
            }
            Text(verbatim: item.title)
                .font(.scaled(.title2).weight(.semibold))
                .textSelection(.enabled)
            Text(verbatim: item.reason)
                .font(.scaled(.body))
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
        }
    }

    private var excerptBox: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Cited excerpt")
                .font(.scaled(.caption).weight(.semibold))
                .foregroundStyle(.secondary)
            HStack(alignment: .top, spacing: 10) {
                RoundedRectangle(cornerRadius: 1.5)
                    .fill(kindColor.opacity(0.6))
                    .frame(width: 3)
                Text(verbatim: item.excerpt)
                    .font(.scaled(.callout))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(12)
            .lbGroupedSurface()
        }
    }

    private var sourceRow: some View {
        HStack(spacing: 10) {
            Image(systemName: "arrow.uturn.backward.circle")
                .foregroundStyle(Brand.teal)
            VStack(alignment: .leading, spacing: 2) {
                Text("Source")
                    .font(.scaled(.caption))
                    .foregroundStyle(.secondary)
                Text(verbatim: item.sourceLabel)
                    .font(.scaled(.callout).weight(.medium))
            }
            Spacer(minLength: 0)
            Button("Open source") {
                app.openReviewDeskFollowUpSource(item)
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .padding(12)
        .lbGroupedSurface()
    }

    private var noteSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Operator note")
                .font(.scaled(.caption).weight(.semibold))
                .foregroundStyle(.secondary)
            TextEditor(text: $noteDraft)
                .font(.scaled(.body))
                .frame(minHeight: 84, maxHeight: 160)
                .padding(6)
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.secondary.opacity(0.25), lineWidth: 1))
            HStack {
                Button("Save Note") {
                    app.reviewDesk.updateFollowUp(id: item.id, note: .some(noteDraft))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                if let handedOff = item.handedOffTo {
                    Text("Handed off to \(handedOff)")
                        .font(.scaled(.caption))
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
            }
        }
    }

    private var actionBar: some View {
        HStack(spacing: 10) {
            if item.status == .dismissed {
                Button("Reopen") {
                    app.reviewDesk.updateFollowUp(id: item.id, status: .open)
                }
                .buttonStyle(.bordered)
            } else {
                Button("Dismiss") {
                    app.reviewDesk.updateFollowUp(id: item.id, status: .dismissed)
                }
                .buttonStyle(.bordered)
            }

            Menu("Send to Agent") {
                Button("Open in Claude Code") {
                    _ = app.reviewDesk.handOffFollowUp(item, to: .claudeCode)
                }
                Button("Open in Codex") {
                    _ = app.reviewDesk.handOffFollowUp(item, to: .codex)
                }
            }
            .menuStyle(.borderedButton)
            .accessibilityIdentifier("reviewDesk.followUp.sendToAgent")

            Spacer(minLength: 0)
        }
    }

    private var kindColor: Color {
        switch item.kind {
        case .unfinished: LBTokens.Palette.attentionText
        case .missed: Brand.teal
        case .contradiction: LBTokens.Palette.recordingText
        }
    }
}
