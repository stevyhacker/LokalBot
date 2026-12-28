import Combine
import Foundation
@testable import LokalBot
import XCTest

@MainActor
final class OutcomeIndexRefreshTests: XCTestCase {
    private final class Loads: @unchecked Sendable {
        private let lock = NSLock()
        private var ids: [UUID] = []

        func add(_ id: UUID) { lock.withLock { ids.append(id) } }
        func take() -> [UUID] {
            lock.withLock {
                defer { ids = [] }
                return ids
            }
        }
    }

    private final class ReadFailures: @unchecked Sendable {
        private let lock = NSLock()
        private var paths: Set<String> = []

        func set(_ urls: [URL]) { lock.withLock { paths = Set(urls.map(\.path)) } }
        func read(_ url: URL) throws -> Data {
            if lock.withLock({ paths.contains(url.path) }) { throw CocoaError(.fileReadUnknown) }
            return try Data(contentsOf: url)
        }
    }

    private var root: URL!
    private var storage: StorageManager!
    private let loads = Loads()
    private let failures = ReadFailures()

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("outcome-refresh-\(UUID())")
        storage = StorageManager(rootURL: root)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func makeIndex(settled: Bool = true) -> OutcomeIndex {
        OutcomeIndex(storage: storage, load: { [loads, failures] meeting, root in
            loads.add(meeting.id)
            return LoadedOutcomes.load(for: meeting, root: root, now: settled ? Date().addingTimeInterval(60) : Date(),
                                       read: failures.read)
        })
    }

    private func makeMeeting(_ name: String, daysAgo: Int = 0, action: String? = nil) throws -> Meeting {
        let start = Date(timeIntervalSince1970: 1_790_000_000 - Double(daysAgo) * 86_400)
        let meeting = Meeting(id: UUID(), title: name, appName: "Meet", startedAt: start,
                              endedAt: start.addingTimeInterval(1_800), relativePath: "meetings/\(name)")
        let folder = folder(meeting)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let transcript = Transcript(segments: [.init(start: 0, end: 4, speaker: "me", text: "Synthetic \(name)")], engine: "synthetic")
        try JSONEncoder().encode(transcript).write(to: folder.appendingPathComponent("transcript.json"))
        var outcomes = MeetingOutcomes(actionItems: [
            .init(text: action ?? "Send the synthetic \(name) report", owner: "Me", due: "by Friday"),
        ])
        outcomes.transcriptRevision = transcript.evidenceRevision
        try outcomes.write(to: folder)
        return meeting
    }

    private func folder(_ meeting: Meeting) -> URL { meeting.folderURL(in: storage) }

    private func assertMatchesFreshIndex(_ index: OutcomeIndex, _ meetings: [Meeting],
                                         file: StaticString = #filePath, line: UInt = #line) {
        let fresh = OutcomeIndex(storage: storage)
        fresh.refresh(meetings: meetings)
        XCTAssertEqual(index.allActionThreads, fresh.allActionThreads, file: file, line: line)
        XCTAssertEqual(index.userActionThreads, fresh.userActionThreads, file: file, line: line)
        XCTAssertEqual(index.projections.mapValues(\.outcomes), fresh.projections.mapValues(\.outcomes),
                       file: file, line: line)
        XCTAssertEqual(index.projections.mapValues(\.state), fresh.projections.mapValues(\.state),
                       file: file, line: line)
    }

    func testDeleteMergeUndoAndClipReadOnlyTheMeetingsThatChanged() async throws {
        let first = try makeMeeting("first", daysAgo: 1), second = try makeMeeting("second", daysAgo: 2)
        let third = try makeMeeting("third", daysAgo: 3), deleted = try makeMeeting("deleted", daysAgo: 4)
        let index = makeIndex()
        await index.refreshInBackground(meetings: [first, second, third, deleted])
        XCTAssertEqual(loads.take().count, 4)

        try storage.deleteMeeting(deleted)
        index.refresh(meetings: [first, second, third])
        XCTAssertEqual(loads.take(), [])
        assertMatchesFreshIndex(index, [first, second, third])

        let merged = try makeMeeting("merged", daysAgo: 1)
        index.refresh(meetings: [merged, third])
        XCTAssertEqual(loads.take(), [merged.id])
        assertMatchesFreshIndex(index, [merged, third])

        try storage.deleteMeeting(merged)
        index.refresh(meetings: [third])
        XCTAssertEqual(loads.take(), [])
        index.refresh(meetings: [first, second, third])
        XCTAssertEqual(loads.take(), [first.id, second.id])
        assertMatchesFreshIndex(index, [first, second, third])

        let clip = try makeMeeting("clip")
        index.refresh(meetings: [clip, first, second, third])
        XCTAssertEqual(loads.take(), [clip.id])
        assertMatchesFreshIndex(index, [clip, first, second, third])
    }

