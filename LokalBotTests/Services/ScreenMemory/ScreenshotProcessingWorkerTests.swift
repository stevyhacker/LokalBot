import AppKit
import CoreGraphics
import CryptoKit
import ImageIO
import XCTest
@testable import LokalBot

@MainActor
final class ScreenshotProcessingWorkerTests: XCTestCase {
    func testScreenTextRecognitionReadsChineseAndJapanese() throws {
        for line in ["周四上午十点团队会议", "金曜日までに予算報告書を送ってください"] {
            let image = try Self.renderedText(line)
            let recognized = ScreenshotImageProcessing.recognizeText(in: image)
            XCTAssertTrue(recognized.contains(String(line.prefix(4))), "recognized: \(recognized)")
        }
    }

    private static func renderedText(_ line: String) throws -> CGImage {
        let width = 1_400
        let height = 120
        let context = try XCTUnwrap(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(NSColor.white.cgColor)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 40),
            .foregroundColor: NSColor.black,
        ]
        NSAttributedString(string: line, attributes: attributes).draw(at: CGPoint(x: 20, y: 40))
        return try XCTUnwrap(context.makeImage())
    }

    func testCaptureConsentRejectsPauseRoundTripAndSettingsChanges() {
        var settings = AppSettings()
        settings.trackingEnabled = true
        settings.screenContextCaptureMode = .visualContext
        let consent = ScreenshotCaptureConsent(generation: 1, pauseRevision: 4, settings: settings)
        XCTAssertTrue(consent.permits(current: consent, paused: false, cancelled: false))
        XCTAssertFalse(consent.permits(current: consent, paused: true, cancelled: false))
        XCTAssertFalse(consent.permits(current: consent, paused: false, cancelled: true))
        XCTAssertFalse(consent.permits(current: .init(generation: 2, pauseRevision: 4, settings: settings),
                                       paused: false, cancelled: false))
        XCTAssertFalse(consent.permits(current: .init(generation: 1, pauseRevision: 6, settings: settings),
                                       paused: false, cancelled: false), "Resume does not revive a pre-pause capture")
        settings.excludedApps += ",Notes"
        XCTAssertFalse(consent.permits(current: .init(generation: 1, pauseRevision: 4, settings: settings),
                                       paused: false, cancelled: false))
    }

    func testStagedCaptureEncryptsWithoutWritingBeforeConsentCommit() async throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("uncommitted-\(UUID()).enc")
        let image = try XCTUnwrap(Self.onePixelImage())
        let plaintext = Data("fixture pixels".utf8)
        let key = SymmetricKey(size: .bits256)
        let worker = ScreenshotProcessingWorker(dependencies: .init(
            contentHash: { _ in Data(repeating: 1, count: 32) },
            heicData: { _ in plaintext }, recognizeText: { _ in "fixture text" },
            write: { _, _ in XCTFail("Staging must not persist before authorization is rechecked") }))
        let outcome = try await worker.process(.init(
            image: image, trigger: .manual, key: key, fileURL: file, stageOnly: true))
        guard case .stored(let staged) = outcome else { return XCTFail("Expected staged pixels") }
        let bytes = try XCTUnwrap(staged.sealedPixels)
        XCTAssertNotEqual(bytes, plaintext)
        XCTAssertEqual(try AES.GCM.open(AES.GCM.SealedBox(combined: bytes), using: key), plaintext)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    func testRetentionScheduleSurvivesRelaunch() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("retention-\(UUID())")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let marker = root.appendingPathComponent(ScreenshotRetentionSchedule.markerFileName)
        let start = Date(timeIntervalSince1970: 1_700_000_000)

        var first = ScreenshotRetentionSchedule.load(markerURL: marker)
        XCTAssertTrue(first.shouldPrune(at: start), "a library with no recorded pass prunes")

        var relaunched = ScreenshotRetentionSchedule.load(markerURL: marker)
        XCTAssertEqual(relaunched.lastPrune, start)
        XCTAssertFalse(relaunched.shouldPrune(at: start.addingTimeInterval(3_600)))
        XCTAssertTrue(relaunched.shouldPrune(at: start.addingTimeInterval(3_600), force: true))

        var nextDay = ScreenshotRetentionSchedule.load(markerURL: marker)
        XCTAssertFalse(nextDay.shouldPrune(at: start.addingTimeInterval(86_399)))
        XCTAssertTrue(nextDay.shouldPrune(at: start.addingTimeInterval(3_600 + 86_400)))
    }

    func testFailedRetentionPassIsRetriedWithinTheHour() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("retention-\(UUID())")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let marker = root.appendingPathComponent(ScreenshotRetentionSchedule.markerFileName)
        let start = Date(timeIntervalSince1970: 1_700_000_000)
        let hour = ScreenshotRetentionSchedule.retryInterval

        var schedule = ScreenshotRetentionSchedule.load(markerURL: marker)
        XCTAssertTrue(schedule.shouldPrune(at: start))
        schedule.passFailed(at: start)
        XCTAssertFalse(schedule.shouldPrune(at: start.addingTimeInterval(hour - 1)),
                       "the hourly check, not every trigger, retries")
        var relaunched = ScreenshotRetentionSchedule.load(markerURL: marker)
        XCTAssertFalse(relaunched.shouldPrune(at: start.addingTimeInterval(hour - 1)))
        XCTAssertTrue(relaunched.shouldPrune(at: start.addingTimeInterval(hour)), "a relaunch retries too")
        XCTAssertTrue(schedule.shouldPrune(at: start.addingTimeInterval(hour)))

        var checked = ScreenshotRetentionSchedule()
        XCTAssertTrue(checked.shouldPrune(at: start))
        checked.passFailed(at: start)
        XCTAssertTrue(checked.shouldPrune(
            at: start.addingTimeInterval(ScreenshotRetentionSchedule.checkInterval - 1)))

        schedule.passSucceeded()
        XCTAssertFalse(schedule.shouldPrune(at: start.addingTimeInterval(2 * hour)))
        XCTAssertFalse(schedule.shouldPrune(at: start.addingTimeInterval(hour + 86_399)))

        var stuck = ScreenshotRetentionSchedule()
        var now = start
        for _ in 0..<ScreenshotRetentionSchedule.maximumRetries {
            XCTAssertTrue(stuck.shouldPrune(at: now))
            stuck.passFailed(at: now)
            now = now.addingTimeInterval(hour)
        }
        XCTAssertTrue(stuck.shouldPrune(at: now))
        stuck.passFailed(at: now)
        XCTAssertFalse(stuck.shouldPrune(at: now.addingTimeInterval(hour)))
        XCTAssertFalse(stuck.shouldPrune(at: now.addingTimeInterval(86_399)))
        XCTAssertTrue(stuck.shouldPrune(at: now.addingTimeInterval(86_400)))
    }

    func testRetentionScheduleRunsDailyAndRespondsToPrivacyChanges() {
        var schedule = ScreenshotRetentionSchedule()
        let start = Date(timeIntervalSince1970: 1_700_000_000)

        XCTAssertTrue(schedule.shouldPrune(at: start))
        XCTAssertFalse(schedule.shouldPrune(at: start.addingTimeInterval(86_399)))
        XCTAssertTrue(schedule.shouldPrune(at: start.addingTimeInterval(86_400)))

        XCTAssertTrue(schedule.shouldPrune(
            at: start.addingTimeInterval(86_460),
            force: true
        ))
        XCTAssertTrue(schedule.shouldPrune(at: start))

        XCTAssertTrue(ScreenshotRetentionSchedule.requiresImmediatePrune(
            previousDays: 14,
            currentDays: 7
        ))
        XCTAssertFalse(ScreenshotRetentionSchedule.requiresImmediatePrune(
            previousDays: 7,
            currentDays: 7
        ))
        XCTAssertFalse(ScreenshotRetentionSchedule.requiresImmediatePrune(
            previousDays: 7,
            currentDays: 14
        ))
    }

    func testRetentionMaintenanceUsesInjectedClockAndPreservesSavedMoments() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScreenshotRetentionTests-\(UUID().uuidString)",
                                    isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let storage = StorageManager(rootURL: root)
        let store = ActivityStore(databaseURL: root.appendingPathComponent("activity.sqlite"))
        let sampler = ActivitySampler(store: store, notificationCenter: NotificationCenter())
        var clock = Date(timeIntervalSince1970: 2_000_000_000)
        var configuration = AppSettings()
        configuration.retentionDays = 1
        configuration.keepOCRTextForever = false
        let service = ScreenshotService(
            store: store,
            storage: storage,
            sampler: sampler,
            now: { clock },
            settings: { configuration }
        )

        let expired = clock.addingTimeInterval(-2 * 86_400)
        let ordinaryURL = root.appendingPathComponent("ordinary.heic.enc")
        let savedURL = root.appendingPathComponent("saved.heic.enc")
        try Data("ordinary pixels".utf8).write(to: ordinaryURL)
        try Data("saved pixels".utf8).write(to: savedURL)
        let ordinaryID = try store.insertScreenshot(
            ts: expired,
            path: ordinaryURL.path,
            app: "Notes",
            ocr: "ordinary private text"
        )
        let savedID = try store.insertScreenshot(
            ts: expired,
            path: savedURL.path,
            app: "Notes",
            ocr: "saved private text"
        )
        try store.saveMoment(snapshotID: savedID, note: "Keep this")

        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())
        XCTAssertFalse(FileManager.default.fileExists(atPath: ordinaryURL.path))
        XCTAssertNil(store.ocrText(snapshotID: ordinaryID))
        XCTAssertTrue(FileManager.default.fileExists(atPath: savedURL.path))
        XCTAssertEqual(store.ocrText(snapshotID: savedID), "saved private text")

        let delayedURL = root.appendingPathComponent("delayed.heic.enc")
        try Data("delayed pixels".utf8).write(to: delayedURL)
        let delayedID = try store.insertScreenshot(
            ts: expired,
            path: delayedURL.path,
            app: "Mail",
            ocr: "delete on next daily pass"
        )

        clock.addTimeInterval(86_399)
        XCTAssertFalse(service.runRetentionMaintenanceIfNeeded())
        XCTAssertTrue(FileManager.default.fileExists(atPath: delayedURL.path))
        XCTAssertEqual(store.ocrText(snapshotID: delayedID), "delete on next daily pass")

        clock.addTimeInterval(1)
        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())
        XCTAssertFalse(FileManager.default.fileExists(atPath: delayedURL.path))
        XCTAssertNil(store.ocrText(snapshotID: delayedID))
        XCTAssertTrue(FileManager.default.fileExists(atPath: savedURL.path))
        XCTAssertEqual(store.ocrText(snapshotID: savedID), "saved private text")
    }

    func testAutomaticRetentionRevokesExactEvidenceBeforeDeletingAndFailsClosed() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("RetentionRevocationTests-\(UUID())", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let store = ActivityStore(databaseURL: root.appendingPathComponent("activity.sqlite"))
        let sampler = ActivitySampler(store: store, notificationCenter: NotificationCenter())
        let now = Date(timeIntervalSince1970: 2_000_000_000)
        let expired = now.addingTimeInterval(-2 * 86_400)
        var settings = AppSettings()
        settings.retentionDays = 1
        settings.keepOCRTextForever = false
        let service = ScreenshotService(store: store, storage: storage, sampler: sampler,
                                        now: { now }, settings: { settings })
        let pixels = root.appendingPathComponent("expired.heic.enc")
        try Data("fixture pixels".utf8).write(to: pixels)
        let expiredID = try store.insertScreenshot(
            ts: expired, path: pixels.path, app: "Notes", ocr: "expired evidence")
        let savedID = try store.insertScreenshot(
            ts: expired.addingTimeInterval(-86_400), path: "", app: "Notes", ocr: "saved evidence")
        try store.saveMoment(snapshotID: savedID)
        var callbacks = 0
        service.mutateEvidence = { dates, _ in
            callbacks += 1
            XCTAssertEqual(dates, [expired])
            throw CocoaError(.fileWriteNoPermission)
        }

        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())
        XCTAssertEqual(callbacks, 1)
        XCTAssertNotNil(service.lastRetentionError)
        XCTAssertTrue(FileManager.default.fileExists(atPath: pixels.path))
        XCTAssertEqual(store.ocrText(snapshotID: expiredID), "expired evidence")

        var lateID: Int64 = 0
        service.mutateEvidence = { dates, mutation in
            callbacks += 1
            XCTAssertEqual(dates, [expired])
            XCTAssertTrue(FileManager.default.fileExists(atPath: pixels.path))
            XCTAssertEqual(store.ocrText(snapshotID: expiredID), "expired evidence")
            lateID = try store.insertScreenshot(
                ts: expired.addingTimeInterval(-3 * 86_400), path: "",
                app: "Notes", ocr: "later discovered evidence")
            try mutation()
        }
        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded(force: true))
        XCTAssertEqual(callbacks, 2)
        XCTAssertNil(service.lastRetentionError)
        XCTAssertFalse(FileManager.default.fileExists(atPath: pixels.path))
        XCTAssertNil(store.ocrText(snapshotID: expiredID))
        XCTAssertEqual(store.ocrText(snapshotID: savedID), "saved evidence")
        XCTAssertEqual(store.ocrText(snapshotID: lateID), "later discovered evidence")
    }

    func testDailyRetentionRemovesHandOffPackagesOlderThanTheirLimit() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("HandoffRetentionTests-\(UUID())", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let store = ActivityStore(databaseURL: root.appendingPathComponent("activity.sqlite"))
        let sampler = ActivitySampler(store: store, notificationCenter: NotificationCenter())
        let now = Date(timeIntervalSince1970: 2_000_000_000)
        let service = ScreenshotService(store: store, storage: storage, sampler: sampler,
                                        now: { now }, settings: { AppSettings() })
        let handoffs = WindowHandoffPackage.root(library: root)
        func package(_ name: String, age: TimeInterval) throws -> URL {
            let folder = handoffs.appendingPathComponent(name, isDirectory: true)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            let created = ISO8601DateFormatter().string(from: now.addingTimeInterval(-age))
            try JSONSerialization.data(withJSONObject: ["createdAt": created])
                .write(to: folder.appendingPathComponent("handoff.json"))
            return folder
        }
        let expired = try package("expired", age: WindowHandoffPackage.retention + 86_400)
        let recent = try package("recent", age: 86_400)

        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())

        XCTAssertFalse(FileManager.default.fileExists(atPath: expired.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: recent.path))
    }

    func testAutomaticRetentionDoesNotDeleteWhenEvidenceScopeCannotBeRead() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("RetentionScopeFailureTests-\(UUID())", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let databaseURL = root.appendingPathComponent("activity.sqlite")
        let store = ActivityStore(databaseURL: databaseURL)
        let sampler = ActivitySampler(store: store, notificationCenter: NotificationCenter())
        let now = Date(timeIntervalSince1970: 2_000_000_000)
        let pixels = root.appendingPathComponent("expired.heic.enc")
        try Data("fixture pixels".utf8).write(to: pixels)
        let id = try store.insertScreenshot(
            ts: now.addingTimeInterval(-30 * 86_400), path: pixels.path,
            app: "Notes", ocr: "must remain")
        let database = try XCTUnwrap(SQLiteDatabase(url: databaseURL))
        try database.execute("DROP TABLE ocr_metadata")
        let service = ScreenshotService(store: store, storage: storage, sampler: sampler,
                                        now: { now }, settings: { AppSettings() })
        service.mutateEvidence = { _, _ in XCTFail("A failed scope read must stop before revocation") }

        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())
        XCTAssertNotNil(service.lastRetentionError)
        XCTAssertTrue(FileManager.default.fileExists(atPath: pixels.path))
        try OCRMetadataIndex.migrate(database)
        XCTAssertEqual(store.ocrText(snapshotID: id), "must remain")
    }

    func testAutomaticRetentionRevokesAndExpiresOrphanTextUnlessKeptForever() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("OrphanRetentionTests-\(UUID())", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let databaseURL = root.appendingPathComponent("activity.sqlite")
        let store = ActivityStore(databaseURL: databaseURL)
        let database = try XCTUnwrap(SQLiteDatabase(url: databaseURL))
        let sampler = ActivitySampler(store: store, notificationCenter: NotificationCenter())
        let now = Date(timeIntervalSince1970: 2_000_000_000)
        let old = now.addingTimeInterval(-2 * 86_400)
        let vectorDay = old.addingTimeInterval(-86_400)
        for (rowID, snapshotID, date) in [(501, 0, old), (502, 9_001, old), (503, 9_002, now)] {
            try database.runChecked("""
                INSERT INTO ocr_fts (rowid, text, window_title, ts, app, text_source, snapshot_id)
                VALUES (?1, 'orphan fixture', '', ?2, 'Notes', 'ocr', ?3)
                """, bind: [rowID, date.timeIntervalSince1970, snapshotID])
            try database.runChecked("INSERT INTO ocr_metadata (rowid, snapshot_id, ts) VALUES (?1, ?2, ?3)",
                                    bind: [rowID, snapshotID, date.timeIntervalSince1970])
        }
        try database.runChecked("""
            INSERT INTO ocr_fts (rowid, text, window_title, ts, app, text_source, snapshot_id)
            VALUES (505, 'legacy missing identity', '', ?1, 'Notes', 'ocr', NULL)
            """, bind: [old.timeIntervalSince1970])
        try database.runChecked("INSERT INTO ocr_metadata (rowid, snapshot_id, ts) VALUES (505, 0, ?1)",
                                bind: [old.timeIntervalSince1970])
        try database.execute("""
            CREATE TABLE screen_embeddings (
                snapshot_id INTEGER PRIMARY KEY, ts REAL NOT NULL,
                app TEXT NOT NULL, text TEXT NOT NULL, vec BLOB NOT NULL,
                model_id TEXT NOT NULL DEFAULT '');
            """)
        for (snapshotID, date) in [(9_001, old), (9_002, now), (9_003, vectorDay)] {
            try database.runChecked("""
                INSERT INTO screen_embeddings (snapshot_id, ts, app, text, vec)
                VALUES (?1, ?2, 'Notes', 'orphan vector', ?3)
                """, bind: [snapshotID, date.timeIntervalSince1970, Data([0])])
        }
        var settings = AppSettings()
        settings.retentionDays = 1
        settings.keepOCRTextForever = true
        let service = ScreenshotService(store: store, storage: storage, sampler: sampler,
                                        now: { now }, settings: { settings })
        service.mutateEvidence = { _, _ in XCTFail("Keeping text forever must preserve orphan evidence too") }
        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded())
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid = 501"))
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM screen_embeddings WHERE snapshot_id = 9003"))

        settings.keepOCRTextForever = false
        service.mutateEvidence = { dates, _ in
            XCTAssertEqual(dates, [vectorDay, old])
            throw CocoaError(.fileWriteNoPermission)
        }
        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded(force: true))
        XCTAssertNotNil(service.lastRetentionError)
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid = 501"))
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM screen_embeddings WHERE snapshot_id = 9003"))

        var revoked = false
        service.mutateEvidence = { dates, mutation in
            XCTAssertEqual(dates, [vectorDay, old])
            XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid = 501"))
            XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM screen_embeddings WHERE snapshot_id = 9003"))
            try database.runChecked("""
                INSERT INTO ocr_fts (rowid, text, window_title, ts, app, text_source, snapshot_id)
                VALUES (504, 'late orphan', '', ?1, 'Notes', 'ocr', 0)
                """, bind: [old.addingTimeInterval(-2 * 86_400).timeIntervalSince1970])
            revoked = true
            try mutation()
        }
        XCTAssertTrue(service.runRetentionMaintenanceIfNeeded(force: true))
        XCTAssertTrue(revoked)
        XCTAssertNil(service.lastRetentionError)
        XCTAssertFalse(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid IN (501, 502, 505)"))
        XCTAssertFalse(try database.hasRowChecked("SELECT 1 FROM ocr_metadata WHERE rowid IN (501, 502, 505)"))
        XCTAssertFalse(try database.hasRowChecked("SELECT 1 FROM screen_embeddings WHERE snapshot_id IN (9001, 9003)"))
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid = 503"))
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM ocr_fts WHERE rowid = 504"))
        XCTAssertTrue(try database.hasRowChecked("SELECT 1 FROM screen_embeddings WHERE snapshot_id = 9002"))
    }

    func testAutomaticDedupSkipsWorkButManualCaptureStillStoresEncryptedImage() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScreenshotProcessingWorkerTests-\(UUID().uuidString)",
                                    isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let image = try XCTUnwrap(Self.onePixelImage())
        let rawHEIC = Data("deterministic-heic-payload".utf8)
        let deterministicHash = Data(repeating: 0x17, count: 32)
        let key = SymmetricKey(data: Data(repeating: 0x2A, count: 32))
        let worker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in deterministicHash },
            heicData: { _ in rawHEIC },
            recognizeText: { _ in "Quarterly report revenue grew" },
            write: { data, url in
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
            }))

        let firstURL = root.appendingPathComponent("first.heic.enc")
        let first = try await worker.process(ScreenshotProcessingRequest(
            image: image, trigger: .appSwitch, key: key, fileURL: firstURL))
        guard case .stored(let stored) = first else {
            return XCTFail("The first automatic capture should be stored")
        }
        XCTAssertEqual(stored.contentHash, deterministicHash)
        XCTAssertEqual(stored.text, "Quarterly report revenue grew")
        XCTAssertEqual(stored.textSource, "ocr")
        XCTAssertTrue(stored.hasPixels)
        XCTAssertTrue(stored.usedOCR)
        XCTAssertEqual(try Self.decrypt(firstURL, key: key), rawHEIC)

        let duplicateURL = root.appendingPathComponent("duplicate.heic.enc")
        let duplicate = try await worker.process(ScreenshotProcessingRequest(
            image: image, trigger: .windowChange, key: key, fileURL: duplicateURL))
        guard case .unchanged = duplicate else {
            return XCTFail("An unchanged automatic capture should be skipped")
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: duplicateURL.path))

        let manualURL = root.appendingPathComponent("manual.heic.enc")
        let manual = try await worker.process(ScreenshotProcessingRequest(
            image: image, trigger: .manual, key: key, fileURL: manualURL))
        guard case .stored(let manualCapture) = manual else {
            return XCTFail("A manual capture should bypass automatic dedup")
        }
        XCTAssertEqual(manualCapture.text, "Quarterly report revenue grew")
        XCTAssertEqual(try Self.decrypt(manualURL, key: key), rawHEIC)
    }

    func testDiscardedPersistenceAllowsIdenticalAutomaticCaptureToRetry() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScreenshotProcessingWorkerTests-\(UUID().uuidString)",
                                    isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let image = try XCTUnwrap(Self.onePixelImage())
        let contentHash = Data(repeating: 0x44, count: 32)
        let key = SymmetricKey(data: Data(repeating: 0x55, count: 32))
        let worker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in contentHash },
            heicData: { _ in Data("image".utf8) },
            recognizeText: { _ in "retry me" },
            write: { data, url in
                try FileManager.default.createDirectory(
                    at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
            }))

        let first = try await worker.process(.init(
            image: image, trigger: .interval, key: key,
            fileURL: root.appendingPathComponent("first.heic.enc")))
        guard case .stored(let stored) = first else {
            return XCTFail("The initial capture should store")
        }

        await worker.discardStored(contentHash: stored.contentHash)
        let retry = try await worker.process(.init(
            image: image, trigger: .interval, key: key,
            fileURL: root.appendingPathComponent("retry.heic.enc")))

        guard case .stored = retry else {
            return XCTFail("A rolled-back capture must not poison dedup state")
        }
    }

    func testCaretOnlyFramesOfTheSameWindowAreNotStoredAgain() async throws {
        let key = SymmetricKey(data: Data(repeating: 0x66, count: 32))
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("unused-\(UUID()).heic.enc")
        let text = "Quarterly planning notes for the design review"
        let caretOn = try XCTUnwrap(SyntheticWindowImage.make(caret: true))
        let caretOff = try XCTUnwrap(SyntheticWindowImage.make(caret: false))
        let otherLines = try XCTUnwrap(SyntheticWindowImage.make(caret: false, lineCount: 9))
        let worker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { ScreenshotImageProcessing.contentHash(of: $0) },
            heicData: { _ in Data("image".utf8) },
            recognizeText: { _ in "" },
            write: { _, _ in XCTFail("staged captures are not written") }))
        func process(_ image: CGImage, text: String = text, source: String = "Notes\u{1f}Plan",
                     trigger: ScreenCaptureTrigger = .typingPause) async throws -> Bool {
            let outcome = try await worker.process(ScreenshotProcessingRequest(
                image: image, trigger: trigger, key: key, fileURL: url, accessibleText: text,
                stageOnly: true, source: source))
            if case .stored = outcome { return true }
            return false
        }

        XCTAssertNotEqual(ScreenshotImageProcessing.contentHash(of: caretOn),
                          ScreenshotImageProcessing.contentHash(of: caretOff), "the frames differ by bytes")
        let first = try await process(caretOn)
        let blink = try await process(caretOff)
        let blinkAgain = try await process(caretOn)
        XCTAssertEqual([first, blink, blinkAgain], [true, false, false])
        let otherWindow = try await process(caretOff, source: "Notes\u{1f}Other")
        let editedText = try await process(caretOn, text: text + " and budget", source: "Notes\u{1f}Other")
        let changedImage = try await process(otherLines, text: text + " and budget", source: "Notes\u{1f}Other")
        let manual = try await process(caretOn, text: text + " and budget", source: "Notes\u{1f}Other",
                                       trigger: .manual)
        XCTAssertEqual([otherWindow, editedText, changedImage, manual], [true, true, true, true])
    }

    func testRichAccessibilityTextAvoidsOCRAndCredentialsDropPixels() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScreenshotPrivacyTests-\(UUID().uuidString)",
                                    isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let image = try XCTUnwrap(Self.onePixelImage())
        let key = SymmetricKey(data: Data(repeating: 0x61, count: 32))
        let secret = "sk-proj-abcdefghijklmnopqrstuvwxyz123456"
        let accessibleText = """
        Deployment settings for the local desktop application. This paragraph is deliberately
        long enough to be useful without optical recognition. API key: \(secret)
        """
        let worker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in Data(repeating: 0x71, count: 32) },
            heicData: { _ in XCTFail("Pixels must not be encoded when a secret is detected"); return Data() },
            recognizeText: { _ in XCTFail("Rich accessibility text must avoid OCR"); return "" },
            write: { _, _ in XCTFail("Pixels must not be written when a secret is detected") }))
        let destination = root.appendingPathComponent("private.heic.enc")

        let outcome = try await worker.process(.init(
            image: image,
            trigger: .typingPause,
            key: key,
            fileURL: destination,
            accessibleText: accessibleText))

        guard case .stored(let stored) = outcome else {
            return XCTFail("The redacted text context should still be retained")
        }
        XCTAssertFalse(stored.hasPixels)
        XCTAssertFalse(stored.usedOCR)
        XCTAssertEqual(stored.textSource, "accessibility_redacted")
        XCTAssertGreaterThan(stored.privacyRedactionCount, 0)
        XCTAssertTrue(stored.text.contains("[REDACTED"))
        XCTAssertFalse(stored.text.contains(secret))
        XCTAssertFalse(FileManager.default.fileExists(atPath: destination.path))
    }

    func testRichAccessibilityTextStillRunsOCRBeforesavingPixelsAndDropsOnSecretOrFailure() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ScreenshotRichOCRTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let image = try XCTUnwrap(Self.onePixelImage())
        let key = SymmetricKey(data: Data(repeating: 0x62, count: 32))
        let richAccessibleText = String(repeating: "Quarterly architecture planning notes. ", count: 5)
        XCTAssertTrue(ScreenContextPrivacy.hasRichAccessibleText(richAccessibleText))

        let secretWorker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in Data(repeating: 0x72, count: 32) },
            heicData: { _ in XCTFail("Pixels containing an OCR secret must not be encoded"); return Data() },
            recognizeText: { _ in "API_KEY=supersecretvalue123" },
            write: { _, _ in XCTFail("Pixels containing an OCR secret must not be written") }))
        let secretOutcome = try await secretWorker.process(.init(
            image: image, trigger: .manual, key: key,
            fileURL: root.appendingPathComponent("secret.heic.enc"),
            accessibleText: richAccessibleText, stageOnly: true))
        guard case .stored(let secretStored) = secretOutcome else {
            return XCTFail("Expected stored text-only capture when OCR finds a secret")
        }
        XCTAssertFalse(secretStored.hasPixels)
        XCTAssertNil(secretStored.sealedPixels)
        XCTAssertTrue(secretStored.usedOCR)
        XCTAssertFalse(secretStored.missedOCR)
        XCTAssertGreaterThan(secretStored.privacyRedactionCount, 0)
        XCTAssertEqual(secretStored.textSource, "accessibility_redacted")

        let failedOCRWorker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in Data(repeating: 0x73, count: 32) },
            heicData: { _ in XCTFail("Unscreened pixels must not be encoded when OCR fails"); return Data() },
            recognizeText: { _ in nil },
            write: { _, _ in XCTFail("Unscreened pixels must not be written when OCR fails") }))
        let failedOutcome = try await failedOCRWorker.process(.init(
            image: image, trigger: .manual, key: key,
            fileURL: root.appendingPathComponent("failed.heic.enc"),
            accessibleText: richAccessibleText, stageOnly: true))
        guard case .stored(let failedStored) = failedOutcome else {
            return XCTFail("Expected stored text-only capture when OCR fails")
        }
        XCTAssertFalse(failedStored.hasPixels)
        XCTAssertNil(failedStored.sealedPixels)
        XCTAssertFalse(failedStored.usedOCR)
        XCTAssertTrue(failedStored.missedOCR)
        XCTAssertEqual(failedStored.text, richAccessibleText)

        let cleanWorker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { _ in Data(repeating: 0x74, count: 32) },
            heicData: { _ in Data("screened-heic".utf8) },
            recognizeText: { _ in "Clean visible window text" },
            write: { _, _ in }))
        let cleanOutcome = try await cleanWorker.process(.init(
            image: image, trigger: .manual, key: key,
            fileURL: root.appendingPathComponent("clean.heic.enc"),
            accessibleText: richAccessibleText, stageOnly: true))
        guard case .stored(let cleanStored) = cleanOutcome else {
            return XCTFail("Expected stored capture when OCR succeeds cleanly")
        }
        XCTAssertTrue(cleanStored.hasPixels)
        XCTAssertNotNil(cleanStored.sealedPixels)
        XCTAssertTrue(cleanStored.usedOCR)
        XCTAssertFalse(cleanStored.missedOCR)
        XCTAssertEqual(cleanStored.textSource, "accessibility")
    }

    private static func workerWithSilentTextRecognition(
        _ unanswered: DispatchSemaphore
    ) -> ScreenshotProcessingWorker {
        ScreenshotProcessingWorker(
            dependencies: ScreenshotProcessingDependencies(
                contentHash: { _ in Data(repeating: 0x51, count: 32) },
                heicData: { _ in XCTFail("Pixels nothing checked for credentials must not be encoded"); return Data() },
                recognizeText: { _ in
                    unanswered.wait()
                    return "read too late"
                },
                write: { _, _ in XCTFail("Pixels nothing checked for credentials must not be written") }),
            textRecognition: TextRecognitionQueue(stallLimit: 60),
            textRecognitionLimit: 0.1)
    }

    private func outcomeWithinTenSeconds(
        of worker: ScreenshotProcessingWorker, accessibleText: String
    ) async throws -> ScreenshotProcessingWorker.Outcome? {
        let request = ScreenshotProcessingRequest(
            image: try XCTUnwrap(Self.onePixelImage()), trigger: .appSwitch, key: SymmetricKey(size: .bits256),
            fileURL: FileManager.default.temporaryDirectory.appendingPathComponent("unanswered-\(UUID()).enc"),
            accessibleText: accessibleText, stageOnly: true)
        let processed = expectation(description: "the capture is processed")
        let processing = Task { () -> ScreenshotProcessingWorker.Outcome? in
            defer { processed.fulfill() }
            return try? await worker.process(request)
        }
        guard await XCTWaiter().fulfillment(of: [processed], timeout: 10) == .completed else { return nil }
        return await processing.value
    }

    func testACaptureGoesOnWithoutTextRecognitionThatNeverAnswers() async throws {
        let unanswered = DispatchSemaphore(value: 0)
        defer { unanswered.signal() }
        let worker = Self.workerWithSilentTextRecognition(unanswered)

        guard let outcome = try await outcomeWithinTenSeconds(of: worker, accessibleText: "Budget review") else {
            return XCTFail("the capture is still waiting for text recognition")
        }
        guard case .stored(let stored) = outcome else {
            return XCTFail("the capture should be stored with the text Accessibility read")
        }
        XCTAssertEqual(stored.text, "Budget review")
        XCTAssertEqual(stored.textSource, "accessibility")
        XCTAssertTrue(stored.missedOCR)
        XCTAssertFalse(stored.usedOCR)
        XCTAssertFalse(stored.hasPixels)
        XCTAssertNil(stored.sealedPixels)
    }

    func testAWindowNothingCouldReadIsLeftForTheNextCapture() async throws {
        let unanswered = DispatchSemaphore(value: 0)
        defer { unanswered.signal() }
        let worker = Self.workerWithSilentTextRecognition(unanswered)

        guard let outcome = try await outcomeWithinTenSeconds(of: worker, accessibleText: "") else {
            return XCTFail("the capture is still waiting for text recognition")
        }
        guard case .unreadable = outcome else {
            return XCTFail("with no text from either source there is nothing to store")
        }
        guard let again = try await outcomeWithinTenSeconds(of: worker, accessibleText: "Budget review") else {
            return XCTFail("the capture is still waiting for text recognition")
        }
        guard case .stored = again else { return XCTFail("the frame was never stored, so it is not a duplicate") }
    }

    func testCaptureDimensionsBoundLandscapeAndPortraitFrames() {
        XCTAssertEqual(
            ScreenshotCaptureDimensions.bounded(pixelWidth: 6_016, pixelHeight: 3_384),
            ScreenshotCaptureDimensions(width: 1_500, height: 844))
        XCTAssertEqual(
            ScreenshotCaptureDimensions.bounded(pixelWidth: 2_160, pixelHeight: 3_840),
            ScreenshotCaptureDimensions(width: 844, height: 1_500))
        XCTAssertEqual(
            ScreenshotCaptureDimensions.bounded(pixelWidth: 1_200, pixelHeight: 800),
            ScreenshotCaptureDimensions(width: 1_200, height: 800))
    }

    func testProcessingBoundsPixelsBeforeHashOCRAndEncoding() async throws {
        let image = try XCTUnwrap(Self.testImage(width: 3_000, height: 1_500))
        let observedSizes = LockedImageSizes()
        let worker = ScreenshotProcessingWorker(dependencies: ScreenshotProcessingDependencies(
            contentHash: { image in
                observedSizes.append(image)
                return Data(repeating: 0x31, count: 32)
            },
            heicData: { image in
                observedSizes.append(image)
                return Data("bounded image".utf8)
            },
            recognizeText: { image in
                observedSizes.append(image)
                return "Text recovered from the bounded frame"
            },
            write: { _, _ in }))
        let key = SymmetricKey(data: Data(repeating: 0x32, count: 32))

        _ = try await worker.process(.init(
            image: image,
            trigger: .manual,
            key: key,
            fileURL: FileManager.default.temporaryDirectory
                .appendingPathComponent("bounded-\(UUID().uuidString).heic.enc")))

        XCTAssertEqual(observedSizes.values, Array(repeating: CGSize(width: 1_500, height: 750), count: 3))
    }

    func testEventCoalescerKeepsRawTypingAndScrollBurstsOffMainActor() async throws {
        let triggers = LockedTriggers()
        let coalescer = ScreenContextEventCoalescer(
            typingDelay: 0.03,
            scrollDelay: 0.03
        ) { trigger in
            triggers.append(trigger.rawValue)
        }
        for _ in 0..<250 {
            coalescer.receive(.keyDown)
            coalescer.receive(.scrollWheel)
        }

        try await Task.sleep(for: .milliseconds(150))
        coalescer.cancel()

        XCTAssertEqual(triggers.values.filter { $0 == ScreenCaptureTrigger.typingPause.rawValue }.count, 1)
        XCTAssertEqual(triggers.values.filter { $0 == ScreenCaptureTrigger.scrollSettled.rawValue }.count, 1)
    }

    func testEventCoalescerCancellationDropsPendingBoundaries() async throws {
        let triggers = LockedTriggers()
        let coalescer = ScreenContextEventCoalescer(
            typingDelay: 0.05,
            scrollDelay: 0.05
        ) { trigger in
            triggers.append(trigger.rawValue)
        }

        coalescer.receive(.keyDown)
        coalescer.receive(.scrollWheel)
        coalescer.cancel()
        coalescer.receive(.click)
        try await Task.sleep(for: .milliseconds(100))

        XCTAssertTrue(triggers.values.isEmpty)
    }

    func testThumbnailDecoderBoundsPixelsAndDecodedMemory() throws {
        let source = try XCTUnwrap(Self.testImage(width: 800, height: 400))
        let encoded = try Self.pngData(from: source)

        let thumbnail = try XCTUnwrap(ScreenshotService.downsampledThumbnail(
            data: encoded,
            maxPixelSize: 160))

        XCTAssertEqual(thumbnail.image.width, 160)
        XCTAssertEqual(thumbnail.image.height, 80)
        XCTAssertLessThan(thumbnail.byteCost, source.bytesPerRow * source.height)
    }

    private static func onePixelImage() -> CGImage? {
        testImage(width: 1, height: 1)
    }

    private static func testImage(width: Int, height: Int) -> CGImage? {
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        context.setFillColor(CGColor(red: 0.1, green: 0.2, blue: 0.3, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage()
    }

    private static func pngData(from image: CGImage) throws -> Data {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            data, "public.png" as CFString, 1, nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            throw CocoaError(.fileWriteUnknown)
        }
        return data as Data
    }

    private static func decrypt(_ url: URL, key: SymmetricKey) throws -> Data {
        let encrypted = try Data(contentsOf: url)
        let box = try AES.GCM.SealedBox(combined: encrypted)
        return try AES.GCM.open(box, using: key)
    }
}

private final class LockedImageSizes: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [CGSize] = []

    var values: [CGSize] {
        lock.withLock { storage }
    }

    func append(_ image: CGImage) {
        lock.withLock {
            storage.append(CGSize(width: image.width, height: image.height))
        }
    }
}

private final class LockedTriggers: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String] = []

    var values: [String] {
        lock.withLock { storage }
    }

    func append(_ trigger: String) {
        lock.withLock { storage.append(trigger) }
    }
}
