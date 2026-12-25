import LokalBotCompanionKit
import SwiftUI

extension View {
    func actionUndoToast() -> some View { modifier(ActionUndoToast()) }
}

private struct ActionUndoToast: ViewModifier {
    @Environment(CompanionSession.self) private var session
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOverEnabled

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .bottom) {
                if let change = session.actionChange {
                    toast(change)
                        .transition(reduceMotion ? .opacity : .move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(WorkspaceMotion.animation(.drawer, reduceMotion: reduceMotion), value: session.actionChange)
    }

    private func toast(_ change: CompanionSession.ActionChange) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon(change.to))
                .foregroundStyle(change.to == .done ? Brand.teal : LBTokens.Palette.supporting)
                .accessibilityHidden(true)
            Text(message(change.to)).font(LBTokens.Typography.body)
            Spacer(minLength: 12)
            Button("Undo") { undo() }
                .font(LBTokens.Typography.body.weight(.semibold))
                .buttonStyle(.workspaceLink)
                .frame(minWidth: 44, minHeight: 44)
        }
        .padding(.leading, 16)
        .padding(.trailing, 14)
        .padding(.vertical, 4)
        .frame(maxWidth: 420)
        .background(LBTokens.Palette.elevated, in: RoundedRectangle(cornerRadius: LBTokens.Radius.composer, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: LBTokens.Radius.composer, style: .continuous)
                .strokeBorder(LBTokens.Palette.groupStroke)
                .allowsHitTesting(false)
        }
        .shadow(color: .black.opacity(0.18), radius: 14, y: 5)
        .padding(.horizontal, 16)
        .padding(.bottom, 12)
        .accessibilityElement(children: .contain)
        .task(id: change.id) {
            AccessibilityNotification.Announcement(message(change.to)).post()
            try? await Task.sleep(for: .seconds(voiceOverEnabled ? 15 : 5))
            if !Task.isCancelled { session.dismissActionChange(change.id) }
        }
    }

    private func undo() {
        Task {
            do {
                try await session.undoActionChange()
            } catch {
                session.notice = error.localizedDescription
            }
        }
    }

    private func message(_ status: ActionStatus) -> String {
        switch status {
        case .done: String(localized: "Marked done")
        case .deferred: String(localized: "Deferred")
        case .open: String(localized: "Marked open")
        }
    }

    private func icon(_ status: ActionStatus) -> String {
        switch status {
        case .done: "checkmark.circle.fill"
        case .deferred: "clock.arrow.circlepath"
        case .open: "circle"
        }
    }
}
