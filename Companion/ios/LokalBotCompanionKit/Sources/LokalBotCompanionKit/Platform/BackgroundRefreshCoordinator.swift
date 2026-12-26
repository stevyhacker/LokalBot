import Foundation

public struct BackgroundRefreshCoordinator: Sendable {
    public enum Outcome: Equatable, Sendable {
        case skippedUnpaired
        case completed
        case expired
        case failed
    }

    public static let defaultBudget: Duration = .seconds(20)

    private let storeProvider: @Sendable () -> any CompanionStore
    private let discoverAddresses: @Sendable (_ fingerprint: String?) async -> [String]
    private let scheduleNext: @Sendable () -> Void
    private let cancelScheduled: @Sendable () -> Void
    private let onSynced: @Sendable () async -> Void
    private let onInterrupted: @Sendable () async -> Void
    private let onRevoked: @Sendable () async -> Void
    private let budget: Duration

    public init(
        storeProvider: @escaping @Sendable () -> any CompanionStore,
        discoverAddresses: @escaping @Sendable (_ fingerprint: String?) async -> [String] = { _ in [] },
        scheduleNext: @escaping @Sendable () -> Void,
        cancelScheduled: @escaping @Sendable () -> Void,
        onSynced: @escaping @Sendable () async -> Void = {},
        onInterrupted: @escaping @Sendable () async -> Void = {},
        onRevoked: @escaping @Sendable () async -> Void = {},
        budget: Duration = BackgroundRefreshCoordinator.defaultBudget
    ) {
        self.storeProvider = storeProvider
        self.discoverAddresses = discoverAddresses
        self.scheduleNext = scheduleNext
        self.cancelScheduled = cancelScheduled
        self.onSynced = onSynced
        self.onInterrupted = onInterrupted
        self.onRevoked = onRevoked
        self.budget = budget
    }

    public func run() async -> Outcome {
        guard !Task.isCancelled else { return .expired }
        let store = storeProvider()
        let schedule = scheduleNext
        let discover = discoverAddresses
        let cancelNext = cancelScheduled
        let synced = onSynced
        let interrupted = onInterrupted
        let revoked = onRevoked
        let limit = budget

        let work = Task.detached(priority: .utility) { () -> Outcome in
            do {
                try Task.checkCancellation()
                let status: SyncStatus
                do {
                    status = try await store.status()
                } catch CompanionStoreError.revoked {
                    throw CompanionStoreError.revoked
                } catch CompanionStoreError.notPaired {
                    cancelNext()
                    return .skippedUnpaired
                } catch {
                    schedule()
                    return Task.isCancelled || error is CancellationError ? .expired : .failed
                }
                guard status.paired else {
                    cancelNext()
                    return .skippedUnpaired
                }
                schedule()
                try Task.checkCancellation()
                let mac = try? await store.pairedMac()
                try Task.checkCancellation()
                let fingerprint = mac.flatMap { KeyFingerprint.fingerprint(base64Key: $0.macKeyB64) }
                let addresses = await discover(fingerprint)
                try Task.checkCancellation()
                _ = try await store.sync(extraAddresses: addresses)
                try Task.checkCancellation()
                await synced()
                return .completed
            } catch is CancellationError {
                await interrupted()
                return .expired
            } catch CompanionStoreError.revoked {
                cancelNext()
                await revoked()
                return .failed
            } catch {
                await interrupted()
                return .failed
            }
        }

        let timer = Task.detached(priority: .utility) {
            try? await Task.sleep(for: limit)
            if !Task.isCancelled {
                work.cancel()
            }
        }

        let outcome = await withTaskCancellationHandler {
            await work.value
        } onCancel: {
            timer.cancel()
            work.cancel()
        }
        timer.cancel()
        return outcome
    }
}
