import SwiftUI

struct EvidenceTimeButton: View {
    let time: TimeInterval
    var excerpt = ""
    var plays = true
    var searchQuery = ""
    var activeMatchIndex: Int?
    var searchLocation: MeetingPageSearchMatch.Location?
    let action: () -> Void

    var body: some View {
        let stamp = Transcript.shortStamp(time)
        Button(action: action) {
            HStack(spacing: 4) {
                Image(systemName: plays ? "play.fill" : "quote.bubble")
                    .font(.system(size: plays ? 7 : 10))
                    .accessibilityHidden(true)
                if let searchLocation {
                    SearchHighlightedText(stamp, query: searchQuery, activeMatchIndex: activeMatchIndex)
                        .id(searchLocation)
                } else {
                    Text(verbatim: stamp)
                }
            }
            .font(AppFont.scaled(.callout).monospacedDigit())
            .foregroundStyle(LBTokens.Palette.accentText)
            .padding(.horizontal, Self.hitInset)
            .padding(.vertical, 3)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .help(excerpt)
        .accessibilityLabel(plays ? Text("Play from \(stamp)") : Text("Show passage in meeting"))
        .accessibilityValue(plays ? "" : stamp)
    }

    static let hitInset: CGFloat = 4
}

struct MeetingDecisionRow: View {
    let decision: MeetingOutcomes.Decision
    let displayText: String
    let searchQuery: String
    let activeMatch: MeetingPageSearchMatch?
    let onPlay: (OutcomeSourceCitation) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            SearchHighlightedText(
                displayText,
                query: searchQuery,
                activeMatchIndex: activeOccurrence(for: .text))
                .id(MeetingPageSearchMatch.Location.decision(id: decision.id, field: .text))
                .font(AppFont.scaled(.body))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let citation = decision.citations.first {
                EvidenceTimeButton(
                    time: citation.start, excerpt: citation.excerpt,
                    searchQuery: searchQuery,
                    activeMatchIndex: activeOccurrence(for: .evidence),
                    searchLocation: .decision(id: decision.id, field: .evidence)) {
                    onPlay(citation)
                }
                .padding(.trailing, -EvidenceTimeButton.hitInset)
                .accessibilityIdentifier("meeting.decision.play.\(decision.id)")
            }
        }
        .padding(.vertical, 10)
    }

    private func activeOccurrence(for field: MeetingPageSearchMatch.DecisionField) -> Int? {
        let location = MeetingPageSearchMatch.Location.decision(id: decision.id, field: field)
        guard activeMatch?.location == location else { return nil }
        return activeMatch?.occurrenceIndex
    }
}

struct MeetingActionRow: View {
    @EnvironmentObject var app: AppState
    let reference: OutcomeActionReference
    let displayOwner: String?
    var showsOwner = true
    var ownerOptions: [MeetingDetailPresentation.OwnerOption] = []
    var canNameSpeakers = false
    let searchQuery: String
    let activeMatch: MeetingPageSearchMatch?
    let onStatus: (OutcomeStatus) -> Void
    let onCorrect: () -> Void
    let onOwner: (MeetingDetailPresentation.OwnerOption) -> Void
    let onNameSpeakers: () -> Void
    let onPlay: (OutcomeSourceCitation) -> Void
    var isEditable = true
    var canSetStatus = true

