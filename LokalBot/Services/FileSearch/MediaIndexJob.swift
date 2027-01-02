import DigUpKit
import Foundation

struct MediaIndexJob: Codable {
    static let reading = "Reading media"

    let parent: pid_t
    let directory: URL
    let id: Int64
    let info: WorkerInfo
    let photoBudget: Int
    let screenshotBudget: Int
    let pageBudget: Int
    let frameBudget: Int
    let frameInterval: Double
    let audioWindow: Double
    let audioHop: Double

    init(directory: URL, id: Int64, info: WorkerInfo, options: IndexOptions) {
        self.parent = getpid()
        self.directory = directory
        self.id = id
        self.info = info
        photoBudget = options.photoBudget
        screenshotBudget = options.screenshotBudget
        pageBudget = options.pageBudget
        frameBudget = options.frameBudget
        frameInterval = options.frameInterval
        audioWindow = options.audioWindow
        audioHop = options.audioHop
    }

    var options: IndexOptions {
        var settings = IndexOptions()
        settings.photoBudget = photoBudget
        settings.screenshotBudget = screenshotBudget
        settings.pageBudget = pageBudget
        settings.frameBudget = frameBudget
        settings.frameInterval = frameInterval
        settings.audioWindow = audioWindow
        settings.audioHop = audioHop
        return settings
    }

    enum Input: Codable {
        case audio(String)
        case frame(String)
    }

    struct Reply: Codable {
        let vector: [Float]?
        let error: String?
    }

    static func scratch(for pid: pid_t) -> URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("DigUp-\(pid)", isDirectory: true)
    }

    static func send(_ value: some Encodable, to output: FileHandle) throws {
        var data = try JSONEncoder().encode(value)
        data.append(0x0a)
        try output.write(contentsOf: data)
    }
}
