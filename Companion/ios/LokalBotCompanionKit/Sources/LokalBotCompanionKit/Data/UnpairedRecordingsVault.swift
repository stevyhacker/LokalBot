import Foundation

public actor UnpairedRecordingsVault {
    private struct Entry: Codable, Sendable, Equatable {
        var id: String
        var title: String
        var state: RecordingItem.State
        var startedAt: Date
        var durationSeconds: Double?
        var byteCount: Int64
    }

    public let directory: URL
    private let indexURL: URL
    private let now: @Sendable () -> Date
    private var entries: [Entry]
    private var loaded: Bool

    public init(directory: URL, now: @escaping @Sendable () -> Date = { Date() }) {
        self.directory = directory
        self.indexURL = directory.appendingPathComponent("index.json")
        self.now = now
        let entries = try? Self.readEntries(from: directory.appendingPathComponent("index.json"))
        self.entries = entries ?? []
        self.loaded = entries != nil
    }

    public static func defaultDirectory() throws -> URL {
        try CompanionStorage.directory().appendingPathComponent("unpaired-recordings", isDirectory: true)
    }

    public func begin(title: String?) throws -> RecordingItem {
        try ensureLoaded()
        try ensureDirectory()
        let id = UUID().uuidString.lowercased()
        let entry = Entry(
            id: id,
            title: title?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
            state: .recording,
            startedAt: now(),
            durationSeconds: nil,
            byteCount: 0)
        entries.insert(entry, at: 0)
        try save()
        return item(for: entry)
    }

    public func finish(id: String, durationSeconds: Double) throws -> RecordingItem {
        try ensureLoaded()
        guard let index = entries.firstIndex(where: { $0.id == id }) else {
            throw CompanionStoreError.failed(String(localized: "There is no such recording."))
        }
        let path = fileURL(for: id).path
        let size = try Self.fileSize(atPath: path)
        guard size > 0 else {
            entries.remove(at: index)
            try? FileManager.default.removeItem(atPath: path)
            try save()
            throw CompanionStoreError.failed(String(localized: "Nothing was recorded."))
        }
        if entries[index].state == .recording {
            entries[index].state = .waiting
            entries[index].durationSeconds = (durationSeconds.isFinite && durationSeconds > 0) ? durationSeconds : nil
            entries[index].byteCount = size
            try save()
        }
        return item(for: entries[index])
    }

    public func recover() throws -> Int {
        try ensureLoaded()
        var kept = 0
        var changed = false
        var remaining: [Entry] = []
        for var entry in entries {
            guard entry.state == .recording else {
                remaining.append(entry)
                continue
            }
            let path = fileURL(for: entry.id).path
            guard let size = try? Self.fileSize(atPath: path) else {
                remaining.append(entry)
                continue
            }
            changed = true
            if size > 0 {
                entry.state = .waiting
                entry.byteCount = size
                remaining.append(entry)
                kept += 1
            } else {
                try? FileManager.default.removeItem(atPath: path)
            }
        }
        if changed {
            entries = remaining
            try save()
        }
        return kept
    }

    public func discard(id: String) throws {
        try ensureLoaded()
        entries.removeAll { $0.id == id }
        try? FileManager.default.removeItem(at: fileURL(for: id))
        if FileManager.default.fileExists(atPath: indexURL.path) || !entries.isEmpty {
            try save()
        }
    }

    public func setTitle(id: String, title: String) throws {
        try ensureLoaded()
        guard let index = entries.firstIndex(where: { $0.id == id }) else { return }
        entries[index].title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        try save()
    }

    public func contains(_ id: String) -> Bool {
        try? ensureLoaded()
        return entries.contains { $0.id == id }
    }

    public func recordings() -> [RecordingItem] {
        try? ensureLoaded()
        return entries
            .sorted { $0.startedAt > $1.startedAt }
            .map(item(for:))
    }

    public func waitingForMigration() -> [RecordingItem] {
        try? ensureLoaded()
        return entries
            .filter { $0.state == .waiting }
            .sorted { $0.startedAt < $1.startedAt }
            .map(item(for:))
    }

    public func removeAll() throws {
        entries = []
        loaded = true
        if FileManager.default.fileExists(atPath: directory.path) {
            try FileManager.default.removeItem(at: directory)
        }
    }

    private func fileURL(for id: String) -> URL {
        directory.appendingPathComponent("\(id).aac")
    }

    private func item(for entry: Entry) -> RecordingItem {
        RecordingItem(
            id: entry.id,
            title: entry.title,
            state: entry.state,
            startedAt: entry.startedAt,
            durationSeconds: entry.durationSeconds,
            byteCount: entry.byteCount,
            sentBytes: 0,
            message: nil,
            filePath: fileURL(for: entry.id).path)
    }

    private func ensureDirectory() throws {
        if !FileManager.default.fileExists(atPath: directory.path) {
            var attributes: [FileAttributeKey: Any] = [:]
            #if os(iOS)
            attributes[.protectionKey] = FileProtectionType.completeUntilFirstUserAuthentication
            #endif
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: attributes)
        }
        var target = directory
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? target.setResourceValues(values)
    }

    private func save() throws {
        try ensureDirectory()
        let data = try CompanionJSON.encoder().encode(entries)
        try data.write(to: indexURL, options: .atomic)
    }

    private func ensureLoaded() throws {
        guard !loaded else { return }
        entries = try Self.readEntries(from: indexURL)
        loaded = true
    }

    private static func readEntries(from url: URL) throws -> [Entry] {
        guard FileManager.default.fileExists(atPath: url.path) else { return [] }
        let data = try Data(contentsOf: url)
        return try CompanionJSON.decoder().decode([Entry].self, from: data)
    }

    private static func fileSize(atPath path: String) throws -> Int64 {
        guard FileManager.default.fileExists(atPath: path) else { return 0 }
        let attributes = try FileManager.default.attributesOfItem(atPath: path)
        guard let size = attributes[.size] as? NSNumber else {
            throw CompanionStoreError.failed(String(localized: "The recording's size could not be read."))
        }
        return size.int64Value
    }
}

