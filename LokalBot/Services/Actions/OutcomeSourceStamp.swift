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

    func isSettled(at date: Date) -> Bool {
        let limit = date.timeIntervalSince1970 - Self.settlingInterval
        return files.allSatisfy { file in
            file.map { TimeInterval($0.changedSeconds) + 1 < limit } ?? true
        }
    }
}

struct LoadedOutcomes: Sendable {
    let projection: MeetingOutcomeProjection
    let stamp: OutcomeSourceStamp?

    static func load(for meeting: Meeting, root: URL, now: Date = Date()) -> Self? {
        let stamp = OutcomeSourceStamp(folder: root.path + "/" + meeting.relativePath)
        let isSettled = stamp.isSettled(at: now)
        guard let projection = MeetingOutcomeProjection.load(for: meeting, root: root) else { return nil }
        return Self(projection: projection, stamp: isSettled ? stamp : nil)
    }
}
