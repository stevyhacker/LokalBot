import Darwin
import Foundation

final class StorageManager {

    final class ActiveMeetingLease: @unchecked Sendable {
        private let meetingID: UUID
        private let folderPath: String
        private let lock = NSLock()
        private var lockFD: Int32
        private var released = false

        fileprivate init(meetingID: UUID, folder: URL) {
            self.meetingID = meetingID
            self.folderPath = StorageManager.canonicalPath(folder)
            self.lockFD = Self.acquireDirectoryLock(at: self.folderPath)
            StorageManager.registerActive(meetingID: meetingID, folderPath: self.folderPath)
        }

        func release() {
            lock.lock()
            guard !released else {
                lock.unlock()
                return
            }
            released = true
            let fd = lockFD
            lockFD = -1
            lock.unlock()
            StorageManager.unregisterActive(meetingID: meetingID, folderPath: folderPath)
            if fd >= 0 {
                _ = flock(fd, LOCK_UN)
                Darwin.close(fd)
            }
        }

        deinit {
            release()
        }

        private static func acquireDirectoryLock(at path: String) -> Int32 {
            let fd = open(path, O_RDONLY | O_CLOEXEC)
            guard fd >= 0 else { return -1 }
            if flock(fd, LOCK_EX | LOCK_NB) == 0 { return fd }
            Darwin.close(fd)
            return -1
        }
    }

    private static let activeLock = NSLock()
    private static var activeMeetingIDCounts: [UUID: Int] = [:]
    private static var activeFolderCounts: [String: Int] = [:]

    let rootURL: URL

    init(rootURL: URL = AppDirectories.libraryRoot) {
        self.rootURL = rootURL
        try? FileManager.default.createDirectory(at: rootURL.appendingPathComponent("meetings"),
                                                 withIntermediateDirectories: true)
    }

    func createMeetingFolder(title: String, appName: String) throws -> Meeting {
        let now = Date()
        let relative = try reserveMeetingFolder(title: title, startedAt: now)
        let meeting = Meeting(id: UUID(), title: title, appName: appName,
                              startedAt: now, endedAt: nil, relativePath: relative)
        try saveMeta(meeting)
        return meeting
    }

