import AVFoundation
import Network
import os
import XCTest
@testable import LokalBot

private final class FakeSocket: MuseRealtimeSocket, @unchecked Sendable {
    private let lock = NSLock()
    private var replies: [String]
    private var sentMessages: [URLSessionWebSocketTask.Message] = []
    private var isClosed = false
    private let closeAfterReplies: Duration?

    init(replies: [String], closeAfterReplies: Duration? = .milliseconds(300)) {
        self.replies = replies
        self.closeAfterReplies = closeAfterReplies
    }

    var sent: [URLSessionWebSocketTask.Message] { lock.withLock { sentMessages } }
    var closed: Bool { lock.withLock { isClosed } }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        try lock.withLock {
            if isClosed { throw URLError(.networkConnectionLost) }
            sentMessages.append(message)
        }
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        if let next = lock.withLock({ replies.isEmpty ? nil : replies.removeFirst() }) { return .string(next) }
        if let closeAfterReplies {
            try await Task.sleep(for: closeAfterReplies)
            close()
        }
        while !closed { try await Task.sleep(for: .milliseconds(5)) }
        throw URLError(.networkConnectionLost)
    }

    func close() { lock.withLock { isClosed = true } }
}

@MainActor
private final class Recorder {
    var outputs: [MuseLiveTextTrack.Output] = []
    var turns: [MuseLiveTextTrack.Output] { outputs.filter { if case .progress = $0 { false } else { true } } }
}

private final class ConnectCount: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0
    var count: Int { lock.withLock { value } }
    func increment() { lock.withLock { value += 1 } }
}

private func json(_ object: [String: Any]) -> String {
    (try? JSONSerialization.data(withJSONObject: object)).map { String(decoding: $0, as: UTF8.self) } ?? "{}"
}

private func writeTrack(_ url: URL, seconds: Double) throws {
    let settings: [String: Any] = [
        AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000.0, AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsBigEndianKey: false,
        AVLinearPCMIsNonInterleaved: true,
    ]
    let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
    let frames = AVAudioFrameCount(seconds * 16_000)
    let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames))
    buffer.frameLength = frames
    let channel = try XCTUnwrap(buffer.floatChannelData?[0])
    for index in 0..<Int(frames) { channel[index] = 0.1 * sin(Float(index) * 0.05) }
    try file.write(from: buffer)
}

