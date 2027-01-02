import Darwin
import DigUpKit
import Foundation

@main
enum MediaReader {
    static func main() {
        do {
            let job = try receive(MediaIndexJob.self)
            guard getppid() == job.parent, launchedByApp(job.parent) else { exit(EX_USAGE) }
            let parent = DispatchSource.makeProcessSource(identifier: job.parent, eventMask: .exit, queue: .global())
            parent.setEventHandler {
                try? FileManager.default.removeItem(at: MediaIndexJob.scratch(for: getpid()))
                _exit(EX_TEMPFAIL)
            }
            parent.activate()
            defer { parent.cancel() }
            guard getppid() == job.parent else { exit(EX_TEMPFAIL) }
            try index(job)
        } catch {
            exit(EX_SOFTWARE)
        }
    }

    private static func launchedByApp(_ pid: pid_t) -> Bool {
        var path = [CChar](repeating: 0, count: 4096)
        guard pid > 1, proc_pidpath(pid, &path, UInt32(path.count)) > 0,
              let helper = Bundle.main.executableURL else { return false }
        let app = helper.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let expected = Bundle(url: app)?.executableURL?.resolvingSymlinksInPath()
        return expected?.path == URL(fileURLWithPath: String(cString: path)).resolvingSymlinksInPath().path
    }

    private static func index(_ job: MediaIndexJob) throws {
        let store = try IndexStore(directory: job.directory)
        guard let file = try store.pending(limit: 1, only: [job.id]).first,
              file.detail == MediaIndexJob.reading,
              file.kind == .audio || file.kind == .video else { throw WorkerError.failed("Expected pending media") }
        let indexer = try Indexer(store: store, options: job.options) {
            try store.db.run("UPDATE files SET detail = NULL WHERE id = ?", [.int(job.id)])
            return ParentEmbedder(info: job.info)
        }
        defer { indexer.finish() }
        try indexer.run(only: [file.id])
    }

    static func receive<T: Decodable>(_ type: T.Type) throws -> T {
        guard let line = readLine() else { throw WorkerError.died("Indexing stopped") }
        return try JSONDecoder().decode(type, from: Data(line.utf8))
    }
}

private final class ParentEmbedder: Embedder {
    let info: WorkerInfo

    init(info: WorkerInfo) { self.info = info }

    func embedTexts(_ texts: [String]) throws -> [[Float]] {
        throw WorkerError.failed("Expected media")
    }

    func embedImages(_ paths: [String], budget: Int) throws -> [Embedding] {
        try paths.map { try embed(.frame($0)) }
    }

    func embedAudio(_ paths: [String]) throws -> [Embedding] {
        try paths.map { try embed(.audio($0)) }
    }

    private func embed(_ input: MediaIndexJob.Input) throws -> Embedding {
        try MediaIndexJob.send(input, to: .standardOutput)
        let reply = try MediaReader.receive(MediaIndexJob.Reply.self)
        return Embedding(vector: reply.vector, error: reply.error)
    }

    func close() {}
}
