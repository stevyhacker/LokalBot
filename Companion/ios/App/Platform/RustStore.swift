import Foundation
import LokalBotCompanionKit
@preconcurrency import LokalBotSync
import os
import UIKit

final class RustStore: CompanionStore, @unchecked Sendable {
    let deviceName: String
    private let platform: String
    private let clientSlot: ClientSlot<SyncClient>
    private let unpaired: UnpairedRecordingsVault
    private let migrationGate = AsyncSerialGate()
    private let local = DispatchQueue(label: "me.dotenv.LokalBot.companion.store", qos: .userInitiated)
    private let network = DispatchQueue(label: "me.dotenv.LokalBot.companion.network", qos: .utility)
    private let uploads = DispatchQueue(label: "me.dotenv.LokalBot.companion.uploads", qos: .utility)
    private let asking = DispatchQueue(label: "me.dotenv.LokalBot.companion.ask", qos: .userInitiated, attributes: .concurrent)
    private static let logger = Logger(subsystem: "me.dotenv.LokalBot.companion", category: "RustStore")

    init(client: SyncClient, deviceName: String, platform: String = "ios", unpaired: UnpairedRecordingsVault) {
        self.deviceName = deviceName
        self.platform = platform
        self.unpaired = unpaired
        clientSlot = ClientSlot(
            initial: client,
            make: { try Self.makeClient(deviceName: deviceName, platform: platform) },
            eraseIdentity: { DeviceIdentity.reset() })
    }

    @MainActor
    static func open(deviceName: String = DeviceName.current) throws -> RustStore {
        let platform = UIDevice.current.userInterfaceIdiom == .pad ? "ipados" : "ios"
        let client = try makeClient(deviceName: deviceName, platform: platform)
        let vault = UnpairedRecordingsVault(directory: try UnpairedRecordingsVault.defaultDirectory())
        return RustStore(client: client, deviceName: deviceName, platform: platform, unpaired: vault)
    }

    private static func makeClient(deviceName: String, platform: String) throws -> SyncClient {
        let key = try DeviceIdentity.privateKey { generateStaticKey().privateKey }
        let config = ClientConfig(
            dbPath: try CompanionStorage.databaseURL().path,
            deviceId: try DeviceIdentity.deviceID(),
            deviceName: deviceName,
            platform: platform,
            staticPrivateKey: key)
        return try SyncClient(config: config)
    }

    private func currentClient() throws -> SyncClient {
        try clientSlot.acquire()
    }

    private func run<T: Sendable>(on queue: DispatchQueue, _ work: @escaping @Sendable (SyncClient) throws -> T) async throws -> T {
        let client: SyncClient
        do {
            client = try currentClient()
        } catch {
            throw Self.storeError(error)
        }
        return try await withCheckedThrowingContinuation { continuation in
            queue.async {
                do {
                    continuation.resume(returning: try work(client))
                } catch {
                    if case SyncError.Revoked = error {
                        self.clientSlot.reset(ifSameAs: client)
                    }
                    continuation.resume(throwing: Self.storeError(error))
                }
            }
        }
    }

    private func read<T: Sendable>(_ work: @escaping @Sendable (SyncClient) throws -> T) async throws -> T {
        try await run(on: local, work)
    }

    static func storeError(_ error: Error) -> Error {
        guard let error = error as? SyncError else { return error }
        switch error {
        case .Unreachable: return CompanionStoreError.unreachable
        case .Interrupted: return CompanionStoreError.interrupted
        case .NotPaired: return CompanionStoreError.notPaired
        case .PairingRejected: return CompanionStoreError.pairingRejected
        case .PairingExpired: return CompanionStoreError.pairingExpired
        case .Revoked: return CompanionStoreError.revoked
        case .Io(let message), .Protocol(let message), .Crypto(let message), .Storage(let message),
             .InvalidInput(let message):
            return CompanionStoreError.failed(message)
        }
    }

    private static func decode<T: Decodable>(_ type: T.Type, _ json: String?) -> T? {
        guard let json else { return nil }
        do {
            return try CompanionJSON.decode(type, from: json)
        } catch {
            logger.error("Failed to decode \(String(describing: type), privacy: .public): \(Self.decodeErrorSummary(error), privacy: .public)")
            return nil
        }
    }

