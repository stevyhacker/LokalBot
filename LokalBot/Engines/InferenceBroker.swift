import Foundation

actor InferenceBroker {

    struct RuntimeHooks {
        let ensure: (URL, URL?, Bool) async throws -> Void
        let stop: () async -> Void
        let supportsToolCalling: @Sendable () -> Bool

        init(
            ensure: @escaping (URL) async throws -> Void,
            stop: @escaping () async -> Void,
            supportsToolCalling: @escaping @Sendable () -> Bool = { false }
        ) {
            self.ensure = { model, _, _ in try await ensure(model) }
            self.stop = stop
            self.supportsToolCalling = supportsToolCalling
        }

        init(
            ensureWithProjector: @escaping (URL, URL?) async throws -> Void,
            stop: @escaping () async -> Void,
            supportsToolCalling: @escaping @Sendable () -> Bool = { false }
        ) {
            self.ensure = { model, projector, _ in try await ensureWithProjector(model, projector) }
            self.stop = stop
            self.supportsToolCalling = supportsToolCalling
        }

        init(
            ensureWithRequirements: @escaping (URL, URL?, Bool) async throws -> Void,
            stop: @escaping () async -> Void,
            supportsToolCalling: @escaping @Sendable () -> Bool = { false }
        ) {
            self.ensure = ensureWithRequirements
            self.stop = stop
            self.supportsToolCalling = supportsToolCalling
        }
    }

    static let shared = InferenceBroker()

    private let hooks: [InferenceRole: RuntimeHooks]
    private let lingerSeconds: [InferenceRole: TimeInterval]
    private let leaseStateSink: @MainActor (Set<String>, [String: [String]]) async -> Void

    private var book = LeaseBook()
    private var generations: [InferenceRole: UInt64] = [:]
    private var lingerTasks: [InferenceRole: Task<Void, Never>] = [:]
    private var expiryTasks: [UUID: Task<Void, Never>] = [:]
    private struct ModelWaiter {
        let id: UUID
        let modelPath: String
        let requiresToolCalling: Bool
        let priority: InferencePriority
        let order: UInt64
        let continuation: CheckedContinuation<Void, Error>
    }
    private struct ActiveSelection {
        let modelPath: String
        var supportsToolCalling: Bool
    }
    private var modelWaiters: [InferenceRole: [ModelWaiter]] = [:]
    private var nextWaiterOrder: UInt64 = 0
    private var selectedModels: [InferenceRole: ActiveSelection] = [:]

    init(hooks: [InferenceRole: RuntimeHooks]? = nil,
         lingerSeconds: [InferenceRole: TimeInterval] = [:],
         leaseStateSink: (@MainActor (Set<String>, [String: [String]]) async -> Void)? = nil) {
        self.hooks = hooks ?? [
            .mainLLM: RuntimeHooks(
                ensureWithRequirements: {
                    try await LlamaServer.shared.ensureRunning(
                        modelAt: $0,
                        projectorAt: $1,
                        requiresToolCalling: $2)
                },
                stop: { await LlamaServer.shared.stop() },
                supportsToolCalling: { LlamaServer.shared.supportsToolCallingRuntime }),
            .embedder: RuntimeHooks(
                ensure: { try await LlamaServer.embedder.ensureRunning(modelAt: $0) },
                stop: { await LlamaServer.embedder.stop() }),
            .cotypingServer: RuntimeHooks(
                ensure: { try await LlamaServer.cotyping.ensureRunning(modelAt: $0) },
                stop: { await LlamaServer.cotyping.stop() }),
        ]
        self.lingerSeconds = lingerSeconds
        self.leaseStateSink = leaseStateSink ?? { pinned, descriptions in
            ModelResidency.shared.setLeaseState(pinned: pinned, descriptions: descriptions)
            await ModelResidency.shared.waitForEvictions(of: pinned)
        }
    }

    func lease(_ role: InferenceRole, model: URL, projector: URL? = nil,
               requiresToolCalling: Bool = false,
               priority: InferencePriority,
               purpose: String,
               expiresAfter ttl: TimeInterval? = nil) async throws -> InferenceLease {
        let modelPath = Self.canonicalModelPath(model, projector: projector)
        let needsToolCalling = role == .mainLLM
            && (requiresToolCalling || LlamaServer.requiresToolCallingContext)
        let queued = ProcessInfo.processInfo.systemUptime
        try await waitUntilCompatible(
            role: role,
            modelPath: modelPath,
            requiresToolCalling: needsToolCalling,
            priority: priority)
        let queueSeconds = ProcessInfo.processInfo.systemUptime - queued
        do {
            try Task.checkCancellation()
        } catch {
            releaseModelTurnIfUnused(role)
            throw error
        }
        generations[role, default: 0] += 1
        lingerTasks[role]?.cancel()
        lingerTasks[role] = nil
        let expiresAt = ttl.map { Date().addingTimeInterval($0) }
        let lease = book.acquire(role: role, modelPath: modelPath,
                                 priority: priority, purpose: purpose,
                                 expiresAt: expiresAt)
        await MeetingGenerationBudget.current?.recordPhase("runtimeQueue", seconds: queueSeconds)
        await pushLeaseState()
        let preparationStarted = ProcessInfo.processInfo.systemUptime
        do {
            try await LlamaServer.$requiresToolCallingContext.withValue(needsToolCalling) {
                try await runtimeHooks(for: role).ensure(model, projector, needsToolCalling)
            }
            try Task.checkCancellation()
            let runtimeSupportsTools = needsToolCalling || runtimeHooks(for: role).supportsToolCalling()
            if selectedModels[role]?.modelPath == modelPath, runtimeSupportsTools {
                selectedModels[role]?.supportsToolCalling = true
                resumeCompatibleWaiters(for: role)
            }
            await MeetingGenerationBudget.current?.recordPhase("runtimePreparation", seconds: ProcessInfo.processInfo.systemUptime - preparationStarted)
        } catch {
            await MeetingGenerationBudget.current?.recordPhase("runtimePreparation", seconds: ProcessInfo.processInfo.systemUptime - preparationStarted)
            book.release(id: lease.id)
            await pushLeaseState()
            if book.activeCount(for: role) == 0 {
                scheduleLinger(for: role)
                releaseModelTurnIfUnused(role)
            }
            throw error
        }
        if let ttl { scheduleExpiry(for: lease, after: ttl) }
        return lease
    }

    func release(_ lease: InferenceLease) async {
        expiryTasks[lease.id]?.cancel()
        expiryTasks[lease.id] = nil
        guard book.release(id: lease.id) else { return }
        await pushLeaseState()
        if book.activeCount(for: lease.role) == 0 {
            scheduleLinger(for: lease.role)
            releaseModelTurnIfUnused(lease.role)
        }
    }

    nonisolated func withLease<T>(_ role: InferenceRole, model: URL, projector: URL? = nil,
                                  requiresToolCalling: Bool = false,
                                  priority: InferencePriority, purpose: String,
                                  _ body: () async throws -> T) async throws -> T {
        let acquired = try await lease(
            role,
            model: model,
            projector: projector,
            requiresToolCalling: requiresToolCalling,
            priority: priority,
            purpose: purpose)
        do {
            let value = try await body()
            await release(acquired)
            return value
        } catch {
            await release(acquired)
            throw error
        }
    }

    func activeLeaseCount(_ role: InferenceRole) -> Int {
        book.activeCount(for: role)
    }

    func activeModelPath(_ role: InferenceRole) -> String? {
        selectedModels[role]?.modelPath
    }

    private func isCompatible(
        active: ActiveSelection,
        modelPath: String,
        requiresToolCalling: Bool
    ) -> Bool {
        active.modelPath == modelPath && (!requiresToolCalling || active.supportsToolCalling)
    }

    private func waitUntilCompatible(
        role: InferenceRole,
        modelPath: String,
        requiresToolCalling: Bool,
        priority: InferencePriority
    ) async throws {
        while let active = selectedModels[role],
              !isCompatible(
                  active: active,
                  modelPath: modelPath,
                  requiresToolCalling: requiresToolCalling) {
            let waiterID = UUID()
            nextWaiterOrder &+= 1
            let order = nextWaiterOrder
            try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                    guard !Task.isCancelled else {
                        continuation.resume(throwing: CancellationError())
                        return
                    }
                    modelWaiters[role, default: []].append(ModelWaiter(
                        id: waiterID,
                        modelPath: modelPath,
                        requiresToolCalling: requiresToolCalling,
                        priority: priority,
                        order: order,
                        continuation: continuation))
                }
            } onCancel: {
                Task { [weak self] in await self?.cancelWaiter(id: waiterID, role: role) }
            }
        }
        if selectedModels[role] == nil {
            selectedModels[role] = ActiveSelection(
                modelPath: modelPath,
                supportsToolCalling: requiresToolCalling)
        }
    }

    private func cancelWaiter(id: UUID, role: InferenceRole) {
        guard let index = modelWaiters[role]?.firstIndex(where: { $0.id == id }),
              let waiter = modelWaiters[role]?.remove(at: index) else { return }
        waiter.continuation.resume(throwing: CancellationError())
        if modelWaiters[role]?.isEmpty == true { modelWaiters[role] = nil }
    }

    private func resumeCompatibleWaiters(for role: InferenceRole) {
        guard let active = selectedModels[role],
              let waiting = modelWaiters[role], !waiting.isEmpty else { return }
        let admitted = waiting.filter {
            isCompatible(
                active: active,
                modelPath: $0.modelPath,
                requiresToolCalling: $0.requiresToolCalling)
        }
        guard !admitted.isEmpty else { return }
        let admittedIDs = Set(admitted.map(\.id))
        modelWaiters[role] = waiting.filter { !admittedIDs.contains($0.id) }
        if modelWaiters[role]?.isEmpty == true { modelWaiters[role] = nil }
        for waiter in admitted { waiter.continuation.resume() }
    }

    private func resumeEligibleWaiters(for role: InferenceRole) {
        guard selectedModels[role] == nil,
              book.activeCount(for: role) == 0,
              let waiting = modelWaiters[role], !waiting.isEmpty else { return }
        let selected = waiting.min {
            ($0.priority.rawValue, $0.order) < ($1.priority.rawValue, $1.order)
        }!
        let selection = ActiveSelection(
            modelPath: selected.modelPath,
            supportsToolCalling: selected.requiresToolCalling)
        let admitted = waiting.filter {
            isCompatible(
                active: selection,
                modelPath: $0.modelPath,
                requiresToolCalling: $0.requiresToolCalling)
        }
        let admittedIDs = Set(admitted.map(\.id))
        selectedModels[role] = selection
        modelWaiters[role] = waiting.filter { !admittedIDs.contains($0.id) }
        if modelWaiters[role]?.isEmpty == true { modelWaiters[role] = nil }
        for waiter in admitted { waiter.continuation.resume() }
    }

    private func releaseModelTurnIfUnused(_ role: InferenceRole) {
        guard book.activeCount(for: role) == 0 else { return }
        selectedModels[role] = nil
        resumeEligibleWaiters(for: role)
    }

    private nonisolated static func canonicalModelPath(_ url: URL, projector: URL? = nil) -> String {
        let base = url.standardizedFileURL.resolvingSymlinksInPath().path
        guard let projector else { return base }
        return "\(base)|mmproj=\(projector.standardizedFileURL.resolvingSymlinksInPath().path)"
    }

    private func scheduleLinger(for role: InferenceRole) {
        let generation = generations[role, default: 0]
        let delay = lingerSeconds[role] ?? role.defaultLingerSeconds
        lingerTasks[role] = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.lingerFired(role: role, generation: generation)
        }
    }

    private func lingerFired(role: InferenceRole, generation: UInt64) async {
        guard generations[role, default: 0] == generation,
              book.activeCount(for: role) == 0 else { return }
        lingerTasks[role] = nil
        lokalbotLog("inference broker: stopping idle \(role.rawValue) after linger")
        await runtimeHooks(for: role).stop()
    }

    private func scheduleExpiry(for lease: InferenceLease, after ttl: TimeInterval) {
        expiryTasks[lease.id] = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(ttl * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.expiryFired(leaseID: lease.id)
        }
    }

    private func expiryFired(leaseID: UUID) async {
        guard let record = book.record(id: leaseID),
              let expiresAt = record.expiresAt, expiresAt <= Date() else { return }
        await release(record.lease)
    }

    private func runtimeHooks(for role: InferenceRole) -> RuntimeHooks {
        guard let roleHooks = hooks[role] else {
            preconditionFailure("no runtime hooks for \(role.rawValue)")
        }
        return roleHooks
    }

    private func pushLeaseState() async {
        let pinned = book.pinnedResidencyIDs
        let descriptions = book.descriptionsByResidencyID
        await leaseStateSink(pinned, descriptions)
    }
}
