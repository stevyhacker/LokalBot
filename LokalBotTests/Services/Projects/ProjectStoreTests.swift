import XCTest
@testable import LokalBot

private struct NoteEngine: TextEngine {
    var displayName: String { "Stub" }
    func generate(system: String, prompt: String, context: [String]) async throws -> String {
        #"{"overview": "The pilot passed review.", "points": [{"text": "Passed review.", "source": "M1"}], "open_questions": []}"#
    }
}

@MainActor
final class ProjectStoreTests: XCTestCase {
    private var root: URL!
    private var directory: URL { root.appendingPathComponent("projects", isDirectory: true) }

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory
            .appendingPathComponent("ProjectStoreTests-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func project(_ id: UUID, meetingID: UUID = UUID(), line: String = "Larkspur pilot passed review.") -> ProjectProfile {
        ProjectProfile(
            id: "tracked:" + id.uuidString, name: "Larkspur", kind: .tracked(id), otherNames: [],
            meetings: [.init(id: meetingID, title: "Product Standup", startedAt: Date(),
                             mentions: [.init(text: line, seek: nil)])],
            myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
    }

    func testTrackingRenamingMergingAndHidingPersist() throws {
        let store = ProjectStore(directory: directory)
        let larkspur = try XCTUnwrap(store.track(name: "  Larkspur  "))
        XCTAssertEqual(store.track(name: "larkspur"), larkspur, "The same name is not tracked twice")
        let spike = try XCTUnwrap(store.track(name: "Larkspur pilot", otherNames: ["Heron vault", "larkspur pilot", " "]))
        XCTAssertEqual(store.curation.tracked(spike)?.otherNames, ["Heron vault"])

        store.update(larkspur, name: "Larkspur platform", otherNames: ["Larkspur"])
        store.merge(spike, into: larkspur)
        store.hideSuggestion(named: "Labs")
        store.hideSuggestion(named: "labs")

        let reloaded = ProjectStore(directory: directory)
        XCTAssertEqual(reloaded.curation.tracked.map(\.name), ["Larkspur platform"])
        XCTAssertEqual(reloaded.curation.tracked.first?.otherNames, ["Larkspur", "Larkspur pilot", "Heron vault"])
        XCTAssertEqual(reloaded.curation.hiddenNames, ["labs"])
        XCTAssertTrue(reloaded.curation.isHidden("LABS"))
        XCTAssertEqual(reloaded.curation.trackedProject(named: "heron vault")?.id, larkspur)
        XCTAssertEqual(ProjectCuration.load(libraryRoot: root)?.trackedNames,
                       ["Larkspur platform", "Larkspur", "Larkspur pilot", "Heron vault"])
        XCTAssertNil(ProjectCuration.load(libraryRoot: root.appendingPathComponent("missing")))

        _ = reloaded.track(name: "Labs")
        XCTAssertFalse(reloaded.curation.isHidden("Labs"))
        reloaded.stopTracking(larkspur)
        XCTAssertEqual(reloaded.curation.tracked.map(\.name), ["Labs"])
    }

    func testNotesAreWithdrawnWithTheirMeetingsAndProjects() async throws {
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Larkspur"))
        let meetingID = UUID()
        let profile = project(id, meetingID: meetingID)
        XCTAssertEqual(store.summaryState(for: profile), .missing)

        await store.writeSummary(for: profile, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertEqual(store.summaries[id]?.overview, "The pilot passed review.")
        XCTAssertEqual(store.summaries[id]?.points.first?.meetingID, meetingID)
        XCTAssertEqual(store.summaryState(for: profile), .current)
        XCTAssertEqual(store.summaryState(for: project(id, meetingID: meetingID, line: "Larkspur is paused.")), .outdated)
        XCTAssertEqual(ProjectStore(directory: directory).summaries[id]?.overview, "The pilot passed review.")

        store.withdrawSummaries(missingFrom: [meetingID])
        XCTAssertNotNil(store.summaries[id])
        store.withdrawSummaries(citing: [meetingID])
        XCTAssertNil(store.summaries[id])
        XCTAssertNil(ProjectStore(directory: directory).summaries[id])

        await store.writeSummary(for: profile, automatic: false, location: "this Mac") { NoteEngine() }
        store.stopTracking(id)
        XCTAssertNil(store.summaries[id])
    }

    func testAutomaticWritesTryEachEvidenceOnce() async throws {
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Larkspur"))
        let profile = project(id)
        XCTAssertTrue(store.shouldWriteAutomatically(profile))

        struct FailingEngine: Error {}
        await store.writeSummary(for: profile, automatic: true, location: "this Mac") { throw FailingEngine() }
        XCTAssertNotNil(store.errors[id])
        XCTAssertFalse(store.shouldWriteAutomatically(profile), "A failed automatic write is not retried on every visit")
        XCTAssertTrue(store.shouldWriteAutomatically(project(id, line: "Larkspur is paused.")))
    }

    func testAssignmentsRulesMergeAndDayWithdrawalPersist() async throws {
        let store = ProjectStore(directory: directory)
        let atlas = try XCTUnwrap(store.track(name: "Atlas"))
        let legacy = try XCTUnwrap(store.track(name: "Legacy"))
        let start = Date(timeIntervalSince1970: 1_780_000_000)
        let end = start.addingTimeInterval(1_800)

        store.assignWork(dayKey: "2026-05-27", start: start, end: end, to: legacy)
        store.addRule(kind: .agentProject, value: "legacy-repo", to: legacy)
        store.merge(legacy, into: atlas)

        let reloaded = ProjectStore(directory: directory)
        XCTAssertEqual(reloaded.curation.assignments.first?.projectID, atlas)
        XCTAssertEqual(reloaded.curation.rules.first?.projectID, atlas)

        var timelineProfile = ProjectProfile(
            id: "tracked:" + atlas.uuidString, name: "Atlas", kind: .tracked(atlas), otherNames: [],
            meetings: [], myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
        timelineProfile.workSessions = [
            .init(id: "t1", dayKey: "2026-05-27", start: start, end: end, duration: 1_800,
                  title: "Atlas design", apps: ["Figma"], isAssigned: true),
        ]
        await reloaded.writeSummary(for: timelineProfile, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertEqual(reloaded.summaries[atlas]?.sourceDayKeys, ["2026-05-27"])

        reloaded.withdrawSummaries(citingDays: ["2026-05-27"])
        XCTAssertNil(reloaded.summaries[atlas])

        if let ruleID = reloaded.curation.rules.first?.id {
            reloaded.removeRule(ruleID)
        }
        reloaded.clearWorkAssignment(dayKey: "2026-05-27", start: start, end: end)
        XCTAssertTrue(reloaded.curation.rules.isEmpty)
        XCTAssertTrue(reloaded.curation.assignments.isEmpty)
    }

    func testAssignAndClearWorkSplitOverlappingAssignments() throws {
        let store = ProjectStore(directory: directory)
        let atlas = try XCTUnwrap(store.track(name: "Atlas"))
        let beta = try XCTUnwrap(store.track(name: "Beta"))
        let base = Date(timeIntervalSince1970: 1_780_000_000)
        let at: (Int) -> Date = { base.addingTimeInterval(TimeInterval($0 * 60)) }

        store.assignWork(dayKey: "2026-05-27", start: at(0), end: at(90), to: nil)
        store.assignWork(dayKey: "2026-05-27", start: at(0), end: at(45), to: atlas)
        let afterSplit = store.curation.assignments.sorted { $0.start < $1.start }
        XCTAssertEqual(afterSplit.count, 2)
        XCTAssertEqual(afterSplit[0].projectID, atlas)
        XCTAssertEqual(afterSplit[0].start, at(0))
        XCTAssertEqual(afterSplit[0].end, at(45))
        XCTAssertNil(afterSplit[1].projectID)
        XCTAssertEqual(afterSplit[1].start, at(45))
        XCTAssertEqual(afterSplit[1].end, at(90))

        store.assignWork(dayKey: "2026-05-27", start: at(15), end: at(30), to: beta)
        let afterMiddle = store.curation.assignments.sorted { $0.start < $1.start }
        XCTAssertEqual(afterMiddle.map(\.projectID), [atlas, beta, atlas, nil])
        XCTAssertEqual(afterMiddle.map(\.start), [at(0), at(15), at(30), at(45)])
        XCTAssertEqual(afterMiddle.map(\.end), [at(15), at(30), at(45), at(90)])

        store.clearWorkAssignment(dayKey: "2026-05-27", start: at(45), end: at(60))
        let afterPartialClear = store.curation.assignments.sorted { $0.start < $1.start }
        XCTAssertEqual(afterPartialClear.count, 4)
        XCTAssertNil(afterPartialClear[3].projectID)
        XCTAssertEqual(afterPartialClear[3].start, at(60))
        XCTAssertEqual(afterPartialClear[3].end, at(90))
    }

    func testInFlightSummaryIsDiscardedAfterWithdrawal() async throws {
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Atlas"))
        let start = Date(timeIntervalSince1970: 1_780_000_000)
        var profile = ProjectProfile(
            id: "tracked:" + id.uuidString, name: "Atlas", kind: .tracked(id), otherNames: [],
            meetings: [], myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
        profile.workSessions = [
            .init(id: "t1", dayKey: "2026-05-27", start: start, end: start.addingTimeInterval(1_800),
                  duration: 1_800, title: "Atlas design", apps: ["Figma"], isAssigned: true),
        ]

        actor Gate {
            private var startedContinuation: CheckedContinuation<Void, Never>?
            private var releaseContinuation: CheckedContinuation<Void, Never>?
            private var isStarted = false
            private var isReleased = false

            func markStartedAndWait() async {
                isStarted = true
                startedContinuation?.resume()
                startedContinuation = nil
                if isReleased { return }
                await withCheckedContinuation { releaseContinuation = $0 }
            }

            func waitUntilStarted() async {
                if isStarted { return }
                await withCheckedContinuation { startedContinuation = $0 }
            }

            func release() {
                isReleased = true
                releaseContinuation?.resume()
                releaseContinuation = nil
            }
        }

        struct GatedEngine: TextEngine {
            let gate: Gate
            var displayName: String { "Gated" }
            func generate(system: String, prompt: String, context: [String]) async throws -> String {
                await gate.markStartedAndWait()
                return #"{"overview": "Stale summary.", "points": [{"text": "Worked on Atlas.", "source": "T1"}], "open_questions": []}"#
            }
        }

        let gate = Gate()
        let task = try XCTUnwrap(store.startWritingSummary(for: profile, automatic: true, location: "this Mac") {
            GatedEngine(gate: gate)
        })
        await gate.waitUntilStarted()
        try store.withdrawSummariesOrThrow(citingDays: ["2026-05-27"])
        await gate.release()
        await task.value

        XCTAssertNil(store.summaries[id])
        XCTAssertNil(ProjectStore(directory: directory).summaries[id])
        XCTAssertTrue(store.shouldWriteAutomatically(profile))

        await store.writeSummary(for: profile, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertNotNil(store.summaries[id])
    }

    func testWithdrawalPropagatesNonEnoentRemovalFailure() async throws {
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Atlas"))
        let start = Date(timeIntervalSince1970: 1_780_000_000)
        var profile = ProjectProfile(
            id: "tracked:" + id.uuidString, name: "Atlas", kind: .tracked(id), otherNames: [],
            meetings: [], myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
        profile.workSessions = [
            .init(id: "t1", dayKey: "2026-05-27", start: start, end: start.addingTimeInterval(1_800),
                  duration: 1_800, title: "Atlas design", apps: ["Figma"], isAssigned: true),
        ]
        await store.writeSummary(for: profile, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertNotNil(store.summaries[id])

        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: directory.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: directory.path)
        }

        XCTAssertThrowsError(try store.withdrawSummariesOrThrow(citingDays: ["2026-05-27"]))
        XCTAssertNotNil(store.lastError)
        XCTAssertNotNil(store.summaries[id])

        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: directory.path)
        try store.withdrawSummariesOrThrow(citingDays: ["2026-05-27"])
        XCTAssertNil(store.lastError)
        XCTAssertNil(store.summaries[id])
        XCTAssertNil(ProjectStore(directory: directory).summaries[id])
    }

    func testStaleProfileFromBeforeWithdrawalIsNotWrittenUntilRefreshed() async throws {
        let store = ProjectStore(directory: directory)
        let id = try XCTUnwrap(store.track(name: "Atlas"))
        let start = Date(timeIntervalSince1970: 1_780_000_000)
        var staleProfile = ProjectProfile(
            id: "tracked:" + id.uuidString, name: "Atlas", kind: .tracked(id), otherNames: [],
            meetings: [], myActions: [], othersActions: [], olderOthersActions: [], decisions: [], reviewNotes: [],
            days: [], windows: [], people: [], lastActive: nil)
        staleProfile.workSessions = [
            .init(id: "t1", dayKey: "2026-05-27", start: start, end: start.addingTimeInterval(1_800),
                  duration: 1_800, title: "Atlas design", apps: ["Figma"], isAssigned: true),
        ]
        staleProfile.evidenceEpoch = store.currentEvidenceEpoch

        try store.withdrawSummariesOrThrow(citingDays: ["2026-05-27"])

        XCTAssertFalse(store.shouldWriteAutomatically(staleProfile))
        let rejected = store.startWritingSummary(for: staleProfile, automatic: false, location: "this Mac") {
            NoteEngine()
        }
        XCTAssertNil(rejected)
        XCTAssertNil(store.summaries[id])

        var refreshedProfile = staleProfile
        refreshedProfile.evidenceEpoch = store.currentEvidenceEpoch
        XCTAssertTrue(store.shouldWriteAutomatically(refreshedProfile))
        await store.writeSummary(for: refreshedProfile, automatic: true, location: "this Mac") { NoteEngine() }
        XCTAssertNotNil(store.summaries[id])
    }

    func testDeletingActionMeetingBeyondCapOrClearingDreamMemoryWithdrawsPersistedSummary() async throws {
        let store = ProjectStore(directory: directory)
        let dreamProjectID = try XCTUnwrap(store.track(name: "Larkspur"))
        let meetingOnlyID = try XCTUnwrap(store.track(name: "Cedar"))
        let now = Date(timeIntervalSince1970: 1_780_000_000)

        let meetings = (0..<11).map { index in
            ProjectProfile.MeetingRef(
                id: UUID(), title: "Sync \(index + 1)",
                startedAt: now.addingTimeInterval(-Double(index + 1) * 86_400),
                mentions: [.init(text: "Larkspur mention \(index + 1)", seek: nil)])
        }
        let eleventhMeeting = Meeting(
            id: meetings[10].id, title: "Sync 11", appName: "Meet",
            startedAt: meetings[10].startedAt, endedAt: meetings[10].startedAt.addingTimeInterval(1_800),
            relativePath: "meetings/\(meetings[10].id.uuidString)")
        let eleventhOutcomes = MeetingOutcomes(actionItems: [.init(text: "Close Larkspur action", owner: "Me")])
        let eleventhProjection = MeetingOutcomeProjection(
            meeting: eleventhMeeting, outcomes: eleventhOutcomes, state: MeetingOutcomeState(),
            followUp: FollowUpDraft.seeded(for: eleventhMeeting, outcomes: eleventhOutcomes))
        let eleventhThread = ActionThreadClusterer.cluster(eleventhProjection.actionReferences)[0]

        let profileWithActionBeyondCap = ProjectProfile(
            id: "tracked:" + dreamProjectID.uuidString, name: "Larkspur", kind: .tracked(dreamProjectID),
            otherNames: [], meetings: meetings, myActions: [eleventhThread], othersActions: [],
            olderOthersActions: [], decisions: [],
            reviewNotes: [.init(name: "Larkspur", status: "In review", lastActiveDay: "2026-05-20")],
            days: [], windows: [], people: [], lastActive: now)
        let meetingOnlyProfile = project(meetingOnlyID)

        await store.writeSummary(for: profileWithActionBeyondCap, automatic: false, location: "this Mac") { NoteEngine() }
        await store.writeSummary(for: meetingOnlyProfile, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertNotNil(store.summaries[dreamProjectID])
        XCTAssertNotNil(store.summaries[meetingOnlyID])

        try store.withdrawSummariesOrThrow(citing: [meetings[10].id])
        XCTAssertNil(store.summaries[dreamProjectID])
        XCTAssertNil(ProjectStore(directory: directory).summaries[dreamProjectID])
        XCTAssertNotNil(store.summaries[meetingOnlyID])

        await store.writeSummary(for: profileWithActionBeyondCap, automatic: false, location: "this Mac") { NoteEngine() }
        XCTAssertNotNil(store.summaries[dreamProjectID])

        try store.withdrawSummariesUsingDreamMemoryOrThrow()
        XCTAssertNil(store.summaries[dreamProjectID])
        XCTAssertNil(ProjectStore(directory: directory).summaries[dreamProjectID])
        XCTAssertNotNil(store.summaries[meetingOnlyID])
        XCTAssertNotNil(ProjectStore(directory: directory).summaries[meetingOnlyID])
    }
}