    private var ownerNeedsAttention: Bool {
        MeetingDetailPresentation.ownerNeedsAttention(
            owner: reference.owner, displayOwner: displayOwner, isForUser: reference.isForUser)
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Button { onStatus(reference.status == .done ? .open : .done) } label: {
                Image(systemName: reference.status == .done ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: LBTokens.Metric.actionToggleSize))
                    .foregroundStyle(reference.status == .done ? Brand.teal : .secondary)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("meeting.action.toggle.\(reference.action.id)")
            .accessibilityLabel(reference.status == .done ? "Reopen action" : "Mark action done")
            .accessibilityValue(reference.text)
            .disabled(!isEditable || !canSetStatus)
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    SearchHighlightedText(
                        reference.text,
                        query: searchQuery,
                        activeMatchIndex: activeOccurrence(for: .text))
                        .id(MeetingPageSearchMatch.Location.action(id: reference.action.id, field: .text))
                        .font(AppFont.scaled(.body))
                        .strikethrough(reference.status == .done)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("meeting.action.text.\(reference.action.id)")
                    if let citation = reference.action.citations.first {
                        EvidenceTimeButton(
                            time: citation.start, excerpt: citation.excerpt,
                            searchQuery: searchQuery,
                            activeMatchIndex: activeOccurrence(for: .evidence),
                            searchLocation: .action(id: reference.action.id, field: .evidence)) {
                            onPlay(citation)
                        }
                        .accessibilityIdentifier("meeting.action.play.\(reference.action.id)")
                    }
                }
                details
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            WorkspaceMenu(title: "Action options", symbol: "ellipsis",
                          label: "Options for action: \(reference.text)",
                          identifier: "meeting.action.status.\(reference.action.id)", items: menuItems)
            .frame(minWidth: 32, minHeight: 24)
            .fixedSize()
            .disabled(!isEditable)
        }
        .padding(.vertical, 11)
    }

    @ViewBuilder private var details: some View {
        let due = ActionListWording.dueLabel(for: reference, locale: app.settings.appLanguage.locale,
                                             localize: app.settings.appLanguage.catalog)
        if showsOwner || due != nil {
            HStack(spacing: 8) {
                if showsOwner {
                    MeetingActionOwnerMenu(
                        owner: displayOwner,
                        needsAttention: ownerNeedsAttention,
                        options: ownerOptions,
                        identifier: "meeting.action.owner.\(reference.action.id)",
                        language: app.settings.appLanguage,
                        offersNaming: canNameSpeakers && ownerNeedsAttention && displayOwner != nil,
                        searchQuery: searchQuery,
                        activeMatchIndex: activeOccurrence(for: .owner),
                        onChoose: onOwner,
                        onNameSpeakers: onNameSpeakers)
                        .id(MeetingPageSearchMatch.Location.action(id: reference.action.id, field: .owner))
                        .disabled(!isEditable)
                }
                if let due {
                    SearchHighlightedText(
                        due.text,
                        query: searchQuery,
                        activeMatchIndex: activeOccurrence(for: .due))
                        .id(MeetingPageSearchMatch.Location.action(id: reference.action.id, field: .due))
                        .font(AppFont.scaled(.callout))
                        .foregroundStyle(ActionThreadRow.color(for: due.tone))
                        .lineLimit(1)
                        .help(ActionListWording.dueSource(
                            of: reference.due, localize: app.settings.appLanguage.catalog) ?? "")
                }
            }
        }
    }

    private var menuItems: [WorkspaceMenu.Item] {
        var items: [WorkspaceMenu.Item] = OutcomeStatus.allCases.map { status in
            .init(title: status.label, enabled: canSetStatus, selected: status == reference.status,
                  action: { onStatus(status) })
        }
        items.append(.separator)
        if !ownerOptions.isEmpty {
            let language = app.settings.appLanguage
            items.append(.init(title: language.localized("Owner"), children: ownerOptions.map { option in
                .init(title: MeetingActionOwnerMenu.title(of: option, in: language), selected: option.isSelected,
                      action: { onOwner(option) })
            }))
        }
        items += [.init(title: "Correct owner or due date", action: onCorrect),
                  .init(title: "Open in Agent", action: {
            app.openAgent(.init(
                title: reference.text,
                prompt: "Help me complete this action from \(reference.meetingTitle): \(reference.text)",
                meetingID: reference.meetingID,
                actionID: reference.action.id))
        })]
        for target in ActionAgentAvailability.installed {
            items.append(.init(title: "Open in \(target.rawValue)", action: {
                app.handOff(reference, owner: displayOwner, to: target)
            }))
        }
        items.append(.init(title: "Follow through…", action: { app.followThrough(reference) }))
        return items
    }

    private func activeOccurrence(for field: MeetingPageSearchMatch.ActionField) -> Int? {
        let location = MeetingPageSearchMatch.Location.action(id: reference.action.id, field: field)
        guard activeMatch?.location == location else { return nil }
        return activeMatch?.occurrenceIndex
    }
}

struct MeetingActionOwnerMenu: View {
    let owner: String?
    let needsAttention: Bool
    let options: [MeetingDetailPresentation.OwnerOption]
    let identifier: String
    let language: AppLanguage
    var offersNaming = false
    var searchQuery = ""
    var activeMatchIndex: Int?
    let onChoose: (MeetingDetailPresentation.OwnerOption) -> Void
    let onNameSpeakers: () -> Void
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let shown = owner ?? language.localized(Self.missingOwnerText)
        HStack(spacing: 3) {
            if let owner {
                SearchHighlightedText(owner, query: searchQuery, activeMatchIndex: activeMatchIndex)
            } else if searchQuery.isEmpty {
                Text("No owner")
            } else {
                SearchHighlightedText(Self.missingOwnerText, query: searchQuery,
                                      activeMatchIndex: activeMatchIndex)
            }
            Image(systemName: "chevron.down")
                .font(.system(size: 7, weight: .semibold))
                .opacity(0.7)
        }
        .font(AppFont.scaled(.callout))
        .lineLimit(1)
        .foregroundStyle(needsAttention ? AnyShapeStyle(LBTokens.Palette.attentionText) : AnyShapeStyle(.primary))
        .padding(.leading, 7)
        .padding(.trailing, 5)
        .padding(.vertical, 2)
        .background(needsAttention ? LBTokens.Palette.attention.opacity(0.12) : Color.clear,
                    in: RoundedRectangle(cornerRadius: 5, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 5, style: .continuous)
                .strokeBorder(stroke)
        }
        .accessibilityHidden(true)
        .overlay {
            WorkspaceMenu(title: shown, label: "\(language.localized("Owner")): \(shown)",
                          identifier: identifier, items: menuItems, drawsButton: false)
        }
        .fixedSize()
    }

    static let missingOwnerText = "No owner"

    static func title(of option: MeetingDetailPresentation.OwnerOption, in language: AppLanguage) -> String {
        switch option.kind {
        case .you, .none: language.localized(option.title)
        case .speaker, .invited: option.title
        }
    }

    private var menuItems: [WorkspaceMenu.Item] {
        func item(_ option: MeetingDetailPresentation.OwnerOption) -> WorkspaceMenu.Item {
            .init(title: Self.title(of: option, in: language), selected: option.isSelected,
                  action: { onChoose(option) })
        }
        var items = options.filter { $0.kind == .you || $0.kind == .speaker }.map(item)
        let invited = options.filter { $0.kind == .invited }
        if !invited.isEmpty {
            items += [.separator, .init(title: language.localized("Invited"), enabled: false)] + invited.map(item)
        }
        items.append(.separator)
        if offersNaming {
            items.append(.init(title: language.localized("Name this speaker…"), action: onNameSpeakers))
        }
        return items + options.filter { $0.kind == .none }.map(item)
    }

    private var stroke: Color {
        if contrast == .increased { return needsAttention ? LBTokens.Palette.attentionText : .primary.opacity(0.5) }
        return needsAttention ? LBTokens.Palette.attention.opacity(0.4) : .primary.opacity(0.16)
    }
}
