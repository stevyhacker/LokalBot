import Darwin
import XCTest
@testable import LokalBot

final class ParallelRangeDownloaderTests: XCTestCase {
    private let url = URL(string: "https://models.example/model.gguf")!
    private var stashDirectory: URL!
    private var session: URLSession!

    override func setUp() {
        super.setUp()
        RangeServerStub.reset()
        stashDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-ranged-\(UUID().uuidString)", isDirectory: true)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RangeServerStub.self]
        session = URLSession(configuration: configuration)
    }

    override func tearDown() {
        session.invalidateAndCancel()
        try? FileManager.default.removeItem(at: stashDirectory)
        RangeServerStub.reset()
        super.tearDown()
    }

    func testRangedDownloadWritesEachByteToDiskOnce() async throws {
        let blob = Self.numberedBytes(count: 48 * 1024 * 1024)
        RangeServerStub.configure(blob: blob)

        let before = try Self.logicalWriteBytes()
        let staged = try await download(partSize: 4 * 1024 * 1024, maxConcurrentParts: 4)
        let written = try Self.logicalWriteBytes() - before

        XCTAssertLessThan(
            written, UInt64(blob.count) * 3 / 2,
            "a \(blob.count)-byte download dirtied \(written) bytes of files")
        XCTAssertEqual(try Data(contentsOf: staged), blob)
    }

    func testRetryFetchesOnlyMissingPartsAndAssemblesExactBytes() async throws {
        let partSize: Int64 = 256 * 1024
        let blob = Self.numberedBytes(count: 3 * 1024 * 1024 + 123)
        let failingStart = partSize * 2
        RangeServerStub.configure(blob: blob, failingRangeStarts: [failingStart])

        do {
            _ = try await download(partSize: partSize, maxConcurrentParts: 1)
            XCTFail("the failing part must stop the first attempt")
        } catch ParallelRangeDownloader.DownloadError.unexpectedRangeStatus(let status) {
            XCTAssertEqual(status, 500)
        }

        let manifestURL = stashDirectory.appendingPathComponent(
            "LokalBot-resume-\(ParallelRangeDownloader.stashName(for: url)).json")
        let state = try JSONDecoder().decode(
            ParallelRangeDownloader.ResumeState.self, from: Data(contentsOf: manifestURL))
        XCTAssertEqual(state.completedParts, [0, 1])
        let totalParts = ParallelRangeDownloader.ranges(
            totalBytes: Int64(blob.count), partSize: partSize).count

        RangeServerStub.configure(blob: blob)
        let staged = try await download(partSize: partSize, maxConcurrentParts: 3)

        let retried = RangeServerStub.rangeRequests
        XCTAssertEqual(retried.count, totalParts - 2)
        XCTAssertFalse(retried.contains("bytes=0-\(partSize - 1)"))
        XCTAssertTrue(retried.contains("bytes=\(failingStart)-\(failingStart + partSize - 1)"))
        XCTAssertEqual(try Data(contentsOf: staged), blob)
    }

    func testWholeFileAnswerToARangeIsRejectedBeforeWriting() async throws {
        let blob = Self.numberedBytes(count: 1024 * 1024)
        RangeServerStub.configure(blob: blob, ignoresRanges: true)

        do {
            _ = try await download(partSize: 256 * 1024, maxConcurrentParts: 2)
            XCTFail("a 200 answer to a ranged request must fail the download")
        } catch ParallelRangeDownloader.DownloadError.unexpectedRangeStatus(let status) {
            XCTAssertEqual(status, 200)
        }

        let partial = ParallelRangeDownloader.stashPartialURL(for: url, in: stashDirectory)
        let size = try FileManager.default.attributesOfItem(atPath: partial.path)[.size] as? NSNumber
        XCTAssertEqual(size?.int64Value, 0)
    }

