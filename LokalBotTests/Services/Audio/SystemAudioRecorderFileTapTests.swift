import AVFoundation
import XCTest
@testable import LokalBot

final class SystemAudioRecorderFileTapTests: XCTestCase {
    func testFileTapRecordsThroughTheRealWriter() throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("system-file-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("tone.wav")
        try MicRecorderFileInputTests.writeTone(to: source, seconds: 2)

        let tap = try FileSystemAudioTap(url: source, speed: 4)
        let recorder = SystemAudioRecorder(makeTap: { tap })
        let output = folder.appendingPathComponent("system.m4a")
        try recorder.start(capturingPID: ProcessInfo.processInfo.processIdentifier, writingTo: output)
        Thread.sleep(forTimeInterval: 1.0)
        let health = recorder.captureHealth()
        recorder.stop()

        XCTAssertGreaterThan(health.duration, 1.5)
        XCTAssertGreaterThan(health.audibleDuration, 0.5, "the tone is audible, so audible time is tracked")
        XCTAssertGreaterThan(try AVAudioFile(forReading: output).length, 0)
    }

    func testVirtualSpeakerRecordsWithoutAMeetingProcess() throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("virtual-speaker-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("tone.wav")
        let output = folder.appendingPathComponent("system.m4a")
        try MicRecorderFileInputTests.writeTone(to: source, seconds: 2)
        let tap = try FileSystemAudioTap(url: source, speed: 4)
        let recorder = SystemAudioRecorder(
            makeTap: { XCTFail("Virtual speaker capture must not create a process tap"); return tap },
            makeVirtualSpeakerTap: { tap })

        try recorder.startVirtualSpeaker(writingTo: output,
                                         previewTee: folder.appendingPathComponent("system-preview.caf"),
                                         timeline: nil)
        let deadline = Date().addingTimeInterval(2)
        while recorder.captureHealth().audibleDuration < 0.5, Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        let health = recorder.captureHealth()
        recorder.stop()

        XCTAssertGreaterThanOrEqual(health.audibleDuration, 0.5)
        XCTAssertEqual(health.capturedPID, 0)
        XCTAssertGreaterThan(try AVAudioFile(forReading: output).length, 0)
    }

    func testVirtualSpeakerReconnectAppendsToTheSameRecording() throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("virtual-speaker-reconnect-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("tone.wav")
        let output = folder.appendingPathComponent("system.m4a")
        let preview = folder.appendingPathComponent(AudioPreviewTee.systemFileName)
        try MicRecorderFileInputTests.writeTone(to: source, seconds: 2)
        var taps = try (0..<2).map { _ in try FileSystemAudioTap(url: source, speed: 4) }
        let recorder = SystemAudioRecorder(makeVirtualSpeakerTap: { taps.removeFirst() })

        try recorder.startVirtualSpeaker(writingTo: output, previewTee: preview, timeline: nil)
        defer { recorder.stop() }
        func waitForAudibleAudio(_ seconds: TimeInterval) {
            let deadline = Date().addingTimeInterval(2)
            while recorder.captureHealth().audibleDuration < seconds, Date() < deadline {
                Thread.sleep(forTimeInterval: 0.02)
            }
        }

        waitForAudibleAudio(0.25)
        let before = recorder.captureHealth()
        XCTAssertGreaterThanOrEqual(before.audibleDuration, 0.25)
        try recorder.reattachVirtualSpeaker()
        waitForAudibleAudio(before.audibleDuration + 0.25)
        let after = recorder.captureHealth()
        XCTAssertGreaterThanOrEqual(after.audibleDuration, before.audibleDuration + 0.25)
        XCTAssertGreaterThan(after.duration, before.duration)
        XCTAssertEqual(after.capturedPID, 0)
    }

    func testVirtualPlaybackPadsARequestLargerThanTheBacklog() {
        let buffer = VirtualSpeakerPlaybackBuffer()
        let input = [Float](repeating: 0.5, count: 7_000)
        input.withUnsafeBufferPointer { buffer.write($0.baseAddress!, frames: 3_500) }
        var left = [Float](repeating: .nan, count: 4_096)
        var right = left
        let received = left.withUnsafeMutableBufferPointer { left in
            right.withUnsafeMutableBufferPointer { right in
                buffer.render(left: left.baseAddress!, right: right.baseAddress!, frames: left.count)
            }
        }
        XCTAssertTrue(received)
        XCTAssertEqual(left, [Float](repeating: 0.5, count: 3_500) + [Float](repeating: 0, count: 596))
        XCTAssertEqual(right, left)
    }

    func testReattachToAMissingProcessKeepsTheCurrentCapture() throws {
        final class PickyTap: SystemAudioTap {
            private let base: FileSystemAudioTap
            init(_ base: FileSystemAudioTap) { self.base = base }
            func resolves(processID: pid_t) -> Bool { processID != 424_242 }
            func attach(processID: pid_t) throws -> AVAudioFormat { try base.attach(processID: processID) }
            func start(_ deliver: @escaping (UnsafePointer<AudioBufferList>, UnsafePointer<AudioTimeStamp>) -> Void) throws {
                try base.start(deliver)
            }
            func stopDelivery() { base.stopDelivery() }
            func destroy() { base.destroy() }
        }
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("system-reattach-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("tone.wav")
        try MicRecorderFileInputTests.writeTone(to: source, seconds: 4)

        var taps = [PickyTap(try FileSystemAudioTap(url: source, speed: 4)),
                    PickyTap(try FileSystemAudioTap(url: source, speed: 4))]
        let recorder = SystemAudioRecorder(makeTap: { taps.removeFirst() })
        try recorder.start(capturingPID: ProcessInfo.processInfo.processIdentifier,
                           writingTo: folder.appendingPathComponent("system.m4a"))
        Thread.sleep(forTimeInterval: 0.3)
        XCTAssertThrowsError(try recorder.reattach(capturingPID: 424_242))
        let before = recorder.captureHealth().framesSinceAttach
        Thread.sleep(forTimeInterval: 0.5)
        let after = recorder.captureHealth().framesSinceAttach
        recorder.stop()
        XCTAssertGreaterThan(after, before, "the original tap keeps delivering")
    }
}
