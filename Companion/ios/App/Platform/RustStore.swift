import Foundation
import LokalBotCompanionKit
@preconcurrency import LokalBotSync
import UIKit

final class RustStore: CompanionStore, @unchecked Sendable {
    let deviceName: String
    private let platform: String
    private let clientLock = NSLock()
    private var client: SyncClient
    private let unpaired: UnpairedRecordingsVault
    private let local = DispatchQueue(label: "me.dotenv.LokalBot.companion.store", qos: .userInitiated)
    private let network = DispatchQueue(label: "me.dotenv.LokalBot.companion.network", qos: .utility)
    private let uploads = DispatchQueue(label: "me.dotenv.LokalBot.companion.uploads", qos: .utility)
    private let asking = DispatchQueue(label: "me.dotenv.LokalBot.companion.ask", qos: .userInitiated, attributes: .concurrent)
    private let overlayLock = NSLock()
    private var optimisticReviewOps: [(type: String, dedupKey: String, json: String)] = []

    init(client: SyncClient, deviceName: String, platform: String = "ios", unpaired: UnpairedRecordingsVault) {
        self.client = client
        self.deviceName = deviceName
        self.platform = platform
        self.unpaired = unpaired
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

    private func currentClient() -> SyncClient {
        clientLock.withLock { client }
    }

    private func run<T: Sendable>(on queue: DispatchQueue, _ work: @escaping @Sendable (SyncClient) throws -> T) async throws -> T {
        let client = currentClient()
        return try await withCheckedThrowingContinuation { continuation in
            queue.async {
                do {
                    continuation.resume(returning: try work(client))
                } catch {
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
        return try? CompanionJSON.decode(type, from: json)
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

    func reviewDocuments() async throws -> [ReviewDocument] {
        let (docs, failures) = try await read {
            (
                Self.decodeAll(ReviewDocument.self, try $0.reviewDocuments()),
                try $0.failedReviewOps().map(Self.convertedFailure)
            )
        }
        return docs.map { applyPendingAndFailedOps(to: $0, failures: failures) }
    }

    func reviewDocument(id: String) async throws -> ReviewDocument? {
        let (doc, failures) = try await read {
            (
                Self.decode(ReviewDocument.self, try $0.reviewDocument(id: id)),
                try $0.failedReviewOps().map(Self.convertedFailure)
            )
        }
        return doc.map { applyPendingAndFailedOps(to: $0, failures: failures) }
    }

    func reviewFollowUps() async throws -> [ReviewFollowUp] {
        let items = try await read { Self.decodeAll(ReviewFollowUp.self, try $0.reviewFollowUps()) }
        return items.map { applyOptimisticOps(to: $0) }
    }

    func reviewFollowUp(id: String) async throws -> ReviewFollowUp? {
        let item = try await read { Self.decode(ReviewFollowUp.self, try $0.reviewFollowUp(id: id)) }
        return item.map { applyOptimisticOps(to: $0) }
    }

    func failedReviewOps() async throws -> [LokalBotCompanionKit.ReviewOpFailure] {
        try await read { try $0.failedReviewOps().map(Self.convertedFailure) }
    }

    func retryFailedReviewOp(opID: String) async throws {
        let outcome: (failure: LokalBotCompanionKit.ReviewOpFailure, requeued: Bool)? = try await read { client in
            let failure = try client.failedReviewOps().first { $0.opId == opID }.map(Self.convertedFailure)
            let pendingBefore = try client.status().pendingOps
            try client.retryFailedReviewOp(opId: opID)
            let pendingAfter = try client.status().pendingOps
            guard let failure else { return nil }
            return (failure, pendingAfter > pendingBefore)
        }
        if let outcome {
            overlayLock.withLock {
                if outcome.failure.opType == ReviewUpdateFollowUpOp.typeName {
                    optimisticReviewOps.insert(
                        (outcome.failure.opType, outcome.failure.dedupKey, outcome.failure.bodyJson),
                        at: 0)
                } else if outcome.requeued {
                    let hasNewerQueued = optimisticReviewOps.contains { $0.dedupKey == outcome.failure.dedupKey }
                    if !hasNewerQueued {
                        optimisticReviewOps.append(
                            (outcome.failure.opType, outcome.failure.dedupKey, outcome.failure.bodyJson))
                    }
                }
            }
        }
    }

    func discardFailedReviewOp(opID: String) async throws {
        try await read { try $0.discardFailedReviewOp(opId: opID) }
    }

    private static func convertedFailure(_ raw: LokalBotSync.ReviewOpFailure) -> LokalBotCompanionKit.ReviewOpFailure {
        LokalBotCompanionKit.ReviewOpFailure(
            opId: raw.opId,
            opType: raw.opType,
            dedupKey: raw.dedupKey,
            bodyJson: raw.bodyJson,
            result: raw.result,
            message: raw.message,
            failedAt: raw.failedAt)
    }

    func search(_ query: String, limit: Int) async throws -> [LokalBotCompanionKit.SearchHit] {
        try await read { client in
            try client.search(query: query, limit: Self.limit(limit)).map {
                LokalBotCompanionKit.SearchHit(kind: $0.kind, key: $0.key, meetingId: $0.meetingId, title: $0.title,
                                               snippet: $0.snippet, at: $0.at, date: $0.date)
            }
        }
    }

    func setActionStatus(meetingID: String, actionID: String, status: ActionStatus) async throws {
        try await read { try $0.setActionStatus(meetingId: meetingID, actionId: actionID, status: status.rawValue) }
    }

    func submitReviewOp(type: String, dedupKey: String, json: String) async throws {
        try await read { try $0.submitReviewOp(opType: type, dedupKey: dedupKey, opJson: json) }
        overlayLock.withLock {
            optimisticReviewOps.append((type, dedupKey, json))
        }
    }

    private func applyPendingAndFailedOps(
        to doc: ReviewDocument,
        failures: [LokalBotCompanionKit.ReviewOpFailure]
    ) -> ReviewDocument {
        var doc = doc
        for failure in failures.reversed() {
            if let op = failure.failedUpsertOp,
               op.documentId == doc.id,
               doc.revisions.contains(where: { $0.revisionHash == op.revisionHash }) {
                var ann = op.annotation
                ann.revisionHash = op.revisionHash
                if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                    doc.annotations[idx] = ann
                } else {
                    doc.annotations.append(ann)
                }
            }
        }
        return applyOptimisticOps(to: doc)
    }

    private func applyOptimisticOps(to doc: ReviewDocument) -> ReviewDocument {
        let ops = overlayLock.withLock { optimisticReviewOps }
        guard !ops.isEmpty else { return doc }
        var doc = doc
        for entry in ops {
            switch entry.type {
            case ReviewUpsertAnnotationOp.typeName:
                if let op = try? CompanionJSON.decode(ReviewUpsertAnnotationOp.self, from: entry.json),
                   op.documentId == doc.id,
                   doc.revisions.contains(where: { $0.revisionHash == op.revisionHash }) {
                    var ann = op.annotation
                    ann.revisionHash = op.revisionHash
                    if let idx = doc.annotations.firstIndex(where: { $0.id == ann.id }) {
                        doc.annotations[idx] = ann
                    } else {
                        doc.annotations.append(ann)
                    }
                }
            case ReviewDeleteAnnotationOp.typeName:
                if let op = try? CompanionJSON.decode(ReviewDeleteAnnotationOp.self, from: entry.json),
                   op.documentId == doc.id {
                    doc.annotations.removeAll { $0.id == op.annotationId }
                }
            case ReviewSetStatusOp.typeName:
                if let op = try? CompanionJSON.decode(ReviewSetStatusOp.self, from: entry.json),
                   op.documentId == doc.id {
                    doc.status = op.status
                }
            default:
                break
            }
        }
        return doc
    }

    private func applyOptimisticOps(to item: ReviewFollowUp) -> ReviewFollowUp {
        let ops = overlayLock.withLock { optimisticReviewOps }
        guard !ops.isEmpty else { return item }
        var item = item
        for entry in ops {
            switch entry.type {
            case ReviewUpdateFollowUpOp.typeName:
                if let op = try? CompanionJSON.decode(ReviewUpdateFollowUpOp.self, from: entry.json),
                   op.followUpId == item.id {
                    if let status = op.status { item.status = status }
                    if let note = op.note { item.note = note }
                }
            case ReviewQueueAgentHandoffOp.typeName:
                if let op = try? CompanionJSON.decode(ReviewQueueAgentHandoffOp.self, from: entry.json),
                   op.followUpId == item.id {
                    item.handedOffTo = op.agent
                    item.status = "handedOff"
                }
            default:
                break
            }
        }
        return item
    }

    func ask(_ request: AskRequest, extraAddresses: [String],
             onDelta: @escaping @Sendable (String) -> Void) async throws -> AskResult {
        let json = try CompanionJSON.encodeString(request)
        let listener = DeltaListener(onDelta)
        let result = try await run(on: asking) { try $0.ask(requestJson: json, extraAddresses: extraAddresses, listener: listener) }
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
        return try await run(on: uploads) { client in
            let report = try client.uploadRecordings(extraAddresses: extraAddresses, listener: listener)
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
        let report = try await run(on: network) { client in
            let report = try client.sync(extraAddresses: extraAddresses)
            return LokalBotCompanionKit.SyncReport(
                received: Int(report.received), deleted: Int(report.deleted), opsApplied: Int(report.opsApplied),
                cursor: report.cursor, address: report.address.isEmpty ? nil : report.address,
                finishedAt: CompanionJSON.parseInstant(report.finishedAt) ?? Date())
        }
        overlayLock.withLock {
            optimisticReviewOps.removeAll()
        }
        return report
    }

    func unpair() async throws {
        let wasPaired = (try? await read { try $0.pairedMac() != nil }) ?? false
        try await run(on: network) { try $0.unpair() }
        overlayLock.withLock {
            optimisticReviewOps.removeAll()
        }
        if wasPaired {
            try? await unpaired.removeAll()
            DeviceIdentity.reset()
            if let rotated = try? Self.makeClient(deviceName: deviceName, platform: platform) {
                clientLock.withLock { client = rotated }
            }
        }
    }

    private func migrateUnpairedToClient() async {
        let pending = await unpaired.waitingForMigration()
        guard !pending.isEmpty else { return }
        for item in pending {
            guard FileManager.default.fileExists(atPath: item.filePath) else {
                try? await unpaired.discard(id: item.id)
                continue
            }
            do {
                try await read { client in
                    let queued = try client.beginRecordingAt(
                        title: item.title.isEmpty ? nil : item.title,
                        startedAt: CompanionJSON.formatInstant(item.startedAt))
                    let destination = URL(fileURLWithPath: queued.filePath)
                    try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
                    if FileManager.default.fileExists(atPath: destination.path) {
                        try FileManager.default.removeItem(at: destination)
                    }
                    try FileManager.default.copyItem(atPath: item.filePath, toPath: destination.path)
                    _ = try client.finishRecording(id: queued.id, durationSeconds: item.durationSeconds ?? 0)
                }
                try? await unpaired.discard(id: item.id)
            } catch {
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
