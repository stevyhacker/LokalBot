import SwiftUI

public enum SyncPresentation: Equatable, Sendable {
    case sample
    case notPaired
    case neverSynced
    case syncing(lastSync: Date?)
    case synced(at: Date, route: NetworkRoute?)
    case unreachable(lastSync: Date?)
    case failed(message: String, lastSync: Date?)

    public var isAttention: Bool {
        switch self {
        case .unreachable, .failed: true
        default: false
        }
    }
}

public struct SyncStatusPill: View {
    let state: SyncPresentation
    var format: LBFormat
    var pinnedNow: Date?

    public init(state: SyncPresentation, format: LBFormat = .current, pinnedNow: Date? = nil) {
        self.state = state
        self.format = format
        self.pinnedNow = pinnedNow
    }

    public var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            content(now: pinnedNow ?? context.date)
        }
    }

    private func content(now: Date) -> some View {
        let tint = state.isAttention ? LBTokens.Palette.attentionText : Brand.teal
        return HStack(spacing: 6) {
            switch state {
            case .syncing:
                ProgressView().controlSize(.mini).tint(tint)
            case .sample, .notPaired:
                Image(systemName: "shippingbox").imageScale(.small)
            default:
                StatusDot(color: state.isAttention ? Brand.amber : Brand.teal, size: 7)
            }
            Text(text(now: now))
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(LBTokens.Typography.caption.weight(.medium))
        .foregroundStyle(tint)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(state.isAttention ? LBTokens.Palette.attentionWash : LBTokens.Palette.accentWash, in: Capsule())
        .accessibilityElement(children: .combine)
    }

    nonisolated public func text(now: Date) -> String {
        switch state {
        case .sample:
            return String(localized: "Sample library · not connected to a computer")
        case .notPaired:
            return String(localized: "Not paired with a computer")
        case .neverSynced:
            return String(localized: "Waiting for the first sync with your computer")
        case .syncing:
            return String(localized: "Syncing with your computer…")
        case .synced(let at, let route):
            return ([String(localized: "Synced with your computer"), format.ago(at, now: now)] + [route?.label].compactMap { $0 })
                .joined(separator: " · ")
        case .unreachable(let lastSync):
            return [String(localized: "Computer not reachable"),
                    lastSync.map { String(localized: "last synced \(format.ago($0, now: now))") }]
                .compactMap { $0 }.joined(separator: " · ")
        case .failed(let message, _):
            return message
        }
    }
}
