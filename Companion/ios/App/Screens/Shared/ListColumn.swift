import LokalBotCompanionKit
import SwiftUI

extension EnvironmentValues {
    @Entry var isListColumn = false
}

extension View {
    func listColumnSurface() -> some View { modifier(ListColumnSurface()) }

    func listColumnRow(isSelected: Bool) -> some View { modifier(ListColumnRow(isSelected: isSelected)) }
}

private struct ListColumnSurface: ViewModifier {
    @Environment(\.isListColumn) private var isListColumn

    func body(content: Content) -> some View {
        content
            .scrollContentBackground(isListColumn ? .hidden : .automatic)
            .background(isListColumn ? LBTokens.Palette.sidebar : Color(uiColor: .systemBackground))
    }
}

private struct ListColumnRow: ViewModifier {
    @Environment(\.isListColumn) private var isListColumn
    let isSelected: Bool

    func body(content: Content) -> some View {
        if isListColumn {
            content
                .foregroundStyle(Color(uiColor: .label))
                .listRowBackground(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(isSelected ? LBTokens.Palette.accentWash : .clear)
                        .padding(.horizontal, 8))
        } else {
            content
        }
    }
}
