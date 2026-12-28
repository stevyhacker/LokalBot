import Foundation

struct OutcomeSourceStamp: Equatable, Sendable {
    private struct FileStamp: Equatable, Sendable {
        let device: dev_t
        let inode: ino_t
        let size: off_t
        let modifiedSeconds: Int
        let modifiedNanoseconds: Int
        let changedSeconds: Int
        let changedNanoseconds: Int

        init?(path: String) {
            var info = stat()
            guard stat(path, &info) == 0 else { return nil }
            device = info.st_dev
            inode = info.st_ino
            size = info.st_size
            modifiedSeconds = info.st_mtimespec.tv_sec
            modifiedNanoseconds = info.st_mtimespec.tv_nsec
            changedSeconds = info.st_ctimespec.tv_sec
            changedNanoseconds = info.st_ctimespec.tv_nsec
        }
    }

    static let settlingInterval: TimeInterval = 2
    static let fileNames = [
        MeetingOutcomes.fileName, "transcript.json", MeetingOutcomeState.fileName, FollowUpDraft.fileName,
    ]

    private let files: [FileStamp?]

    init(folder: String) {
        files = Self.fileNames.map { FileStamp(path: folder + "/" + $0) }
    }

    func hasFile(_ name: String) -> Bool {
        zip(Self.fileNames, files).contains { $0 == name && $1 != nil }
    }

    func isSettled(at date: Date) -> Bool {
        let limit = date.timeIntervalSince1970 - Self.settlingInterval
        return files.allSatisfy { file in
            file.map { $0.changedSeconds > 0 && TimeInterval($0.changedSeconds) + 1 < limit } ?? true
        }
    }

    static func keepsChangeTimes(folder: String) -> Bool {
        fileNames.allSatisfy { name in
            var volume = statfs()
            guard statfs(folder + "/" + name, &volume) == 0 else { return errno == ENOENT }
            let kind = withUnsafeBytes(of: volume.f_fstypename) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
            return volume.f_flags & UInt32(MNT_LOCAL) != 0 && ["apfs", "hfs"].contains(kind)
        }
    }
}

struct LoadedOutcomes: Sendable {
    let projection: MeetingOutcomeProjection
    let stamp: OutcomeSourceStamp?

    static func load(for meeting: Meeting, root: URL, now: Date = Date(),
                     read: @escaping (URL) throws -> Data = { try Data(contentsOf: $0) },
                     keepsChangeTimes: (String) -> Bool = OutcomeSourceStamp.keepsChangeTimes) -> Self? {
        let folder = root.path + "/" + meeting.relativePath
        let stamp = OutcomeSourceStamp(folder: folder)
        let isTrusted = stamp.isSettled(at: now) && keepsChangeTimes(folder)
        var isComplete = true
        let reader = MeetingOutcomeStore.Reader(read: read) { name in
            if stamp.hasFile(name) { isComplete = false }
        }
        guard let projection = MeetingOutcomeProjection.load(for: meeting, root: root, reader: reader) else { return nil }
        return Self(projection: projection, stamp: isTrusted && isComplete ? stamp : nil)
    }
}
