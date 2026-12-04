import Foundation

public struct AppLockPolicy: Sendable, Equatable {
    public enum Phase: Sendable, Equatable {
        case active
        case inactive
        case background
    }

    public static let defaultRelockGrace: TimeInterval = 30

    public private(set) var isEnabled: Bool
    public private(set) var isLocked: Bool
    public private(set) var isObscured: Bool
    public let relockGrace: TimeInterval
    private var backgroundedAt: Date?

    public init(isEnabled: Bool, relockGrace: TimeInterval = Self.defaultRelockGrace) {
        self.isEnabled = isEnabled
        self.isLocked = isEnabled
        self.isObscured = false
        self.relockGrace = relockGrace
    }

    @discardableResult
    public mutating func transition(to phase: Phase, at now: Date = Date()) -> Bool {
        guard isEnabled else {
            isObscured = false
            backgroundedAt = nil
            return false
        }
        switch phase {
        case .background:
            if !isLocked && backgroundedAt == nil {
                backgroundedAt = now
            }
            isObscured = true
            return false
        case .inactive:
            isObscured = true
            return false
        case .active:
            isObscured = false
            if let left = backgroundedAt {
                if now.timeIntervalSince(left) >= relockGrace || now < left {
                    isLocked = true
                }
                backgroundedAt = nil
            }
            return isLocked
        }
    }

    public mutating func finishUnlock(succeeded: Bool) {
        if succeeded {
            isLocked = false
            backgroundedAt = nil
        }
    }

    public mutating func applyEnableChange(enabled: Bool, authenticated: Bool) {
        guard authenticated else { return }
        if enabled {
            isEnabled = true
        } else if !isLocked {
            isEnabled = false
            isObscured = false
            backgroundedAt = nil
        }
    }
}