    private static func decodeErrorSummary(_ error: Error) -> String {
        guard let decodingError = error as? DecodingError else {
            return String(describing: Swift.type(of: error))
        }
        func path(_ keys: [CodingKey]) -> String {
            keys.isEmpty ? "<root>" : keys.map(\.stringValue).joined(separator: ".")
        }
        switch decodingError {
        case .keyNotFound(let key, let context):
            return "keyNotFound(\(path(context.codingPath + [key])))"
        case .typeMismatch(let expected, let context):
            return "typeMismatch(\(expected) at \(path(context.codingPath)))"
        case .valueNotFound(let expected, let context):
            return "valueNotFound(\(expected) at \(path(context.codingPath)))"
        case .dataCorrupted(let context):
            return "dataCorrupted(at \(path(context.codingPath)))"
        @unknown default:
            return "decodingError"
        }
    }

    private static func decodeAll<T: Decodable>(_ type: T.Type, _ items: [String]) -> [T] {
        items.compactMap { decode(type, $0) }
    }

    private static func limit(_ value: Int) -> UInt32 {
        value >= Int(UInt32.max) ? 0 : UInt32(max(0, value))
    }

    func manifest() async throws -> Manifest? {
        try await read { Self.decode(Manifest.self, try $0.manifest()) }
    }

    func meetings(fromDay: String?, toDay: String?, limit: Int) async throws -> [Meeting] {
        try await read { Self.decodeAll(Meeting.self, try $0.meetings(fromDay: fromDay, toDay: toDay, limit: Self.limit(limit))) }
    }

    func newestMeetings(limit: Int) async throws -> MeetingsPage {
        try await read { MeetingsPage(rows: try $0.meetings(fromDay: nil, toDay: nil, limit: Self.limit(limit + 1)), limit: limit) }
    }

    func meeting(id: String) async throws -> Meeting? {
        try await read { Self.decode(Meeting.self, try $0.meeting(id: id)) }
    }

    func transcript(meetingID: String) async throws -> Transcript? {
        try await read { Self.decode(Transcript.self, try $0.transcript(meetingId: meetingID)) }
    }

    func days(limit: Int) async throws -> [String] {
        try await read { try $0.days(limit: Self.limit(limit)) }
    }

    func day(_ date: String) async throws -> DayRecord? {
        try await read { Self.decode(DayRecord.self, try $0.day(date: date)) }
    }

    func actions(_ filter: LokalBotCompanionKit.ActionFilter) async throws -> [ActionRow] {
        let ffiFilter = LokalBotSync.ActionFilter(
            mineOnly: filter.mineOnly, status: filter.status?.rawValue,
            ownerUnclearOnly: filter.ownerUnclearOnly, dueBefore: filter.dueBefore)
        return try await read { Self.decodeAll(ActionRow.self, try $0.actions(filter: ffiFilter)) }
    }

    func people() async throws -> [Person] {
        try await read { Self.decodeAll(Person.self, try $0.people()) }
    }

    func person(id: String) async throws -> Person? {
        try await read { Self.decode(Person.self, try $0.person(id: id)) }
    }

    func projects() async throws -> [Project] {
        try await read { Self.decodeAll(Project.self, try $0.projects()) }
    }

    func project(id: String) async throws -> Project? {
        try await read { Self.decode(Project.self, try $0.project(id: id)) }
    }

    func search(_ query: String, limit: Int) async throws -> [LokalBotCompanionKit.SearchHit] {
        try await read { client in
            try client.search(query: query, limit: Self.limit(limit)).map {
                LokalBotCompanionKit.SearchHit(kind: $0.kind, key: $0.key, meetingId: $0.meetingId, title: $0.title,
                                               snippet: $0.snippet, at: $0.at, date: $0.date)
            }
        }
    }

    func renameMeeting(meetingID: String, title: String) async throws {
        try await read { try $0.renameMeeting(meetingId: meetingID, title: title) }
    }

    func setActionStatus(meetingID: String, actionID: String, status: ActionStatus) async throws {
        try await read { try $0.setActionStatus(meetingId: meetingID, actionId: actionID, status: status.rawValue) }
    }

    func ask(_ request: AskRequest, extraAddresses: [String],
             onDelta: @escaping @Sendable (String) -> Void) async throws -> AskResult {
        let json = try CompanionJSON.encodeString(request)
        let listener = DeltaListener(onDelta)
        let result = try await runCancellable(on: asking) {
            try $0.askCancellable(requestJson: json, extraAddresses: extraAddresses, listener: listener, cancel: $1)
        }
        return try CompanionJSON.decode(AskResult.self, from: result)
    }

    func queueQuestion(_ request: AskRequest) async throws {
        let json = try CompanionJSON.encodeString(request)
        try await read { try $0.queueQuestion(requestJson: json) }
    }

