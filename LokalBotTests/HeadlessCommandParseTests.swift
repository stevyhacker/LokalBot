import XCTest
@testable import LokalBot

final class HeadlessCommandParseTests: XCTestCase {
    func testDictationReplayRequiresExplicitFixtureAndServer() {
        XCTAssertEqual(HeadlessCommand.parse(["app", "--dictation-replay", "/tmp/input.json", "--server-url", "http://127.0.0.1:18973/v1"]),
                       .dictationReplay(input: URL(fileURLWithPath: "/tmp/input.json"), endpoint: URL(string: "http://127.0.0.1:18973/v1")!))
        XCTAssertNil(HeadlessCommand.parse(["app", "--dictation-replay", "/tmp/input.json"]))
    }
    func testCotypingReplayRequiresExplicitFixtureAndModel() {
        XCTAssertEqual(
            HeadlessCommand.parse(["LokalBot", "--cotyping-replay", "/tmp/fixture.json", "--model-path", "/tmp/model.gguf"]),
            .cotypingReplay(input: URL(fileURLWithPath: "/tmp/fixture.json"),
                            engine: .local(model: URL(fileURLWithPath: "/tmp/model.gguf"))))
        XCTAssertNil(HeadlessCommand.parse(["LokalBot", "--cotyping-replay", "/tmp/fixture.json"]))
    }

    func testCotypingReplayAcceptsOnlyEncryptedOrLoopbackRemoteEndpoints() {
        let base = ["LokalBot", "--cotyping-replay", "/tmp/fixture.json", "--completions-model", "qwen-3.8-27b"]
        XCTAssertEqual(
            HeadlessCommand.parse(base + ["--completions-url", "https://api.cerebras.ai/v1",
                                          "--completions-extra-body", #"{"top_k":20}"#]),
            .cotypingReplay(input: URL(fileURLWithPath: "/tmp/fixture.json"),
                            engine: .remote(baseURL: URL(string: "https://api.cerebras.ai/v1")!,
                                            model: "qwen-3.8-27b", extraBodyJSON: #"{"top_k":20}"#)))
        XCTAssertEqual(
            HeadlessCommand.parse(base + ["--completions-url", "http://127.0.0.1:18080/v1"]),
            .cotypingReplay(input: URL(fileURLWithPath: "/tmp/fixture.json"),
                            engine: .remote(baseURL: URL(string: "http://127.0.0.1:18080/v1")!,
                                            model: "qwen-3.8-27b", extraBodyJSON: nil)))
        XCTAssertEqual(
            HeadlessCommand.parse(base + ["--completions-url", "https://openrouter.ai/api/v1", "--completions-chat"]),
            .cotypingReplay(input: URL(fileURLWithPath: "/tmp/fixture.json"),
                            engine: .remote(baseURL: URL(string: "https://openrouter.ai/api/v1")!,
                                            model: "qwen-3.8-27b", extraBodyJSON: nil, chat: true)))
        XCTAssertNil(HeadlessCommand.parse(base + ["--completions-url", "http://api.example.com/v1"]))
        XCTAssertNil(HeadlessCommand.parse(["LokalBot", "--cotyping-replay", "/tmp/fixture.json",
                                            "--completions-url", "https://api.cerebras.ai/v1"]))
    }

    func testRemoteReplayRetriesOnlyTransientFailures() {
        func status(_ code: Int, retryAfter: TimeInterval? = nil) -> Error {
            TextEngineError.httpStatus(code: code, detail: "", retryAfter: retryAfter)
        }
        XCTAssertEqual(CotypingQualityReplay.retryDelay(after: status(429, retryAfter: 3), attempt: 1), 3)
        XCTAssertEqual(CotypingQualityReplay.retryDelay(after: status(503), attempt: 3), 4)
        XCTAssertNil(CotypingQualityReplay.retryDelay(after: status(401), attempt: 1))
        XCTAssertNil(CotypingQualityReplay.retryDelay(after: status(400), attempt: 1))
        XCTAssertEqual(CotypingQualityReplay.extraBody(from: #"{"top_k":20}"#)?["top_k"] as? Int, 20)
        XCTAssertEqual(CotypingQualityReplay.extraBody(from: nil)?.isEmpty, true)
        XCTAssertNil(CotypingQualityReplay.extraBody(from: "[1]"))
    }

    func testParsesExportDiagnostics() {
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--export-diagnostics", "/tmp/d.zip"]),
                       .exportDiagnostics(destination: URL(fileURLWithPath: "/tmp/d.zip")))
    }

    func testParsesHealthWithDayAndJSON() {
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--health"]), .health(dayKey: nil, json: false))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--health", "--day", "2026-09-29", "--json"]),
                       .health(dayKey: "2026-09-29", json: true))
    }

    func testParsesRecordCaptureWithAnOptionalScenario() {
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--record-capture", "30"]),
                       .recordCapture(seconds: 30, scenario: "real"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--record-capture", "45", "--scenario", "meet-join"]),
                       .recordCapture(seconds: 45, scenario: "meet-join"))
        XCTAssertNil(HeadlessCommand.parse(["LokalBot", "--record-capture", "soon"]))
    }

    func testGatedHeadlessCommandsParseOnlyWhenTestHooksAreCompiledIn() {
        XCTAssertTrue(HeadlessCommand.testHooksEnabled)
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--chat", "hi"]), .chat(question: "hi"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--agent", "hi"]), .agent(prompt: "hi"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--search", "redis"]), .search(query: "redis"))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--record", "5"]), .record(seconds: 5))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--shot-test"]), .shotTest)
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--digest"]), .digest(dayKey: nil))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--dream"]), .dream(dayKey: nil))
        XCTAssertEqual(HeadlessCommand.parse(["LokalBot", "--agent-sessions"]), .agentSessions(dayKey: nil))
    }

    func testLibraryInstanceLockRefusesSecondAcquireUntilReleased() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("headless-lock-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        var first: LibraryInstanceLock? = LibraryInstanceLock.acquire(root: root, timeout: 0)
        XCTAssertNotNil(first)
        XCTAssertNil(LibraryInstanceLock.acquire(root: root, timeout: 0))
        first = nil
        XCTAssertNotNil(LibraryInstanceLock.acquire(root: root, timeout: 0))
    }

    func testLibraryInstanceLockFailsClosedWhenLockCannotBeOpenedOrIsSymlink() throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("headless-lock-failclosed-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }

        let fileAsRoot = base.appendingPathComponent("not-a-directory")
        try Data("x".utf8).write(to: fileAsRoot)
        XCTAssertNil(LibraryInstanceLock.acquire(root: fileAsRoot, timeout: 0))

        let symlinkRoot = base.appendingPathComponent("symlink-root", isDirectory: true)
        try FileManager.default.createDirectory(at: symlinkRoot, withIntermediateDirectories: true)
        let outsideTarget = base.appendingPathComponent("outside-target")
        try FileManager.default.createSymbolicLink(
            at: symlinkRoot.appendingPathComponent(LibraryInstanceLock.fileName),
            withDestinationURL: outsideTarget)
        XCTAssertNil(LibraryInstanceLock.acquire(root: symlinkRoot, timeout: 0))
        XCTAssertFalse(FileManager.default.fileExists(atPath: outsideTarget.path))

        let readOnlyRoot = base.appendingPathComponent("readonly-root", isDirectory: true)
        try FileManager.default.createDirectory(at: readOnlyRoot, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: readOnlyRoot.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: readOnlyRoot.path) }
        XCTAssertNil(LibraryInstanceLock.acquire(root: readOnlyRoot, timeout: 0))
    }
}