    func testOutsideEditsAreReadEvenWithTheSameSizeAndModificationTime() throws {
        let kept = try makeMeeting("kept"), edited = try makeMeeting("edited", action: "Send the draft budget report")
        let meetings = [kept, edited]
        let index = makeIndex()
        index.refresh(meetings: meetings)
        _ = loads.take()

        let url = folder(edited).appendingPathComponent(MeetingOutcomes.fileName)
        let before = try FileManager.default.attributesOfItem(atPath: url.path)
        let text = try String(contentsOf: url, encoding: .utf8).replacingOccurrences(of: "draft", with: "final")
        let handle = try FileHandle(forWritingTo: url)
        try handle.write(contentsOf: Data(text.utf8))
        try handle.close()
        try FileManager.default.setAttributes(
            [.modificationDate: try XCTUnwrap(before[.modificationDate])], ofItemAtPath: url.path)
        let after = try FileManager.default.attributesOfItem(atPath: url.path)
        XCTAssertEqual(after[.size] as? Int, before[.size] as? Int)

        index.refresh(meetings: meetings)
        XCTAssertEqual(loads.take(), [edited.id])
        XCTAssertTrue(index.allActionThreads.contains { $0.text == "Send the final budget report" })
        assertMatchesFreshIndex(index, meetings)
    }

    func testStateDraftTranscriptAndTitleChangesAreRead() throws {
        var meeting = try makeMeeting("source")
        let index = makeIndex()
        index.refresh(meetings: [meeting])
        let action = try XCTUnwrap(index.projection(for: meeting.id)?.outcomes.actionItems.first)

        try MeetingOutcomeStore.writeState(
            .init(actions: [action.id: .init(status: .done, userEdited: true)]), to: folder(meeting))
        index.refresh(meetings: [meeting])
        XCTAssertEqual(index.allActionThreads.first?.status, .done)

        try MeetingOutcomeStore.writeFollowUp(.init(subject: "Edited elsewhere", seeded: false), to: folder(meeting))
        index.refresh(meetings: [meeting])
        XCTAssertEqual(index.projection(for: meeting.id)?.followUp.subject, "Edited elsewhere")

        meeting.title = "Renamed"
        index.refresh(meetings: [meeting])
        XCTAssertEqual(index.allActionThreads.first?.latestReference.meetingTitle, meeting.displayTitle)

        let transcript = Transcript(segments: [.init(start: 0, end: 4, speaker: "me", text: "Replaced")], engine: "synthetic")
        try JSONEncoder().encode(transcript)
            .write(to: folder(meeting).appendingPathComponent("transcript.json"), options: .atomic)
        index.refresh(meetings: [meeting])
        XCTAssertNil(index.projection(for: meeting.id))
        XCTAssertTrue(index.allActionThreads.isEmpty)
    }

    func testCorruptMissingAndRestoredOutcomesFollowTheDisk() throws {
        let kept = try makeMeeting("kept"), damaged = try makeMeeting("damaged")
        let meetings = [kept, damaged]
        let index = makeIndex()
        index.refresh(meetings: meetings)
        let url = folder(damaged).appendingPathComponent(MeetingOutcomes.fileName)
        let original = try Data(contentsOf: url)

        for content in [Data("{ not json".utf8), Data(), nil] {
            if let content { try content.write(to: url) } else { try FileManager.default.removeItem(at: url) }
            index.refresh(meetings: meetings)
            XCTAssertEqual(Set(index.projections.keys), [kept.id])
            assertMatchesFreshIndex(index, meetings)
        }
        try original.write(to: url)
        index.refresh(meetings: meetings)
        XCTAssertEqual(index.projections.count, 2)
        assertMatchesFreshIndex(index, meetings)
        index.refresh(meetings: [])
        XCTAssertTrue(index.allActionThreads.isEmpty)
    }

