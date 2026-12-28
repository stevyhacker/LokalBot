import Foundation

enum MeetingAudioFiles {

    private static let completenessTolerance: TimeInterval = 0.1

    enum Track: String, CaseIterable {
        case mic
        case system

        var primaryFileName: String { "\(rawValue).m4a" }

        var portableFileName: String { "\(rawValue).wav" }

        var recoveryFileName: String {
            switch self {
            case .mic: AudioPreviewTee.micFileName
            case .system: AudioPreviewTee.systemFileName
            }
        }
    }

    static func primaryURL(for track: Track, in folder: URL) -> URL {
        folder.appendingPathComponent(track.primaryFileName)
    }

    static func recoveryURL(for track: Track, in folder: URL) -> URL {
        folder.appendingPathComponent(track.recoveryFileName)
    }

    static func portableURL(for track: Track, in folder: URL) -> URL {
        folder.appendingPathComponent(track.portableFileName)
    }

    static func readableURL(for track: Track, in folder: URL) -> URL? {
        preferredURL(for: track, in: folder, minimumDuration: 0)
    }

    static func transcribableURL(for track: Track, in folder: URL) -> URL? {
        preferredURL(for: track, in: folder,
                     minimumDuration: AudioFileInspector.minimumTranscribableDuration)
    }

    static func duration(for track: Track, in folder: URL) -> TimeInterval? {
        guard let url = readableURL(for: track, in: folder) else { return nil }
        return AudioFileInspector.duration(at: url)
    }

    static func longestDuration(in folder: URL) -> TimeInterval? {
        Track.allCases.compactMap { duration(for: $0, in: folder) }.max()
    }

    struct SettledAudio: Sendable, Equatable {
        var micDuration: TimeInterval?
        var systemDuration: TimeInterval?
        var hasSystemTrack = false

        var recordedDuration: TimeInterval? { [micDuration, systemDuration].compactMap { $0 }.max() }
    }

    static func settleStoppedRecording(in folder: URL, fileManager: FileManager = .default) -> SettledAudio {
        removeRedundantRecoveryFiles(in: folder, fileManager: fileManager)
        return SettledAudio(
            micDuration: duration(for: .mic, in: folder),
            systemDuration: duration(for: .system, in: folder),
            hasSystemTrack: transcribableURL(for: .system, in: folder) != nil)
    }

    static func removeRedundantRecoveryFiles(in folder: URL, fileManager: FileManager = .default) {
        for track in Track.allCases where hasRecoveryFiles(for: track, in: folder) {
            let primary = primaryURL(for: track, in: folder)
            let preview = recoveryURL(for: track, in: folder)
            let journalDir = AudioRecoveryJournal.directory(for: preview)
            let existingRecovered = AudioRecoveryJournal.recoveredURL(for: preview)
            try? fileManager.removeItem(at: retiredJournalURL(for: preview))
            let hasJournal = FileManager.default.fileExists(atPath: journalDir.path)
            if let complete = AudioFileInspector.fullyDecodedDuration(at: primary), complete > 0 {
                let previewDuration = AudioFileInspector.duration(at: preview)
                let existingRecoveredDuration = AudioFileInspector.duration(at: existingRecovered)
                if !hasJournal {
                    let durations = [previewDuration, existingRecoveredDuration].compactMap { $0 }
                    guard durations.allSatisfy({ $0 <= complete + completenessTolerance }) else { continue }
                    removeRecoveryFiles(for: preview, fileManager: fileManager)
                    continue
                }
                if let committed = AudioRecoveryJournal.committedDuration(previewURL: preview) {
                    let durations = [previewDuration, existingRecoveredDuration, committed].compactMap { $0 }
                    guard durations.allSatisfy({ $0 <= complete + completenessTolerance }) else { continue }
                    removeRecoveryFiles(for: preview, fileManager: fileManager)
                    continue
                }
            }
            guard readableURL(for: track, in: folder) == primary else { continue }
            let rebuilt = try? AudioRecoveryJournal.recover(previewURL: preview)
            if hasJournal,
               AudioRecoveryJournal.receipt(previewURL: preview)?.complete != true { continue }
            let sources = [preview, rebuilt].compactMap { $0 }
            guard let complete = AudioFileInspector.fullyDecodedDuration(at: primary),
                  sources.compactMap({ AudioFileInspector.duration(at: $0) }).allSatisfy({ $0 <= complete + completenessTolerance }) else {
                continue
            }
            if rebuilt != nil, AudioRecoveryJournal.receipt(previewURL: preview)?.complete == true {
                removeRecoveryFiles(for: preview, fileManager: fileManager)
            } else {
                for source in sources { try? fileManager.removeItem(at: source) }
            }
        }
    }

