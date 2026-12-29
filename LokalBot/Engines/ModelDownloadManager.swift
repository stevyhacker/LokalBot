import Darwin
import Foundation

enum DownloadURLSession {
    static let redirectGuard = HTTPSRedirectGuard()
    static let shared: URLSession = make()

    static func defaultConfiguration() -> URLSessionConfiguration {
        let configuration = URLSessionConfiguration.default
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.timeoutIntervalForRequest = 60
        configuration.timeoutIntervalForResource = 7 * 24 * 60 * 60
        configuration.waitsForConnectivity = true
        configuration.httpMaximumConnectionsPerHost = ParallelRangeDownloader.defaultMaxConcurrentParts
        configuration.networkServiceType = .responsiveData
        configuration.httpShouldSetCookies = false
        return configuration
    }

    static func make(configuration: URLSessionConfiguration = defaultConfiguration()) -> URLSession {
        configuration.httpShouldSetCookies = false
        return URLSession(configuration: configuration, delegate: redirectGuard, delegateQueue: nil)
    }

    static func ephemeral(requestTimeout: TimeInterval = 20) -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = requestTimeout
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        return make(configuration: configuration)
    }

    static func failingFast(like session: URLSession) -> URLSession {
        let configuration = session.configuration
        configuration.waitsForConnectivity = false
        return make(configuration: configuration)
    }

    static func allowsRedirect(to url: URL?) -> Bool {
        guard let destination = url,
              destination.scheme?.lowercased() == "https",
              destination.user == nil,
              destination.password == nil,
              let rawHost = destination.host?.lowercased(),
              !rawHost.isEmpty else {
            return false
        }
        let unbracketed: String
        if rawHost.hasPrefix("["), rawHost.hasSuffix("]") {
            unbracketed = String(rawHost.dropFirst().dropLast())
        } else {
            unbracketed = rawHost
        }
        let withoutZone = unbracketed.split(separator: "%", maxSplits: 1).first.map(String.init) ?? unbracketed
        let trimmed = withoutZone.hasSuffix(".") ? String(withoutZone.dropLast()) : withoutZone
        guard !trimmed.isEmpty, !trimmed.hasSuffix(".") else {
            return false
        }
        if trimmed == "localhost" || trimmed.hasSuffix(".localhost") {
            return false
        }
        if trimmed.contains(":") {
            guard let addr6 = parseIPv6(trimmed) else { return false }
            return !isDisallowedIPv6(addr6)
        }
        let ipv4Candidates = parseIPv4Candidates(trimmed)
        if !ipv4Candidates.isEmpty {
            return ipv4Candidates.allSatisfy { !isDisallowedIPv4($0) }
        }
        guard !InferenceEndpointPolicy.isLoopback(destination),
              !InferenceEndpointPolicy.isPrivateNetwork(destination) else {
            return false
        }
        return true
    }

    private static func parseIPv6(_ host: String) -> in6_addr? {
        var addr = in6_addr()
        let result = host.withCString { inet_pton(AF_INET6, $0, &addr) }
        return result == 1 ? addr : nil
    }

    private static func isDisallowedIPv6(_ addr: in6_addr) -> Bool {
        var copy = addr
        let bytes = withUnsafeBytes(of: &copy) { Array($0) }
        guard bytes.count == 16 else { return true }
        let zeroPrefix10 = bytes[0..<10].allSatisfy { $0 == 0 }
        let zeroPrefix12 = zeroPrefix10 && bytes[10] == 0 && bytes[11] == 0
        if zeroPrefix12 {
            return true
        }
        if zeroPrefix10 && bytes[10] == 0xFF && bytes[11] == 0xFF {
            return true
        }
        if bytes[0] == 0x00 && bytes[1] == 0x64 && bytes[2] == 0xFF && bytes[3] == 0x9B
            && bytes[4..<12].allSatisfy({ $0 == 0 }) {
            return true
        }
        if bytes[0] & 0xFE == 0xFC { return true }
        if bytes[0] == 0xFE && (bytes[1] & 0xC0 == 0x80 || bytes[1] & 0xC0 == 0xC0) { return true }
        if bytes[0] == 0xFF { return true }
        return false
    }

    private static func parseIPv4Candidates(_ host: String) -> [UInt32] {
        var result: [UInt32] = []
        var addr = in_addr()
        if host.withCString({ inet_aton($0, &addr) }) == 1 {
            result.append(UInt32(bigEndian: addr.s_addr))
        }
        addr = in_addr()
        if host.withCString({ inet_pton(AF_INET, $0, &addr) }) == 1 {
            result.append(UInt32(bigEndian: addr.s_addr))
        }
        return result
    }

    private static func isDisallowedIPv4(_ ip: UInt32) -> Bool {
        let a = (ip >> 24) & 0xFF
        let b = (ip >> 16) & 0xFF
        let c = (ip >> 8) & 0xFF
        if a == 0 || a == 10 || a == 127 || a >= 224 { return true }
        if a == 100 && (64...127).contains(b) { return true }
        if a == 169 && b == 254 { return true }
        if a == 172 && (16...31).contains(b) { return true }
        if a == 192 && b == 168 { return true }
        if a == 192 && b == 0 && (c == 0 || c == 2) { return true }
        if a == 198 && (b == 18 || b == 19) { return true }
        return false
    }

    final class HTTPSRedirectGuard: NSObject, URLSessionTaskDelegate, Sendable {
        func urlSession(
            _ session: URLSession,
            task: URLSessionTask,
            willPerformHTTPRedirection response: HTTPURLResponse,
            newRequest request: URLRequest,
            completionHandler: @escaping (URLRequest?) -> Void
        ) {
            completionHandler(DownloadURLSession.allowsRedirect(to: request.url) ? request : nil)
        }
    }
}

