import SQLite3
import XCTest
@testable import LokalBot

@MainActor
final class TranscriptSpeakerLookupTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("speaker-lookup-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    func testChunksNameSpeakersLikeTheTranscriptAndFollowRenames() {
        var random = SeededGenerator(state: 0x5EED)
        for _ in 0..<150 {
            var transcript = Self.randomTranscript(using: &random)
            assertChunksMatch(transcript)

            for speaker in Self.labels.shuffled(using: &random).prefix(4) {
                transcript.setSpeakerAlias(Self.aliases.randomElement(using: &random), for: speaker)
                assertChunksMatch(transcript)
                transcript.confirmSpeaker(speaker, isUser: [true, false, nil].randomElement(using: &random)!)
                assertChunksMatch(transcript)
                transcript.setSpeakerAlias(nil, for: speaker)
                assertChunksMatch(transcript)
            }
        }
    }

    func testSearchRowsNameSpeakersLikeTheTranscriptAndFollowRenames() throws {
        var random = SeededGenerator(state: 0xCAFE)
        let (storage, meetings) = try fixture(count: 1)
        let databaseURL = root.appendingPathComponent("lookup.sqlite")
        let index = SearchIndex(databaseURL: databaseURL)
        let database = try XCTUnwrap(SQLiteDatabase(url: databaseURL, readOnly: true))

        for round in 1...15 {
            var transcript = Self.randomTranscript(using: &random)
            for rename in 0...1 {
                if rename == 1 { transcript.setSpeakerAlias("Zoë Šarić", for: transcript.segments[0].speaker) }
                try save(transcript, for: meetings[0], in: storage, age: Double(round * 2 + rename))
                index.reindex(meetings[0], storage: storage)
                let speakers = database.query(
                    "SELECT speaker FROM docs WHERE kind = 'segment' ORDER BY rowid"
                ) { String(cString: sqlite3_column_text($0, 0)) }
                XCTAssertEqual(speakers, transcript.segments.map { transcript.displaySpeaker(for: $0.speaker) })
            }
        }
    }

    func testMergedMeetingNamesSpeakersLikeItsSources() async throws {
        var random = SeededGenerator(state: 0xF00D)
        let (storage, meetings) = try fixture(count: 2)
        let transcripts = meetings.map { _ in Self.randomTranscript(using: &random) }
        for (meeting, transcript) in zip(meetings, transcripts) { try save(transcript, for: meeting, in: storage) }

        let result = try await MeetingMergeService.merge(meetings: meetings, title: "Merged", storage: storage)

        let merged = try JSONDecoder().decode(Transcript.self, from: Data(
            contentsOf: result.meeting.folderURL(in: storage).appendingPathComponent("transcript.json")))
        var expected: [String: String] = [:]
        for (index, transcript) in transcripts.enumerated() {
            for segment in transcript.segments {
                let key = Transcript.canonicalSpeakerKey(segment.speaker)
                expected["source\(index + 1):\(key.isEmpty ? "speaker" : key)"]
                    = "\(transcript.displaySpeaker(for: key)) · source \(index + 1)"
            }
        }
        XCTAssertEqual(merged.speakerAliases, expected)
        assertChunksMatch(merged)
    }

    func testStoredSpeakerNamesMatchTheTranscript() {
        var random = SeededGenerator(state: 0xBEEF)
        for _ in 0..<50 {
            let transcript = Self.randomTranscript(using: &random)
            let speakers = (Self.labels + ["them 9"]).map {
                MeetingDetailPresentation.Speaker(
                    id: Transcript.canonicalSpeakerKey($0), name: "", colorIndex: 0, isUser: false, needsName: false)
            }
            let stored = MeetingDetailPresentation.storedSpeakerNames(in: transcript, speakers: speakers)
            for speaker in speakers {
                XCTAssertEqual(stored[speaker.id], transcript.displaySpeaker(for: speaker.id))
            }
        }
    }

    func testUnnamedSpeakersDoNotRescanTheTranscriptPerSegment() async throws {
        let unnamed = Self.longTranscript(named: false)
        let named = Self.longTranscript(named: true)
        XCTAssertLessThan(
            fastest { _ = EmbeddingIndex.transcriptChunks(unnamed) },
            fastest { _ = EmbeddingIndex.transcriptChunks(named) } * 6)

        let (storage, meetings) = try fixture(count: 2)
        let index = SearchIndex(databaseURL: root.appendingPathComponent("scaling.sqlite"))
        try save(named, for: meetings[0], in: storage)
        try save(unnamed, for: meetings[1], in: storage)
        let namedReindex = fastest(runs: 1) { index.reindex(meetings[0], storage: storage) }
        let unnamedReindex = fastest(runs: 1) { index.reindex(meetings[1], storage: storage) }
        XCTAssertLessThan(unnamedReindex, namedReindex * 6)
    }

    private func assertChunksMatch(_ transcript: Transcript, line: UInt = #line) {
        let expected = transcript.segments
            .map { "\(transcript.displaySpeaker(for: $0.speaker)): \($0.text)\n" }.joined()
        XCTAssertEqual(
            Data(EmbeddingIndex.transcriptChunks(transcript).map(\.text).joined().utf8), Data(expected.utf8), line: line)
    }

    private func fastest(runs: Int = 3, _ work: () -> Void) -> Duration {
        (0..<runs).map { _ in ContinuousClock().measure(work) }.min()!
    }

    private func fixture(count: Int) throws -> (StorageManager, [Meeting]) {
        try MeetingFixture.write((0..<count).map {
            .init(title: "Meeting \($0)", startedAt: Date(timeIntervalSince1970: 1_752_000_000 + Double($0) * 3_600),
                  summary: "## Decisions\n\nKeep the plan.", transcriptLines: ["One.", "Two."])
        }, under: root)
        let storage = StorageManager(rootURL: root)
        return (storage, storage.loadMeetings().sorted { $0.startedAt < $1.startedAt })
    }

    private func save(_ transcript: Transcript, for meeting: Meeting, in storage: StorageManager, age: Double = 0) throws {
        let url = meeting.folderURL(in: storage).appendingPathComponent("transcript.json")
        try JSONEncoder().encode(transcript).write(to: url)
        try FileManager.default.setAttributes(
            [.modificationDate: Date().addingTimeInterval(60 + age)], ofItemAtPath: url.path)
    }

    private static let labels = [
        "", "  ", "me", " Me ", "them", "THEM", "them 1", "Them 2 ", "local", "local 1", "local unclear",
        "them unclear", "unknown", "source1:them 2", "говорник 3", "话者 2", "المتحدث ١", "İpek", "straße"
    ]
    private static let aliases = ["Ana Marić", "Марко", "花子", "ليلى", "Ana Marić · source 1", "Me", "Them 1", "  ", ""]

    private static func randomTranscript(using random: inout SeededGenerator) -> Transcript {
        let sources: [SpeakerAttribution.Source] = [.microphone, .system, .unknown]
        let identities: [SpeakerAttribution.Identity] = [.user, .other, .unresolved]
        let methods: [SpeakerAttribution.Method] = [
            .track, .diarization, .overlappingSpeech, .suspectedEcho, .confirmation, .profile, .legacy
        ]
        let pool = Array(labels.shuffled(using: &random).prefix(Int.random(in: 1...8, using: &random)))
        let settled = Bool.random(using: &random)
        let attributions = Dictionary(uniqueKeysWithValues: pool.map { label in
            (label, SpeakerAttribution(source: sources.randomElement(using: &random)!,
                                       identity: identities.randomElement(using: &random)!,
                                       method: methods.randomElement(using: &random)!))
        })
        let segments = (0..<Int.random(in: 1...40, using: &random)).map { index in
            let speaker = pool.randomElement(using: &random)!
            var attribution = Int.random(in: 0..<4, using: &random) == 0 ? nil : attributions[speaker]
            if !settled { attribution?.identity = identities.randomElement(using: &random)! }
            return Transcript.Segment(
                start: Double(index) * 5, end: Double(index) * 5 + 4, speaker: speaker,
                text: "Update \(index) on the plan.", attribution: attribution)
        }
        var names: [String: String] = [:]
        for label in pool where Bool.random(using: &random) { names[label] = aliases.randomElement(using: &random)! }
        return Transcript(segments: segments, engine: "test", speakerAliases: names)
    }

    private static func longTranscript(named: Bool) -> Transcript {
        let segments = (0..<3_000).map {
            Transcript.Segment(start: Double($0) / 2, end: Double($0) / 2 + 0.4,
                               speaker: "them \($0 % 6)", text: "Update \($0) on the plan.")
        }
        let names = named ? Dictionary(uniqueKeysWithValues: (0..<6).map { ("them \($0)", "Person \($0)") }) : [:]
        return Transcript(segments: segments, engine: "test", speakerAliases: names)
    }

    private struct SeededGenerator: RandomNumberGenerator {
        var state: UInt64

        mutating func next() -> UInt64 {
            state ^= state << 13
            state ^= state >> 7
            state ^= state << 17
            return state
        }
    }
}
