import SwiftUI

public struct WorkspaceSection<Content: View, Accessory: View>: View {
    let title: Text
    let accessory: Accessory
    let content: Content

    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) where Accessory == EmptyView {
        self.title = Text(title)
        self.accessory = EmptyView()
        self.content = content()
    }

    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content, @ViewBuilder accessory: () -> Accessory) {
        self.title = Text(title)
        self.accessory = accessory()
        self.content = content()
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: LBTokens.Spacing.headerToContent) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                title
                    .font(LBTokens.Typography.section)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                accessory
            }
            VStack(alignment: .leading, spacing: 8) {
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, LBTokens.Spacing.panelPadding)
            .padding(.vertical, 6)
            .lbGroupedSurface()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

public struct EmptyWorkspaceRow: View {
    let text: Text

    public init(_ text: LocalizedStringKey) { self.text = Text(text) }

    public var body: some View {
        text
            .font(LBTokens.Typography.body)
            .workspaceSupportingForeground()
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 10)
    }
}

public struct SectionHeader: View {
    let text: Text

    public init(_ text: LocalizedStringKey) { self.text = Text(text) }

    @_disfavoredOverload
    public init(_ text: String) { self.text = Text(text) }

    public var body: some View {
        text
            .font(LBTokens.Typography.caption.weight(.semibold))
            .workspaceSupportingForeground()
            .accessibilityAddTraits(.isHeader)
    }
}

public enum ChipSize: Sendable {
    case regular, compact

    var font: Font { self == .regular ? LBTokens.Typography.secondary : LBTokens.Typography.caption.weight(.medium) }
    var horizontalPadding: CGFloat { self == .regular ? 10 : 8 }
    var verticalPadding: CGFloat { self == .regular ? 5 : 3 }
}

extension View {
    public func chipChrome(_ size: ChipSize = .regular, fill: Color = LBTokens.Palette.chipFill) -> some View {
        padding(.horizontal, size.horizontalPadding)
            .padding(.vertical, size.verticalPadding)
            .background(fill, in: Capsule())
    }
}

public struct BrandChip: View {
    let icon: String?
    let text: Text
    var size: ChipSize
    var tint: Color?
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    public init(icon: String? = nil, _ text: LocalizedStringKey, size: ChipSize = .regular, tint: Color? = nil) {
        self.init(icon: icon, text: Text(text), size: size, tint: tint)
    }

    @_disfavoredOverload
    public init(icon: String? = nil, _ text: String, size: ChipSize = .regular, tint: Color? = nil) {
        self.init(icon: icon, text: Text(text), size: size, tint: tint)
    }

    private init(icon: String?, text: Text, size: ChipSize, tint: Color?) {
        self.icon = icon
        self.text = text
        self.size = size
        self.tint = tint
    }

    public var body: some View {
        Group {
            if let icon {
                Label { text } icon: { Image(systemName: icon) }.labelStyle(.titleAndIcon)
            } else {
                text
            }
        }
        .font(size.font.monospacedDigit())
        .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
        .foregroundStyle(tint ?? LBTokens.Palette.supporting)
        .chipChrome(size, fill: tint.map { $0.opacity(0.12) } ?? LBTokens.Palette.chipFill)
    }
}

public struct FilterChip: View {
    let title: String
    let count: Int?
    let isSelected: Bool
    let action: () -> Void

    public init(_ title: String, count: Int? = nil, isSelected: Bool, action: @escaping () -> Void) {
        self.title = title
        self.count = count
        self.isSelected = isSelected
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Text(title)
                if let count {
                    Text(count, format: .number)
                        .monospacedDigit()
                        .foregroundStyle(isSelected ? Color.white.opacity(0.85) : LBTokens.Palette.supporting)
                }
            }
            .font(LBTokens.Typography.secondary.weight(isSelected ? .semibold : .medium))
            .foregroundStyle(isSelected ? Color.white : Color.primary)
            .padding(.horizontal, 12)
            .padding(.vertical, 7)
            .background(isSelected ? Brand.tealFill : LBTokens.Palette.chipFill, in: Capsule())
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .lbHoverEffect()
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

public struct StatusDot: View {
    var color: Color
    var size: CGFloat
    var pulses: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var pulse = false

    public init(color: Color, size: CGFloat = 8, pulses: Bool = false) {
        self.color = color
        self.size = size
        self.pulses = pulses
    }

    private var animates: Bool { pulses && !reduceMotion }

    public var body: some View {
        Circle()
            .fill(color)
            .frame(width: size, height: size)
            .overlay {
                if animates {
                    Circle()
                        .stroke(color.opacity(0.55), lineWidth: 3)
                        .scaleEffect(pulse ? 2.4 : 1)
                        .opacity(pulse ? 0 : 0.7)
                        .animation(.easeOut(duration: 1.2).repeatForever(autoreverses: false), value: pulse)
                }
            }
            .onAppear { pulse = animates }
            .onChange(of: animates) { _, now in pulse = now }
            .accessibilityHidden(true)
    }
}

public struct EvidencePill: View {
    let start: Double
    let excerpt: String?
    let action: () -> Void

    public init(start: Double, excerpt: String? = nil, action: @escaping () -> Void) {
        self.start = start
        self.excerpt = excerpt
        self.action = action
    }

    public init(citation: Citation, action: @escaping () -> Void) {
        self.init(start: citation.start, excerpt: citation.excerpt, action: action)
    }