@MainActor
final class ModelDownloadManager: ObservableObject {

    struct ProgressSink: Sendable {
        let publish: @Sendable (ParallelRangeDownloader.Progress) -> Void
    }

    typealias StagedDownloader = @Sendable (
        URL, URLSession, URL, String?, ProgressSink
    ) async throws -> URL
    typealias SHA256Digest = @Sendable (URL) async throws -> String

    enum PreparationError: LocalizedError {
        case failed(String)
        case unusableSource(String)

        var errorDescription: String? {
            switch self {
            case .failed(let message), .unusableSource(let message): message
            }
        }

        var isRetryable: Bool {
            if case .unusableSource = self { return false }
            return true
        }
    }

    nonisolated static let unpinnedHuggingFaceMessage = "For safety, Hugging Face models must use an immutable revision and an advertised SHA-256 digest. Remove this model, then add it again from Browse Hugging Face."

    static let shared = ModelDownloadManager()

    @Published private(set) var progress: [String: Double] = [:]
    @Published private(set) var errors: [String: String] = [:]

    private var tasks: [String: Task<Void, Never>] = [:]
    private var generations: [String: UUID] = [:]
    private var verificationTasks: [String: (token: UUID, task: Task<URL?, Never>)] = [:]
    private var lastProgressPublish: [String: (fraction: Double, time: TimeInterval)] = [:]

    private let session: URLSession
    private let stagedDownloader: StagedDownloader
    private let sha256Digest: SHA256Digest

    init(
        session: URLSession? = nil,
        stagedDownloader: @escaping StagedDownloader = { url, session, stashDirectory, expectedSHA256, progress in
            try await ModelDownloadRouting.download(
                from: url,
                session: session,
                expectedSHA256: expectedSHA256,
                stashDirectory: stashDirectory,
                progress: progress.publish)
        },
        sha256Digest: @escaping SHA256Digest = { url in
            try await Task.detached(priority: .utility) {
                try SHA256Verifier.hexDigest(of: url)
            }.value
        }
    ) {
        self.session = session ?? Self.makeSession()
        self.stagedDownloader = stagedDownloader
        self.sha256Digest = sha256Digest
    }

    nonisolated static func makeSession() -> URLSession {
        DownloadURLSession.make()
    }

    nonisolated static func allowsRedirect(to url: URL?) -> Bool {
        DownloadURLSession.allowsRedirect(to: url)
    }

    func download(_ entry: ModelCatalog.Entry, storage: StorageManager) {
        if entry.additionalFiles.isEmpty {
            download(url: entry.url, fileName: entry.fileName, id: entry.id,
                     expectedSizeGB: entry.sizeGB, expectedSHA256: entry.expectedSHA256,
                     storage: storage)
        } else {
            downloadShards(entry, storage: storage)
        }
    }

