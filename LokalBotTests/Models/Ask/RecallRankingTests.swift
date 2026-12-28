import XCTest
@testable import LokalBot

final class RecallRankingTests: XCTestCase {
    func testSemanticOnlyMatchSurfacesWhenLexicalResultsFillTheLimit() {
        let semanticID = UUID()
        let lexical = (0..<40).map { _ in hit(UUID(), "Weak lexical match") }
        let ranked = RecallSearch.fusedMeetings(keyword: lexical, semantic: [hit(semanticID, "Strong conceptual match")])
        XCTAssertEqual(ranked.count, 40)
        XCTAssertEqual(ranked[1].id, semanticID)
        XCTAssertFalse(ranked.contains { $0.id == lexical.last?.meetingID })
    }

    func testTiedMeetingRanksPreferRecentUnlessAskingForTheOriginal() {
        let old = UUID(), new = UUID()
        let dates = [old: Date(timeIntervalSince1970: 100), new: Date(timeIntervalSince1970: 200)]
        let keyword = [hit(old, "Old"), hit(new, "New")]
        let semantic = Array(keyword.reversed())
        XCTAssertEqual(RecallSearch.fusedMeetings(keyword: keyword, semantic: semantic, dates: dates).first?.id, new)
        XCTAssertEqual(RecallSearch.fusedMeetings(keyword: keyword, semantic: semantic, dates: dates, oldestFirst: true).first?.id, old)
    }

    func testMeetingsListFilterFindsEveryMatchingMeeting() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("recall-filter-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        try MeetingFixture.write((0..<45).map { index in
            .init(title: "Sync \(index)", startedAt: Date(timeIntervalSince1970: 1_780_000_000 + Double(index) * 3_600),
                  transcriptLines: (0..<60).map { "Rollout step \($0) for team \(index)." })
        }, under: root)
        let storage = StorageManager(rootURL: root)
        let meetings = storage.loadMeetings()
        let index = SearchIndex(databaseURL: root.appendingPathComponent("lokalbotv3.sqlite"))
        index.reindexAll(meetings, storage: storage)

        XCTAssertEqual(index.matchingMeetingIDs("rollout"), Set(meetings.map(\.id)))
        XCTAssertLessThan(RecallSearch.groups(index.search("rollout", limit: 2_000), limit: .max).count, meetings.count,
                          "ranked search reaches only the meetings in its first 2,000 rows")
    }

    func testResultSaysWhenItListsFewerSourcesThanMatched() {
        let groups = (0...RecallSearch.displayLimit).map { _ in
            MeetingRecallGroup(id: UUID(), matches: [hit(UUID(), "Match")])
        }
        var cut = RecallSearch.Result()
        cut.setMeetings(groups)
        XCTAssertEqual(cut.meetings.count, RecallSearch.displayLimit)
        XCTAssertTrue(cut.isTruncated)

        var whole = RecallSearch.Result()
        whole.setMeetings(Array(groups.prefix(RecallSearch.displayLimit)))
        whole.setScreens([])
        XCTAssertFalse(whole.isTruncated)
    }

    func testAgreementOutranksOneSidedMatchesAndKeepsSemanticOnlySources() {
        let first = UUID(), shared = UUID(), semanticOnly = UUID()
        let ranked = RecallSearch.fusedMeetings(
            keyword: [hit(first, "Exact"), hit(shared, "Shared")],
            semantic: [hit(shared, "Shared"), hit(semanticOnly, "Related")])
        XCTAssertEqual(ranked.first?.id, shared)
        XCTAssertEqual(Set(ranked.map(\.id)), [first, shared, semanticOnly])
        XCTAssertEqual(ranked.first?.matches.count, 1)
    }

    func testDuplicatePassagesDoNotInflateScoreOrHideOtherMeetings() {
        let repeated = UUID(), shared = UUID()
        let ranked = RecallSearch.fusedMeetings(
            keyword: Array(repeating: hit(repeated, "Repeated"), count: 100) + [hit(shared, "«Shared»")],
            semantic: [hit(shared, "Shared")], limit: 1)
        XCTAssertEqual(ranked.map(\.id), [shared])
        XCTAssertEqual(ranked[0].primary.snippet, "«Shared»", "Keep the highlighted lexical excerpt")
        XCTAssertEqual(ranked[0].matches.count, 1)
    }

    func testStableTiesAndEmptySemanticFallback() {
        let first = UUID(uuidString: "00000000-0000-0000-0000-000000000001")!
        let second = UUID(uuidString: "00000000-0000-0000-0000-000000000002")!
        XCTAssertEqual(RecallSearch.fusedMeetings(keyword: [hit(second, "B")], semantic: [hit(first, "A")]).map(\.id), [second, first])
        XCTAssertEqual(RecallSearch.fusedMeetings(keyword: [hit(second, "B"), hit(first, "A")], semantic: []).map(\.id), [second, first])
        XCTAssertTrue(RecallSearch.fusedMeetings(keyword: [hit(first, "A")], semantic: [], limit: 0).isEmpty)
    }

    func testOneSummaryDestinationForOverviewAndFullNotesSearch() {
        XCTAssertEqual(MeetingWorkspaceTab.allCases.map(\.rawValue), ["Summary", "Transcript", "Notes"])
        XCTAssertEqual(MeetingWorkspaceTab.containing(.sectionHeader(.summary)), .summary)
        XCTAssertEqual(MeetingWorkspaceTab.containing(.sectionHeader(.actionItems)), .summary)
        XCTAssertEqual(MeetingWorkspaceTab.containing(.sectionHeader(.transcript)), .transcript)
    }

    private func hit(_ id: UUID, _ text: String) -> SearchIndex.Hit {
        .init(meetingID: id, kind: .segment, start: 12, snippet: text, speaker: "Me")
    }
}