    func queuedQuestions() async throws -> [AskRequest] {
        try await read { Self.decodeAll(AskRequest.self, try $0.queuedQuestions()) }
    }

    func askHistory(limit: Int) async throws -> [AskExchange] {
        try await read { Self.decodeAll(AskExchange.self, try $0.askHistory(limit: Self.limit(limit))) }
    }

    func askExchanges(requestIDs: [String]) async throws -> [AskExchange] {
        try await read { Self.decodeAll(AskExchange.self, try $0.askExchanges(requestIds: requestIDs)) }
    }

    private static func converted(_ info: RecordingInfo) -> RecordingItem {
        RecordingItem(id: info.id, title: info.title, state: RecordingItem.State(rawValue: info.state) ?? .waiting,
                      startedAt: CompanionJSON.parseInstant(info.startedAt) ?? Date(),
                      durationSeconds: info.durationSeconds, byteCount: Int64(info.byteCount),
                      sentBytes: Int64(info.sentBytes), message: info.message, filePath: info.filePath)
    }

    func beginRecording(title: String?) async throws -> RecordingItem {
        let isPaired = (try? await read { try $0.pairedMac() != nil }) ?? false
        if isPaired {
            return try await read { Self.converted(try $0.beginRecording(title: title)) }
        }
        return try await unpaired.begin(title: title)
    }

    func finishRecording(id: String, durationSeconds: Double) async throws -> RecordingItem {
        if await unpaired.contains(id) {
            return try await unpaired.finish(id: id, durationSeconds: durationSeconds)
        }
        return try await read { Self.converted(try $0.finishRecording(id: id, durationSeconds: durationSeconds)) }
    }

    func recoverRecordings() async throws {
        try await read { _ = try $0.recoverRecordings() }
        _ = try? await unpaired.recover()
        let isPaired = (try? await read { try $0.pairedMac() != nil }) ?? false
        if isPaired {
            await migrateUnpairedToClient()
        }
    }

    func discardRecording(id: String) async throws {
        if await unpaired.contains(id) {
            try await unpaired.discard(id: id)
            return
        }
        try await read { try $0.discardRecording(id: id) }
    }

    func setRecordingTitle(id: String, title: String) async throws {
        if await unpaired.contains(id) {
            try await unpaired.setTitle(id: id, title: title)
            return
        }
        try await read { try $0.setRecordingTitle(id: id, title: title) }
    }

    func retryRecording(id: String) async throws {
        if await unpaired.contains(id) {
            return
        }
        try await read { try $0.retryRecording(id: id) }
    }

    func recordings() async throws -> [RecordingItem] {
        let synced = try await read { try $0.recordings().map(Self.converted) }
        let localOnly = await unpaired.recordings()
        return (synced + localOnly).sorted { $0.startedAt > $1.startedAt }
    }

    func uploadRecordings(extraAddresses: [String],
                          onProgress: @escaping @Sendable (String, Int64, Int64) -> Void) async throws -> LokalBotCompanionKit.UploadReport {
        await migrateUnpairedToClient()
        let listener = ProgressListener(onProgress)
        return try await runCancellable(on: uploads) { client, token in
            let report = try client.uploadRecordingsCancellable(
                extraAddresses: extraAddresses,
                listener: listener,
                cancel: token)
            return LokalBotCompanionKit.UploadReport(uploaded: Int(report.uploaded), waiting: Int(report.waiting),
                                                     failed: Int(report.failed))
        }
    }

    func pair(payload: String) async throws -> LokalBotCompanionKit.PairedMac {
        let mac = try await run(on: network) { Self.converted(try $0.pair(payload: payload)) }
        await migrateUnpairedToClient()
        return mac
    }

    func pairedMac() async throws -> LokalBotCompanionKit.PairedMac? {
        try await read { try $0.pairedMac().map(Self.converted) }
    }

    func sync(extraAddresses: [String]) async throws -> LokalBotCompanionKit.SyncReport {
        try await runCancellable(on: network) { client, token in
            let report = try client.syncCancellable(extraAddresses: extraAddresses, cancel: token)
            return LokalBotCompanionKit.SyncReport(
                received: Int(report.received), deleted: Int(report.deleted), opsApplied: Int(report.opsApplied),
                cursor: report.cursor, address: report.address.isEmpty ? nil : report.address,
                finishedAt: CompanionJSON.parseInstant(report.finishedAt) ?? Date())
        }
    }

    func unpair() async throws {
        let wasPaired = (try? await read { try $0.pairedMac() != nil }) ?? false
        try await run(on: network) { try $0.unpair() }
        if wasPaired {
            try? await unpaired.removeAll()
            clientSlot.reset()
        }
    }

