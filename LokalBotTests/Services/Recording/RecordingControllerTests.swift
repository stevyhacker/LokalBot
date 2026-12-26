import AVFoundation
import XCTest
@testable import LokalBot

@MainActor
final class RecordingControllerTests: XCTestCase {
    func testDeviceReconnectRearmsOnlyAnActiveExhaustedRecovery() {
        XCTAssertTrue(MicRecorder.shouldRearmAfterDeviceEvent(
            isRecording: true, recovery: .degraded(errorDescription: "Unavailable")))
        XCTAssertFalse(MicRecorder.shouldRearmAfterDeviceEvent(
            isRecording: false, recovery: .degraded(errorDescription: "Unavailable")))
        XCTAssertFalse(MicRecorder.shouldRearmAfterDeviceEvent(isRecording: true, recovery: .healthy))
        XCTAssertFalse(MicRecorder.shouldRearmAfterDeviceEvent(isRecording: true, recovery: .recovering(attempt: 2)))
    }

    func testADegradedMicrophoneKeepsBeingRetriedAtASlowPace() {
        let now = Date(timeIntervalSince1970: 10_000)
        XCTAssertTrue(RecordingController.shouldRetryDegradedMicrophone(lastAttemptAt: nil, now: now))
        XCTAssertFalse(RecordingController.shouldRetryDegradedMicrophone(
            lastAttemptAt: now.addingTimeInterval(-29), now: now))
        XCTAssertTrue(RecordingController.shouldRetryDegradedMicrophone(
            lastAttemptAt: now.addingTimeInterval(-RecordingController.degradedMicRetryInterval), now: now))
        XCTAssertTrue(RecordingController.shouldRetryDegradedMicrophone(
            lastAttemptAt: now.addingTimeInterval(-3_600), now: now), "an hour into a meeting it is still retried")
    }

    func testFailedMetadataFinalizationReloadsLaterEditsAndFinishesOnlyOnce() throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let metadata = meeting.folderURL(in: storage).appendingPathComponent("meta.json")
        try FileManager.default.removeItem(at: metadata)
        try FileManager.default.createDirectory(at: metadata, withIntermediateDirectories: false)
        let jobs = PipelineJobStore(databaseURL: storage.rootURL.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        var errors: [String] = []
        var finishedIDs: [UUID] = []
        let controller = RecordingController(storage: storage,
            settingsStore: SettingsStore(initialSettings: automaticProcessingSettings()),
            audioMonitor: AudioSourceMonitor(), pipeline: pipeline, isInteractive: { false },
            onError: { if let error = $0 { errors.append(error) } },
            onMeetingFinished: { finishedIDs.append($0.id) })

        XCTAssertFalse(controller.finalize(meeting, process: true, deferProcessing: true))
        XCTAssertFalse(controller.prepareForTermination())
        XCTAssertFalse(controller.isTerminating)
        XCTAssertTrue(errors.contains { $0.contains("details could not be saved") })
        XCTAssertNil(jobs.job(meetingID: meeting.id))
        XCTAssertFalse(pipeline.hasActiveWork)

        try FileManager.default.removeItem(at: metadata)
        var edited = meeting
        edited.title = "Title edited after failed finalization"
        edited.endedAt = nil
        edited.contentRange = .init(start: 5, end: 45)
        try storage.saveMeta(edited)
        XCTAssertTrue(controller.prepareForTermination())
        let saved = try XCTUnwrap(SessionLookup.loadAllMeetings(root: storage.rootURL).first)
        XCTAssertEqual(saved.title, edited.title)
        XCTAssertEqual(saved.contentRange, edited.contentRange)
        XCTAssertEqual(saved.endedAt?.timeIntervalSince1970 ?? 0,
                       meeting.endedAt?.timeIntervalSince1970 ?? 0, accuracy: 1)
        let job = try XCTUnwrap(jobs.job(meetingID: meeting.id))
        XCTAssertTrue(job.transcribe)
        XCTAssertTrue(job.summarize)
        XCTAssertTrue(job.summaryFollowsSetting)
        XCTAssertEqual(finishedIDs, [meeting.id])
        XCTAssertFalse(pipeline.hasActiveWork)
    }

    func testQueueFailureRetriesWithoutOverwritingSavedMeetingEdits() throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let databaseURL = storage.rootURL.appendingPathComponent("jobs.sqlite")
        let jobs = PipelineJobStore(databaseURL: databaseURL)
        let database = try XCTUnwrap(SQLiteDatabase(url: databaseURL))
        try database.execute("""
            CREATE TRIGGER reject_job BEFORE INSERT ON pipeline_jobs
            BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;
            """)
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        var errors: [String] = []
        let controller = RecordingController(storage: storage,
            settingsStore: SettingsStore(initialSettings: automaticProcessingSettings()),
            audioMonitor: AudioSourceMonitor(), pipeline: pipeline, isInteractive: { false },
            onError: { if let error = $0 { errors.append(error) } }, onMeetingFinished: { _ in })