public actor AsyncSerialGate {
    private var locked = false
    private var nextID: UInt64 = 0
    private var pendingIDs: Set<UInt64> = []
    private var cancelledPendingIDs: Set<UInt64> = []
    private var waiters: [(id: UInt64, continuation: CheckedContinuation<Bool, Never>)] = []

    public init() {}

    public func withLockIfNotCancelled(_ operation: @Sendable () async -> Void) async {
        guard await acquire() else { return }
        defer { release() }
        guard !Task.isCancelled else { return }
        await operation()
    }

    private func acquire() async -> Bool {
        guard !Task.isCancelled else { return false }
        if !locked {
            locked = true
            return true
        }
        let id = nextID
        nextID &+= 1
        pendingIDs.insert(id)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                enqueueWaiter(id: id, continuation: continuation)
            }
        } onCancel: {
            Task { await self.cancelWaiter(id: id) }
        }
    }

    private func enqueueWaiter(id: UInt64, continuation: CheckedContinuation<Bool, Never>) {
        pendingIDs.remove(id)
        if cancelledPendingIDs.remove(id) != nil || Task.isCancelled {
            continuation.resume(returning: false)
            return
        }
        if !locked {
            locked = true
            continuation.resume(returning: true)
            return
        }
        waiters.append((id: id, continuation: continuation))
    }

    private func cancelWaiter(id: UInt64) {
        if let index = waiters.firstIndex(where: { $0.id == id }) {
            let waiter = waiters.remove(at: index)
            waiter.continuation.resume(returning: false)
        } else if pendingIDs.contains(id) {
            cancelledPendingIDs.insert(id)
        }
    }

    private func release() {
        if waiters.isEmpty {
            locked = false
        } else {
            waiters.removeFirst().continuation.resume(returning: true)
        }
    }
}

public struct UnpairedRecordingsMigrator: Sendable {
    private let vault: UnpairedRecordingsVault
    private let gate = AsyncSerialGate()

    public init(vault: UnpairedRecordingsVault) {
        self.vault = vault
    }

    public func migrate(
        canMigrate: @escaping @Sendable () async -> Bool,
        importItem: @escaping @Sendable (RecordingItem) async throws -> Void,
        onError: @escaping @Sendable (Error) -> Void = { _ in }
    ) async {
        guard !Task.isCancelled else { return }
        await gate.withLockIfNotCancelled {
            await self.migrateLocked(canMigrate: canMigrate, importItem: importItem, onError: onError)
        }
    }

    private func migrateLocked(
        canMigrate: @Sendable () async -> Bool,
        importItem: @Sendable (RecordingItem) async throws -> Void,
        onError: @Sendable (Error) -> Void
    ) async {
        guard !Task.isCancelled else { return }
        guard await canMigrate(), !Task.isCancelled else { return }
        let pending = await vault.waitingForMigration()
        guard !pending.isEmpty, !Task.isCancelled else { return }
        for item in pending {
            guard !Task.isCancelled else { return }
            let fileSize = (try? FileManager.default.attributesOfItem(atPath: item.filePath)[.size] as? NSNumber)?.int64Value ?? 0
            guard FileManager.default.fileExists(atPath: item.filePath), fileSize > 0 else {
                try? await vault.discard(id: item.id)
                continue
            }
            guard !Task.isCancelled else { return }
            do {
                try await importItem(item)
                try? await vault.discard(id: item.id)
            } catch is CancellationError {
                return
            } catch {
                onError(error)
                break
            }
        }
    }
}