    func verifiedExistingURL(_ entry: ModelCatalog.Entry,
                             storage: StorageManager) async -> URL? {
        guard let existing = ModelCatalog.localURL(for: entry, storage: storage) else { return nil }
        guard entry.files.contains(where: { $0.sha256 != nil }) else {
            return existing
        }
        if let running = verificationTasks[entry.id] {
            return await running.task.value
        }

        let token = UUID()
        let task = Task { @MainActor [weak self] () -> URL? in
            guard let self else { return nil }
            return await self.verifyExistingUncoalesced(entry, storage: storage)
        }
        verificationTasks[entry.id] = (token, task)
        let result = await task.value
        if verificationTasks[entry.id]?.token == token {
            verificationTasks.removeValue(forKey: entry.id)
        }
        return result
    }

    private func verifyExistingUncoalesced(_ entry: ModelCatalog.Entry,
                                           storage: StorageManager) async -> URL? {
        guard let existing = ModelCatalog.localURL(for: entry, storage: storage) else { return nil }
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        for file in entry.files {
            guard let expectedSHA256 = file.sha256 else { continue }
            let target = folder.appendingPathComponent(file.fileName)
            let isValid: Bool
            do {
                if let expectedBytes = file.sizeBytes {
                    isValid = try await DownloadIntegrity.verifyExisting(
                        at: target,
                        expectedBytes: expectedBytes,
                        expectedSHA256: expectedSHA256)
                } else {
                    try Task.checkCancellation()
                    isValid = try await sha256Digest(target).lowercased() == expectedSHA256
                }
            } catch {
                guard !Task.isCancelled else { return nil }
                errors[entry.id] = "Could not verify the existing model: \(error.localizedDescription)"
                return nil
            }
            guard !Task.isCancelled else { return nil }
            guard isValid else {
                DownloadIntegrity.removeFileAndMarker(at: target)
                errors[entry.id] = "The existing model failed its SHA-256 integrity check."
                objectWillChange.send()
                return nil
            }
        }
        errors[entry.id] = nil
        return existing
    }

    func ensureAvailable(_ entry: ModelCatalog.Entry, storage: StorageManager) async throws -> URL {
        if let existing = await verifiedExistingURL(entry, storage: storage) {
            return existing
        }
        try Task.checkCancellation()
        if let refusal = Self.sourceRefusal(for: entry) {
            errors[entry.id] = refusal
            throw PreparationError.unusableSource(refusal)
        }

        download(entry, storage: storage)
        while tasks[entry.id] != nil {
            try Task.checkCancellation()
            try await Task.sleep(for: .milliseconds(200))
        }

        if let downloaded = await verifiedExistingURL(entry, storage: storage) {
            return downloaded
        }
        throw PreparationError.failed(
            errors[entry.id] ?? "Could not prepare \(entry.displayName). Check your connection and free disk space.")
    }

    func download(url urlString: String, fileName: String, id: String,
                  expectedSizeGB: Double? = nil, expectedSHA256: String? = nil,
                  storage: StorageManager) {
        guard tasks[id] == nil, let rawURL = URL(string: urlString) else { return }
        verificationTasks.removeValue(forKey: id)?.task.cancel()
        guard Self.isSafeFileName(fileName) else {
            errors[id] = "The model filename is unsafe. Choose the file again."
            return
        }
        let requiredSHA256 = expectedSHA256 ?? Self.embeddedSHA256(in: rawURL)
        if let refusal = Self.sourceRefusal(for: rawURL, requiredSHA256: requiredSHA256) {
            errors[id] = refusal
            return
        }
        guard let url = Self.networkURL(from: rawURL) else { return }
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let destination = folder.appendingPathComponent(fileName)
        let stashDirectory = folder.appendingPathComponent(".partial", isDirectory: true)
        let stashedBytes = ParallelRangeDownloader.stashedByteCount(
            for: url, stashDirectory: stashDirectory)
        if let advisory = DiskSpacePrecheck.advisory(
            expectedBytes: expectedSizeGB.map { max(0, Int64($0 * 1_000_000_000) - stashedBytes) },
            availableBytes: DiskSpacePrecheck.availableBytes(at: folder)) {
            errors[id] = advisory
            return
        }
        progress[id] = 0
        errors[id] = nil
        let generation = UUID()
        generations[id] = generation
        let session = session
        let progressHandler: @Sendable (ParallelRangeDownloader.Progress) -> Void = { [weak self] update in
            Task { @MainActor [weak self] in
                self?.publishProgress(
                    id: id, generation: generation,
                    fraction: update.fractionCompleted)
            }
        }
        let stagedDownloader = stagedDownloader
        let sha256Digest = sha256Digest
        tasks[id] = Task(priority: .utility) { [weak self] in
            var stagedURL: URL?
            do {
                let stashed = try await stagedDownloader(
                    url, session, stashDirectory, requiredSHA256,
                    ProgressSink(publish: progressHandler))
                stagedURL = stashed
                try Task.checkCancellation()
                if let requiredSHA256 {
                    let digest = try await sha256Digest(stashed)
                    try Task.checkCancellation()
                    guard digest.lowercased() == requiredSHA256.lowercased() else {
                        DownloadFileRescuer.cleanup(stashed)
                        throw PreparationError.failed(
                            "The downloaded model failed its SHA-256 integrity check.")
                    }
                }
                if let self {
                    self.finish(
                        id: id, generation: generation,
                        destination: destination, stashed: stashed,
                        expectedSHA256: requiredSHA256)
                } else {
                    DownloadFileRescuer.cleanup(stashed)
                }
                stagedURL = nil
            } catch {
                if let stagedURL { DownloadFileRescuer.cleanup(stagedURL) }
                self?.fail(id: id, generation: generation, error: error)
            }
        }
    }