    func testDroppedPartContinuesFromTheBytesItAlreadyHas() async throws {
        let blob = Self.numberedBytes(count: 512 * 1024)
        RangeServerStub.configure(blob: blob, faults: Array(
            repeating: .init(bytesBeforeFault: 64 * 1024, error: .networkConnectionLost), count: 5))
        let seen = ProgressLog()

        let staged = try await download(partSize: 256 * 1024, maxConcurrentParts: 1, seen: seen)

        XCTAssertEqual(try Data(contentsOf: staged), blob)
        XCTAssertEqual(RangeServerStub.rangeStarts, [0, 65_536, 131_072, 196_608, 262_144, 327_680])
        XCTAssertEqual(seen.values, seen.values.sorted())
        XCTAssertEqual(seen.values.last, Int64(blob.count))
    }

    func testPartRestartsWhenTheFileChangedOnTheServer() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        RangeServerStub.configure(blob: blob, faults: [
            .init(bytesBeforeFault: 64 * 1024, error: .networkConnectionLost,
                  etag: "\"old\"", body: Data(repeating: 0x78, count: blob.count)),
        ])

        let staged = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)

        XCTAssertEqual(RangeServerStub.rangeStarts, [0, 65_536, 0])
        XCTAssertEqual(try Data(contentsOf: staged), blob)
    }

    func testServerWithoutAFileVersionRestartsThePartAndStillGivesUp() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        RangeServerStub.configure(blob: blob, faults: Array(
            repeating: .init(bytesBeforeFault: 64 * 1024, error: .networkConnectionLost, etag: "W/\"weak\""),
            count: 50))

        await assertDownloadFails(with: .networkConnectionLost)

        XCTAssertEqual(RangeServerStub.rangeStarts, [0, 0, 0, 0])
    }

    func testGivingUpIsBoundedAndTheNextRunKeepsThePartialPart() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        let offline = RangeFault(error: .notConnectedToInternet)
        let dropped = RangeFault(bytesBeforeFault: 128 * 1024, error: .networkConnectionLost)
        RangeServerStub.configure(blob: blob, faults: [dropped] + Array(repeating: offline, count: 50))

        await assertDownloadFails(with: .notConnectedToInternet)
        XCTAssertEqual(RangeServerStub.rangeStarts.count, 5)

        RangeServerStub.configure(blob: blob)
        let seen = ProgressLog()
        let staged = try await download(partSize: 256 * 1024, maxConcurrentParts: 1, seen: seen)

        XCTAssertEqual(RangeServerStub.rangeStarts, [131_072])
        XCTAssertEqual(seen.values.first, 131_072)
        XCTAssertEqual(try Data(contentsOf: staged), blob)
    }

    func testRefusalsFailAtOnceAndABusyServerIsAskedAgain() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        for status in [401, 403, 404, 416] {
            RangeServerStub.configure(blob: blob, faults: [.init(status: status)])
            do {
                _ = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)
                XCTFail("HTTP \(status) must fail the download")
            } catch ParallelRangeDownloader.DownloadError.unexpectedRangeStatus(let refused) {
                XCTAssertEqual(refused, status)
            }
            XCTAssertEqual(RangeServerStub.rangeStarts.count, 1)
        }

        RangeServerStub.configure(blob: blob, faults: [
            .init(status: 503, retryAfter: "0.4"), .init(status: 429),
        ])
        let started = ContinuousClock.now
        _ = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)
        XCTAssertGreaterThanOrEqual(ContinuousClock.now - started, .milliseconds(400))
        XCTAssertEqual(RangeServerStub.rangeStarts.count, 3)
    }

    func testWholeFileAnswerToAResumedRangeIsRejected() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        RangeServerStub.configure(blob: blob, faults: [
            .init(bytesBeforeFault: 64 * 1024, error: .networkConnectionLost), .init(body: blob, status: 200),
        ])
        do {
            _ = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)
            XCTFail("a 200 answer to a resumed range must fail the download")
        } catch ParallelRangeDownloader.DownloadError.unexpectedRangeStatus(let status) {
            XCTAssertEqual(status, 200)
        }
        let partial = ParallelRangeDownloader.stashPartialURL(for: url, in: stashDirectory)
        XCTAssertEqual(try Data(contentsOf: partial).count, 64 * 1024)
    }

    func testCancellingDuringALongWaitReturnsPromptly() async throws {
        RangeServerStub.configure(blob: Self.numberedBytes(count: 256 * 1024), faults: [
            .init(status: 503, retryAfter: "30"),
        ])
        let task = Task { try await download(partSize: 256 * 1024, maxConcurrentParts: 1) }
        while RangeServerStub.rangeStarts.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(100))
        let cancelled = ContinuousClock.now
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("a cancelled download must not finish")
        } catch {
            XCTAssertTrue(DownloadOutcomeClassifier.isUserCancellation(error), "\(error)")
        }
        XCTAssertLessThan(ContinuousClock.now - cancelled, .seconds(2))
    }

    func testStartingOfflineWaitsForTheConnection() async throws {
        let blob = Self.numberedBytes(count: 256 * 1024)
        RangeServerStub.configure(blob: blob, offlineProbes: 6)
        let staged = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)
        XCTAssertEqual(try Data(contentsOf: staged), blob)
    }

    func testDownloadsNeverWaitForConnectivitySoSilentConnectionsTimeOut() {
        let shared = DownloadURLSession.make()
        let own = DownloadURLSession.failingFast(like: shared)
        defer { shared.invalidateAndCancel(); own.invalidateAndCancel() }
        XCTAssertTrue(shared.configuration.waitsForConnectivity)
        XCTAssertFalse(own.configuration.waitsForConnectivity)
        XCTAssertTrue(own.delegate is DownloadURLSession.HTTPSRedirectGuard)
        XCTAssertFalse(own.configuration.httpShouldSetCookies)
    }

    func testFailedWritesAreNeverCountedOrSaved() throws {
        let partial = stashDirectory.appendingPathComponent("part")
        let manifest = stashDirectory.appendingPathComponent("manifest.json")
        try FileManager.default.createDirectory(at: stashDirectory, withIntermediateDirectories: true)
        try Data(count: 100).write(to: partial)
        let file = try FileHandle(forWritingTo: partial)
        defer { try? file.close() }
        let ranges = ParallelRangeDownloader.ranges(totalBytes: 400, partSize: 200)
        let saved = ParallelRangeDownloader.ResumeState(
            url: "u", totalBytes: 400, partSize: 200, validator: "v", completedParts: [1, 7],
            partialParts: [.init(index: 0, bytes: 150, version: "v"), .init(index: 9, bytes: 1, version: "v")])
        let usable = RangeDownloadLedger.usable(saved, ranges: ranges, fileSize: 100)
        XCTAssertEqual(usable.completedParts, [])
        XCTAssertEqual(usable.partialParts, [])

        let ledger = RangeDownloadLedger(
            state: usable, ranges: ranges, manifestURL: manifest, partialURL: partial,
            fileDescriptor: file.fileDescriptor, progress: { _ in })
        ledger.accept(0, version: "v")
        ledger.wrote(0, bytes: 100)
        ledger.save()
        let state = try JSONDecoder().decode(
            ParallelRangeDownloader.ResumeState.self, from: Data(contentsOf: manifest))
        XCTAssertEqual(state.partialParts, [.init(index: 0, bytes: 100, version: "v")])

        try FileManager.default.removeItem(at: manifest)
        try FileManager.default.removeItem(at: partial)
        try Data(count: 100).write(to: partial)
        ledger.save()
        XCTAssertFalse(FileManager.default.fileExists(atPath: manifest.path))
    }

    func testRetryDelayIsBoundedAndHonoursRetryAfter() throws {
        let policy = DownloadRetryPolicy()
        let dropped = URLError(.networkConnectionLost)
        XCTAssertEqual(policy.delay(fruitlessTries: 0, after: dropped, jitter: 1), 0.5)
        XCTAssertEqual(policy.delay(fruitlessTries: 4, after: dropped, jitter: 1), 4)
        XCTAssertEqual(policy.delay(fruitlessTries: 40, after: dropped, jitter: 1), 16)
        let busy = DownloadRetryPolicy.Postponed(error: dropped, retryAfter: 9_000)
        XCTAssertEqual(policy.delay(fruitlessTries: 1, after: busy, jitter: 1), 60)
        let response = try XCTUnwrap(HTTPURLResponse(
            url: url, statusCode: 503, httpVersion: nil,
            headerFields: ["Retry-After": "Wed, 21 Oct 2026 07:28:00 GMT"]))
        let now = Date(timeIntervalSince1970: 1_792_567_660)
        XCTAssertEqual(DownloadRetryPolicy.retryAfter(response, now: now), 20)
        XCTAssertFalse(DownloadRetryPolicy.isTransient(POSIXError(.ENOSPC)))
        XCTAssertFalse(DownloadRetryPolicy.isTransient(URLError(.serverCertificateUntrusted)))
    }

    private func assertDownloadFails(with code: URLError.Code) async {
        do {
            _ = try await download(partSize: 256 * 1024, maxConcurrentParts: 1)
            XCTFail("the download must give up")
        } catch {
            XCTAssertEqual((error as? URLError)?.code, code)
        }
    }

    private static let quickRetry: DownloadRetryPolicy = {
        var policy = DownloadRetryPolicy()
        policy.triesWithoutProgress = 4
        policy.firstDelay = 0.005
        policy.longestDelay = 0.02
        policy.offlineRecheck = 0.01
        return policy
    }()

    private func download(partSize: Int64, maxConcurrentParts: Int,
                          seen: ProgressLog = ProgressLog()) async throws -> URL {
        try await ParallelRangeDownloader.download(
            from: url,
            session: session,
            partSize: partSize,
            maxConcurrentParts: maxConcurrentParts,
            minimumRangedBytes: 1,
            stashDirectory: stashDirectory,
            retry: Self.quickRetry,
            progress: { seen.append($0.bytesWritten) })
    }

    private static func numberedBytes(count: Int) -> Data {
        var data = Data(count: count)
        data.withUnsafeMutableBytes { buffer in
            let words = buffer.bindMemory(to: UInt32.self)
            for index in words.indices {
                words[index] = UInt32(truncatingIfNeeded: index)
            }
        }
        return data
    }

    private static func logicalWriteBytes() throws -> UInt64 {
        var info = rusage_info_v4()
        let result = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
                proc_pid_rusage(getpid(), RUSAGE_INFO_V4, $0)
            }
        }
        guard result == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        return info.ri_logical_writes
    }
}

