import SwiftUI

struct RetentionSettingsControls: View {
    @EnvironmentObject private var app: AppState
    @State private var review: RetentionReview?
    @State private var error: String?
    @State private var completion: String?

    var body: some View {
        Group {
            Stepper(value: Binding(
                get: { app.settings.retentionDays },
                set: { propose(days: $0, forever: app.settings.keepOCRTextForever) }), in: 1...90) {
                SettingsLabel("Keep screen context \(app.settings.retentionDays) days",
                              help: "Old images, screen text, screen titles, URLs, document names, saved coding agent sessions, and activity titles expire. App names and durations remain. Saved moments stay until unsaved or deleted.")
            }
                .settingTarget("settings.retentionDays", selected: app.focusedSettingID)
                .accessibilityIdentifier("settings.retention")
            Toggle(isOn: Binding(
                get: { app.settings.keepOCRTextForever },
                set: { propose(days: app.settings.retentionDays, forever: $0) })) {
                SettingsLabel("Keep screen text forever",
                              help: "Images and activity titles still expire. Screen text, titles, URLs, and document names stay searchable.")
            }
                .settingTarget("settings.keepOCRTextForever", selected: app.focusedSettingID)
            LabeledContent {
                Button("Review expired context…") {
                    loadReview(days: app.settings.retentionDays, forever: app.settings.keepOCRTextForever)
                }
            } label: {
                SettingsLabel("Cleanup", help: "Shortening retention opens this review before anything is deleted.")
            }
            .sheet(item: $review) { proposal in
                RetentionReviewSheet(review: proposal, error: error, onCancel: { review = nil }, onApply: { apply(proposal) })
            }
            Text("Unedited generated journals and dependent Dream memory retract when their source is removed. Edited or legacy journals, saved Ask/Agent conversations, and exported or routine files have separate lifetimes. Delete conversations in Ask or clear saved Agent history; remove edited journals and exported files from their folders.")
                .workspaceTextRole(.trust)
            if let error { Text(error).workspaceTextRole(.warning) }
            if let completion { Text(LocalizedStringKey(completion)).workspaceTextRole(.supporting) }
        }
    }

    private func propose(days: Int, forever: Bool) {
        if days < app.settings.retentionDays || (app.settings.keepOCRTextForever && !forever) {
            loadReview(days: days, forever: forever)
        } else {
            app.settings.retentionDays = days
            app.settings.keepOCRTextForever = forever
        }
    }

    private func loadReview(days: Int, forever: Bool) {
        do {
            let proposal = try app.activityStore.retentionReview(days: days, keepTextForever: forever)
            error = nil
            completion = nil
            if proposal.isEmpty {
                apply(proposal)
            } else {
                review = proposal
            }
        } catch { self.error = error.localizedDescription }
    }

    private func apply(_ proposal: RetentionReview) {
        do {
            let failures = try app.applyRetentionReview(proposal)
            review = nil
            let done = proposal.isEmpty ? "Nothing needed to be deleted." : "Retention updated. Reviewed cleanup completed."
            completion = failures.isEmpty ? done : nil
            error = failures.isEmpty ? nil : "Retention updated; \(failures.count) moments could not be fully cleaned up.\n" + failures.joined(separator: "\n")
        } catch RetentionReviewError.scopeChanged {
            loadReview(days: proposal.days, forever: proposal.keepTextForever)
            error = RetentionReviewError.scopeChanged.localizedDescription
        } catch { self.error = error.localizedDescription }
    }
}

private struct RetentionReviewSheet: View {
    let review: RetentionReview
    let error: String?
    let onCancel: () -> Void
    let onApply: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Review retention change").font(AppFont.scaled(.largeTitle).bold())
            Text("Keep images and activity titles for \(review.days) days.") + Text(verbatim: " ")
                + (review.keepTextForever
                    ? Text("Keep unsaved screen text and metadata indefinitely.")
                    : Text("Delete unsaved screen text, metadata, and search vectors on the same schedule."))
            Grid(alignment: .leading, horizontalSpacing: 28, verticalSpacing: 8) {
                ForEach(review.rows, id: \.title) { row in
                    GridRow { Text(LocalizedStringKey(row.title)); Text(row.count, format: .number) }
                }
                if review.bytes > 0 {
                    GridRow {
                        Text("Image space recovered")
                        Text(ByteCountFormatter.string(fromByteCount: review.bytes, countStyle: .file))
                    }
                }
            }
            if let first = review.oldest, let last = review.newest {
                Text("Affected captures: \(first.formatted()) – \(last.formatted())")
                    .workspaceTextRole(.supporting)
            }
            Text("Cleanup cannot be undone. The policy stays unchanged until you apply this review. Failed deletions remain visible and can be retried.")
                .workspaceTextRole(.trust)
            if let error { Text(error).workspaceTextRole(.warning) }
            HStack {
                Spacer()
                Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                Button("Apply policy and cleanup", role: .destructive, action: onApply)
                    .primaryActionButton()
                    .accessibilityIdentifier("retention.confirm")
            }
        }
        .padding(24)
        .frame(width: 520)
    }
}