    private struct ShardDownloadSpec: Sendable {
        let destination: URL
        let networkURL: URL
        let sha256: String
        let sizeBytes: Int64
    }

    private func downloadShards(_ entry: ModelCatalog.Entry, storage: StorageManager) {
        let id = entry.id
        guard tasks[id] == nil else { return }
        verificationTasks.removeValue(forKey: id)?.task.cancel()
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        var specs: [ShardDownloadSpec] = []
        for file in entry.files {
            guard Self.isSafeFileName(file.fileName) else {
                errors[id] = "The model filename is unsafe. Choose the file again."
                return
            }
            guard let rawURL = URL(string: file.url) else {
                errors[id] = "The model download URL is invalid."
                return
            }
            let requiredSHA256 = file.sha256 ?? Self.embeddedSHA256(in: rawURL)
            if let refusal = Self.sourceRefusal(for: rawURL, requiredSHA256: requiredSHA256) {
                errors[id] = refusal
                return
            }
            guard let networkURL = Self.networkURL(from: rawURL),
                  let sha256 = requiredSHA256,
                  let sizeBytes = file.sizeBytes, sizeBytes > 0 else {
                errors[id] = "The model download metadata is incomplete."
                return
            }
            specs.append(ShardDownloadSpec(
                destination: folder.appendingPathComponent(file.fileName),
                networkURL: networkURL,
                sha256: sha256,
                sizeBytes: sizeBytes))
        }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let stashDirectory = folder.appendingPathComponent(".partial", isDirectory: true)
        let neededBytes = specs.reduce(Int64(0)) { sum, spec in
            if ModelFileValidator.looksLikeGGUF(spec.destination),
               let attrs = try? FileManager.default.attributesOfItem(atPath: spec.destination.path),
               (attrs[.size] as? NSNumber)?.int64Value == spec.sizeBytes {
                return sum
            }
            let stashed = ParallelRangeDownloader.stashedByteCount(
                for: spec.networkURL, stashDirectory: stashDirectory)
            return sum + max(0, spec.sizeBytes - stashed)
        }
        if let advisory = DiskSpacePrecheck.advisory(
            expectedBytes: neededBytes,
            availableBytes: DiskSpacePrecheck.availableBytes(at: folder)) {
            errors[id] = advisory
            return
        }
        progress[id] = 0
        errors[id] = nil
        let generation = UUID()
        generations[id] = generation
        let session = session
        let stagedDownloader = stagedDownloader
        let sha256Digest = sha256Digest
        let totalBytes = max(Int64(1), specs.reduce(Int64(0)) { $0 + $1.sizeBytes })
        tasks[id] = Task(priority: .utility) { [weak self] in
            var stagedURL: URL?
            var completedBytes: Int64 = 0
            do {
                for spec in specs {
                    try Task.checkCancellation()
                    if ModelFileValidator.looksLikeGGUF(spec.destination),
                       (try? await DownloadIntegrity.verifyExisting(
                           at: spec.destination,
                           expectedBytes: spec.sizeBytes,
                           expectedSHA256: spec.sha256)) == true {
                        completedBytes += spec.sizeBytes
                        let fraction = Double(completedBytes) / Double(totalBytes)
                        self?.publishProgress(id: id, generation: generation, fraction: fraction, force: true)
                        continue
                    }
                    let baseBytes = completedBytes
                    let shardBytes = spec.sizeBytes
                    let progressHandler: @Sendable (ParallelRangeDownloader.Progress) -> Void = { [weak self] update in
                        let fraction = (Double(baseBytes) + Double(shardBytes) * update.fractionCompleted)
                            / Double(totalBytes)
                        Task { @MainActor [weak self] in
                            self?.publishProgress(id: id, generation: generation, fraction: fraction)
                        }
                    }
                    let stashed = try await stagedDownloader(
                        spec.networkURL, session, stashDirectory, spec.sha256,
                        ProgressSink(publish: progressHandler))
                    stagedURL = stashed
                    try Task.checkCancellation()
                    let digest = try await sha256Digest(stashed)
                    try Task.checkCancellation()
                    guard digest.lowercased() == spec.sha256.lowercased() else {
                        DownloadFileRescuer.cleanup(stashed)
                        throw PreparationError.failed(
                            "The downloaded model failed its SHA-256 integrity check.")
                    }
                    let looksGGUF = ModelFileValidator.looksLikeGGUF(stashed)
                    let outcome = DownloadOutcomeClassifier.classify(
                        httpStatus: 200, error: nil, looksLikeGGUF: looksGGUF)
                    guard case .success = outcome else {
                        DownloadFileRescuer.cleanup(stashed)
                        throw PreparationError.failed(outcome.userMessage)
                    }
                    guard self?.generations[id] == generation else {
                        DownloadFileRescuer.cleanup(stashed)
                        return
                    }
                    try DownloadFileRescuer.install(stashed: stashed, to: spec.destination)
                    try spec.sha256.lowercased().write(
                        to: spec.destination.appendingPathExtension("sha256"),
                        atomically: true,
                        encoding: .utf8)
                    stagedURL = nil
                    completedBytes += spec.sizeBytes
                    let fraction = Double(completedBytes) / Double(totalBytes)
                    self?.publishProgress(id: id, generation: generation, fraction: fraction, force: true)
                }
                self?.completeMultiShard(id: id, generation: generation)
            } catch {
                if let stagedURL { DownloadFileRescuer.cleanup(stagedURL) }
                self?.fail(id: id, generation: generation, error: error)
            }
        }
    }

