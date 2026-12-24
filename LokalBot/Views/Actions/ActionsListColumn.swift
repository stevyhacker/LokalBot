import AppKit
import SwiftUI

struct ActionsFilterBar: View {
    @EnvironmentObject private var app: AppState
    @Binding var filter: ActionsListFilter
    let chips: [ActionsListFilter.Chip]
    let links: ActionThreadLinks
    let meetingTitles: [String]

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                statusPicker
                filterMenu
                chipRow
                Spacer(minLength: 0)
                searchField.frame(width: Self.searchWidth)
            }
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    statusPicker
                    filterMenu
                    Spacer(minLength: 0)
                    searchField.frame(width: Self.searchWidth)
                }
                if !chips.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) { chipRow }
                }
            }
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    statusPicker
                    filterMenu
                    Spacer(minLength: 0)
                }
                if !chips.isEmpty {
                    ScrollView(.horizontal, showsIndicators: false) { chipRow }
                }
                searchField
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .frame(minHeight: 44)
    }

    private static let searchWidth: CGFloat = 230

    private var statusPicker: some View {
        ToolbarTabs(label: "Status", tabs: [OutcomeStatus.open, .deferred, .done],
                    selection: Binding(get: { filter.status }, set: { filter.show($0) }),
                    drawsTrack: true, title: \.stateKey)
            .controlSize(.small)
            .fixedSize()
            .accessibilityIdentifier("actions.status")
    }

    private var chipRow: some View {
        HStack(spacing: 6) {
            ForEach(chips) { chip in chipButton(chip) }
        }
    }

    private var filterMenu: some View {
        WorkspaceMenu(title: text("Filter"), identifier: "actions.filter", items: filterItems,
                      font: .systemFont(ofSize: 13))
            .fixedSize()
            .pullDownChrome(highlighted: !chips.isEmpty)
    }

    private var filterItems: [WorkspaceMenu.Item] {
        var items = [WorkspaceMenu.Item(title: text("Due"), enabled: false)]
        items += [("Any date", ActionsListFilter.Due.any), ("Overdue", .overdue),
                  ("Has a date", .dated), ("No date", .undated)].map { key, due in
            .init(title: text(key), selected: filter.due == due, action: { filter.due = due })
        }
        items.append(.separator)
        if !links.people.isEmpty {
            items.append(choices("Person", none: "Anyone", links.people.map { ($0.name, $0.id) },
                                 at: \.personID, enabled: filter.status != .done))
        }
        if !links.projects.isEmpty {
            items.append(choices("Project", none: "Any project", links.projects.map { ($0.name, $0.id) },
                                 at: \.projectID, enabled: filter.status != .done))
        }
        if !meetingTitles.isEmpty {
            items.append(choices("Meeting", none: "Any meeting", meetingTitles.map { ($0, $0) }, at: \.meetingTitle))
        }
        items += [
            .init(title: text("Not mentioned in 3 weeks"), enabled: filter.status == .open,
                  selected: filter.staleOnly, action: { filter.staleOnly.toggle() }),
            .separator,
            .init(title: text("Group by"), enabled: false),
        ]
        items += [("Due date", ActionsListFilter.Grouping.due), ("Meeting", .meeting), ("None", .none)].map { key, grouping in
            .init(title: text(key), enabled: filter.status == .open, selected: filter.grouping == grouping, action: {
                filter.grouping = grouping
                filter.staleOnly = false
            })
        }
        return items
    }

    private func choices(_ title: String, none: String, _ values: [(name: String, id: String)],
                         at keyPath: WritableKeyPath<ActionsListFilter, String?>,
                         enabled: Bool = true) -> WorkspaceMenu.Item {
        let current = filter[keyPath: keyPath]
        let all = WorkspaceMenu.Item(title: text(none), selected: current == nil,
                                     action: { filter[keyPath: keyPath] = nil })
        return .init(title: text(title), enabled: enabled, children: [all] + values.map { value in
            .init(title: value.name, selected: current == value.id, action: { filter[keyPath: keyPath] = value.id })
        })
    }

    private func text(_ key: String) -> String { app.settings.appLanguage.localized(key) }

    private func chipButton(_ chip: ActionsListFilter.Chip) -> some View {
        Button {
            filter.remove(chip.kind)
        } label: {
            HStack(spacing: 5) {
                Text(verbatim: chip.label).lineLimit(1).fixedSize()
                Image(systemName: "xmark")
                    .font(.system(size: 8, weight: .bold))
                    .accessibilityHidden(true)
            }
            .font(AppFont.scaled(.callout).weight(.medium))
            .foregroundStyle(Brand.teal)
            .padding(.leading, 9)
            .padding(.trailing, 8)
            .padding(.vertical, 3)
            .background(Brand.teal.opacity(0.12), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help("Remove filter")
        .accessibilityLabel(Text(verbatim: chip.label))
        .accessibilityHint("Remove filter")
        .accessibilityIdentifier("actions.chip.\(chip.kind)")
    }

    private var searchField: some View {
        ListColumnSearchField(prompt: "Search actions and meetings", text: $filter.query, identifier: "actions.search")
    }
}

struct ActionsList: View {
    let content: ActionsListContent
    let current: Set<String>
    let emptyText: String
    let offersClearFilters: Bool
    let onClick: (_ id: String, _ command: Bool, _ shift: Bool) -> Void
    let onMove: (_ step: Int, _ extending: Bool) -> String?
    let onSelectAll: () -> Void
    let onCollapse: () -> Void
    let onStatus: (OutcomeStatus, ActionThread) -> Void
    let onEdit: (ActionThread) -> Void
    let onNotMine: (ActionThread) -> Void
    let onClearFilters: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(content.sections) { section in
                        if let title = section.title {
                            heading(title, section: section)
                        }
                        ForEach(section.rows) { row in
                            ActionThreadRow(thread: row.thread, list: ActionListRowStyle(
                                source: row.source, due: row.due,
                                isSelected: current.contains(row.id), isBatch: current.count > 1,
                                onStatus: { onStatus($0, row.thread) },
                                onEdit: { onEdit(row.thread) },
                                onNotMine: { onNotMine(row.thread) }))
                                .onTapGesture { click(row.id) }
                                .accessibilityAction(named: Text("Show details")) { onClick(row.id, false, false) }
                                .id(row.id)
                        }
                    }
                }
                .padding(.horizontal, 10)
                .padding(.top, 6)
                .padding(.bottom, 24)
            }
            .overlay(alignment: .top) {
                if content.isEmpty { empty }
            }
            .focusable()
            .focused($focused)
            .focusEffectDisabled()
            .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                guard let id = onMove(press.key == .upArrow ? -1 : 1, press.modifiers.contains(.shift)) else {
                    return .ignored
                }
                proxy.scrollTo(id)
                return .handled
            }
            .onKeyPress(.escape) {
                guard current.count > 1 else { return .ignored }
                onCollapse()
                return .handled
            }
            .onCommand(#selector(NSResponder.selectAll(_:)), perform: onSelectAll)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("actions.list")
        .accessibilityLabel("Actions")
    }

    private func click(_ id: String) {
        let modifiers = NSEvent.modifierFlags
        focused = true
        onClick(id, modifiers.contains(.command), modifiers.contains(.shift))
    }

    private func heading(_ title: String, section: ActionsListContent.Section) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(verbatim: title)
                .font(AppFont.scaled(.callout).weight(.bold))
                .foregroundStyle(section.isLate ? AnyShapeStyle(LBTokens.Palette.recordingText) : AnyShapeStyle(.primary))
            Text(section.rows.count, format: .number)
                .font(AppFont.scaled(.callout).monospacedDigit())
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 10)
        .padding(.top, 12)
        .padding(.bottom, 5)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    private var empty: some View {
        VStack(spacing: 8) {
            Text(verbatim: emptyText)
                .font(.scaled(.body))
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            if offersClearFilters {
                Button("Clear filters", action: onClearFilters)
                    .buttonStyle(.workspaceLink)
                    .accessibilityIdentifier("actions.clearFilters")
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 64)
        .accessibilityIdentifier("actions.empty")
    }
}

struct ActionsStaleBar: View {
    let summary: String
    let onReview: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "clock")
                .foregroundStyle(LBTokens.Palette.attentionText)
                .accessibilityHidden(true)
            Text(verbatim: summary)
                .foregroundStyle(.secondary)
                .lineLimit(2)
            Button("Review", action: onReview)
                .buttonStyle(.workspaceLink)
                .accessibilityIdentifier("actions.staleReview")
            Spacer(minLength: 0)
        }
        .font(AppFont.scaled(.callout))
        .padding(.horizontal, 16)
        .frame(minHeight: 34)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("actions.staleBar")
    }
}
