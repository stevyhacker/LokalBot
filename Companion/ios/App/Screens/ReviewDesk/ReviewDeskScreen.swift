import LokalBotCompanionKit
import SwiftUI

enum ReviewDeskSelection: Hashable {
    case document(ReviewDocRoute)
    case followUp(ReviewFollowUpRoute)
}

struct ReviewDeskSplit: View {
    @Environment(AppNavigator.self) private var navigator
    @Environment(CompanionSession.self) private var session
    @State private var selection: ReviewDeskSelection?
    @State private var model = ReviewDeskModel()

    var body: some View {
        NavigationSplitView {
            ReviewDeskList(selection: $selection)
        } detail: {
            NavigationStack {
                switch selection {
                case .document(let route):
                    ReviewDeskReaderScreen(documentID: route.id, revisionHash: route.revisionHash)
                        .companionDestinations()
                case .followUp(let route):
                    ReviewDeskFollowUpScreen(followUpID: route.id)
                        .companionDestinations()
                case nil:
                    emptyDetailPane
                }
            }
            .id(selection)
        }
        .onAppear(perform: consumeSelection)
        .onChange(of: navigator.reviewDocSelection) { consumeSelection() }
        .onChange(of: navigator.reviewFollowUpSelection) { consumeSelection() }
        .task(id: session.revision) { await model.load(session) }
    }

    private var emptyDetailPane: some View {
        VStack(spacing: 20) {
            VStack(spacing: 10) {
                Image(systemName: "doc.text.magnifyingglass")
                    .font(.system(size: 34, weight: .light))
                    .foregroundStyle(Brand.teal)
                    .padding(14)
                    .background(LBTokens.Palette.accentWash, in: Circle())
                Text("Review Desk")
                    .font(LBTokens.Typography.section)
                Text("Select a plan, result, or follow-up from the sidebar to read and mark up.")
                    .font(LBTokens.Typography.secondary)
                    .workspaceSupportingForeground()
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 320)
            }

            HStack(spacing: 12) {
                emptyMetricTile(count: model.plansAwaitingSignOff, label: "Plans")
                emptyMetricTile(count: model.resultsToCheck, label: "Results")
                emptyMetricTile(count: model.openFollowUpsCount, label: "Follow-ups")
            }

            if let firstDoc = model.filteredDocuments.first {
                Button {
                    selection = .document(ReviewDocRoute(id: firstDoc.id, revisionHash: nil))
                } label: {
                    Label("Open \(firstDoc.title)", systemImage: "arrow.right.circle")
                        .lineLimit(1)
                }
                .primaryActionButton()
                .controlSize(.regular)
            } else if let firstFollowUp = model.filteredFollowUps.first {
                Button {
                    selection = .followUp(ReviewFollowUpRoute(id: firstFollowUp.id))
                } label: {
                    Label("Open \(firstFollowUp.title)", systemImage: "arrow.right.circle")
                        .lineLimit(1)
                }
                .primaryActionButton()
                .controlSize(.regular)
            }
        }
        .padding(32)
        .frame(maxWidth: 460)
        .lbGroupedSurface(radius: LBTokens.Radius.composer)
        .padding(28)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(uiColor: .systemGroupedBackground))
    }

    private func emptyMetricTile(count: Int, label: String) -> some View {
        VStack(spacing: 2) {
            Text(count, format: .number)
                .font(.title3.weight(.semibold).monospacedDigit())
                .foregroundStyle(count > 0 ? Brand.teal : LBTokens.Palette.supporting)
            Text(label)
                .font(LBTokens.Typography.caption)
                .workspaceSupportingForeground()
        }
        .frame(minWidth: 84)
        .padding(.vertical, 10)
        .padding(.horizontal, 12)
        .lbGroupedSurface(radius: LBTokens.Radius.panel)
    }

    private func consumeSelection() {
        if let doc = navigator.reviewDocSelection {
            selection = .document(doc)
            navigator.reviewDocSelection = nil
        } else if let followUp = navigator.reviewFollowUpSelection {
            selection = .followUp(followUp)
            navigator.reviewFollowUpSelection = nil
        }
    }
}

struct ReviewDeskList: View {
    @Environment(CompanionSession.self) private var session
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let selection: Binding<ReviewDeskSelection?>?
    @State private var model = ReviewDeskModel()

