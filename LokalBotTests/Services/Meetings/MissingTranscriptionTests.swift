import AVFoundation
import XCTest
@testable import LokalBot

final class MissingTranscriptionTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("missing-transcription-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: root)
    }

    private enum Audio: CaseIterable {
        case none, readable, unreadable, longerPreview, systemOnly, journalOnly, journalBesidePrimary
    }

    private enum Text: CaseIterable {
        case missing, empty, corrupt, saved, mergedGap, repairedGap, corruptMergedGap
    }

    private enum Shape: CaseIterable {
        case finished, tooShort, mergedSource, recording
    }

    private func writeAudio(to url: URL, seconds: Double) throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 8_000, channels: 1))
        let file = try AVAudioFile(forWriting: url, settings: format.settings)
        try file.write(from: silence(format, seconds: seconds))
    }

    private func silence(_ format: AVAudioFormat, seconds: Double) throws -> AVAudioPCMBuffer {
        let count = AVAudioFrameCount(seconds * format.sampleRate)
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: count))
        buffer.frameLength = count
        return buffer
    }

    private func writeJournal(for track: MeetingAudioFiles.Track, in folder: URL) throws {
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 8_000, channels: 1))
        let journal = try AudioRecoveryJournal(
            previewURL: MeetingAudioFiles.recoveryURL(for: track, in: folder), format: format)
        for _ in 0..<3 { try journal.append(silence(format, seconds: 2)) }
        journal.close()
    }

    private func write(_ audio: Audio, in folder: URL) throws {
        let mic = MeetingAudioFiles.primaryURL(for: .mic, in: folder)
        switch audio {
        case .none: break
        case .readable: try writeAudio(to: MeetingAudioFiles.portableURL(for: .mic, in: folder), seconds: 1)
        case .unreadable: try Data("not audio".utf8).write(to: mic)
        case .longerPreview:
            try Data("not audio".utf8).write(to: mic)
            try writeAudio(to: MeetingAudioFiles.recoveryURL(for: .mic, in: folder), seconds: 2)
        case .systemOnly: try writeAudio(to: MeetingAudioFiles.portableURL(for: .system, in: folder), seconds: 1)
        case .journalOnly: try writeJournal(for: .mic, in: folder)
        case .journalBesidePrimary:
            try writeAudio(to: MeetingAudioFiles.portableURL(for: .mic, in: folder), seconds: 1)
            try writeJournal(for: .mic, in: folder)
        }
    }

    private func write(_ text: Text, in folder: URL) throws {
        let transcript = folder.appendingPathComponent("transcript.json")
        let saved = try JSONEncoder().encode(Transcript(
            segments: [.init(start: 41, end: 58, speaker: "them", text: "words")], engine: "test"))
        switch text {
        case .missing: break
        case .empty: try Data().write(to: transcript)
        case .corrupt, .corruptMergedGap: try Data("{".utf8).write(to: transcript)
        case .saved, .mergedGap, .repairedGap: try saved.write(to: transcript)
        }
        if [.mergedGap, .repairedGap, .corruptMergedGap].contains(text) {
            try JSONSerialization.data(withJSONObject: ["sources": [["duration": 40.0], ["duration": 20.0]]])
                .write(to: folder.appendingPathComponent("merge-manifest.json"))
        }
        if text == .repairedGap { try MissingTranscription.markGapRepairRequested(in: folder) }
    }

    private func meeting(_ shape: Shape) -> Meeting {
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        var meeting = Meeting(id: UUID(), title: "Standup", appName: "Meet", startedAt: start,
                              endedAt: start.addingTimeInterval(60), relativePath: "meetings/standup")
        meeting.recordedDuration = 60
        switch shape {
        case .finished: break
        case .tooShort: meeting.recordedDuration = 3
        case .mergedSource: meeting.mergedIntoMeetingID = UUID()
        case .recording: meeting.endedAt = nil
        }
        return meeting
    }

    private func audioFirstReason(for meeting: Meeting, folder: URL) -> MissingTranscription.Reason? {
        guard meeting.mergedIntoMeetingID == nil, meeting.endedAt != nil,
              (meeting.recordedDuration ?? meeting.duration ?? 0) >= MissingTranscription.minimumRecordingSeconds,
              MeetingAudioFiles.Track.allCases.contains(where: { MeetingAudioFiles.readableURL(for: $0, in: folder) != nil })
        else { return nil }
        guard FileManager.default.fileExists(atPath: folder.appendingPathComponent("transcript.json").path)
        else { return .neverTranscribed }
        return MissingTranscription.hasMergedSourceGap(in: folder) ? .mergedGap : nil
    }

    private func files(in folder: URL) throws -> [String] {
        try FileManager.default.subpathsOfDirectory(atPath: folder.path).sorted()
    }

    func testEveryKindOfMeetingGetsTheAnswerAndFilesItGotWhenAudioWasOpenedFirst() throws {
        var reasons: [MissingTranscription.Reason?: Int] = [:]
        for audio in Audio.allCases {
            for text in Text.allCases {
                for shape in Shape.allCases {
                    let name = "\(audio)-\(text)-\(shape)"
                    let folder = root.appendingPathComponent(name), copy = root.appendingPathComponent("\(name)-copy")
                    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                    try write(audio, in: folder)
                    try write(text, in: folder)
                    try FileManager.default.copyItem(at: folder, to: copy)
                    let meeting = meeting(shape)
                    let expected = audioFirstReason(for: meeting, folder: copy)
                    let reason = MissingTranscription.reason(for: meeting, folder: folder)
                    XCTAssertEqual(reason, expected, name)
                    XCTAssertEqual(try files(in: folder), try files(in: copy), name)
                    XCTAssertEqual(MeetingAudioFiles.recoveryNeedsAttention(in: folder),
                                   MeetingAudioFiles.recoveryNeedsAttention(in: copy), name)
                    reasons[reason, default: 0] += 1
                }
            }
        }
        XCTAssertEqual(reasons[.neverTranscribed], 5)
        XCTAssertEqual(reasons[.mergedGap], 5)
    }

    func testAudioIsOpenedOnlyWhenATranscriptIsMissingOrHasAGap() throws {
        for text in Text.allCases {
            let folder = root.appendingPathComponent("\(text)")
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try write(text, in: folder)
            var opened: [MeetingAudioFiles.Track] = []
            _ = MissingTranscription.reason(for: meeting(.finished), folder: folder) { track, _ in
                opened.append(track)
                return false
            }
            XCTAssertEqual(opened, [.missing, .mergedGap].contains(text) ? [.mic, .system] : [], "\(text)")
        }
    }

    func testAJournalBesideATranscriptIsStillRebuiltAndKeptForReview() throws {
        try writeJournal(for: .mic, in: root)
        try write(.saved, in: root)
        let preview = MeetingAudioFiles.recoveryURL(for: .mic, in: root)
        XCTAssertTrue(MeetingAudioFiles.recoveryNeedsAttention(in: root))
        XCTAssertNil(MissingTranscription.reason(for: meeting(.finished), folder: root))
        XCTAssertFalse(MeetingAudioFiles.recoveryNeedsAttention(in: root))
        XCTAssertTrue(FileManager.default.fileExists(atPath: AudioRecoveryJournal.directory(for: preview).path))
        let rebuilt = try XCTUnwrap(AudioFileInspector.duration(at: AudioRecoveryJournal.recoveredURL(for: preview)))
        XCTAssertEqual(rebuilt, 6, accuracy: 0.01)
    }
}
