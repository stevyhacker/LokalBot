import Combine
import Foundation

@MainActor
final class ReviewDeskAccessManager: ObservableObject {
    @Published private(set) var isEnabled = false
    private let gate: ReviewDeskAccessGate
    private let featureEnabled: () -> Bool
    private let onError: (String) -> Void

    init(
        gate: ReviewDeskAccessGate = ReviewDeskAccessGate(),
        featureEnabled: @escaping () -> Bool = { true },
        onError: @escaping (String) -> Void = { _ in }
    ) {
        self.gate = gate
        self.featureEnabled = featureEnabled
        self.onError = onError
    }

    func start() {
        guard featureEnabled() else {
            gate.disable()
            isEnabled = false
            return
        }
        isEnabled = gate.isEnabled
    }

    func setEnabled(_ enabled: Bool) {
        if enabled {
            guard featureEnabled() else {
                gate.disable()
                isEnabled = false
                return
            }
            do {
                try gate.enable()
                isEnabled = true
            } catch {
                onError("Could not enable Review Desk agent access: \(error.localizedDescription)")
            }
        } else {
            gate.disable()
            isEnabled = false
        }
    }
}

@MainActor
final class ReviewDeskSubmitAccessManager: ObservableObject {
    @Published private(set) var policy: ReviewDeskSubmitPolicy = ReviewDeskSubmitPolicy()
    private let gate: ReviewDeskSubmitGate
    private let featureEnabled: () -> Bool
    private let onError: (String) -> Void
    private var watcher: DispatchSourceFileSystemObject?

    init(
        gate: ReviewDeskSubmitGate = ReviewDeskSubmitGate(),
        featureEnabled: @escaping () -> Bool = { true },
        onError: @escaping (String) -> Void = { _ in }
    ) {
        self.gate = gate
        self.featureEnabled = featureEnabled
        self.onError = onError
    }

    var isEnabled: Bool { policy.enabled }
    var agents: [ReviewDeskSubmitAgentGrant] { policy.agents }

    func start() {
        if !featureEnabled(), gate.isEnabled {
            try? gate.setEnabled(false)
        }
        reload()
        guard watcher == nil else { return }
        try? FileManager.default.createDirectory(
            at: gate.controlDirectory,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        let fd = open(gate.controlDirectory.path, O_EVTONLY)
        guard fd >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: fd,
            eventMask: [.write, .rename],
            queue: .main)
        source.setEventHandler { [weak self] in
            Task { @MainActor in self?.reload() }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
        watcher = source
    }

    func stop() {
        watcher?.cancel()
        watcher = nil
    }

    func reload() {
        policy = gate.loadPolicy()
    }

    func setEnabled(_ enabled: Bool) {
        let effective = enabled && featureEnabled()
        do {
            try gate.setEnabled(effective)
            reload()
        } catch {
            onError("Could not update Review Desk submit access: \(error.localizedDescription)")
        }
    }

    func setAgentGrant(id: String, label: String? = nil, allowed: Bool) {
        do {
            try gate.setAgentGrant(id: id, label: label, allowed: allowed)
            reload()
        } catch {
            onError("Could not update agent grant: \(error.localizedDescription)")
        }
    }

    func removeAgent(id: String) {
        do {
            try gate.removeAgent(id: id)
            reload()
        } catch {
            onError("Could not remove agent grant: \(error.localizedDescription)")
        }
    }
}
