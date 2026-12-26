import Foundation

enum MissingTranscription {
    enum Reason: Equatable, Sendable {
        case neverTranscribed
        case mergedGap
    }

    static let gapRepairMarkerFileName = "transcript-gap-repair.json"
    static let minimumRecordingSeconds: TimeInterval = 5
    static let minimumGapSeconds: TimeInterval = 30

    static func reason(
        for meeting: Meeting, folder: URL,
        isReadable: (MeetingAudioFiles.Track, URL) -> Bool = { MeetingAudioFiles.readableURL(for: $0, in: $1) != nil }
    ) -> Reason? {
        guard meeting.mergedIntoMeetingID == nil, meeting.endedAt != nil else { return nil }
        let duration = meeting.recordedDuration ?? meeting.duration ?? 0
        guard duration >= minimumRecordingSeconds else { return nil }
        let transcriptURL = folder.appendingPathComponent("transcript.json")
        let reason: Reason
        if !FileManager.default.fileExists(atPath: transcriptURL.path) {
            reason = .neverTranscribed
        } else if hasMergedSourceGap(in: folder) {
            reason = .mergedGap
        } else {
            _ = try? AudioRecoveryJournal.recover(previewURL: MeetingAudioFiles.recoveryURL(for: .mic, in: folder))
            return nil
        }
        return MeetingAudioFiles.Track.allCases.contains { isReadable($0, folder) } ? reason : nil
    }

    static func hasMergedSourceGap(in folder: URL) -> Bool {
        let fileManager = FileManager.default
        guard !fileManager.fileExists(atPath: folder.appendingPathComponent(gapRepairMarkerFileName).path),
              let manifestData = try? Data(contentsOf: folder.appendingPathComponent("merge-manifest.json")),
              let manifest = try? JSONSerialization.jsonObject(with: manifestData) as? [String: Any],
              let sources = manifest["sources"] as? [[String: Any]],
              let transcriptData = try? Data(contentsOf: folder.appendingPathComponent("transcript.json")),
              let transcript = try? JSONDecoder().decode(Transcript.self, from: transcriptData)
        else { return false }
        var offset: TimeInterval = 0
        for source in sources {
            let duration = (source["duration"] as? Double) ?? 0
            defer { offset += max(0, duration) }
            guard duration >= minimumGapSeconds else { continue }
            let span = offset...(offset + duration)
            let covered = transcript.segments.contains { segment in
                segment.end > span.lowerBound && segment.start < span.upperBound
            }
            if !covered { return true }
        }
        return false
    }

    static func markGapRepairRequested(in folder: URL, at date: Date = Date()) throws {
        let data = try JSONSerialization.data(
            withJSONObject: ["requestedAt": ISO8601DateFormatter().string(from: date)])
        try data.write(to: folder.appendingPathComponent(gapRepairMarkerFileName), options: .atomic)
    }
}