    func testFilesStillSettlingAreReadAgain() throws {
        let meeting = try makeMeeting("recent")
        let index = makeIndex(settled: false)
        index.refresh(meetings: [meeting])
        index.refresh(meetings: [meeting])
        XCTAssertEqual(loads.take(), [meeting.id, meeting.id])
    }

    func testAPassingReadFailureIsReadAgainThoughTheFilesNeverChanged() throws {
        let meeting = try makeMeeting("flaky"), untouched = try makeMeeting("untouched")
        let meetings = [meeting, untouched]
        try editState(of: meeting, due: "tomorrow")
        try MeetingOutcomeStore.writeFollowUp(.init(subject: "Saved draft", seeded: false), to: folder(meeting))
        for name in [MeetingOutcomeState.fileName, FollowUpDraft.fileName] {
            let index = makeIndex()
            let before = OutcomeSourceStamp(folder: folder(meeting).path)
            failures.set([folder(meeting).appendingPathComponent(name)])
            index.refresh(meetings: meetings)
            index.refresh(meeting: meeting)
            let damaged = try XCTUnwrap(index.projection(for: meeting.id))
            XCTAssertEqual(damaged.state.actions.isEmpty, name == MeetingOutcomeState.fileName)
            XCTAssertEqual(damaged.followUp.seeded, name == FollowUpDraft.fileName)

            failures.set([])
            XCTAssertEqual(OutcomeSourceStamp(folder: folder(meeting).path), before)
            _ = loads.take()
            index.refresh(meetings: meetings)
            XCTAssertEqual(loads.take(), [meeting.id])
            assertMatchesFreshIndex(index, meetings)
            XCTAssertEqual(savedDrafts(index), savedDrafts(freshIndex(meetings)))
            index.refresh(meetings: meetings)
            XCTAssertEqual(loads.take(), [])
        }
    }

    func testDrivesWithoutDependableChangeTimesAreReadAgain() throws {
        let meeting = try makeMeeting("external")
        let index = OutcomeIndex(storage: storage, load: { [loads] meeting, root in
            loads.add(meeting.id)
            return LoadedOutcomes.load(for: meeting, root: root, now: Date().addingTimeInterval(60),
                                       keepsChangeTimes: { _ in false })
        })
        index.refresh(meetings: [meeting])
        index.refresh(meetings: [meeting])
        XCTAssertEqual(loads.take(), [meeting.id, meeting.id])
        XCTAssertFalse(OutcomeSourceStamp.keepsChangeTimes(folder: "/dev/null"))
        XCTAssertTrue(OutcomeSourceStamp.keepsChangeTimes(folder: folder(meeting).path))
    }