    private static func removeRecoveryFiles(for preview: URL, fileManager: FileManager) {
        let journal = AudioRecoveryJournal.directory(for: preview)
        let retired = retiredJournalURL(for: preview)
        if fileManager.fileExists(atPath: journal.path) {
            guard (try? fileManager.moveItem(at: journal, to: retired)) != nil else { return }
        }
        for url in [preview, AudioRecoveryJournal.recoveredURL(for: preview),
                    AudioRecoveryJournal.receiptURL(for: preview), retired] {
            try? fileManager.removeItem(at: url)
        }
    }

    private static func retiredJournalURL(for preview: URL) -> URL {
        AudioRecoveryJournal.directory(for: preview).appendingPathExtension("retired")
    }

    private static func hasRecoveryFiles(for track: Track, in folder: URL) -> Bool {
        let preview = recoveryURL(for: track, in: folder)
        return [preview, AudioRecoveryJournal.directory(for: preview), AudioRecoveryJournal.recoveredURL(for: preview),
                AudioRecoveryJournal.receiptURL(for: preview), retiredJournalURL(for: preview)].contains {
            (try? FileManager.default.attributesOfItem(atPath: $0.path)) != nil
        }
    }

    private static func preferredURL(for track: Track, in folder: URL,
                                     minimumDuration: TimeInterval) -> URL? {
        let primary = primaryURL(for: track, in: folder)
        let preview = recoveryURL(for: track, in: folder)
        let rebuilt = try? AudioRecoveryJournal.recover(previewURL: preview)
        let recovery = [preview, rebuilt].compactMap { $0 }.max {
            (AudioFileInspector.duration(at: $0) ?? 0) < (AudioFileInspector.duration(at: $1) ?? 0)
        } ?? preview
        let hasRecovery = AudioFileInspector.duration(at: recovery) != nil
        let primaryDuration = (hasRecovery ? AudioFileInspector.fullyDecodedDuration(at: primary)
            : AudioFileInspector.duration(at: primary))
            .flatMap { $0 >= minimumDuration && $0 > 0 ? $0 : nil }
        let recoveryDuration = AudioFileInspector.duration(at: recovery)
            .flatMap { $0 >= minimumDuration && $0 > 0 ? $0 : nil }

        switch (primaryDuration, recoveryDuration) {
        case (.some(let primaryDuration), .some(let recoveryDuration)):
            return recoveryDuration > primaryDuration + completenessTolerance ? recovery : primary
        case (.some, .none):
            return primary
        case (.none, .some):
            return recovery
        case (.none, .none):
            let portable = portableURL(for: track, in: folder)
            guard let duration = AudioFileInspector.duration(at: portable),
                  duration >= minimumDuration, duration > 0 else { return nil }
            return portable
        }
    }

    static func recoveryNeedsAttention(in folder: URL) -> Bool {
        Track.allCases.contains { track in
            let preview = recoveryURL(for: track, in: folder)
            return FileManager.default.fileExists(atPath: AudioRecoveryJournal.directory(for: preview).path)
                && AudioRecoveryJournal.receipt(previewURL: preview)?.complete != true
        }
    }
}