    private func completeMultiShard(id: String, generation: UUID) {
        guard generations[id] == generation else { return }
        tasks[id] = nil
        generations[id] = nil
        progress[id] = nil
        lastProgressPublish[id] = nil
    }

    func cancel(_ entry: ModelCatalog.Entry) { cancel(id: entry.id) }

    func cancel(id: String) {
        tasks[id]?.cancel()
        verificationTasks.removeValue(forKey: id)?.task.cancel()
        tasks[id] = nil
        generations[id] = nil
        progress[id] = nil
        lastProgressPublish[id] = nil
    }

    func delete(_ entry: ModelCatalog.Entry, storage: StorageManager) {
        cancel(id: entry.id)
        errors[entry.id] = nil
        let folder = storage.rootURL.appendingPathComponent("models", isDirectory: true)
        let stashDirectory = folder.appendingPathComponent(".partial", isDirectory: true)
        var filesToRemove = entry.allManagedFiles
        if let projector = entry.visionProjector,
           ModelCatalog.shouldRemoveVisionProjector(for: entry, storage: storage) {
            cancel(id: projector.id)
            errors[projector.id] = nil
            filesToRemove.append(contentsOf: projector.catalogEntry.files)
        }
        var removedPaths: Set<String> = []
        for file in filesToRemove {
            let target = folder.appendingPathComponent(file.fileName)
            removedPaths.insert(target.path)
            removedPaths.insert(target.standardizedFileURL.path)
            DownloadIntegrity.removeFileAndMarker(at: target)
            if let rawURL = URL(string: file.url), let networkURL = Self.networkURL(from: rawURL) {
                for source in ModelDownloadSource.allCases {
                    for candidate in ModelDownloadRouting.candidates(for: networkURL, source: source) {
                        ParallelRangeDownloader.removeStashedDownload(for: candidate.url, in: stashDirectory)
                    }
                }
            }
        }
        if !removedPaths.isEmpty {
            Task { await LlamaServer.stopServersUsing(paths: removedPaths) }
        }
        objectWillChange.send()
    }