    func testRandomEditsDeletesMergesAndUndoMatchAFullReload() throws {
        for seed in UInt64(1)...6 {
            var random = SeededGenerator(state: seed)
            var hidden: [(merged: Meeting, sources: [Meeting])] = []
            var meetings = try (0..<6).map { try makeMeeting("s\(seed)-\($0)", daysAgo: $0, action: "Send the weekly report") }
            let index = makeIndex()
            index.refresh(meetings: meetings)
            var fullReloads = 0
            for step in 0..<60 {
                let name = "s\(seed)-new\(step)"
                let target = meetings.randomElement(using: &random)
                switch Int.random(in: 0..<12, using: &random) {
                case 0:
                    if let thread = index.allActionThreads.randomElement(using: &random) {
                        XCTAssertTrue(index.setStatus(
                            try XCTUnwrap(OutcomeStatus.allCases.randomElement(using: &random)), thread: thread))
                    }
                case 1:
                    if let target { try editState(of: target, due: "in \(step % 9 + 1) days") }
                case 2:
                    if let target, let projection = index.projection(for: target.id) {
                        XCTAssertTrue(index.saveFollowUp(
                            .init(subject: "Draft \(step)", updatedAt: target.startedAt), meetingID: projection.id))
                    }
                case 3:
                    if let target { try editInAnotherProcess(target, step: step) }
                case 4:
                    if let target {
                        try Data("{ broken".utf8).write(to: folder(target).appendingPathComponent(MeetingOutcomes.fileName))
                    }
                case 5:
                    if let target, meetings.count > 2 {
                        try storage.deleteMeeting(target)
                        meetings.removeAll { $0.id == target.id }
                    }
                case 6:
                    if meetings.count > 2 {
                        let sources = Array(meetings.shuffled(using: &random).prefix(2))
                        let merged = try makeMeeting(name, daysAgo: step % 9, action: "Review the merged report")
                        meetings.removeAll { meeting in sources.contains { $0.id == meeting.id } }
                        meetings.append(merged)
                        hidden.append((merged, sources))
                    }
                case 7:
                    if let undo = hidden.popLast(), meetings.contains(where: { $0.id == undo.merged.id }) {
                        try storage.deleteMeeting(undo.merged)
                        meetings.removeAll { $0.id == undo.merged.id }
                        meetings += undo.sources
                    }
                case 8:
                    meetings.append(try makeMeeting(name, daysAgo: step % 9, action: "Send the weekly report"))
                case 9:
                    if let target {
                        try editState(of: target, due: "tomorrow")
                        try MeetingOutcomeStore.writeFollowUp(
                            .init(subject: "Outside \(step)", updatedAt: target.startedAt, seeded: false), to: folder(target))
                        let names = [MeetingOutcomeState.fileName, FollowUpDraft.fileName].filter { _ in
                            Bool.random(using: &random)
                        }
                        failures.set(names.map { folder(target).appendingPathComponent($0) })
                        index.refresh(meetings: meetings)
                        failures.set([])
                    }
                case 10:
                    if let target {
                        let name = try XCTUnwrap(OutcomeSourceStamp.fileNames.randomElement(using: &random))
                        let path = folder(target).appendingPathComponent(name).path
                        if FileManager.default.fileExists(atPath: path) {
                            try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: path)
                            index.refresh(meetings: meetings)
                            try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: path)
                        }
                    }
                default:
                    if let position = meetings.indices.randomElement(using: &random) {
                        meetings[position].title = "Renamed \(step)"
                    }
                }
                index.refresh(meetings: meetings)
                fullReloads += meetings.count
                assertMatchesFreshIndex(index, meetings)
                XCTAssertEqual(savedDrafts(index), savedDrafts(freshIndex(meetings)))
            }
            XCTAssertLessThan(loads.take().count, fullReloads)
        }
    }

    private struct SeededGenerator: RandomNumberGenerator {
        var state: UInt64

        mutating func next() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var value = state
            value = (value ^ (value >> 30)) &* 0xBF58_476D_1CE4_E5B9
            value = (value ^ (value >> 27)) &* 0x94D0_49BB_1331_11EB
            return value ^ (value >> 31)
        }
    }

    private func freshIndex(_ meetings: [Meeting]) -> OutcomeIndex {
        let index = OutcomeIndex(storage: storage)
        index.refresh(meetings: meetings)
        return index
    }

    private func savedDrafts(_ index: OutcomeIndex) -> [UUID: FollowUpDraft] {
        index.projections.mapValues { projection in
            var draft = projection.followUp
            if draft.seeded { draft.updatedAt = .distantPast }
            return draft
        }
    }

    private func editState(of meeting: Meeting, due: String) throws {
        guard let action = MeetingOutcomes.load(from: folder(meeting))?.actionItems.first else { return }
        var state = MeetingOutcomeStore.loadState(from: folder(meeting))
        state.actions[action.id] = .init(dueOverride: due, updatedAt: meeting.startedAt, userEdited: true)
        try MeetingOutcomeStore.writeState(state, to: folder(meeting))
    }

    private func editInAnotherProcess(_ meeting: Meeting, step: Int) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = ["-c", """
            touch -r "$1" "$1.time" && sed "s/report/r\(1000 + step)t/" "$1" > "$1.next" \
            && cat "$1.next" > "$1" && touch -r "$1.time" "$1" && rm "$1.time" "$1.next"
            """, "sh", folder(meeting).appendingPathComponent(MeetingOutcomes.fileName).path]
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
    }

    func testRapidRepeatedClicksKeepDiskAndThreadsInStep() throws {
        let meetings = try (0..<6).map { try makeMeeting("sync\($0)", daysAgo: $0, action: "Send the weekly synthetic report") }
        let index = makeIndex()
        index.refresh(meetings: meetings)
        for click in 0..<30 {
            let thread = try XCTUnwrap(index.allActionThreads.first)
            XCTAssertEqual(thread.meetingCount, meetings.count)
            XCTAssertTrue(index.setStatus(click.isMultiple(of: 2) ? .done : .open, thread: thread))
            if click % 7 == 0 { index.refresh(meetings: meetings) }
        }
        XCTAssertEqual(index.allActionThreads.first?.status, .open)
        assertMatchesFreshIndex(index, meetings)
        index.refresh(meetings: meetings)
        assertMatchesFreshIndex(index, meetings)
    }

    func testMarkingSeveralThreadsRegroupsOnceAndReportsOnlyTheFailures() throws {
        let meetings = try (0..<4).map { try makeMeeting("sync\($0)", daysAgo: $0) }
        var notified: [[UUID]] = []
        let index = OutcomeIndex(storage: storage, onWorkflowStateChanged: { notified.append($0.map(\.id)) })
        index.refresh(meetings: meetings)
        var regroupings = 0
        let observer = index.$userActionThreads.dropFirst().sink { _ in regroupings += 1 }
        defer { observer.cancel() }
        let blocked = try XCTUnwrap(index.allActionThreads.first { $0.latestReference.meetingID == meetings[1].id })
        try FileManager.default.createDirectory(
            at: folder(meetings[1]).appendingPathComponent(MeetingOutcomeState.fileName), withIntermediateDirectories: true)

        let failures = index.setStatus(.done, threads: index.allActionThreads)

        XCTAssertEqual(Set(failures.keys), [blocked.id])
        XCTAssertEqual(regroupings, 1)
        XCTAssertEqual(notified, [[meetings[0].id, meetings[2].id, meetings[3].id]])
        XCTAssertEqual(index.allActionThreads.filter { $0.status == .open }.map(\.id), [blocked.id])

        let stale = index.allActionThreads
        XCTAssertTrue(index.setStatus(.deferred, thread: stale[0]))
        XCTAssertEqual(Set(index.setStatus(.done, threads: [stale[0], stale[2]]).keys), [stale[0].id])
    }

    func testRegroupingReusesDueDatesUntilTheirInputsChange() throws {
        let meeting = try makeMeeting("memo")
        var projection = try XCTUnwrap(MeetingOutcomeProjection.load(for: meeting, storage: storage))
        let action = projection.outcomes.actionItems[0]
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = try XCTUnwrap(TimeZone(identifier: "UTC"))
        var auckland = utc
        auckland.timeZone = try XCTUnwrap(TimeZone(identifier: "Pacific/Auckland"))
        var memo = ActionThreadMemo()
        func due(_ calendar: Calendar) -> Date? {
            let reused = ActionThreadClusterer.cluster(projection.actionReferences, memo: &memo, calendar: calendar)
            var empty = ActionThreadMemo()
            XCTAssertEqual(reused, ActionThreadClusterer.cluster(
                projection.actionReferences, memo: &empty, calendar: calendar))
            return reused.first?.resolvedDueDate
        }

        let first = due(utc)
        XCTAssertNotNil(first)
        XCTAssertEqual(memo.computations, 2)
        projection.state.actions[action.id] = .init(status: .done, userEdited: true)
        XCTAssertEqual(due(utc), first)
        XCTAssertEqual(memo.computations, 2)
        XCTAssertNotEqual(due(auckland), first)
        XCTAssertEqual(due(utc), first)
        projection.state.actions[action.id]?.dueOverride = "2026-11-03"
        projection.state.actions[action.id]?.dueCorrectedAt = meeting.startedAt
        XCTAssertNotEqual(due(utc), first)
    }
}