    public var body: some View {
        Button(action: action) {
            EvidencePillLabel(start: start)
        }
        .buttonStyle(.plain)
        .lbHoverEffect()
        .help(excerpt ?? "")
        .accessibilityLabel("Jump to evidence at \(LBFormat.stamp(start))")
        .accessibilityHint(excerpt ?? "")
    }
}

public struct EvidencePillLabel: View {
    let start: Double

    public init(start: Double) { self.start = start }

    public var body: some View {
        Label {
            Text(LBFormat.stamp(start))
        } icon: {
            Image(systemName: "quote.bubble")
        }
        .font(LBTokens.Typography.timestamp)
        .labelStyle(EvidenceLabelStyle())
        .foregroundStyle(Brand.teal)
        .fixedSize()
        .padding(.horizontal, 6)
        .padding(.vertical, 4)
        .touchTarget()
        .accessibilityLabel("Evidence at \(LBFormat.stamp(start))")
    }
}

private struct EvidenceLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 5) {
            configuration.icon.imageScale(.small)
            configuration.title
        }
    }
}

public struct SubjectChip: View {
    public enum Kind: Sendable {
        case person, project
    }

    let name: String
    let kind: Kind

    public init(_ name: String, kind: Kind) {
        self.name = name
        self.kind = kind
    }

    public var body: some View {
        HStack(spacing: 6) {
            switch kind {
            case .person: InitialsAvatar(name: name, size: 22)
            case .project: ProjectMonogram(name: name, size: 22)
            }
            Text(name)
                .font(LBTokens.Typography.secondary)
                .foregroundStyle(Color.primary)
                .lineLimit(1)
        }
        .padding(.leading, 4)
        .padding(.trailing, 10)
        .padding(.vertical, 4)
        .background(LBTokens.Palette.chipFill, in: Capsule())
        .touchTarget()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
    }
}

public struct InitialsAvatar: View {
    let name: String
    var size: CGFloat

    public init(name: String, size: CGFloat = 30) {
        self.name = name
        self.size = size
    }

    public var body: some View {
        let color = Self.color(for: name)
        Circle()
            .fill(color.opacity(0.16))
            .overlay(Circle().strokeBorder(color.opacity(0.28), lineWidth: 0.5))
            .overlay {
                Text(Self.initials(name))
                    .font(.system(size: size * 0.4, weight: .semibold, design: .rounded))
                    .foregroundStyle(color)
            }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    nonisolated public static func initials(_ name: String) -> String {
        let words = name.split(separator: " ").filter { $0.first?.isLetter == true }
        let letters = words.count >= 2 ? [words.first, words.last] : [words.first]
        return letters.compactMap { $0?.first.map { String($0).uppercased() } }.joined()
    }

    nonisolated public static func colorIndex(for name: String) -> Int {
        let hash = normalized(name).unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xFFFF }
        return hash % LBTokens.speakers.count
    }

    nonisolated public static func color(for name: String) -> Color {
        LBTokens.Palette.speakers[colorIndex(for: name)]
    }

    nonisolated static func normalized(_ value: String) -> String {
        value.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
            .components(separatedBy: CharacterSet.letters.union(.decimalDigits).inverted)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}

public struct ProjectMonogram: View {
    let name: String
    var size: CGFloat

    public init(name: String, size: CGFloat = 30) {
        self.name = name
        self.size = size
    }

    public var body: some View {
        let color = InitialsAvatar.color(for: name)
        let shape = RoundedRectangle(cornerRadius: size * 0.26, style: .continuous)
        shape
            .fill(color.opacity(0.16))
            .overlay(shape.strokeBorder(color.opacity(0.28), lineWidth: 0.5))
            .overlay {
                Text(name.first.map { String($0).uppercased() } ?? "")
                    .font(.system(size: size * 0.46, weight: .semibold, design: .rounded))
                    .foregroundStyle(color)
            }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

public struct StatTile: View {
    let icon: String
    let text: AttributedString

    public init(icon: String, _ text: String, emphasizing value: String) {
        var attributed = AttributedString(text)
        attributed.foregroundColor = LBTokens.Palette.supporting
        if let range = attributed.range(of: value) {
            attributed[range].foregroundColor = Color.primary
            attributed[range].inlinePresentationIntent = .stronglyEmphasized
        }
        self.icon = icon
        self.text = attributed
    }

    public var body: some View {
        HStack(spacing: 5) {
            Image(systemName: icon).foregroundStyle(LBTokens.Palette.supporting).accessibilityHidden(true)
            Text(text).monospacedDigit()
        }
        .font(LBTokens.Typography.secondary)
        .lineLimit(1)
        .fixedSize()
        .chipChrome()
        .accessibilityElement(children: .combine)
    }
}

public struct IconTile: View {
    let systemImage: String
    let tint: Color
    var size: CGFloat

    public init(systemImage: String, tint: Color = Brand.teal, size: CGFloat = 36) {
        self.systemImage = systemImage
        self.tint = tint
        self.size = size
    }

    public var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * 0.26, style: .continuous).fill(tint.opacity(0.12))
            Image(systemName: systemImage)
                .font(.system(size: size * 0.46, weight: .medium))
                .foregroundStyle(tint)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

public struct LoadingStateLabel: View {
    let text: Text

    public init(_ text: LocalizedStringKey) { self.text = Text(text) }

    public var body: some View {
        HStack(spacing: 7) {
            ProgressView().controlSize(.small)
            text.font(LBTokens.Typography.secondary).workspaceSupportingForeground()
        }
        .accessibilityElement(children: .combine)
    }
}
