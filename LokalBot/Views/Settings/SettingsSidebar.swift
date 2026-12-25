import AppKit
import SwiftUI

enum SettingsChrome {
    static let topBarHeight: CGFloat = 50
    static let trafficLightsHeight: CGFloat = 38
}

struct SettingsSidebar: View {
    @EnvironmentObject private var app: AppState
    let status: SettingsStatus
    @Binding var query: String

    private var queryIsEmpty: Bool { query.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Color.clear.frame(height: SettingsChrome.trafficLightsHeight).accessibilityHidden(true)
            searchField.padding(.horizontal, 12)
            List(selection: Binding(get: { queryIsEmpty ? Optional(app.settingsTab) : nil }, set: {
                if let page = $0 { app.selectSettingsTab(page); query = "" }
            })) {
                SettingsIdentityRow(status: status)
                    .tag(AppState.SettingsTab.overview)
                    .listRowSeparator(.hidden)
                ForEach(AppState.SettingsTab.leadingPages, id: \.self) { row($0) }
                ForEach(AppState.SettingsTab.Group.allCases, id: \.self) { group in
                    Text(LocalizedStringKey(group.rawValue))
                        .font(.scaled(.subheadline).bold())
                        .settingsSecondary()
                        .padding(.top, 8)
                        .accessibilityAddTraits(.isHeader)
                        .selectionDisabled(true)
                        .listRowSeparator(.hidden)
                        .accessibilityIdentifier("settings.group.\(group)")
                    ForEach(AppState.SettingsTab.allCases.filter { $0.group == group }, id: \.self) { row($0) }
                }
                Color.clear.frame(height: 14)
                    .selectionDisabled(true)
                    .listRowSeparator(.hidden)
                    .accessibilityHidden(true)
                ForEach(AppState.SettingsTab.trailingPages, id: \.self) { row($0) }
            }
            .listStyle(.inset)
            .scrollContentBackground(.hidden)
            .tint(Brand.tealFill)
            .accessibilityLabel("Settings categories")
            .accessibilityIdentifier("settings.categories")
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Settings navigation")
    }

    private func row(_ page: AppState.SettingsTab) -> some View {
        SettingsCategoryRow(page: page, state: status.rowState(page), badge: status.badge(page))
            .padding(.vertical, 3)
            .tag(page)
            .listRowSeparator(.hidden)
    }

    private var searchField: some View {
        ListColumnSearchField(prompt: "Search settings", text: $query, identifier: "settings.search")
    }
}

private struct SettingsIdentityRow: View {
    @EnvironmentObject private var app: AppState
    let status: SettingsStatus

    var body: some View {
        HStack(spacing: 10) {
            Image(nsImage: NSApplication.shared.applicationIconImage)
                .resizable()
                .interpolation(.high)
                .frame(width: 32, height: 32)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: "LokalBot")
                    .font(.scaled(.body).weight(.semibold))
                    .accessibilityIdentifier("settings.identity")
                Text(verbatim: status.summary.string(app.settings.appLanguage.catalog))
                    .font(.scaled(.callout))
                    .foregroundStyle(.selectableRow(status.needsAttention ? LBTokens.Palette.attentionText : .secondary))
                    .lineLimit(2)
                    .accessibilityIdentifier("settings.identity.summary")
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 5)
        .contentShape(Rectangle())
    }
}

struct SettingsCategoryRow: View {
    let page: AppState.SettingsTab
    let state: SettingsStatus.RowState
    let badge: Int

    var body: some View {
        HStack(spacing: 6) {
            Label {
                Text(LocalizedStringKey(page.displayName))
            } icon: {
                Image(systemName: page.icon)
                    .foregroundStyle(.selectableRow(Brand.teal))
            }
            .font(.scaled(.body))
            Spacer(minLength: 4)
            if badge > 0 {
                Text(badge, format: .number)
                    .font(.scaled(.caption).weight(.bold).monospacedDigit())
                    .foregroundStyle(Color(nsColor: .windowBackgroundColor))
                    .padding(.horizontal, 6)
                    .frame(minWidth: 18, minHeight: 17)
                    .background(LBTokens.Palette.attentionText, in: Capsule())
                    .accessibilityLabel(badgeLabel)
                    .accessibilityIdentifier("settings.category.\(page.rawValue).badge")
            } else if state == .paused {
                Text("Paused")
                    .font(.scaled(.subheadline).weight(.semibold))
                    .foregroundStyle(.selectableRow(LBTokens.Palette.attentionText))
                    .accessibilityIdentifier("settings.category.\(page.rawValue).state")
            } else if state == .off {
                Text("Off")
                    .font(.scaled(.subheadline))
                    .foregroundStyle(.selectableRow(.secondary))
                    .accessibilityIdentifier("settings.category.\(page.rawValue).state")
            }
        }
    }

    private var badgeLabel: Text {
        badge == 1 ? Text("1 thing needs you") : Text("\(badge) things need you")
    }
}