private final class ProgressLog: @unchecked Sendable {
    private let lock = NSLock()
    private var log: [Int64] = []

    var values: [Int64] { lock.withLock { log } }
    func append(_ value: Int64) { lock.withLock { log.append(value) } }
}

private struct RangeFault {
    var bytesBeforeFault = 0
    var error: URLError.Code?
    var etag: String?
    var body: Data?
    var status = 206
    var retryAfter: String?
}

private final class RangeServerStub: URLProtocol {
    private struct State {
        var blob = Data()
        var ignoresRanges = false
        var failingRangeStarts: Set<Int64> = []
        var rangeRequests: [String] = []
        var faults: [RangeFault] = []
        var offlineProbes = 0
    }

    private static let deliveryPause: TimeInterval = 0.05
    private static let lock = NSLock()
    nonisolated(unsafe) private static var state = State()

    static func configure(blob: Data, ignoresRanges: Bool = false,
                          failingRangeStarts: Set<Int64> = [], faults: [RangeFault] = [],
                          offlineProbes: Int = 0) {
        lock.withLock {
            state = State(blob: blob, ignoresRanges: ignoresRanges,
                          failingRangeStarts: failingRangeStarts, faults: faults,
                          offlineProbes: offlineProbes)
        }
    }

    static func reset() {
        lock.withLock { state = State() }
    }