        XCTAssertFalse(controller.finalize(meeting, process: true, deferProcessing: true))
        XCTAssertFalse(controller.prepareForTermination())
        XCTAssertTrue(errors.contains { $0.contains("processing job could not be saved") })
        XCTAssertNil(jobs.job(meetingID: meeting.id))
        var edited = meeting
        edited.title = "Title edited after stopping"
        try storage.saveMeta(edited)
        try database.execute("DROP TRIGGER reject_job")

        XCTAssertTrue(controller.prepareForTermination())
        XCTAssertEqual(try SessionLookup.loadAllMeetings(root: storage.rootURL).first?.title, edited.title)
        XCTAssertNotNil(jobs.job(meetingID: meeting.id))
        XCTAssertFalse(pipeline.hasActiveWork)
    }

    func testFinalizationMergePreservesExplicitEditsOnCompletedMetadata() throws {
        let (_, meeting) = try makeFinalizationFixture()
        var finalized = meeting
        finalized.recordedDuration = 60
        finalized.contentRange = .init(start: 5, end: 45)
        var edited = finalized
        edited.title = "Later title"
        edited.contentRange = nil

        let merged = RecordingController.mergingFinalization(finalized, into: edited)

        XCTAssertEqual(merged.title, edited.title)
        XCTAssertNil(merged.contentRange, "an explicit later boundary reset must not be restored from stale state")
        XCTAssertEqual(merged.endedAt, edited.endedAt)
        XCTAssertEqual(merged.recordedDuration, edited.recordedDuration)
    }

    func testDeletingFailedFinalizationDiscardsTheRetry() throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try storage.deleteMeeting(meeting)
        let jobs = PipelineJobStore(databaseURL: storage.rootURL.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        let controller = RecordingController(storage: storage,
            settingsStore: SettingsStore(initialSettings: automaticProcessingSettings()),
            audioMonitor: AudioSourceMonitor(), pipeline: pipeline, isInteractive: { false },
            onError: { _ in }, onMeetingFinished: { _ in })

        XCTAssertFalse(controller.finalize(meeting, process: true, deferProcessing: true))
        controller.forgetFinalization(meetingIDs: [meeting.id])
        XCTAssertTrue(controller.prepareForTermination())
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
        XCTAssertNil(jobs.job(meetingID: meeting.id))
    }

    func testNoRecordingStartsOnceTheSaveForQuitHasSucceeded() {
        let controller = makeController()

        XCTAssertTrue(controller.prepareForTermination())
        controller.start(systemAudioPolicy: .microphoneOnly)

        XCTAssertTrue(controller.isTerminating)
        XCTAssertEqual(controller.status, .idle)
        XCTAssertTrue(controller.prepareForTermination())
    }

    func testStoppedRecordingIsPublishedOnlyAfterItsAudioIsSettled() async throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic, .system], primarySeconds: 6, recoverySeconds: 6)
        let jobs = PipelineJobStore(databaseURL: storage.rootURL.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        pipeline.setCaptureActive(true)
        var finished: [Meeting] = []
        let controller = makeSettlingController(storage: storage, pipeline: pipeline) { finished.append($0) }

        controller.settle(meeting, contentEndedAt: meeting.startedAt.addingTimeInterval(4), process: true)

        XCTAssertEqual(controller.status, .idle, "another recording can start at once")
        XCTAssertEqual(controller.settlingMeetings.map(\.id), [meeting.id])
        XCTAssertTrue(finished.isEmpty, "the caller must not wait for the audio to be decoded")
        XCTAssertNil(try storage.savedMeeting(for: meeting).endedAt, "an unsettled recording is still recoverable")
        XCTAssertNil(jobs.job(meetingID: meeting.id), "nothing may process audio that is not settled")

        await controller.waitForSettlements()

        XCTAssertTrue(controller.settlingMeetings.isEmpty)
        XCTAssertEqual(finished.map(\.id), [meeting.id])
        let saved = try storage.savedMeeting(for: meeting)
        XCTAssertNotNil(saved.endedAt)
        XCTAssertTrue(saved.hasSystemTrack)
        XCTAssertEqual(saved.recordedDuration ?? 0, 6, accuracy: 0.2)
        XCTAssertEqual(saved.contentRange, .init(start: 0, end: 4))
        XCTAssertNotNil(jobs.job(meetingID: meeting.id))
        XCTAssertEqual(try recoveryFiles(in: folder), [])
    }

    func testQuittingRightAfterStopSavesTheRecordingOnceBeforeReturning() async throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic], primarySeconds: 6, recoverySeconds: 6)
        let jobs = PipelineJobStore(databaseURL: storage.rootURL.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        var finished: [Meeting] = []
        let controller = makeSettlingController(storage: storage, pipeline: pipeline) { finished.append($0) }

        controller.settle(meeting, process: true)
        XCTAssertTrue(controller.prepareForTermination())

        XCTAssertEqual(finished.map(\.id), [meeting.id])
        let saved = try storage.savedMeeting(for: meeting)
        XCTAssertEqual(saved.recordedDuration ?? 0, 6, accuracy: 0.2)
        XCTAssertFalse(saved.hasSystemTrack)
        XCTAssertNotNil(jobs.job(meetingID: meeting.id))
        XCTAssertFalse(pipeline.hasActiveWork, "processing is left for the next launch")
        XCTAssertEqual(try recoveryFiles(in: folder), [])
        await controller.waitForSettlements()
        XCTAssertEqual(finished.count, 1)
    }

    func testQuittingDoesNotQueueARecordingStoppedWithoutProcessing() throws {
        let (storage, meeting) = try makeFinalizationFixture()
        try writeRecording(to: meeting.folderURL(in: storage), tracks: [.mic], primarySeconds: 1, recoverySeconds: 1)
        let jobs = PipelineJobStore(databaseURL: storage.rootURL.appendingPathComponent("jobs.sqlite"))
        let pipeline = ProcessingPipeline(storage: storage, jobStore: jobs, settings: { AppSettings() })
        let controller = makeSettlingController(storage: storage, pipeline: pipeline) { _ in }

        controller.settle(meeting, process: false)

        XCTAssertTrue(controller.prepareForTermination())
        XCTAssertNil(jobs.job(meetingID: meeting.id))
    }

    func testIncompletePrimaryKeepsItsRecoveryCopyWhenSettled() async throws {
        for truncated in [false, true] {
            let (storage, meeting) = try makeFinalizationFixture()
            let folder = meeting.folderURL(in: storage)
            try writeRecording(to: folder, tracks: [.mic, .system], primarySeconds: truncated ? 6 : 1, recoverySeconds: 6)
            if truncated {
                let primary = MeetingAudioFiles.primaryURL(for: .mic, in: folder)
                let whole = try Data(contentsOf: primary)
                try whole.prefix(whole.count / 2).write(to: primary)
            }
            let controller = makeSettlingController(
                storage: storage, pipeline: ProcessingPipeline(storage: storage, settings: { AppSettings() })) { _ in }

            controller.settle(meeting, process: false)
            await controller.waitForSettlements()

            XCTAssertEqual(try storage.savedMeeting(for: meeting).recordedDuration ?? 0, 6, accuracy: 0.2)
            XCTAssertTrue(try recoveryFiles(in: folder).contains("mic.live.recovery"))
            let source = try XCTUnwrap(MeetingAudioFiles.transcribableURL(for: .mic, in: folder))
            XCTAssertNotEqual(source, MeetingAudioFiles.primaryURL(for: .mic, in: folder))
            XCTAssertEqual(AudioFileInspector.fullyDecodedDuration(at: source) ?? 0, 6, accuracy: 0.2)
        }
    }

    func testKilledBeforeSettlementIsRecoveredAtLaunchAndCleanedUpLater() throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic, .system], primarySeconds: 6, recoverySeconds: 6)
        XCTAssertFalse(try recoveryFiles(in: folder).isEmpty)

        let recovered = try XCTUnwrap(StorageManager(rootURL: storage.rootURL).loadMeetings().first)

        XCTAssertEqual(recovered.id, meeting.id)
        XCTAssertNotNil(recovered.endedAt)
        XCTAssertTrue(recovered.hasSystemTrack)
        XCTAssertEqual(recovered.recordedDuration ?? 0, 6, accuracy: 0.2)
        XCTAssertEqual(MissingTranscription.reason(for: recovered, folder: folder), .neverTranscribed,
                       "launch queues it, and transcription ends with the same cleanup")
        MeetingAudioFiles.removeRedundantRecoveryFiles(in: folder)
        XCTAssertEqual(try recoveryFiles(in: folder), [])
    }

    func testBackToBackStopsSettleInOrderAndASaveFailureCanBeRetried() async throws {
        let (storage, first) = try makeFinalizationFixture()
        var second = try storage.createMeetingFolder(title: "Second synthetic recording", appName: "Fixture")
        second.endedAt = second.startedAt.addingTimeInterval(60)
        let folder = first.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic], primarySeconds: 2, recoverySeconds: 2)
        try writeRecording(to: second.folderURL(in: storage), tracks: [.system], primarySeconds: 2, recoverySeconds: 2)
        let metadata = folder.appendingPathComponent("meta.json")
        try FileManager.default.removeItem(at: metadata)
        try FileManager.default.createDirectory(at: metadata, withIntermediateDirectories: false)
        var finished: [Meeting] = []
        var errors: [String] = []
        let controller = makeSettlingController(
            storage: storage, pipeline: ProcessingPipeline(storage: storage, settings: { AppSettings() }),
            onError: { errors.append($0) }) { finished.append($0) }

        controller.settle(first, process: false)
        controller.settle(second, process: false)
        await controller.waitForSettlements()

        XCTAssertEqual(finished.map(\.id), [first.id, second.id])
        XCTAssertEqual(errors.count, 1)
        XCTAssertTrue(try storage.savedMeeting(for: second).hasSystemTrack)
        XCTAssertFalse(controller.prepareForTermination())
        try FileManager.default.removeItem(at: metadata)
        XCTAssertTrue(controller.prepareForTermination())
        XCTAssertEqual(try storage.savedMeeting(for: first).recordedDuration ?? 0, 2, accuracy: 0.2)
    }

    func testFolderRemovedWhileSettlingIsReportedAndForgotten() async throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic], primarySeconds: 6, recoverySeconds: 6)
        var errors: [String] = []
        let controller = makeSettlingController(
            storage: storage, pipeline: ProcessingPipeline(storage: storage, settings: { AppSettings() }),
            onError: { errors.append($0) }) { _ in }

        controller.settle(meeting, process: false)
        for _ in 0..<50 where FileManager.default.fileExists(atPath: folder.path) {
            try? FileManager.default.removeItem(at: folder)
        }
        await controller.waitForSettlements()

        XCTAssertTrue(errors.contains { $0.contains("details could not be saved") })
        controller.forgetFinalization(meetingIDs: [meeting.id])
        XCTAssertTrue(controller.prepareForTermination())
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
    }

    func testDeletingARecordingThatIsStillSettlingRemovesItOnceItIsSettled() async throws {
        let (storage, meeting) = try makeFinalizationFixture()
        let folder = meeting.folderURL(in: storage)
        try writeRecording(to: folder, tracks: [.mic], primarySeconds: 6, recoverySeconds: 6)
        let app = AppState(storage: storage)
        app.pipeline.setCaptureActive(true)

        app.recording.settle(meeting, process: true)
        XCTAssertEqual(app.settlingMeetings.map(\.id), [meeting.id])
        await app.deleteMeetings([meeting.id]).value

        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
        XCTAssertTrue(app.settlingMeetings.isEmpty)
        XCTAssertTrue(app.meetings.isEmpty)
        XCTAssertNil(app.pipelineJobStore.job(meetingID: meeting.id))
        XCTAssertNil(app.pipeline.stages[meeting.id])
        XCTAssertTrue(app.recording.prepareForTermination())
    }

    func testDeletingASettlingAndASavedMeetingTogetherRemovesBothAndKeepsTheRest() async throws {
        let (storage, saved) = try makeFinalizationFixture()
        let app = AppState(storage: storage)
        app.pipeline.setCaptureActive(true)
        var others: [Meeting] = []
        for title in ["Kept", "Settling"] {
            var meeting = try storage.createMeetingFolder(title: title, appName: "Fixture")
            meeting.endedAt = meeting.startedAt.addingTimeInterval(60)
            others.append(meeting)
        }
        for meeting in [saved] + others {
            try writeRecording(to: meeting.folderURL(in: storage), tracks: [.mic], primarySeconds: 6, recoverySeconds: 6)
        }
        app.recording.settle(saved, process: true)
        app.recording.settle(others[0], process: true)
        await app.recording.waitForSettlements()
        XCTAssertEqual(Set(app.meetings.map(\.id)), [saved.id, others[0].id])

        app.recording.settle(others[1], process: true)
        await app.deleteMeetings([saved.id, others[1].id]).value

        XCTAssertEqual(app.meetings.map(\.id), [others[0].id])
        for meeting in [saved, others[1]] {
            XCTAssertFalse(FileManager.default.fileExists(atPath: meeting.folderURL(in: storage).path))
            XCTAssertNil(app.pipelineJobStore.job(meetingID: meeting.id))
        }
        XCTAssertTrue(FileManager.default.fileExists(atPath: others[0].folderURL(in: storage).path))
        XCTAssertNotNil(app.pipelineJobStore.job(meetingID: others[0].id))
    }

    private func makeSettlingController(storage: StorageManager, pipeline: ProcessingPipeline,
                                        onError: @escaping (String) -> Void = { _ in },
                                        onMeetingFinished: @escaping (Meeting) -> Void) -> RecordingController {
        RecordingController(storage: storage,
            settingsStore: SettingsStore(initialSettings: automaticProcessingSettings()),
            audioMonitor: AudioSourceMonitor(), pipeline: pipeline, isInteractive: { false },
            onError: { if let error = $0 { onError(error) } }, onMeetingFinished: onMeetingFinished)
    }

    private func recoveryFiles(in folder: URL) throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { $0.contains(".live.") }.sorted()
    }

    private func writeRecording(to folder: URL, tracks: [MeetingAudioFiles.Track],
                                primarySeconds: Int, recoverySeconds: Int) throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1))
        let second = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 16_000))
        second.frameLength = 16_000
        second.floatChannelData?[0].update(repeating: 0.2, count: 16_000)
        for track in tracks {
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

    private func makeFinalizationFixture() throws -> (StorageManager, Meeting) {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("finalization-\(UUID())")
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let storage = StorageManager(rootURL: root)
        var meeting = try storage.createMeetingFolder(title: "Synthetic recording", appName: "Fixture")
        meeting.endedAt = meeting.startedAt.addingTimeInterval(60)
        return (storage, meeting)
    }

    private func automaticProcessingSettings() -> AppSettings {
        var settings = AppSettings()
        settings.autoTranscribe = true
        settings.autoSummarize = true
        return settings
    }

    private func makeController() -> RecordingController {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("recording-controller-\(UUID().uuidString)",
                                    isDirectory: true)
        let storage = StorageManager(rootURL: root)
        return RecordingController(
            storage: storage,
            settingsStore: SettingsStore(initialSettings: AppSettings()),
            audioMonitor: AudioSourceMonitor(),
            pipeline: ProcessingPipeline(storage: storage, settings: { AppSettings() }),
            isInteractive: { false },
            onError: { message in
                if let message { XCTFail("unexpected error surfaced: \(message)") }
            },
            onMeetingFinished: { _ in XCTFail("no meeting should finish") })
    }

    private var teamsApp: MeetingDetector.DetectedApp {
        MeetingDetector.DetectedApp(
            name: "Teams",
            bundleID: "com.microsoft.teams2",
            pid: 100)
    }

    func testStartsIdleWithZeroElapsedTimer() {
        let controller = makeController()

        XCTAssertFalse(controller.isRecording)
        XCTAssertFalse(controller.isStarting)
        XCTAssertNil(controller.currentMeeting)
        XCTAssertEqual(controller.elapsed, 0)
        XCTAssertEqual(controller.menuBarTimer, "00:00")
    }

    func testIdleMemoryHealthSnapshotReportsIdleRecorders() {
        let snapshot = makeController().memoryHealthSnapshot()

        XCTAssertFalse(snapshot.isRecording)
        XCTAssertEqual(snapshot.microphoneStatus, "Idle")
        XCTAssertEqual(snapshot.systemAudioStatus, "Idle")
        XCTAssertEqual(snapshot.microphoneDroppedBuffers, 0)
        XCTAssertEqual(snapshot.systemAudioDroppedBuffers, 0)
        XCTAssertNil(snapshot.lastRecoveryAt)
    }

    func testHealthReportsSilenceAfterPreviouslyAudibleSystemAudio() {
        let now = Date(timeIntervalSince1970: 1_000)
        XCTAssertEqual(health(at: now, lastAudible: now).systemAudioStatus, "Receiving audio")
        XCTAssertEqual(health(at: now, lastAudible: now.addingTimeInterval(-11)).systemAudioStatus, "Silent")
        XCTAssertEqual(health(at: now, lastAudible: nil).systemAudioStatus, "Silent")
    }

    func testHealthReportsAMicrophoneThatWritesOnlySilence() {
        let now = Date(timeIntervalSince1970: 1_000)
        XCTAssertEqual(health(at: now).microphoneStatus, "Receiving audio")
        XCTAssertEqual(health(at: now, micSignalAge: nil).microphoneStatus, "Receiving silence")
        XCTAssertEqual(health(at: now, micSignalAge: 11).microphoneStatus, "Receiving silence")
        XCTAssertEqual(health(at: now, micWrite: now.addingTimeInterval(-11), micSignalAge: nil).microphoneStatus,
                       "No recent audio", "no buffers at all stays a stall, not silence")
    }

    func testHealthKeepsSourceLossIndependentOfTheOtherSource() {
        let now = Date(timeIntervalSince1970: 1_000)
        let staleMic = health(at: now, micWrite: now.addingTimeInterval(-11), lastAudible: now)
        XCTAssertEqual(staleMic.microphoneStatus, "No recent audio")
        XCTAssertEqual(staleMic.systemAudioStatus, "Receiving audio")

        let staleSystem = health(at: now, systemWrite: now.addingTimeInterval(-11), lastAudible: now)
        XCTAssertEqual(staleSystem.microphoneStatus, "Receiving audio")
        XCTAssertEqual(staleSystem.systemAudioStatus, "No recent audio")
        XCTAssertEqual(health(at: now, engineRunning: false).microphoneStatus, "Stopped")
        XCTAssertEqual(health(at: now, attached: false).systemAudioStatus, "Not attached")
    }

    func testHealthExposesRecoveryAndDegradationEvenWithRecentWrites() {
        let now = Date(timeIntervalSince1970: 1_000)
        let recovering = health(at: now, recovery: .recovering(attempt: 2))
        XCTAssertEqual(recovering.microphoneStatus, "Recovering (attempt 2)")
        XCTAssertEqual(recovering.lastRecoveryAt, now)
        XCTAssertEqual(recovering.microphoneDroppedBuffers, 3)
        XCTAssertEqual(recovering.systemAudioDroppedBuffers, 2)
        XCTAssertEqual(health(at: now, recovery: .degraded(errorDescription: "Input unavailable"))
            .microphoneStatus, "Degraded: Input unavailable")
    }

    func testHealthDoesNotPresentUnstartedSourcesAsReceiving() {
        let now = Date(timeIntervalSince1970: 1_000)
        let snapshot = RecordingMemoryHealthSnapshot.recording(
            microphone: .init(duration: 0, lastAudioWriteAt: nil, lastSignalAt: nil, isEngineRunning: true,
                              droppedBufferCount: 0, recoveryState: .healthy),
            system: .init(duration: 0, audibleDuration: 0, framesSinceAttach: 0,
                          lastAudioWriteAt: nil, lastAudibleWriteAt: nil, capturedPID: 42,
                          lastRMSLevel: 0, peakRMSLevel: 0, droppedBufferCount: 0),
            hasSystemTarget: true, lastRecoveryAt: nil, at: now)
        XCTAssertEqual(snapshot.microphoneStatus, "Waiting for audio")
        XCTAssertEqual(snapshot.systemAudioStatus, "Waiting for audio")
    }

    func testSystemLevelExpiresAndDoesNotReuseHistoricalPeak() {
        let now = Date(timeIntervalSince1970: 1_000)
        XCTAssertEqual(health(at: now, rms: 0.01).systemAudioLevel ?? -1, 1.0 / 3, accuracy: 0.001)
        XCTAssertEqual(health(at: now, rms: 0).systemAudioLevel, 0)
        XCTAssertNil(health(at: now, systemWrite: now.addingTimeInterval(-2), rms: 0.5).systemAudioLevel)
        XCTAssertNil(health(at: now, attached: false, rms: 0.5).systemAudioLevel)
        XCTAssertNil(health(at: now, rms: .nan).systemAudioLevel)
    }

    private func health(
        at now: Date,
        micWrite: Date? = nil,
        micSignalAge: TimeInterval? = 0,
        systemWrite: Date? = nil,
        lastAudible: Date? = nil,
        engineRunning: Bool = true,
        attached: Bool = true,
        recovery: MicRecorder.RecoveryState = .healthy,
        rms: Float = 0
    ) -> RecordingMemoryHealthSnapshot {
        let micWrite = micWrite ?? now
        return .recording(
            microphone: .init(duration: 30, lastAudioWriteAt: micWrite,
                              lastSignalAt: micSignalAge.map { micWrite.addingTimeInterval(-$0) },
                              isEngineRunning: engineRunning, droppedBufferCount: 3, recoveryState: recovery),
            system: .init(duration: 30, audibleDuration: 20, framesSinceAttach: 48_000,
                          lastAudioWriteAt: systemWrite ?? now, lastAudibleWriteAt: lastAudible,
                          capturedPID: 42, lastRMSLevel: rms, peakRMSLevel: 0.5, droppedBufferCount: 2),
            hasSystemTarget: attached, lastRecoveryAt: now, at: now)
    }

    func testStopWhileIdleIsANoOp() {
        let controller = makeController()

        controller.stop()

        XCTAssertFalse(controller.isRecording)
        XCTAssertNil(controller.currentMeeting)
    }

    func testPrepareForTerminationFromIdleKeepsControllerIdle() {
        let controller = makeController()

        XCTAssertTrue(controller.prepareForTermination())

        XCTAssertFalse(controller.isRecording)
        XCTAssertNil(controller.currentMeeting)
    }

    func testExplicitRecordNowBypassesCalendarRepeatCooldown() {
        let now = Date(timeIntervalSince1970: 10_000)
        XCTAssertFalse(RecordingController.shouldSuppressCalendarRepeat(
            source: "ui",
            eventID: "event-1",
            lastEventID: "event-1",
            lastEndedAt: now.addingTimeInterval(-1),
            now: now,
            cooldown: 300))
        XCTAssertFalse(RecordingController.shouldSuppressCalendarRepeat(
            source: "menubar",
            eventID: "event-1",
            lastEventID: "event-1",
            lastEndedAt: now.addingTimeInterval(-1),
            now: now,
            cooldown: 300))
    }

    func testAutomaticCalendarRepeatStillRespectsCooldown() {
        let now = Date(timeIntervalSince1970: 10_000)
        XCTAssertTrue(RecordingController.shouldSuppressCalendarRepeat(
            source: "detector",
            eventID: "event-1",
            lastEventID: "event-1",
            lastEndedAt: now.addingTimeInterval(-1),
            now: now,
            cooldown: 300))
        XCTAssertTrue(RecordingController.shouldSuppressCalendarRepeat(
            source: "audio-monitor",
            eventID: "event-1",
            lastEventID: "event-1",
            lastEndedAt: now.addingTimeInterval(-1),
            now: now,
            cooldown: 300))
    }

    func testMicrophoneOnlyPolicyNeverResolvesASystemAudioApp() {
        var fallbackWasCalled = false

        let app = RecordingSystemAudioPolicy.microphoneOnly.captureApp(
            detectedApp: teamsApp,
            fallback: {
                fallbackWasCalled = true
                return teamsApp
            })

        XCTAssertNil(app)
        XCTAssertFalse(fallbackWasCalled)
        XCTAssertEqual(HeadlessCommandRunner.recordSystemAudioPolicy, .microphoneOnly)
    }

    func testMeetingAudioPolicyUsesFallbackOnlyWhenNoAppWasDetected() {
        var fallbackCalls = 0
        let policy = RecordingSystemAudioPolicy.meetingAppWhenAvailable

        XCTAssertEqual(policy.captureApp(
            detectedApp: teamsApp,
            fallback: {
                fallbackCalls += 1
                return nil
            }), teamsApp)
        XCTAssertEqual(fallbackCalls, 0)

        XCTAssertEqual(policy.captureApp(
            detectedApp: nil,
            fallback: {
                fallbackCalls += 1
                return teamsApp
            }), teamsApp)
        XCTAssertEqual(fallbackCalls, 1)
    }

    func testZeroBufferAttachmentExcludesCurrentPIDFromRecovery() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 200, audibleDuration: 0)
        ledger.retire(200)
        XCTAssertEqual(ledger.retiredPIDs, [200])

        XCTAssertTrue(SystemAudioRecoveryCandidatePolicy.shouldRetrySamePID(
            framesSinceAttach: 0,
            audibleDuration: 30,
            minimumAudibleDuration: 1))
        XCTAssertFalse(SystemAudioRecoveryCandidatePolicy.shouldRetrySamePID(
            framesSinceAttach: 1,
            audibleDuration: 30,
            minimumAudibleDuration: 1))
    }

    func testSamePIDRetryBudgetIsConsumedBeforeTheAttemptOutcome() {
        var budget = SystemAudioSamePIDRetryBudget()

        XCTAssertTrue(budget.beginRetry())
        XCTAssertEqual(budget.attempts, 1)
        XCTAssertTrue(budget.beginRetry())
        XCTAssertEqual(budget.attempts, SystemAudioSamePIDRetryBudget.maximumAttempts)
        XCTAssertFalse(budget.beginRetry(), "failed reattachments must remain bounded")

        budget.reset()
        XCTAssertTrue(budget.canRetry)
        XCTAssertEqual(budget.attempts, 0)
    }

    func testWithdrawsSilentSystemAudioWarningOnlyOnceATrackExists() {
        let audible = AudioFileInspector.minimumTranscribableDuration

        XCTAssertTrue(RecordingController.shouldWithdrawSilentSystemAudioWarning(
            hasWarned: true, audibleDuration: audible))
        XCTAssertTrue(RecordingController.shouldWithdrawSilentSystemAudioWarning(
            hasWarned: true, audibleDuration: audible * 10))

        XCTAssertFalse(RecordingController.shouldWithdrawSilentSystemAudioWarning(
            hasWarned: true, audibleDuration: 0))
        XCTAssertFalse(RecordingController.shouldWithdrawSilentSystemAudioWarning(
            hasWarned: true, audibleDuration: audible / 2))

        XCTAssertFalse(RecordingController.shouldWithdrawSilentSystemAudioWarning(
            hasWarned: false, audibleDuration: audible * 10))
    }

    func testSilentSystemAudioWarningWarnReattachWarnTransition() {
        var warning = SilentSystemAudioWarningState()

        XCTAssertTrue(warning.present())
        XCTAssertTrue(warning.isPresented)
        XCTAssertFalse(warning.present(), "the same target must warn only once")

        XCTAssertTrue(warning.withdraw(), "reattach must withdraw the visible warning")
        XCTAssertFalse(warning.isPresented)
        XCTAssertFalse(warning.withdraw(), "withdrawal must be idempotent")

        XCTAssertTrue(warning.present(), "a silent replacement may surface a fresh warning")
    }

    func testSilentSystemAudioWarningSurvivesStopUntilNextCaptureStarts() {
        var warning = SilentSystemAudioWarningState()

        XCTAssertTrue(warning.present())
        XCTAssertTrue(warning.isPresented, "stop deliberately preserves a true warning")
        XCTAssertTrue(warning.withdraw(), "the next capture start retires the old warning")
        XCTAssertFalse(warning.isPresented)
    }

    private var minimumAudible: TimeInterval { AudioFileInspector.minimumTranscribableDuration }

    func testProofIsAttributedToTheTapThatEarnedIt() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        ledger.observe(pid: 8430, audibleDuration: 132.76, minimum: minimumAudible)
        XCTAssertEqual(ledger.provenPID, 8430)

        ledger.attached(to: 8449, audibleDuration: 132.76)
        ledger.observe(pid: 8449, audibleDuration: 132.76, minimum: minimumAudible)
        XCTAssertEqual(ledger.provenPID, 8430)

        ledger.observe(pid: 8449, audibleDuration: 140, minimum: minimumAudible)
        XCTAssertEqual(ledger.provenPID, 8449)
    }

    func testProvenTapWaitsOutAnOrdinaryPause() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        XCTAssertEqual(ledger.silenceGrace(for: 8430, ordinary: 8, proven: 90), 8)

        ledger.observe(pid: 8430, audibleDuration: 12, minimum: minimumAudible)
        XCTAssertEqual(ledger.silenceGrace(for: 8430, ordinary: 8, proven: 90), 90)
        XCTAssertEqual(ledger.silenceGrace(for: 8449, ordinary: 8, proven: 90), 8)
    }

    func testProvenTapDoesNotWaitForLongGraceWhenSiblingIsEmitting() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        ledger.observe(pid: 8430, audibleDuration: 12, minimum: minimumAudible)

        XCTAssertEqual(ledger.silenceGrace(
            for: 8430,
            ordinary: 8,
            proven: 90,
            activelyEmittingAlternative: true), 8)
        XCTAssertEqual(ledger.silenceGrace(
            for: 8430,
            ordinary: 8,
            proven: 90,
            activelyEmittingAlternative: false), 90)
    }

    func testARetiredTapIsNeverHandedBack() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        ledger.observe(pid: 8430, audibleDuration: 132.76, minimum: minimumAudible)

        ledger.attached(to: 8449, audibleDuration: 132.76)
        ledger.retire(8449)
        XCTAssertEqual(ledger.retiredPIDs, [8449])
        XCTAssertEqual(ledger.provenPID, 8430)

        ledger.attached(to: 8430, audibleDuration: 132.76)
        XCTAssertEqual(ledger.retiredPIDs, [8449])
    }

    func testRetiringClearsStandingAndAttachingRestoresEligibility() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        ledger.observe(pid: 8430, audibleDuration: 20, minimum: minimumAudible)
        ledger.retire(8430)
        XCTAssertNil(ledger.provenPID)
        XCTAssertEqual(ledger.silenceGrace(for: 8430, ordinary: 8, proven: 90), 8)

        ledger.attached(to: 8430, audibleDuration: 20)
        XCTAssertTrue(ledger.retiredPIDs.isEmpty)
    }

    func testLedgerResetForgetsEverything() {
        var ledger = SystemAudioTapLedger()
        ledger.attached(to: 8430, audibleDuration: 0)
        ledger.observe(pid: 8430, audibleDuration: 20, minimum: minimumAudible)
        ledger.retire(8449)
        ledger.reset()
        XCTAssertEqual(ledger, SystemAudioTapLedger())
        XCTAssertNil(ledger.provenPID)
        XCTAssertTrue(ledger.retiredPIDs.isEmpty)
    }
}