    func reserveMeetingFolder(title: String, startedAt: Date) throws -> String {
        let cal = Calendar.current
        let y = cal.component(.year, from: startedAt)
        let m = String(format: "%02d", cal.component(.month, from: startedAt))
        let d = String(format: "%02d", cal.component(.day, from: startedAt))

        let base = Self.folderSlug(title)
        var slug = "\(d)-\(base)"
        var relative = "meetings/\(y)/\(m)/\(slug)"
        var counter = 2
        while !claimFolder(relative) {
            slug = "\(d)-\(base)-\(counter)"
            relative = "meetings/\(y)/\(m)/\(slug)"
            counter += 1
        }

        let folder = rootURL.appendingPathComponent(relative, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return relative
    }

    private static let claimedFoldersLock = NSLock()
    private static var claimedFolders: Set<String> = []

    private func claimFolder(_ relative: String) -> Bool {
        let path = rootURL.resolvingSymlinksInPath().appendingPathComponent(relative).path
        return Self.claimedFoldersLock.withLock {
            !FileManager.default.fileExists(atPath: path) && Self.claimedFolders.insert(path).inserted
        }
    }

    func savedMeeting(for meeting: Meeting) throws -> Meeting {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let url = meeting.folderURL(in: self).appendingPathComponent("meta.json")
        var saved = try decoder.decode(Meeting.self, from: Data(contentsOf: url))
        guard saved.id == meeting.id else { throw CocoaError(.fileNoSuchFile) }
        saved.relativePath = meeting.relativePath
        return saved
    }

    func saveMeta(_ meeting: Meeting) throws {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        encoder.dateEncodingStrategy = .iso8601
        let url = meeting.folderURL(in: self).appendingPathComponent("meta.json")
        try encoder.encode(meeting).write(to: url, options: .atomic)
    }

    func acquireActiveMeetingLease(for meeting: Meeting) -> ActiveMeetingLease {
        ActiveMeetingLease(meetingID: meeting.id, folder: meeting.folderURL(in: self))
    }

    private static func canonicalPath(_ url: URL) -> String {
        url.standardizedFileURL.resolvingSymlinksInPath().path
    }

    private static func registerActive(meetingID: UUID, folderPath: String) {
        activeLock.lock()
        activeMeetingIDCounts[meetingID, default: 0] += 1
        activeFolderCounts[folderPath, default: 0] += 1
        activeLock.unlock()
    }

    private static func unregisterActive(meetingID: UUID, folderPath: String) {
        activeLock.lock()
        if let count = activeMeetingIDCounts[meetingID] {
            if count <= 1 {
                activeMeetingIDCounts.removeValue(forKey: meetingID)
            } else {
                activeMeetingIDCounts[meetingID] = count - 1
            }
        }
        if let count = activeFolderCounts[folderPath] {
            if count <= 1 {
                activeFolderCounts.removeValue(forKey: folderPath)
            } else {
                activeFolderCounts[folderPath] = count - 1
            }
        }
        activeLock.unlock()
    }

    static func isActiveMeeting(id: UUID, folder: URL, excluding: Set<UUID> = []) -> Bool {
        if excluding.contains(id) { return true }
        let canonical = canonicalPath(folder)
        activeLock.lock()
        let inProcess = activeMeetingIDCounts[id] != nil || activeFolderCounts[canonical] != nil
        activeLock.unlock()
        if inProcess { return true }
        if MeetingAudioFiles.Track.allCases.contains(where: {
            AudioRecoveryJournal.isActive(previewURL: MeetingAudioFiles.recoveryURL(for: $0, in: folder))
        }) {
            return true
        }
        let fd = open(canonical, O_RDONLY | O_CLOEXEC)
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }
        if flock(fd, LOCK_EX | LOCK_NB) == 0 {
            _ = flock(fd, LOCK_UN)
            return false
        }
        return errno == EWOULDBLOCK || errno == EAGAIN
    }

    func loadMeetings(includeMergedSources: Bool = false, excluding activeMeetingIDs: Set<UUID> = []) -> [Meeting] {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let meetingsRoot = rootURL.appendingPathComponent("meetings")
        try? FileManager.default.removeItem(at: deletedMeetingsURL)
        guard let enumerator = FileManager.default.enumerator(at: meetingsRoot,
                                                              includingPropertiesForKeys: nil) else { return [] }
        var result: [Meeting] = []
        for case let url as URL in enumerator where url.lastPathComponent == "meta.json" {
            if let data = try? Data(contentsOf: url),
               var meeting = try? decoder.decode(Meeting.self, from: data) {
                let folder = url.deletingLastPathComponent()
                let isActive = Self.isActiveMeeting(id: meeting.id, folder: folder, excluding: activeMeetingIDs)
                if !isActive {
                    if meeting.endedAt == nil {
                        for track in MeetingAudioFiles.Track.allCases {
                            _ = try? AudioRecoveryJournal.recover(
                                previewURL: MeetingAudioFiles.recoveryURL(for: track, in: folder))
                        }
                        let audioURLs = MeetingAudioFiles.Track.allCases.flatMap { track in
                            [MeetingAudioFiles.primaryURL(for: track, in: folder),
                             MeetingAudioFiles.recoveryURL(for: track, in: folder)]
                        }
                        let mtime = audioURLs.compactMap { audioURL in
                            (try? FileManager.default.attributesOfItem(atPath: audioURL.path))?[.modificationDate]
                                as? Date
                        }.max()
                        let duration = MeetingAudioFiles.longestDuration(in: folder) ?? 0
                        meeting.endedAt = max(mtime ?? meeting.startedAt,
                                              meeting.startedAt.addingTimeInterval(duration))
                        try? saveMeta(meeting)
                    }
                    let hasSystemTrack = MeetingAudioFiles.transcribableURL(for: .system, in: folder) != nil
                    if meeting.hasSystemTrack != hasSystemTrack {
                        meeting.hasSystemTrack = hasSystemTrack
                        try? saveMeta(meeting)
                    }
                    if meeting.recordedDuration == nil,
                       let recordedDuration = MeetingAudioFiles.longestDuration(in: folder) {
                        meeting.recordedDuration = recordedDuration
                        try? saveMeta(meeting)
                    }
                }
                result.append(meeting)
            }
        }
        let resolved = Meeting.resolvingMergeRelationships(in: result)
        for index in result.indices {
            guard result[index].mergedIntoMeetingID != resolved[index].mergedIntoMeetingID else { continue }
            guard !Self.isActiveMeeting(
                id: result[index].id,
                folder: result[index].folderURL(in: self),
                excluding: activeMeetingIDs) else { continue }
            do {
                if result[index].isMergedSource, !resolved[index].isMergedSource {
                    result[index] = try restoreMergedSource(result[index])
                } else {
                    result[index] = resolved[index]
                    try saveMeta(resolved[index])
                }
            } catch {
                AppLog.line("Meeting merge recovery failed: \(error.localizedDescription)")
            }
        }
        if !includeMergedSources {
            result.removeAll(where: \.isMergedSource)
        }
        return result.sorted { $0.startedAt > $1.startedAt }
    }