    static var rangeRequests: [String] {
        lock.withLock { state.rangeRequests }
    }

    static var rangeStarts: [Int] {
        rangeRequests.compactMap { parse($0)?.0 }
    }

    override static func canInit(with request: URLRequest) -> Bool { true }
    override static func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let rangeHeader = request.value(forHTTPHeaderField: "Range")
        let isHead = request.httpMethod == "HEAD"
        let (current, fault): (State, RangeFault?) = Self.lock.withLock {
            if isHead, Self.state.offlineProbes > 0 {
                Self.state.offlineProbes -= 1
                return (Self.state, RangeFault(error: .notConnectedToInternet))
            }
            if !isHead, let rangeHeader { Self.state.rangeRequests.append(rangeHeader) }
            let fault = isHead || Self.state.faults.isEmpty ? nil : Self.state.faults.removeFirst()
            return (Self.state, fault)
        }
        let total = current.blob.count

        if isHead, let error = fault?.error {
            client?.urlProtocol(self, didFailWithError: URLError(error))
            return
        }
        if isHead {
            respond(status: 200, headers: [
                "Content-Length": "\(total)",
                "Accept-Ranges": "bytes",
                "ETag": "\"stub-etag\"",
            ], body: nil)
            return
        }
        guard !current.ignoresRanges, let rangeHeader,
              let (start, end) = Self.parse(rangeHeader), end < total else {
            respond(status: 200, headers: ["Content-Length": "\(total)"], body: current.blob)
            return
        }
        if current.failingRangeStarts.contains(Int64(start)) {
            respond(status: 500, headers: ["Content-Length": "0"], body: nil)
            return
        }
        let etag = fault?.etag ?? "\"stub-etag\""
        if let fault, fault.status != 206 {
            respond(status: fault.status,
                    headers: fault.retryAfter.map { ["Retry-After": $0] } ?? [:], body: fault.body)
            return
        }
        if let fault, let error = fault.error {
            let source = fault.body ?? current.blob
            respond(status: 206, headers: [
                "Content-Length": "\(end - start + 1)",
                "Content-Range": "bytes \(start)-\(end)/\(total)",
                "ETag": etag,
            ], body: source.subdata(in: start..<(start + fault.bytesBeforeFault)), failure: error)
            return
        }
        let slice = current.blob.subdata(in: start..<(end + 1))
        respond(status: 206, headers: [
            "Content-Length": "\(slice.count)",
            "Content-Range": "bytes \(start)-\(end)/\(total)",
            "ETag": etag,
        ], body: slice)
    }

    override func stopLoading() {}

    private func respond(status: Int, headers: [String: String], body: Data?,
                         failure: URLError.Code? = nil) {
        guard let url = request.url,
              let response = HTTPURLResponse(
                  url: url, statusCode: status, httpVersion: "HTTP/1.1",
                  headerFields: headers) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        if let body {
            let chunk = 64 * 1024
            var offset = 0
            while offset < body.count {
                let end = min(offset + chunk, body.count)
                client?.urlProtocol(self, didLoad: body.subdata(in: offset..<end))
                offset = end
            }
        }
        if let failure {
            Thread.sleep(forTimeInterval: Self.deliveryPause)
            client?.urlProtocol(self, didFailWithError: URLError(failure))
            return
        }
        client?.urlProtocolDidFinishLoading(self)
    }

    private static func parse(_ header: String) -> (Int, Int)? {
        guard header.hasPrefix("bytes=") else { return nil }
        let bounds = header.dropFirst("bytes=".count).split(separator: "-")
        guard bounds.count == 2, let start = Int(bounds[0]), let end = Int(bounds[1]),
              start <= end else { return nil }
        return (start, end)
    }
}