    private func finish(id: String, generation: UUID, destination: URL, stashed: URL,
                        expectedSHA256: String?) {
        guard generations[id] == generation else {
            DownloadFileRescuer.cleanup(stashed)
            return
        }
        defer {
            tasks[id] = nil
            generations[id] = nil
            progress[id] = nil
            lastProgressPublish[id] = nil
        }

        let looksGGUF = ModelFileValidator.looksLikeGGUF(stashed)
        let outcome = DownloadOutcomeClassifier.classify(
            httpStatus: 200, error: nil, looksLikeGGUF: looksGGUF)
        guard case .success = outcome else {
            DownloadFileRescuer.cleanup(stashed)
            errors[id] = outcome.userMessage
            return
        }

        do {
            try DownloadFileRescuer.install(stashed: stashed, to: destination)
            if let expectedSHA256 {
                try expectedSHA256.lowercased().write(
                    to: destination.appendingPathExtension("sha256"),
                    atomically: true,
                    encoding: .utf8)
            }
        } catch {
            errors[id] = "Could not save model: \(error.localizedDescription)"
        }
    }

    private func fail(id: String, generation: UUID, error: Error) {
        guard generations[id] == generation else { return }
        let outcome = DownloadOutcomeClassifier.classify(
            httpStatus: nil, error: error, looksLikeGGUF: false)
        tasks[id] = nil
        generations[id] = nil
        progress[id] = nil
        lastProgressPublish[id] = nil
        if case .cancelled = outcome { return }
        errors[id] = outcome.userMessage
    }

    private func publishProgress(id: String, generation: UUID,
                                 fraction: Double, force: Bool = false) {
        guard generations[id] == generation else { return }
        let clamped = min(1, max(0, fraction))
        let now = Date().timeIntervalSinceReferenceDate
        if !force, let last = lastProgressPublish[id],
           clamped < 1,
           clamped - last.fraction < 0.0025,
           now - last.time < 0.2 {
            return
        }
        progress[id] = clamped
        lastProgressPublish[id] = (clamped, now)
    }

    nonisolated static func sourceRefusal(for entry: ModelCatalog.Entry) -> String? {
        for file in entry.allManagedFiles {
            guard let url = URL(string: file.url) else { return "The model download URL is invalid." }
            if let refusal = sourceRefusal(for: url, requiredSHA256: file.sha256 ?? embeddedSHA256(in: url)) {
                return refusal
            }
        }
        return nil
    }

    private nonisolated static func sourceRefusal(for rawURL: URL, requiredSHA256: String?) -> String? {
        guard let url = networkURL(from: rawURL) else { return "The model download URL is invalid." }
        guard url.scheme?.lowercased() == "https" else {
            return "Model downloads must use an https:// URL."
        }
        if isHuggingFaceURL(url), !isPinnedHuggingFaceURL(url) || requiredSHA256 == nil {
            return unpinnedHuggingFaceMessage
        }
        if requiredSHA256 == nil {
            return "Model downloads must include a pinned SHA-256 hash."
        }
        return nil
    }

    private nonisolated static func embeddedSHA256(in url: URL) -> String? {
        guard let fragment = URLComponents(url: url, resolvingAgainstBaseURL: false)?.fragment,
              fragment.hasPrefix("sha256=") else { return nil }
        let digest = String(fragment.dropFirst("sha256=".count)).lowercased()
        guard digest.count == 64, digest.allSatisfy({ $0.isHexDigit }) else { return nil }
        return digest
    }

    private nonisolated static func networkURL(from url: URL) -> URL? {
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return nil
        }
        components.fragment = nil
        return components.url
    }

    private nonisolated static func isHuggingFaceURL(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "https" && url.host?.lowercased() == "huggingface.co"
    }

    private nonisolated static func isPinnedHuggingFaceURL(_ url: URL) -> Bool {
        let components = url.pathComponents
        guard let resolveIndex = components.firstIndex(of: "resolve"),
              components.indices.contains(resolveIndex + 1) else { return false }
        let revision = components[resolveIndex + 1]
        return revision.count == 40 && revision.allSatisfy({ $0.isHexDigit })
    }

    private static func isSafeFileName(_ fileName: String) -> Bool {
        !fileName.isEmpty
            && fileName.utf8.count <= 255
            && fileName == (fileName as NSString).lastPathComponent
            && fileName != "."
            && fileName != ".."
            && !fileName.contains("\0")
    }
}