    var body: some View {
        @Bindable var model = model
        VStack(spacing: 0) {
            summaryStrip
            if !model.failedOps.isEmpty {
                failedOpsCard
            }
            filterBar
            listBody
        }
        .navigationTitle("Review Desk")
        .searchable(text: $model.searchText, prompt: "Search plans, docs, follow-ups")
        .refreshable { await session.syncNow() }
        .task(id: session.revision) { await model.load(session) }
    }

    private var summaryStrip: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                summaryTile(
                    count: model.plansAwaitingSignOff,
                    label: "Plans",
                    tint: Brand.teal,
                    active: model.filter == .plans
                ) {
                    selectFilter(model.filter == .plans ? .all : .plans)
                }
                summaryTile(
                    count: model.resultsToCheck,
                    label: "Results",
                    tint: LBTokens.Palette.successText,
                    active: model.filter == .results
                ) {
                    selectFilter(model.filter == .results ? .all : .results)
                }
                summaryTile(
                    count: model.openFollowUpsCount,
                    label: "Follow-ups",
                    tint: LBTokens.Palette.attentionText,
                    active: model.filter == .followUps
                ) {
                    selectFilter(model.filter == .followUps ? .all : .followUps)
                }
            }
            if session.macUnreachable {
                BrandChip(icon: "icloud.slash", "Offline · changes queue locally", size: .compact, tint: LBTokens.Palette.attentionText)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 8)
        .padding(.bottom, 10)
    }

    private func summaryTile(
        count: Int,
        label: String,
        tint: Color,
        active: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    StatusDot(color: count > 0 ? tint : LBTokens.Palette.supporting.opacity(0.4), size: 6)
                    Text(count, format: .number)
                        .font(LBTokens.Typography.section.monospacedDigit())
                        .foregroundStyle(count > 0 ? Color.primary : LBTokens.Palette.supporting)
                }
                Text(label)
                    .font(LBTokens.Typography.caption)
                    .workspaceSupportingForeground()
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(
                active ? LBTokens.Palette.accentWash : LBTokens.Palette.groupFill,
                in: RoundedRectangle(cornerRadius: LBTokens.Radius.panel, style: .continuous)
            )
            .overlay {
                RoundedRectangle(cornerRadius: LBTokens.Radius.panel, style: .continuous)
                    .strokeBorder(active ? Brand.teal.opacity(0.45) : LBTokens.Palette.groupStroke, lineWidth: 1)
                    .allowsHitTesting(false)
            }
        }
        .buttonStyle(.plain)
        .lbHoverEffect()
    }

    private var failedOpsCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(model.failedOps) { failure in
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(LBTokens.Palette.attentionText)
                    Text(failure.displayMessage)
                        .font(LBTokens.Typography.caption)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button("Retry") {
                        Task { await model.retryFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption.weight(.semibold))
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    Button("Discard", role: .destructive) {
                        Task { await model.discardFailedOp(failure, session: session) }
                    }
                    .font(LBTokens.Typography.caption)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .lbStatusSurface(LBTokens.Palette.attention, radius: LBTokens.Radius.panel)
        .padding(.horizontal, 14)
        .padding(.bottom, 10)
    }

    private var filterBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(ReviewDeskModel.QueueFilter.allCases) { tab in
                    FilterChip(
                        tab.rawValue,
                        count: countForTab(tab),
                        isSelected: model.filter == tab
                    ) {
                        selectFilter(tab)
                    }
                }
            }
            .padding(.horizontal, 14)
            .padding(.bottom, 10)
        }
    }

    private func selectFilter(_ tab: ReviewDeskModel.QueueFilter) {
        withAnimation(WorkspaceMotion.animation(.selection, reduceMotion: reduceMotion)) {
            model.filter = tab
        }
    }

    private func countForTab(_ tab: ReviewDeskModel.QueueFilter) -> Int? {
        switch tab {
        case .all, .archive: nil
        case .plans: model.plansAwaitingSignOff > 0 ? model.plansAwaitingSignOff : nil
        case .results: model.resultsToCheck > 0 ? model.resultsToCheck : nil
        case .followUps: model.openFollowUpsCount > 0 ? model.openFollowUpsCount : nil
        }
    }

    @ViewBuilder
    private var listBody: some View {
        Group {
            if let selection {
                List(selection: selection) { rows }
                    .listStyle(.sidebar)
            } else {
                List { rows }
                    .listStyle(.insetGrouped)
            }
        }
        .tint(Brand.tealFill)
        .overlay {
            if model.loaded && model.filteredDocuments.isEmpty && model.filteredFollowUps.isEmpty {
                ContentUnavailableView(
                    "Nothing in Review Desk",
                    systemImage: "doc.text.magnifyingglass",
                    description: Text("Documents and follow-ups you share from your Mac appear here.")
                )
            }
        }
    }

    @ViewBuilder
    private var rows: some View {
        if !model.filteredDocuments.isEmpty {
            Section {
                ForEach(model.filteredDocuments) { doc in
                    if selection != nil {
                        documentRow(doc)
                            .tag(ReviewDeskSelection.document(ReviewDocRoute(id: doc.id, revisionHash: nil)))
                    } else {
                        NavigationLink(value: ReviewDocRoute(id: doc.id, revisionHash: nil)) {
                            documentRow(doc)
                        }
                    }
                }
            } header: {
                SectionHeader(model.filter == .archive ? "Reviewed & Archived" : "Documents")
            }
        }
        if !model.filteredFollowUps.isEmpty {
            Section {
                ForEach(model.filteredFollowUps) { item in
                    if selection != nil {
                        followUpRow(item)
                            .tag(ReviewDeskSelection.followUp(ReviewFollowUpRoute(id: item.id)))
                    } else {
                        NavigationLink(value: ReviewFollowUpRoute(id: item.id)) {
                            followUpRow(item)
                        }
                    }
                }
            } header: {
                SectionHeader("Follow-ups")
            }
        }
    }

    private func documentRow(_ doc: ReviewDocument) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                BrandChip(doc.kindLabel, size: .compact, tint: documentKindTint(doc.kind))
                if doc.status != "open" {
                    HStack(spacing: 4) {
                        StatusDot(color: documentStatusColor(doc.status), size: 5)
                        Text(doc.statusLabel)
                            .font(.caption2)
                            .workspaceSupportingForeground()
                    }
                }
                Spacer(minLength: 0)
                if doc.currentAnnotationsCount > 0 {
                    BrandChip(icon: "pencil.tip", "\(doc.currentAnnotationsCount)", size: .compact, tint: Brand.teal)
                }
            }
            Text(doc.title)
                .font(LBTokens.Typography.body.weight(.medium))
                .lineLimit(2)
            HStack(spacing: 6) {
                Text(doc.sourceLabel)
                if let rev = doc.revision(hash: nil) {
                    Text("· #\(rev.shortHash)")
                        .monospaced()
                }
                if doc.revisions.count > 1 {
                    Text("· \(doc.revisions.count) revs")
                }
            }
            .font(LBTokens.Typography.caption)
            .workspaceSupportingForeground()
            .lineLimit(1)
        }
        .padding(.vertical, 4)
    }

    private func followUpRow(_ item: ReviewFollowUp) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                BrandChip(item.kindLabel, size: .compact, tint: followUpKindTint(item.kind))
                Text("\(Int((item.confidence * 100).rounded()))%")
                    .font(.caption2.monospacedDigit())
                    .workspaceSupportingForeground()
                Spacer(minLength: 0)
                if let agent = item.handedOffTo {
                    BrandChip(
                        icon: "arrow.up.right.circle",
                        agent == "codex" ? "Codex" : "Claude Code",
                        size: .compact,
                        tint: Brand.teal
                    )
                }
            }
            Text(item.title)
                .font(LBTokens.Typography.body.weight(.medium))
                .lineLimit(2)
            Text(item.sourceLabel)
                .font(LBTokens.Typography.caption)
                .workspaceSupportingForeground()
                .lineLimit(1)
        }
        .padding(.vertical, 4)
    }

    private func documentKindTint(_ kind: String) -> Color? {
        switch kind {
        case "plan": Brand.teal
        case "result": LBTokens.Palette.successText
        default: nil
        }
    }

    private func documentStatusColor(_ status: String) -> Color {
        switch status {
        case "reviewed": LBTokens.Palette.successText
        case "ready": Brand.teal
        default: LBTokens.Palette.supporting
        }
    }

    private func followUpKindTint(_ kind: String) -> Color {
        switch kind {
        case "contradiction": LBTokens.Palette.recordingText
        case "missed": Brand.teal
        default: LBTokens.Palette.attentionText
        }
    }
}
