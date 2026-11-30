import SwiftUI

struct ReviewDeskSourceBadge: View {
    @EnvironmentObject private var app: AppState
    let sourceKind: ReviewSourceKind
    let sourceID: String
    let sendAction: () -> Void

    var body: some View {
        if app.settings.reviewDeskEnabled {
            if let existing = app.reviewDesk.badgeRecord(sourceKind: sourceKind, sourceID: sourceID) {
                Button {
                    app.openReviewDesk(
                        documentID: existing.document.id,
                        revisionHash: existing.currentRevision.revisionHash)
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "doc.text.magnifyingglass")
                            .font(.system(size: 11, weight: .semibold))
                        if existing.annotationCount > 0 {
                            Text("In review · \(existing.annotationCount)")
                        } else {
                            Text("In review")
                        }
                    }
                    .font(.scaled(.caption).weight(.semibold))
                    .foregroundStyle(Brand.teal)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(Brand.teal.opacity(0.12), in: Capsule())
                }
                .buttonStyle(.plain)
                .help("Open in Review Desk")
                .accessibilityIdentifier("reviewDesk.badge.\(sourceKind.rawValue)")
            } else {
                Button(action: sendAction) {
                    Label("Send to Review Desk", systemImage: "doc.text.magnifyingglass")
                        .font(.scaled(.callout))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .accessibilityIdentifier("reviewDesk.send.\(sourceKind.rawValue)")
            }
        }
    }
}
