import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class RecordingSaveFaultTests: XCTestCase {
    private final class InterruptingFileManager: FileManager, @unchecked Sendable {
        var willChange: (URL) -> Void = { _ in }
        var didChange: () -> Void = {}
        var failsAt: Int?
        private(set) var changes = 0

        private func change(_ url: URL, _ body: () throws -> Void) throws {
            guard fileExists(atPath: url.path) else { return try body() }
            changes += 1
            if failsAt == changes { throw CocoaError(.fileWriteNoPermission) }
            willChange(url)
            try body()
            didChange()
        }

        override func removeItem(at url: URL) throws { try change(url) { try super.removeItem(at: url) } }
        override func moveItem(at source: URL, to destination: URL) throws {
            try change(source) { try super.moveItem(at: source, to: destination) }
        }
    }

    func testKilledAtEveryFileChangeWhileSavingRecoversOneCompleteMeeting() throws {
        for shortPrimary in [false, true] {
            let library = try makeLibrary(shortPrimary: shortPrimary)
            var states: [(name: String, root: URL)] = [("before", copy(of: library.storage.rootURL))]
            let files = InterruptingFileManager()
            files.willChange = { url in
                states.append(("half removed \(url.lastPathComponent)", self.halfRemoved(url, in: library.storage.rootURL)))
            }
            files.didChange = { states.append(("after \(files.changes)", self.copy(of: library.storage.rootURL))) }

            let audio = MeetingAudioFiles.settleStoppedRecording(in: library.folder, fileManager: files)

            XCTAssertEqual(audio.recordedDuration ?? 0, 6, accuracy: 0.2)
            if shortPrimary {
                let journal = MeetingAudioFiles.recoveryURL(for: .mic, in: library.folder)
                let recovered = AudioRecoveryJournal.recoveredURL(for: journal)
                try FileManager.default.removeItem(at: AudioRecoveryJournal.receiptURL(for: journal))
                states.append(("rebuilt without receipt", copy(of: library.storage.rootURL)))
                try FileManager.default.moveItem(at: recovered, to: AudioRecoveryJournal.directory(for: journal)
                    .appendingPathComponent("reconstruct-interrupted.caf"))
                states.append(("rebuild not published", copy(of: library.storage.rootURL)))
                XCTAssertEqual(MeetingAudioFiles.settleStoppedRecording(in: library.folder), audio)
            } else {
                XCTAssertGreaterThanOrEqual(files.changes, 6)
            }
            var saved = library.meeting
            saved.recordedDuration = audio.recordedDuration
            saved.hasSystemTrack = audio.hasSystemTrack
            try Data("{\"id\":".utf8).write(to: library.folder.appendingPathComponent("meta.json.partial"))
            states.append(("while writing details", copy(of: library.storage.rootURL)))
            try library.storage.saveMeta(saved)
            states.append(("before queueing", copy(of: library.storage.rootURL)))
            let jobs = PipelineJobStore(databaseURL: library.storage.rootURL.appendingPathComponent("jobs.sqlite"))
            XCTAssertTrue(jobs.enqueue(meetingID: saved.id, transcribe: true, summarize: true, summaryFollowsSetting: true))
            states.append(("queued", copy(of: library.storage.rootURL)))

            for state in states { try assertRecovers(state.root, state.name, meetings: [library.meeting.id, library.nextMeeting.id]) }
        }
    }

    func testARemovalThatFailsLosesNothingAndTheNextCleanupFinishesIt() throws {
        for step in 1...8 {
            let library = try makeLibrary(shortPrimary: false)
            let files = InterruptingFileManager()
            files.failsAt = step

            let audio = MeetingAudioFiles.settleStoppedRecording(in: library.folder, fileManager: files)

            XCTAssertEqual(audio.recordedDuration ?? 0, 6, accuracy: 0.2, "step \(step)")
            XCTAssertTrue(audio.hasSystemTrack, "step \(step)")
            MeetingAudioFiles.removeRedundantRecoveryFiles(in: library.folder)
            XCTAssertEqual(try recoveryFiles(in: library.folder), [], "step \(step)")
        }
    }

    func testARebuildRunningDuringCleanupNeverLosesAudioOrLeavesACopy() async throws {
        for _ in 0..<15 {
            let library = try makeLibrary(shortPrimary: false)
            let folder = library.folder
            await withTaskGroup(of: Void.self) { group in
                for track in MeetingAudioFiles.Track.allCases {
                    group.addTask {
                        for _ in 0..<20 {
                            _ = try? AudioRecoveryJournal.recover(
                                previewURL: MeetingAudioFiles.recoveryURL(for: track, in: folder))
                        }
                    }
                }
                group.addTask { MeetingAudioFiles.removeRedundantRecoveryFiles(in: folder) }
            }
            MeetingAudioFiles.removeRedundantRecoveryFiles(in: folder)
            XCTAssertEqual(try recoveryFiles(in: folder).filter { !$0.hasSuffix(".json") }, [])
            for track in MeetingAudioFiles.Track.allCases {
                let url = try XCTUnwrap(MeetingAudioFiles.transcribableURL(for: track, in: folder))
                XCTAssertEqual(AudioFileInspector.fullyDecodedDuration(at: url) ?? 0, 6, accuracy: 0.2)
            }
        }
    }

    func testAFolderFreedWhileItsCleanupRunsIsNeverGivenToANewRecording() throws {
        for removedOutsideTheApp in [false, true] {
            let library = try makeLibrary(shortPrimary: false)
            let storage = StorageManager(rootURL: library.storage.rootURL)
            let files = InterruptingFileManager()
            var replacement: URL?
            files.willChange = { url in
                guard replacement == nil, url.lastPathComponent == "mic.live.recovery" else { return }
                do {
                    if removedOutsideTheApp {
                        try FileManager.default.removeItem(at: library.folder)
                    } else {
                        try storage.deleteMeeting(library.meeting)
                    }
                    let relative = try storage.reserveMeetingFolder(
                        title: library.meeting.title, startedAt: library.meeting.startedAt)
                    let folder = storage.rootURL.appendingPathComponent(relative, isDirectory: true)
                    replacement = folder
                    try self.writeTrack(.mic, in: folder, primarySeconds: 1, recoverySeconds: 3)
                } catch { XCTFail("\(error)") }
            }

            _ = MeetingAudioFiles.settleStoppedRecording(in: library.folder, fileManager: files)

            let folder = try XCTUnwrap(replacement)
            XCTAssertNotEqual(folder.lastPathComponent, library.folder.lastPathComponent)
            let preview = MeetingAudioFiles.recoveryURL(for: .mic, in: folder)
            XCTAssertEqual(AudioRecoveryJournal.committedDuration(previewURL: preview) ?? 0, 3, accuracy: 0.01)
            let saved = MeetingAudioFiles.settleStoppedRecording(in: folder)
            XCTAssertEqual(saved.micDuration ?? 0, 3, accuracy: 0.01)
            let source = try XCTUnwrap(MeetingAudioFiles.transcribableURL(for: .mic, in: folder))
            XCTAssertEqual(AudioFileInspector.fullyDecodedDuration(at: source) ?? 0, 3, accuracy: 0.01)
        }
    }

    func testKilledWhileDeletingNeverBringsTheMeetingBack() throws {
        let library = try makeLibrary(shortPrimary: false)
        let root = library.storage.rootURL
        let deleted = root.appendingPathComponent(".deleted-meetings/interrupted")
        try FileManager.default.createDirectory(
            at: deleted.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.moveItem(at: library.folder, to: deleted)

        XCTAssertEqual(StorageManager(rootURL: root).loadMeetings().map(\.id), [library.nextMeeting.id])
        XCTAssertFalse(FileManager.default.fileExists(atPath: deleted.path))
    }

    func testDeletingWhileSettlingThenQuittingAtOnceDeletesBeforeTheAppGoes() async throws {
        let library = try makeLibrary(shortPrimary: false)
        let app = AppState(storage: library.storage)
        app.pipeline.setCaptureActive(true)

        let gate = AsyncStream<Void>.makeStream()
        let blocked = expectation(description: "A prior deletion is still running")
        app.enqueueMeetingDeletion {
            blocked.fulfill()
            for await _ in gate.stream {}
        }
        await fulfillment(of: [blocked], timeout: 5)
        app.recording.settle(library.meeting, process: true)
        app.deleteMeetings([library.meeting.id])
        XCTAssertTrue(app.prepareRecordingForTermination())
        let earlyQuit = expectation(description: "Quit returned with the confirmed deletion blocked")
        earlyQuit.isInverted = true
        let quit = Task { @MainActor in
            let finished = await app.prepareForTermination()
            if FileManager.default.fileExists(atPath: library.folder.path) { earlyQuit.fulfill() }
            return finished
        }
        await fulfillment(of: [earlyQuit], timeout: 0.5)
        XCTAssertTrue(FileManager.default.fileExists(atPath: library.folder.path))
        gate.continuation.finish()
        let finished = await quit.value

        XCTAssertTrue(finished)
        XCTAssertFalse(FileManager.default.fileExists(atPath: library.folder.path))
        XCTAssertNil(app.pipelineJobStore.job(meetingID: library.meeting.id))
        XCTAssertNil(app.lastError)
        XCTAssertEqual(StorageManager(rootURL: library.storage.rootURL).loadMeetings().map(\.id), [library.nextMeeting.id])
    }

    func testADeleteThatFailsWhileSettlingStillSavesTheMeeting() async throws {
        let library = try makeLibrary(shortPrimary: false)
        let app = AppState(storage: library.storage)
        app.pipeline.setCaptureActive(true)
        let blocker = library.storage.rootURL.appendingPathComponent(".deleted-meetings")
        try Data().write(to: blocker)

        app.recording.settle(library.meeting, process: true)
        await app.deleteMeetings([library.meeting.id]).value
        await app.recording.waitForSettlements()

        XCTAssertTrue(app.lastError?.hasPrefix("Could not delete") == true)
        XCTAssertEqual(app.meetings.map(\.id), [library.meeting.id])
        XCTAssertEqual(try library.storage.savedMeeting(for: library.meeting).recordedDuration ?? 0, 6, accuracy: 0.2)
        XCTAssertNotNil(app.pipelineJobStore.job(meetingID: library.meeting.id))
    }

    func testRecordingAgainWhileSavingKeepsBothRecordings() async throws {
        let library = try makeLibrary(shortPrimary: false)
        let app = AppState(storage: library.storage)
        app.pipeline.setCaptureActive(true)
        let next = try library.storage.createMeetingFolder(title: "Recorded at once", appName: "Fixture")
        let lease = library.storage.acquireActiveMeetingLease(for: next)

        app.recording.settle(library.meeting, process: true)
        try writeTrack(.mic, in: next.folderURL(in: library.storage), primarySeconds: 6)
        await app.recording.waitForSettlements()

        XCTAssertNil(try library.storage.savedMeeting(for: next).endedAt)
        lease.release()
        let recovered = StorageManager(rootURL: library.storage.rootURL).loadMeetings()
        XCTAssertEqual(Set(recovered.map(\.id)), [library.meeting.id, library.nextMeeting.id, next.id])
        for meeting in recovered { XCTAssertEqual(meeting.recordedDuration ?? 0, 6, accuracy: 0.2) }
    }

    private struct Library {
        var storage: StorageManager
        var meeting: Meeting
        var nextMeeting: Meeting
        var folder: URL
    }

    private func makeLibrary(shortPrimary: Bool) throws -> Library {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("save-faults-\(UUID())")
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        var meeting = try storage.createMeetingFolder(title: "Stopped", appName: "Fixture")
        let next = try storage.createMeetingFolder(title: "Started at once", appName: "Fixture")
        meeting.endedAt = meeting.startedAt.addingTimeInterval(6)
        let folder = meeting.folderURL(in: storage)
        for track in MeetingAudioFiles.Track.allCases {
            try writeTrack(track, in: folder, primarySeconds: shortPrimary ? 1 : 6)
            try writeTrack(track, in: next.folderURL(in: storage), primarySeconds: 6)
        }
        return Library(storage: storage, meeting: meeting, nextMeeting: next, folder: folder)
    }

    private func copy(of root: URL) -> URL {
        let target = FileManager.default.temporaryDirectory.appendingPathComponent("save-faults-state-\(UUID())")
        addTeardownBlock { try? FileManager.default.removeItem(at: target) }
        XCTAssertNoThrow(try FileManager.default.copyItem(at: root, to: target))
        return target
    }

    private func halfRemoved(_ url: URL, in root: URL) -> URL {
        let state = copy(of: root)
        let path = url.standardizedFileURL.path.replacingOccurrences(
            of: root.standardizedFileURL.path, with: state.standardizedFileURL.path)
        guard url.lastPathComponent.hasSuffix(".retired"),
              let children = try? FileManager.default.contentsOfDirectory(atPath: path).sorted() else { return state }
        for child in children.prefix(children.count / 2) {
            XCTAssertNoThrow(try FileManager.default.removeItem(atPath: path + "/" + child))
        }
        return state
    }

    private func assertRecovers(_ root: URL, _ name: String, meetings: Set<UUID>) throws {
        let storage = StorageManager(rootURL: root)
        let loaded = storage.loadMeetings()
        XCTAssertEqual(loaded.count, meetings.count, name)
        XCTAssertEqual(Set(loaded.map(\.id)), meetings, name)
        let jobs = PipelineJobStore(databaseURL: root.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        pipeline.setCaptureActive(true)
        pipeline.resumePending(meetings: loaded)
        _ = pipeline.enqueueMissingTranscriptions(in: loaded, summarize: true)
        XCTAssertEqual(jobs.pendingJobs().count, meetings.count, name)
        for meeting in loaded {
            let folder = meeting.folderURL(in: storage)
            XCTAssertNotNil(meeting.endedAt, name)
            XCTAssertTrue(meeting.hasSystemTrack, name)
            XCTAssertEqual(meeting.recordedDuration ?? 0, 6, accuracy: 0.2, name)
            XCTAssertFalse(MeetingAudioFiles.recoveryNeedsAttention(in: folder), name)
            for track in MeetingAudioFiles.Track.allCases {
                let url = try XCTUnwrap(MeetingAudioFiles.transcribableURL(for: track, in: folder), name)
                XCTAssertEqual(AudioFileInspector.fullyDecodedDuration(at: url) ?? 0, 6, accuracy: 0.2, name)
            }
            let primary = AudioFileInspector.duration(at: MeetingAudioFiles.primaryURL(for: .mic, in: folder)) ?? 0
            MeetingAudioFiles.removeRedundantRecoveryFiles(in: folder)
            if primary > 5 { XCTAssertEqual(try recoveryFiles(in: folder), [], name) }
        }
        try FileManager.default.removeItem(at: root)
    }

    private func recoveryFiles(in folder: URL) throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { $0.contains(".live.") }.sorted()
    }

    private func writeTrack(_ track: MeetingAudioFiles.Track, in folder: URL, primarySeconds: Int,
                            recoverySeconds: Int = 6) throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1))
        let second = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 16_000))
        second.frameLength = 16_000
        second.floatChannelData?[0].update(repeating: 0.2, count: 16_000)
        let tee = try XCTUnwrap(AudioPreviewTee(
            url: MeetingAudioFiles.recoveryURL(for: track, in: folder), sourceFormat: format))
        for _ in 0..<recoverySeconds { XCTAssertTrue(tee.write(second)) }
        tee.close()
        let primary = try AVAudioFile(forWriting: MeetingAudioFiles.primaryURL(for: track, in: folder), settings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1,
            AVEncoderBitRateKey: 32_000,
        ], commonFormat: format.commonFormat, interleaved: format.isInterleaved)
        for _ in 0..<primarySeconds { try primary.write(from: second) }
        primary.close()
    }
}
