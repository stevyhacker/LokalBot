import AVFoundation
import XCTest
@testable import LokalBot

final class StorageManagerTests: XCTestCase {
    func testMergeSourceEnumerationDoesNotRepairALiveRecording() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("live-enumeration-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let live = try storage.createMeetingFolder(title: "Live synthetic meeting", appName: "Fixture")
        let metadata = live.folderURL(in: storage).appendingPathComponent("meta.json")
        let before = try Data(contentsOf: metadata)
        let meetings = try SessionLookup.loadAllMeetings(root: root, includeMergedSources: true)
        XCTAssertNil(try XCTUnwrap(meetings.first { $0.id == live.id }).endedAt)
        XCTAssertEqual(try Data(contentsOf: metadata), before)
    }

    func testLoadMeetingsSkipsActiveLeaseAndOpenJournalWhileRecoveringCrashedMeetings() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("live-load-\(UUID())")
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1))
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 32_000))
        buffer.frameLength = 32_000
        buffer.floatChannelData![0].initialize(repeating: 0.25, count: 32_000)

        let leased = try storage.createMeetingFolder(title: "Leased live recording", appName: "Meet")
        let lease = storage.acquireActiveMeetingLease(for: leased)
        let leasedPreview = MeetingAudioFiles.recoveryURL(for: .mic, in: leased.folderURL(in: storage))
        let leasedJournal = try AudioRecoveryJournal(previewURL: leasedPreview, format: format)
        try leasedJournal.append(buffer)
        let leasedMetaBefore = try Data(contentsOf: leased.folderURL(in: storage).appendingPathComponent("meta.json"))

        let journalOnly = try storage.createMeetingFolder(title: "Journal only live recording", appName: "Zoom")
        let journalOnlyPreview = MeetingAudioFiles.recoveryURL(for: .mic, in: journalOnly.folderURL(in: storage))
        let openJournal = try AudioRecoveryJournal(previewURL: journalOnlyPreview, format: format)
        try openJournal.append(buffer)
        let journalOnlyMetaBefore = try Data(
            contentsOf: journalOnly.folderURL(in: storage).appendingPathComponent("meta.json"))

        let crashed = try storage.createMeetingFolder(title: "Crashed recording", appName: "Slack")
        let crashedPreview = MeetingAudioFiles.recoveryURL(for: .mic, in: crashed.folderURL(in: storage))
        let crashedJournal = try AudioRecoveryJournal(previewURL: crashedPreview, format: format)
        try crashedJournal.append(buffer)
        crashedJournal.close()

        let loaded = StorageManager(rootURL: root).loadMeetings()
        XCTAssertNil(try XCTUnwrap(loaded.first { $0.id == leased.id }).endedAt)
        XCTAssertEqual(
            try Data(contentsOf: leased.folderURL(in: storage).appendingPathComponent("meta.json")),
            leasedMetaBefore)
        XCTAssertFalse(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: leasedPreview).path))

        XCTAssertNil(try XCTUnwrap(loaded.first { $0.id == journalOnly.id }).endedAt)
        XCTAssertEqual(
            try Data(contentsOf: journalOnly.folderURL(in: storage).appendingPathComponent("meta.json")),
            journalOnlyMetaBefore)
        XCTAssertFalse(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: journalOnlyPreview).path))

        XCTAssertNotNil(try XCTUnwrap(loaded.first { $0.id == crashed.id }).endedAt)
        XCTAssertTrue(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: crashedPreview).path))

        leasedJournal.close()
        let stillLeased = StorageManager(rootURL: root).loadMeetings()
        XCTAssertNil(try XCTUnwrap(stillLeased.first { $0.id == leased.id }).endedAt)
        XCTAssertFalse(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: leasedPreview).path))

        lease.release()
        openJournal.close()
        let recovered = StorageManager(rootURL: root).loadMeetings()
        XCTAssertNotNil(try XCTUnwrap(recovered.first { $0.id == leased.id }).endedAt)
        XCTAssertTrue(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: leasedPreview).path))
        XCTAssertNotNil(try XCTUnwrap(recovered.first { $0.id == journalOnly.id }).endedAt)
        XCTAssertTrue(FileManager.default.fileExists(atPath: AudioRecoveryJournal.recoveredURL(for: journalOnlyPreview).path))
    }

    func testDeleteMeetingRemovesDurableFolder() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("StorageManagerTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let meeting = try storage.createMeetingFolder(title: "Delete me", appName: "Tests")
        let folder = meeting.folderURL(in: storage)
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.path))

        try storage.deleteMeeting(meeting)

        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
    }

    func testDeleteMeetingSurfacesFilesystemFailure() {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("StorageManagerTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let missing = Meeting(
            id: UUID(), title: "Already gone", appName: "Tests",
            startedAt: Date(), endedAt: Date(), relativePath: "meetings/missing")

        XCTAssertThrowsError(try storage.deleteMeeting(missing))
    }

    func testDeleteMeetingDoesNotRemoveSourceWhenRevocationIntentCannotBeSaved() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("StorageManagerTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        let meeting = try storage.createMeetingFolder(title: "Retain source", appName: "Tests")
        let folder = meeting.folderURL(in: storage)
        let metadata = try Data(contentsOf: folder.appendingPathComponent("meta.json"))
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent(".dream-revocation-pending.json"),
            withIntermediateDirectories: true)

        XCTAssertThrowsError(try storage.deleteMeeting(meeting))
        XCTAssertEqual(try Data(contentsOf: folder.appendingPathComponent("meta.json")), metadata)
    }

    func testSourceDayRetractionCoversTimezoneChangesAndDayOnlyInputs() throws {
        let date = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-09-24T10:00:00Z"))
        let keys = DreamEvidenceInvalidation.sourceDayKeys(for: [date])
        XCTAssertTrue(keys.contains("2026-09-23"))
        XCTAssertTrue(keys.contains("2026-09-25"))
        XCTAssertTrue(keys.contains("2026-09-26"))
    }
}