    private func migrateUnpairedToClient() async {
        await migrationGate.withLock {
            await self.migrateUnpairedLocked()
        }
    }

    private func migrateUnpairedLocked() async {
        let canMigrate = (try? await read { try $0.pairedMac() != nil && !$0.isSample() }) ?? false
        guard canMigrate else { return }
        let pending = await unpaired.waitingForMigration()
        guard !pending.isEmpty else { return }
        for item in pending {
            let fileSize = (try? FileManager.default.attributesOfItem(atPath: item.filePath)[.size] as? NSNumber)?.int64Value ?? 0
            guard FileManager.default.fileExists(atPath: item.filePath), fileSize > 0 else {
                try? await unpaired.discard(id: item.id)
                continue
            }
            do {
                try await read { client in
                    let queued = try client.beginRecordingAt(
                        title: item.title.isEmpty ? nil : item.title,
                        startedAt: CompanionJSON.formatInstant(item.startedAt))
                    do {
                        let destination = URL(fileURLWithPath: queued.filePath)
                        try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
                        if FileManager.default.fileExists(atPath: destination.path) {
                            try FileManager.default.removeItem(at: destination)
                        }
                        try FileManager.default.copyItem(atPath: item.filePath, toPath: destination.path)
                        _ = try client.finishRecording(id: queued.id, durationSeconds: item.durationSeconds ?? 0)
                    } catch {
                        try? client.discardRecording(id: queued.id)
                        throw error
                    }
                }
                try? await unpaired.discard(id: item.id)
            } catch {
                Self.logger.error("Failed to migrate unpaired recording: \(String(describing: Swift.type(of: error)), privacy: .public)")
                break
            }
        }
    }

    func status() async throws -> LokalBotCompanionKit.SyncStatus {
        try await read { client in
            let status = try client.status()
            return LokalBotCompanionKit.SyncStatus(
                paired: status.paired, lastSyncAt: status.lastSyncAt.flatMap(CompanionJSON.parseInstant),
                lastAddress: status.lastAddress, cursor: status.cursor, pendingOps: Int(status.pendingOps),
                macName: status.macName)
        }
    }

    private static func converted(_ mac: LokalBotSync.PairedMac) -> LokalBotCompanionKit.PairedMac {
        LokalBotCompanionKit.PairedMac(macName: mac.macName, macKeyB64: mac.macKeyB64, addresses: mac.addresses,
                                       port: mac.port, pairedAt: CompanionJSON.parseInstant(mac.pairedAt) ?? Date())
    }

    func loadSampleLibrary() async throws {
        let json = try SampleLibrary.json()
        _ = try await read { try $0.importRecords(envelopesJson: json) }
    }

    func isSample() async -> Bool {
        (try? await read { try $0.isSample() }) ?? false
    }

    private func runCancellable<T: Sendable>(
        on queue: DispatchQueue,
        _ work: @escaping @Sendable (SyncClient, CancelToken) throws -> T
    ) async throws -> T {
        try Task.checkCancellation()
        let token = CancelToken()
        return try await withTaskCancellationHandler {
            try await run(on: queue) { client in
                if token.isCancelled() {
                    throw CancellationError()
                }
                do {
                    return try work(client, token)
                } catch {
                    if token.isCancelled() {
                        throw CancellationError()
                    }
                    throw error
                }
            }
        } onCancel: {
            token.cancel()
        }
    }
}

private final class ProgressListener: UploadListener, @unchecked Sendable {
    private let handler: @Sendable (String, Int64, Int64) -> Void

    init(_ handler: @escaping @Sendable (String, Int64, Int64) -> Void) {
        self.handler = handler
    }

    func onProgress(recordingId: String, sentBytes: UInt64, totalBytes: UInt64) {
        handler(recordingId, Int64(sentBytes), Int64(totalBytes))
    }
}

private final class DeltaListener: AskListener, @unchecked Sendable {
    private let handler: @Sendable (String) -> Void

    init(_ handler: @escaping @Sendable (String) -> Void) {
        self.handler = handler
    }

    func onDelta(text: String) {
        handler(text)
    }
}

private actor AsyncSerialGate {
    private var locked = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func withLock<T: Sendable>(_ operation: @Sendable () async -> T) async -> T {
        if locked {
            await withCheckedContinuation { continuation in
                waiters.append(continuation)
            }
        } else {
            locked = true
        }
        defer {
            if waiters.isEmpty {
                locked = false
            } else {
                waiters.removeFirst().resume()
            }
        }
        return await operation()
    }
}
