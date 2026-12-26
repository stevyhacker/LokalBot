import Darwin
import Foundation

final class RangeDownloadLedger: @unchecked Sendable {
    typealias ResumeState = ParallelRangeDownloader.ResumeState
    typealias ByteRange = ParallelRangeDownloader.ByteRange

    struct Kept: Equatable, Sendable {
        var bytes: Int64 = 0
        var version: String?
    }

    private let lock = NSLock()
    private let saveLock = NSLock()
    private let reportLock = NSLock()
    private let base: ResumeState
    private let manifestURL: URL
    private let partialURL: URL
    private let fileDescriptor: Int32
    private let progress: @Sendable (ParallelRangeDownloader.Progress) -> Void
    private var completed: Set<Int>
    private var completedBytes: Int64
    private var kept: [Int: Kept]
    private var reported: Int64 = 0

    init(state: ResumeState, ranges: [ByteRange], manifestURL: URL, partialURL: URL,
         fileDescriptor: Int32,
         progress: @escaping @Sendable (ParallelRangeDownloader.Progress) -> Void) {
        base = state
        self.manifestURL = manifestURL
        self.partialURL = partialURL
        self.fileDescriptor = fileDescriptor
        self.progress = progress
        let done = Set(state.completedParts)
        completed = done
        completedBytes = ranges.filter { done.contains($0.index) }.reduce(0) { $0 + $1.length }
        kept = (state.partialParts ?? []).reduce(into: [:]) {
            $0[$1.index] = Kept(bytes: $1.bytes, version: $1.version)
        }
    }

    static func usable(_ state: ResumeState, ranges: [ByteRange], fileSize: Int64) -> ResumeState {
        var usable = state
        usable.completedParts = Set(state.completedParts).sorted().filter {
            ranges.indices.contains($0) && ranges[$0].end < fileSize
        }
        var seen = Set(usable.completedParts)
        usable.partialParts = state.partialParts?.filter {
            ranges.indices.contains($0.index)
                && $0.bytes > 0 && $0.bytes <= ranges[$0.index].length
                && ranges[$0.index].start + $0.bytes <= fileSize
                && seen.insert($0.index).inserted
        }
        return usable
    }

    var completedParts: Set<Int> { lock.withLock { completed } }

    var bytesWritten: Int64 {
        lock.withLock { completedBytes + kept.values.reduce(0) { $0 + $1.bytes } }
    }

    func resumePoint(_ index: Int) -> Kept {
        lock.withLock {
            guard let entry = kept[index], entry.version != nil else {
                kept[index] = nil
                return Kept()
            }
            return entry
        }
    }

    func accept(_ index: Int, version: String?) {
        lock.withLock { kept[index, default: Kept()].version = version }
    }

    func wrote(_ index: Int, bytes: Int) {
        lock.withLock { kept[index, default: Kept()].bytes += Int64(bytes) }
    }

    func restart(_ index: Int) {
        lock.withLock { kept[index] = nil }
    }

    func complete(_ range: ByteRange) {
        lock.withLock {
            guard completed.insert(range.index).inserted else { return }
            kept[range.index] = nil
            completedBytes += range.length
        }
    }

    func report() {
        reportLock.withLock {
            reported = max(reported, bytesWritten)
            progress(.init(bytesWritten: reported, totalBytes: base.totalBytes))
        }
    }

    func save() {
        saveLock.withLock {
            guard partialFileIsStillInPlace else { return }
            var state = base
            lock.withLock {
                state.completedParts = completed.sorted()
                state.partialParts = kept.sorted { $0.key < $1.key }.compactMap { index, entry in
                    guard entry.bytes > 0, let version = entry.version else { return nil }
                    return .init(index: index, bytes: entry.bytes, version: version)
                }
            }
            if let data = try? JSONEncoder().encode(state) {
                try? data.write(to: manifestURL, options: .atomic)
            }
        }
    }

    private var partialFileIsStillInPlace: Bool {
        var open = stat()
        var named = stat()
        return fstat(fileDescriptor, &open) == 0
            && stat(partialURL.path, &named) == 0
            && open.st_ino == named.st_ino && open.st_dev == named.st_dev
    }
}
