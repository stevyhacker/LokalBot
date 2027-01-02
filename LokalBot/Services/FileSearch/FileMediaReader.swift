import Darwin
import DigUpKit
import Foundation

struct FileMediaReader {
    var timeLimit: TimeInterval = 15 * 60
    var memoryLimit: UInt64 = 4 << 30

    private enum Stop: String, Error {
        case cancelled
        case timeout = "took too long to decode"
        case memory = "exceeded the media decoder memory limit"
        case crashed = "stopped during media decoding"
    }

    func splitQueue(store: IndexStore, only: Set<Int64>?) throws -> (regular: Set<Int64>?, media: [FileRecord]) {
        var hasMedia = false
        try store.db.query("SELECT 1 FROM files WHERE state = 'pending' AND kind IN ('audio', 'video') LIMIT 1") { _ in
            hasMedia = true
        }
        guard hasMedia else { return (only, []) }
        let queue = try store.pending(limit: nil, only: only)
        var regular = Set<Int64>()
        var media: [FileRecord] = []
        for file in queue {
            switch file.kind {
            case .audio, .video: media.append(file)
            default: regular.insert(file.id)
            }
        }
        return (regular, media)
    }

    func read(_ file: FileRecord, store: IndexStore, options: IndexOptions, embedder: any Embedder,
              cancelled: () -> Bool) throws -> Bool {
        if file.detail == MediaIndexJob.reading {
            try store.markStopped(file.path, why: Stop.crashed.rawValue)
            return true
        }

        let process = Process()
        process.executableURL = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/lokalbot-media-reader")
        process.qualityOfService = .utility
        let input = Pipe(), output = Pipe()
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let exited = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in exited.signal() }
        try process.run()
        let scratch = MediaIndexJob.scratch(for: process.processIdentifier)
        defer { try? FileManager.default.removeItem(at: scratch) }

        do {
            let job = MediaIndexJob(directory: store.directory, id: file.id, info: embedder.info, options: options)
            let writer = input.fileHandleForWriting
            guard fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1) == 0,
                  fcntl(writer.fileDescriptor, F_SETFL, O_NONBLOCK) == 0 else { throw POSIXError(.EIO) }
            try store.db.run("UPDATE files SET detail = ? WHERE id = ? AND state = 'pending'",
                             [.text(MediaIndexJob.reading), .int(file.id)])
            try MediaIndexJob.send(job, to: writer)
            let limit = file.size < 16 << 20 ? min(60, timeLimit) : timeLimit
            while let piece = try receive(from: output.fileHandleForReading, pid: process.processIdentifier,
                                          within: limit, cancelled: cancelled) {
                let embedding = try embed(piece, in: scratch, budget: options.frameBudget, with: embedder)
                let reply = MediaIndexJob.Reply(vector: embedding.vector, error: embedding.error)
                try MediaIndexJob.send(reply, to: writer)
            }
            guard exited.wait(timeout: .now() + 2) == .success else { throw Stop.timeout }
            guard process.terminationReason == .exit else { throw Stop.crashed }
            guard process.terminationStatus == 0 else { throw WorkerError.failed("The media reader could not index a file") }
            return true
        } catch {
            if process.isRunning {
                kill(process.processIdentifier, SIGKILL)
                guard exited.wait(timeout: .now() + 3) == .success else {
                    throw WorkerError.died("The media reader did not stop")
                }
            }
            guard try !store.pending(limit: 1, only: [file.id]).isEmpty else { return true }
            if let reason = error as? Stop, reason != .cancelled {
                try store.markStopped(file.path, why: reason.rawValue)
                return true
            }
            try store.db.run("UPDATE files SET detail = NULL WHERE id = ? AND state = 'pending'", [.int(file.id)])
            if error as? Stop == .cancelled { return false }
            throw error
        }
    }

    private func receive(from input: FileHandle, pid: pid_t, within seconds: TimeInterval,
                         cancelled: () -> Bool) throws -> MediaIndexJob.Input? {
        let deadline = DispatchTime.now() + seconds
        var descriptor = pollfd(fd: input.fileDescriptor, events: Int16(POLLIN), revents: 0)
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 8192)
        while data.count < buffer.count {
            if cancelled() { throw Stop.cancelled }
            if DispatchTime.now() >= deadline { throw Stop.timeout }
            if let usage = SystemResourceSampler.processUsage(for: pid), usage.physicalFootprintBytes > memoryLimit {
                throw Stop.memory
            }
            let count = poll(&descriptor, 1, 200)
            if count == 0 || count < 0 && errno == EINTR { continue }
            guard count > 0 else { throw POSIXError(.EIO) }
            let read = Darwin.read(descriptor.fd, &buffer, buffer.count)
            if read < 0 && errno == EINTR { continue }
            guard read >= 0 else { throw POSIXError(.EIO) }
            if read == 0 {
                if data.isEmpty { return nil }
                throw Stop.crashed
            }
            data.append(contentsOf: buffer.prefix(read))
            if data.last == 0x0a { return try JSONDecoder().decode(MediaIndexJob.Input.self, from: data) }
        }
        throw WorkerError.failed("Invalid media reader response")
    }

    private func embed(_ piece: MediaIndexJob.Input, in folder: URL, budget: Int,
                       with embedder: any Embedder) throws -> Embedding {
        let path: String
        switch piece {
        case .audio(let value), .frame(let value): path = value
        }
        let url = URL(fileURLWithPath: path).resolvingSymlinksInPath()
        guard url.path.hasPrefix(folder.resolvingSymlinksInPath().path + "/") else {
            throw WorkerError.failed("Unexpected media reader output")
        }
        let results: [Embedding]
        switch piece {
        case .audio: results = try embedder.embedAudio([url.path])
        case .frame: results = try embedder.embedImages([url.path], budget: budget)
        }
        guard let result = results.first else { throw WorkerError.died("Missing media embedding") }
        return result
    }
}
