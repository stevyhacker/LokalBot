import LokalBotCompanionKit
import SwiftUI

struct ReviewDeskSourceBadge: View {
    let document: ReviewDocument

    var body: some View {
        NavigationLink(value: ReviewDocRoute(id: document.id, revisionHash: nil)) {
            let count = document.currentAnnotationsCount
            BrandChip(
                icon: "doc.text.magnifyingglass",
                count > 0 ? "In review · \(count)" : "Open in Review Desk",
                size: .compact,
                tint: Brand.teal
            )
        }
        .buttonStyle(.plain)
        .lbHoverEffect()
    }
}
