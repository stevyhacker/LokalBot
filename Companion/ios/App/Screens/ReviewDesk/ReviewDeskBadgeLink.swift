import LokalBotCompanionKit
import SwiftUI

struct ReviewDeskSourceBadge: View {
    let document: ReviewDocument

    var body: some View {
        NavigationLink(value: ReviewDocRoute(id: document.id, revisionHash: nil)) {
            let count = document.currentAnnotationsCount
            HStack(spacing: 6) {
                Image(systemName: "doc.text.magnifyingglass")
                Text(count > 0 ? "In review · \(count)" : "Open in Review Desk")
            }
            .font(LBTokens.Typography.caption.weight(.medium))
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(Brand.teal.opacity(0.14), in: Capsule())
            .foregroundStyle(Brand.teal)
        }
        .buttonStyle(.plain)
    }
}
