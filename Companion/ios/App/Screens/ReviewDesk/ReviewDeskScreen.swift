import LokalBotCompanionKit
import SwiftUI

enum ReviewDeskSelection: Hashable {
    case document(ReviewDocRoute)
    case followUp(ReviewFollowUpRoute)
}

struct ReviewDeskSplit: View {
    @Environment(AppNavigator.self) private var navigator
    @State private var selection: ReviewDeskSelection?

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
                    ContentUnavailableView(
                        "Choose an item to review",
                        systemImage: "doc.text.magnifyingglass",
                        description: Text("Plans, results, meetings, projects, and follow-ups synced from your Mac.")
                    )
                }
            }
            .id(selection)
        }
        .onAppear(perform: consumeSelection)
        .onChange(of: navigator.reviewDocSelection) { consumeSelection() }
        .onChange(of: navigator.reviewFollowUpSelection) { consumeSelection() }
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
    let selection: Binding<ReviewDeskSelection?>?
    @State private var model = ReviewDeskModel()

    var body: some View {
        @Bindable var model = model
        VStack(spacing: 0) {
            statusHeader
            if !model.failedOps.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(model.failedOps) { failure in
                        HStack(spacing: 8) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .foregroundStyle(.orange)
                            Text(failure.displayMessage)
                                .font(LBTokens.Typography.caption)
                                .lineLimit(2)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Button("Retry") {
                                Task { await model.retryFailedOp(failure, session: session) }
                            }
                            .font(LBTokens.Typography.caption.weight(.semibold))
                            .buttonStyle(.bordered)
                            Button("Discard", role: .destructive) {
                                Task { await model.discardFailedOp(failure, session: session) }
                            }
                            .font(LBTokens.Typography.caption)
                            .buttonStyle(.bordered)
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(Color.orange.opacity(0.12))
            }
            filterBar
            Divider()
            listBody
        }
        .navigationTitle("Review Desk")
        .searchable(text: $model.searchText, prompt: "Search plans, docs, follow-ups")
        .refreshable { await session.syncNow() }
        .task(id: session.revision) { await model.load(session) }
    }

    private var statusHeader: some View {
        HStack(spacing: 12) {
            statusChip(count: model.plansAwaitingSignOff, label: "Plans", icon: "doc.plaintext")
            statusChip(count: model.resultsToCheck, label: "Results", icon: "checkmark.rectangle")
            statusChip(count: model.openFollowUpsCount, label: "Follow-ups", icon: "exclamationmark.bubble")
            Spacer(minLength: 0)
            if session.macUnreachable {
                Label("Offline", systemImage: "icloud.slash")
                    .font(LBTokens.Typography.caption)
                    .foregroundStyle(LBTokens.Palette.supporting)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
    }

    private func statusChip(count: Int, label: String, icon: String) -> some View {
        HStack(spacing: 4) {
            Image(systemName: icon)
                .font(.caption)
                .foregroundStyle(count > 0 ? Brand.teal : LBTokens.Palette.supporting)
            Text("\(count) \(label)")
                .font(LBTokens.Typography.caption.weight(.medium))
                .foregroundStyle(count > 0 ? .primary : .secondary)
        }
    }

    private var filterBar: some View {
        @Bindable var model = model
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(ReviewDeskModel.QueueFilter.allCases) { tab in
                    Button {
                        model.filter = tab
                    } label: {
                        Text(tab.rawValue)
                            .font(LBTokens.Typography.caption.weight(model.filter == tab ? .semibold : .regular))
                            .padding(.horizontal, 10)
                            .padding(.vertical, 5)
                            .background(
                                model.filter == tab ? Brand.teal.opacity(0.16) : LBTokens.Palette.chipFill,
                                in: Capsule()
                            )
                            .foregroundStyle(model.filter == tab ? Brand.teal : .primary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 14)
            .padding(.bottom, 8)
        }
    }

    @ViewBuilder
    private var listBody: some View {
        Group {
            if let selection {
                List(selection: selection) { rows }
            } else {
                List { rows }
            }
        }
        .listStyle(.plain)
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
            Section(model.filter == .archive ? "Reviewed & Archived" : "Documents") {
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
            }
        }
        if !model.filteredFollowUps.isEmpty {
            Section("Follow-ups") {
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
            }
        }
    }

    private func documentRow(_ doc: ReviewDocument) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(doc.kindLabel)
                    .font(.caption2.weight(.semibold))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Brand.teal.opacity(0.14), in: Capsule())
                    .foregroundStyle(Brand.teal)
                if doc.status != "open" {
                    Text(doc.statusLabel)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                if doc.currentAnnotationsCount > 0 {
                    Label("\(doc.currentAnnotationsCount)", systemImage: "pencil.tip")
                        .font(.caption2)
                        .foregroundStyle(Brand.teal)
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
            .foregroundStyle(LBTokens.Palette.supporting)
            .lineLimit(1)
        }
        .padding(.vertical, 4)
    }

    private func followUpRow(_ item: ReviewFollowUp) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(item.kindLabel)
                    .font(.caption2.weight(.semibold))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.orange.opacity(0.16), in: Capsule())
                    .foregroundStyle(.orange)
                Spacer(minLength: 0)
                if let agent = item.handedOffTo {
                    Label("Queued: \(agent == "codex" ? "Codex" : "Claude Code")", systemImage: "arrow.up.right.circle")
                        .font(.caption2)
                        .foregroundStyle(Brand.teal)
                }
            }
            Text(item.title)
                .font(LBTokens.Typography.body.weight(.medium))
                .lineLimit(2)
            Text(item.sourceLabel)
                .font(LBTokens.Typography.caption)
                .foregroundStyle(LBTokens.Palette.supporting)
                .lineLimit(1)
        }
        .padding(.vertical, 4)
    }
}