    func restoreMergedSource(_ source: Meeting) throws -> Meeting {
        guard let mergedID = source.mergedIntoMeetingID else { return source }
        try SearchIndex.restoreMergedSource(source.id, from: mergedID,
            databaseURL: rootURL.appendingPathComponent("lokalbotv3.sqlite"))
        var restored = source
        restored.mergedIntoMeetingID = nil
        try saveMeta(restored)
        return restored
    }

    func deletionOrder(for meeting: Meeting) throws -> [Meeting] {
        let all = try SessionLookup.loadAllMeetings(root: rootURL, includeMergedSources: true)
        let byID = Dictionary(uniqueKeysWithValues: all.map { ($0.id, $0) })
        var visiting: Set<UUID> = []
        var visited: Set<UUID> = []
        var ordered: [Meeting] = []
        func visit(_ current: Meeting) throws {
            guard !visited.contains(current.id) else { return }
            guard visiting.insert(current.id).inserted else {
                throw CocoaError(.fileReadCorruptFile)
            }
            for id in current.mergedSourceMeetingIDs ?? [] {
                guard let source = byID[id] else { continue }
                guard source.mergedIntoMeetingID == current.id else {
                    throw CocoaError(.fileReadCorruptFile)
                }
                try visit(source)
            }
            visiting.remove(current.id)
            visited.insert(current.id)
            ordered.append(current)
        }
        try visit(byID[meeting.id] ?? meeting)
        return ordered
    }

    private var deletedMeetingsURL: URL { rootURL.appendingPathComponent(".deleted-meetings", isDirectory: true) }

    func deleteMeeting(_ meeting: Meeting) throws {
        let deleted = deletedMeetingsURL.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try DreamStore(root: rootURL).withMeetingEvidenceMutation(for: [meeting]) {
            try FileManager.default.createDirectory(at: deletedMeetingsURL, withIntermediateDirectories: true)
            try FileManager.default.moveItem(at: meeting.folderURL(in: self), to: deleted)
        }
        do { try FileManager.default.removeItem(at: deleted) } catch {
            AppLog.line("Deleted meeting files will be removed at the next launch: \(error.localizedDescription)")
        }
    }

    static func folderSlug(_ title: String) -> String {
        var slug = slugify(title)
        while slug.utf8.count > 120 { slug.removeLast() }
        return slug
    }

    static func slugify(_ s: String) -> String {
        let lowered = s.lowercased()
            .applyingTransform(.stripDiacritics, reverse: false) ?? s.lowercased()
        let allowed = lowered.map { $0.isLetter || $0.isNumber ? $0 : "-" }
        return String(allowed).split(separator: "-").joined(separator: "-")
    }
}

extension Meeting {
    func folderURL(in storage: StorageManager) -> URL {
        storage.rootURL.appendingPathComponent(relativePath, isDirectory: true)
    }
}
