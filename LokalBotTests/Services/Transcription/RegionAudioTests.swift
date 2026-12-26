import XCTest
@testable import LokalBot

final class RegionAudioTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("lokalbot-region-audio-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: directory)
    }

    private final class ListeningASR: TranscriptionEngine, @unchecked Sendable {
        let displayName = "Listening fixture"
        let supportsStreaming = false
        var heard: [[Float]] = []
        var afterRegion: (Int) throws -> Void = { _ in }

        func prepare(progress: ModelPreparationProgressHandler?) async throws {}

        func transcribe(audio: URL, language: String?) async throws -> Transcript {
            let reader = try SpanAudioReader(url: audio)
            heard.append(try reader.samples(from: 0, to: reader.duration))
            try afterRegion(heard.count)
            return Transcript(segments: [.init(start: 0, end: reader.duration, speaker: "", text: "Region words")],
                              engine: displayName)
        }
    }

    private let turns: [DiarizedSegment] = (0..<4).map {
        .init(start: Double($0), end: Double($0 + 1), speakerId: $0.isMultiple(of: 2) ? "A" : "B")
    }

    private func track(_ name: String, levels: [Float]) throws -> URL {
        let url = directory.appendingPathComponent(name)
        try OnnxTranscriptionEngine.writeWav(levels.flatMap { [Float](repeating: $0, count: 16_000) }, to: url)
        return url
    }

    @MainActor
    private func transcribe(_ url: URL, engine: ListeningASR) async throws -> Transcript {
        try await AttributedTrackTranscriber.transcribe(
            url: url, duration: 4, diarization: turns, source: .system, engine: engine, language: nil, prompt: nil)
    }

    private func levels(_ engine: ListeningASR) -> [Float] {
        engine.heard.map { (($0.first ?? 0) * 10).rounded() / 10 }
    }

    @MainActor
    func testEachRegionHearsItsOwnPartOfTheTrack() async throws {
        let engine = ListeningASR()

        let transcript = try await transcribe(try track("track.wav", levels: [0.1, 0.2, 0.3, 0.4]), engine: engine)

        XCTAssertEqual(engine.heard.map(\.count), Array(repeating: 16_000, count: 4))
        XCTAssertEqual(levels(engine), [0.1, 0.2, 0.3, 0.4])
        XCTAssertEqual(transcript.segments.map(\.speaker), ["them 1", "them 2", "them 1", "them 2"])
    }

    @MainActor
    func testATrackReplacedMidwayStaysOneOpenRecording() async throws {
        let url = try track("track.wav", levels: [0.1, 0.2, 0.3, 0.4])
        let replacement = try track("replacement.wav", levels: [0.9, 0.9, 0.9, 0.9])
        let engine = ListeningASR()
        engine.afterRegion = { count in
            guard count == 2 else { return }
            try FileManager.default.removeItem(at: url)
            try FileManager.default.moveItem(at: replacement, to: url)
        }

        _ = try await transcribe(url, engine: engine)

        XCTAssertEqual(levels(engine), [0.1, 0.2, 0.3, 0.4],
                       "the speaker turns belong to the recording that was open, and reopening it costs time per region")
    }

    @MainActor
    func testCancellationStopsBeforeTheNextRegion() async throws {
        let url = try track("track.wav", levels: [0.1, 0.2, 0.3, 0.4])
        let engine = ListeningASR()
        engine.afterRegion = { count in
            if count == 2 { withUnsafeCurrentTask { $0?.cancel() } }
        }

        let job = Task { try await transcribe(url, engine: engine) }

        do {
            _ = try await job.value
            XCTFail("a cancelled track unexpectedly finished")
        } catch is CancellationError {
        }
        XCTAssertEqual(engine.heard.count, 2)
    }

    @MainActor
    func testAMissingTrackStillFails() async throws {
        let engine = ListeningASR()

        do {
            _ = try await transcribe(directory.appendingPathComponent("missing.wav"), engine: engine)
            XCTFail("a missing track unexpectedly finished")
        } catch {
            XCTAssertFalse(error is CancellationError)
        }
        XCTAssertTrue(engine.heard.isEmpty)
    }
}