final class MuseLiveTextTests: XCTestCase {
    func testParsesTheRealtimeEvents() {
        XCTAssertEqual(MuseLiveText.parse(#"{"sessionId":"s1"}"#), .acknowledged(sessionID: "s1"))
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"speechStart","audioProcessedMs":6940,"turnId":1}"#),
                       .speechStart(turn: 1, milliseconds: 6940))
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"transcript","transcript":"I'll send the","final":false,"audioProcessedMs":8080}"#),
                       .partial("I'll send the"))
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"transcript","transcript":"","final":true,"audioProcessedMs":19760}"#),
                       .ignored)
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"speechComplete","audioProcessedMs":10060,"turnId":1,"transcript":" I'll send the deck. "}"#),
                       .speechComplete(turn: 1, milliseconds: 10060, text: "I'll send the deck."))
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"audioProgress","audioProcessedMs":15520}"#), .ignored)
        XCTAssertEqual(MuseLiveText.parse(#"{"type":"error","message":"Invalid key"}"#), .failed("Invalid key"))
        XCTAssertEqual(MuseLiveText.parse("not json"), .ignored)
    }

    func testHandshakeCarriesTheKeyAndEndpointingMode() {
        let message = MuseLiveText.handshake(key: "k", keywords: ["Ana"])
        XCTAssertEqual((message["authorization"] as? [String: String])?["accessToken"], "Bearer k")
        XCTAssertEqual(message["mode"] as? String, "ENDPOINTING")
        XCTAssertEqual(message["audioEncoding"] as? String, "PCM_16KHZ")
        XCTAssertEqual(message["keywords"] as? [String], ["Ana"])
        XCTAssertNil(MuseLiveText.handshake(key: "k", keywords: [])["keywords"])
    }

    func testPCM16IsClampedLittleEndian() {
        let samples: [Float] = [0, 1, -1, 2, -0.5]
        let data = samples.withUnsafeBufferPointer { MuseLiveText.pcm16($0) }
        let values = data.withUnsafeBytes { Array($0.bindMemory(to: Int16.self)).map(Int16.init(littleEndian:)) }
        XCTAssertEqual(values, [0, 32_767, -32_767, 32_767, -16_383])
    }

    func testFastLiveTextNeedsItsOwnSwitchAndTheApproval() {
        var settings = AppSettings()
        settings.approvedRemoteInferenceOrigins = ["https://api.meta.ai"]
        XCTAssertNotNil(MuseLiveText.unavailableReason(settings), "off by default, even with the approval")
        settings.museLiveTextEnabled = true
        settings.approvedRemoteInferenceOrigins = []
        XCTAssertEqual(MuseLiveText.unavailableReason(settings), MetaModelAPI.ConnectionError.notApproved.errorDescription)
    }

    func testPacerStartsNearTheLiveEdgeAndNeverRewinds() {
        XCTAssertEqual(MuseLiveTextPacer.origin(fileLength: 100_000, resumeFrom: nil), 52_000)
        XCTAssertEqual(MuseLiveTextPacer.origin(fileLength: 100_000, resumeFrom: 80_000), 80_000)
        XCTAssertEqual(MuseLiveTextPacer.origin(fileLength: 100_000, resumeFrom: 10_000), 52_000,
                       "a resumed session skips audio from a pause rather than racing ahead of real time")
        XCTAssertEqual(MuseLiveTextPacer.origin(fileLength: 20_000, resumeFrom: nil), 0)
    }

    func testPacerSendsWhatIsRecordedAndPadsAStalledTrack() {
        var pacer = MuseLiveTextPacer(originFrame: 0)
        XCTAssertEqual(pacer.plan(fileLength: 16_000, elapsedSeconds: 0).read, 16_000, "a short backlog goes at once")
        XCTAssertEqual(pacer.plan(fileLength: 17_600, elapsedSeconds: 0.1).read, 1_600)
        XCTAssertEqual(pacer.plan(fileLength: 17_600, elapsedSeconds: 1.0).silence, 0)
        let padded = pacer.plan(fileLength: 17_600, elapsedSeconds: 3.0)
        XCTAssertEqual(padded.read, 0)
        XCTAssertEqual(padded.silence, 48_000 - 17_600 - 8_000)
        XCTAssertEqual(pacer.cursor, 40_000)
        XCTAssertEqual(pacer.plan(fileLength: 50_000, elapsedSeconds: 3.2).read, 10_000)
        pacer.unread(128)
        XCTAssertEqual(pacer.cursor, 49_872)
        var fresh = MuseLiveTextPacer(originFrame: 0)
        XCTAssertEqual(fresh.plan(fileLength: 160_000, elapsedSeconds: 0).read, 48_000)
    }

    @MainActor
    func testSessionStreamsAudioAndReportsTurnsOnTheRecordingTimeline() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("muse-live-\(UUID().uuidString).caf")
        defer { try? FileManager.default.removeItem(at: url) }
        try writeTrack(url, seconds: 5)
        let socket = FakeSocket(replies: [
            json(["sessionId": "s1"]),
            json(["type": "speechStart", "audioProcessedMs": 500, "turnId": 0]),
            json(["type": "transcript", "transcript": "I'll send", "final": false, "audioProcessedMs": 900]),
            json(["type": "speechComplete", "audioProcessedMs": 1_800, "turnId": 0, "transcript": "I'll send the deck."]),
        ])
        let track = MuseLiveTextTrack(source: url, tick: .milliseconds(10), connect: { _ in socket })
        let recorder = Recorder()
        do {
            try await track.run(key: "test-key", keywords: ["Ana"], resumeFrom: nil) { recorder.outputs.append($0) }
            XCTFail("a session ends when the server closes it")
        } catch {}

        XCTAssertEqual(recorder.turns, [
            .connected(origin: 2),
            .partial(time: 2.5, text: "I'll send"),
            .line(time: 2.5, text: "I'll send the deck."),
        ])
        let sent = socket.sent
        guard case .string(let hello) = sent.first else { return XCTFail("the handshake goes first") }
        XCTAssertTrue(hello.contains("Bearer test-key"))
        XCTAssertTrue(hello.contains("ENDPOINTING"))
        let audio = sent.dropFirst().compactMap { message -> Data? in
            if case .data(let data) = message { data } else { nil }
        }
        XCTAssertEqual(Double(audio.reduce(0) { $0 + $1.count }), 48_000 * 2, accuracy: 512)
        XCTAssertTrue(audio.allSatisfy { $0.count <= 3_200 }, "100 ms frames at most")
        XCTAssertTrue(socket.closed)
    }

    @MainActor
    func testRefusedHandshakeFailsWithTheServersMessage() async throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("muse-live-\(UUID().uuidString).caf")
        defer { try? FileManager.default.removeItem(at: url) }
        try writeTrack(url, seconds: 1)
        let socket = FakeSocket(replies: [json(["type": "error", "message": "Invalid key"])])
        let track = MuseLiveTextTrack(source: url, tick: .milliseconds(10), connect: { _ in socket })
        let recorder = Recorder()
        do {
            try await track.run(key: "bad", keywords: [], resumeFrom: nil) { recorder.outputs.append($0) }
            XCTFail("expected a refusal")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("Invalid key"), error.localizedDescription)
        }
        XCTAssertTrue(recorder.outputs.isEmpty)
        XCTAssertEqual(socket.sent.count, 1, "no audio before the session is accepted")
    }

    @MainActor
    func testMissingTrackOpensNoSession() async throws {
        let missing = FileManager.default.temporaryDirectory.appendingPathComponent("missing-\(UUID().uuidString).caf")
        let connections = ConnectCount()
        let track = MuseLiveTextTrack(source: missing, connect: { _ in
            connections.increment()
            return FakeSocket(replies: [])
        })
        try await track.run(key: "k", keywords: [], resumeFrom: nil) { _ in }
        XCTAssertEqual(connections.count, 0, "no call audio yet means nothing is sent or billed")
    }

    @MainActor
    func testPreviewStreamsTurnsAsLinesWhenFastLiveTextIsOn() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("muse-preview-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try writeTrack(root.appendingPathComponent(AudioPreviewTee.micFileName), seconds: 5)
        let socket = FakeSocket(replies: [
            json(["sessionId": "s1"]),
            json(["type": "speechStart", "audioProcessedMs": 500, "turnId": 0]),
            json(["type": "speechComplete", "audioProcessedMs": 1_800, "turnId": 0, "transcript": "I'll send the deck."]),
        ], closeAfterReplies: nil)
        let transcriber = LiveMeetingTranscriber(
            storageRoot: root,
            museTrack: { MuseLiveTextTrack(source: $0, tick: .milliseconds(10), connect: { _ in socket }) },
            museConnection: { _ in ("test-key", []) },
            settings: { AppSettings() })
        transcriber.prepare(folder: root)
        transcriber.activate()
        XCTAssertEqual(transcriber.engine, .muse)
        XCTAssertTrue(transcriber.deliversTurns)
        let deadline = Date().addingTimeInterval(3)
        while transcriber.lines.isEmpty, Date() < deadline { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(transcriber.lines.map(\.text), ["I'll send the deck."])
        XCTAssertEqual(transcriber.lines.first?.speaker, "local", "the microphone track is the person")
        XCTAssertEqual(transcriber.lines.first?.time ?? 0, 2.5, accuracy: 0.001)
        XCTAssertEqual(transcriber.previewStartTime ?? 0, 2, accuracy: 0.001)
        transcriber.stop()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(socket.closed, "stopping the preview closes the session")
    }

    @MainActor
    func testPreviewStaysLocalWhenFastLiveTextIsUnavailable() {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("muse-preview-\(UUID().uuidString)")
        let transcriber = LiveMeetingTranscriber(storageRoot: root, museConnection: { _ in nil }, settings: { AppSettings() })
        transcriber.prepare(folder: root)
        transcriber.activate()
        XCTAssertEqual(transcriber.engine, .local)
        XCTAssertFalse(transcriber.deliversTurns)
        transcriber.stop()
    }

    @MainActor
    func testMuseReconnectLoopStopsWhenConsentOrToggleIsRevoked() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("muse-revoke-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try writeTrack(root.appendingPathComponent(AudioPreviewTee.micFileName), seconds: 5)

        var settings = AppSettings()
        settings.museLiveTextEnabled = true
        settings.approvedRemoteInferenceOrigins = [MetaModelAPI.origin]
        let connections = ConnectCount()
        let transcriber = LiveMeetingTranscriber(
            storageRoot: root,
            timing: .init(idlePoll: .milliseconds(5), retryBaseSeconds: 0.005),
            museTrack: { source in
                MuseLiveTextTrack(source: source, tick: .milliseconds(10), connect: { _ in
                    connections.increment()
                    settings.approvedRemoteInferenceOrigins = []
                    return FakeSocket(replies: [json(["sessionId": "s1"])], closeAfterReplies: .milliseconds(20))
                })
            },
            museConnection: { config in
                config.museLiveTextEnabled && config.metaModelAPIApproved ? ("test-key", []) : nil
            },
            settings: { settings })

        transcriber.prepare(folder: root)
        transcriber.activate()
        let deadline = Date().addingTimeInterval(3)
        while transcriber.state != .off, Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(transcriber.state, .off)
        XCTAssertFalse(transcriber.isRunning)
        XCTAssertEqual(connections.count, 1)
    }

    @MainActor
    func testTogglingMuseOffWhenNotRunningMusePreservesActiveRecordingLiveTextState() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("muse-toggle-\(UUID().uuidString)")
        let folder1 = root.appendingPathComponent("meeting-1", isDirectory: true)
        let folder2 = root.appendingPathComponent("meeting-2", isDirectory: true)
        try FileManager.default.createDirectory(at: folder1, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: folder2, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try writeTrack(folder1.appendingPathComponent(AudioPreviewTee.micFileName), seconds: 5)
        try writeTrack(folder2.appendingPathComponent(AudioPreviewTee.micFileName), seconds: 5)

        let app = AppState(storage: StorageManager(rootURL: root))
        app.settings.museLiveTextEnabled = true
        app.settings.approvedRemoteInferenceOrigins = [MetaModelAPI.origin]

        let transcriber = LiveMeetingTranscriber(
            storageRoot: root,
            detectSpeech: { _ in false },
            transcribe: { _, _ in Transcript(segments: [], engine: "local") },
            timing: .init(idlePoll: .milliseconds(5), retryBaseSeconds: 0.005),
            museTrack: { source in
                MuseLiveTextTrack(source: source, tick: .milliseconds(10), connect: { _ in
                    FakeSocket(replies: [
                        json(["sessionId": "s1"]),
                        json(["type": "speechStart", "audioProcessedMs": 500, "turnId": 0]),
                        json(["type": "speechComplete", "audioProcessedMs": 1_800, "turnId": 0, "transcript": "Captured line."]),
                    ], closeAfterReplies: nil)
                })
            },
            museConnection: { config in
                config.museLiveTextEnabled && config.metaModelAPIApproved ? ("test-key", []) : nil
            },
            settings: { app.settings })
        app.installLiveTranscriberForTesting(transcriber)

        transcriber.prepare(folder: folder1)
        transcriber.activate()
        XCTAssertEqual(transcriber.engine, .muse)
        XCTAssertTrue(transcriber.isRunning)
        transcriber.stop()
        XCTAssertEqual(transcriber.engine, .local)
        XCTAssertFalse(transcriber.isRunning)

        transcriber.prepare(folder: folder2)
        app.settings.museLiveTextEnabled = false
        app.settings.approvedRemoteInferenceOrigins = []
        transcriber.activate()
        XCTAssertTrue(transcriber.isRunning)
        XCTAssertEqual(transcriber.engine, .local)
        transcriber.stop()

        app.settings.approvedRemoteInferenceOrigins = [MetaModelAPI.origin]
        app.settings.museLiveTextEnabled = true
        transcriber.prepare(folder: folder1)
        transcriber.activate()
        let deadline = Date().addingTimeInterval(3)
        while transcriber.lines.isEmpty, Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(transcriber.lines.map(\.text), ["Captured line."])
        XCTAssertEqual(transcriber.engine, .muse)
        transcriber.pause()
        XCTAssertEqual(transcriber.state, .paused)
        XCTAssertFalse(transcriber.isRunning)

        app.settings.museLiveTextEnabled = false
        app.settings.approvedRemoteInferenceOrigins = []
        XCTAssertEqual(transcriber.lines.map(\.text), ["Captured line."])
        transcriber.activate()
        XCTAssertTrue(transcriber.isRunning)
        XCTAssertEqual(transcriber.engine, .local)
        transcriber.stop()

        app.settings.approvedRemoteInferenceOrigins = [MetaModelAPI.origin]
        app.settings.museLiveTextEnabled = true
        transcriber.prepare(folder: folder1)
        transcriber.activate()
        XCTAssertTrue(transcriber.isRunning)
        XCTAssertEqual(transcriber.engine, .muse)
        app.settings.museLiveTextEnabled = false
        XCTAssertFalse(transcriber.isRunning)
        XCTAssertEqual(transcriber.state, .off)
    }

    func testRealtimeSocketRefusesWebSocketRedirects() async throws {
        let session = URLSessionMuseRealtimeSocket.session
        XCTAssertFalse(session.configuration.httpShouldSetCookies)
        XCTAssertNil(session.configuration.urlCache)
        let delegate = try XCTUnwrap(session.delegate as? URLSessionTaskDelegate)
        let sourceURL = URL(string: "https://api.meta.ai/v1/asr/realtime")!
        let redirectURL = URL(string: "https://attacker.example/steal")!
        let response = try XCTUnwrap(HTTPURLResponse(
            url: sourceURL,
            statusCode: 307,
            httpVersion: "HTTP/1.1",
            headerFields: ["Location": redirectURL.absoluteString]))
        let dummyTask = session.dataTask(with: sourceURL)
        let decided = expectation(description: "redirect decision")
        let nextRequest = OSAllocatedUnfairLock<URLRequest?>(initialState: URLRequest(url: redirectURL))
        delegate.urlSession?(
            session,
            task: dummyTask,
            willPerformHTTPRedirection: response,
            newRequest: URLRequest(url: redirectURL)) { result in
                nextRequest.withLock { $0 = result }
                decided.fulfill()
            }
        await fulfillment(of: [decided], timeout: 2)
        XCTAssertNil(nextRequest.withLock { $0 })

        let destination = try MuseRedirectFixture { _ in
            Data("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".utf8)
        }
        try await destination.start()
        defer { destination.stop() }

        let source = try MuseRedirectFixture { _ in
            Data(("HTTP/1.1 307 Temporary Redirect\r\n"
                + "Location: ws://127.0.0.1:\(destination.port)/hijack\r\n"
                + "Content-Length: 0\r\nConnection: close\r\n\r\n").utf8)
        }
        try await source.start()
        defer { source.stop() }

        let socket = URLSessionMuseRealtimeSocket(
            url: URL(string: "ws://127.0.0.1:\(source.port)/v1/asr/realtime")!)
        defer { socket.close() }
        do {
            _ = try await socket.receive()
            XCTFail("Expected redirected WebSocket upgrade to fail")
        } catch {}
        XCTAssertEqual(source.connectionCount, 1)
        XCTAssertEqual(destination.connectionCount, 0)
    }
}

private final class MuseRedirectFixture: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "muse-redirect-fixture")
    private let reply: @Sendable (String) -> Data
    private var connections = 0
    var connectionCount: Int { queue.sync { connections } }
    var port: UInt16 { listener.port!.rawValue }

    init(reply: @escaping @Sendable (String) -> Data) throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        self.reply = reply
    }

    func start() async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            listener.stateUpdateHandler = { [weak self] state in
                switch state {
                case .ready:
                    self?.listener.stateUpdateHandler = nil
                    continuation.resume()
                case .failed(let error):
                    self?.listener.stateUpdateHandler = nil
                    continuation.resume(throwing: error)
                default: break
                }
            }
            listener.newConnectionHandler = { [weak self] connection in
                guard let self else { connection.cancel(); return }
                self.connections += 1
                connection.start(queue: self.queue)
                connection.receive(minimumIncompleteLength: 1, maximumLength: 16_384) { data, _, _, _ in
                    let request = String(decoding: data ?? Data(), as: UTF8.self)
                    connection.send(content: self.reply(request), completion: .contentProcessed { _ in
                        connection.cancel()
                    })
                }
            }
            listener.start(queue: queue)
        }
    }

    func stop() { listener.cancel() }
}
