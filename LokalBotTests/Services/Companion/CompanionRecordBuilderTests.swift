import XCTest
@testable import LokalBot

final class CompanionRecordBuilderTests: XCTestCase {
    private var fixture: CompanionFixtureLibrary!

    override func setUpWithError() throws {
        fixture = try CompanionFixtureLibrary.make()
    }

    override func tearDown() {
        fixture?.remove()
        fixture = nil
    }

    private func body(_ record: CompanionRecord?) throws -> [String: Any] {
        let record = try XCTUnwrap(record)
        return try XCTUnwrap(JSONSerialization.jsonObject(with: Data(record.bodyJSON.utf8)) as? [String: Any])
    }

    private func record(_ records: [CompanionRecord], _ kind: CompanionRecordKind, _ key: String) -> CompanionRecord? {
        records.first { $0.kind == kind && $0.key == key }
    }

    private var designKey: String { fixture.designReview.id.uuidString.lowercased() }

    func testNoRecordContainsExcludedData() throws {
        let records = fixture.records()
        XCTAssertFalse(records.isEmpty)
        for record in records {
            for secret in CompanionFixtureLibrary.secrets {
                XCTAssertFalse(record.bodyJSON.localizedCaseInsensitiveContains(secret),
                               "\(record.kind.rawValue) \(record.key) leaks “\(secret)”")
            }
        }
        XCTAssertTrue(records.contains { $0.bodyJSON.contains(CompanionFixtureLibrary.windowTitleSecret) },
                      "the fixture must exercise window titles")
        var sharing = CompanionSharing()
        sharing.dataClasses.windowTitles = false
        for record in fixture.records(sharing) {
            XCTAssertFalse(record.bodyJSON.contains(CompanionFixtureLibrary.windowTitleSecret),
                           "\(record.kind.rawValue) \(record.key) leaks a window title")
            XCTAssertFalse(record.bodyJSON.contains("WINDOWTITLE"),
                           "\(record.kind.rawValue) \(record.key) leaks part of a window title")
        }
    }

    func testManifestReportsWhatDevicesReceive() throws {
        var sharing = CompanionSharing(history: .days90, answersQuestions: false, acceptsRecordings: false)
        sharing.dataClasses.meetings = false
        let json = try XCTUnwrap(CompanionRecordBuilder.manifest(sharing: sharing, macName: "Test Mac"))
        let manifest = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])
        XCTAssertEqual(manifest["schemaVersion"] as? Int, 1)
        XCTAssertEqual(manifest["macName"] as? String, "Test Mac")
        XCTAssertEqual(manifest["historyDays"] as? Int, 90)
        XCTAssertEqual(manifest["askEnabled"] as? Bool, false)
        XCTAssertEqual(manifest["recordingsEnabled"] as? Bool, false)
        let classes = try XCTUnwrap(manifest["dataClasses"] as? [String: Bool])
        XCTAssertEqual(classes["meetings"], false)
        XCTAssertEqual(classes["transcripts"], false)
        XCTAssertEqual(classes["windowTitles"], true)
        XCTAssertFalse(json.contains(":null"), "optional fields are omitted, never null")
    }

    func testMeetingRecordCarriesCorrectedOutcomesAndDisplayNames() throws {
        let records = fixture.records()
        let meeting = try body(record(records, .meeting, designKey))
        XCTAssertEqual(meeting["id"] as? String, designKey)
        XCTAssertEqual(meeting["title"] as? String, "Design review — onboarding")
        XCTAssertEqual(meeting["day"] as? String, fixture.dayKey)
        XCTAssertEqual(meeting["appName"] as? String, "Zoom")
        XCTAssertEqual(meeting["durationSeconds"] as? Double, 2520)
        XCTAssertEqual(meeting["hasTranscript"] as? Bool, true)
        XCTAssertEqual(meeting["notesMarkdown"] as? String, "- Maya wants to lead the next design review")
        let summary = try XCTUnwrap(meeting["summaryMarkdown"] as? String)
        XCTAssertTrue(summary.hasPrefix("## Recap"), summary)
        XCTAssertFalse(summary.contains("**Model:**"), "the provenance line stays on the Mac")
        let started = try XCTUnwrap(meeting["startedAt"] as? String)
        XCTAssertTrue(started.hasSuffix("Z") && started.contains("."), "UTC with milliseconds: \(started)")

        let actions = try XCTUnwrap(meeting["actions"] as? [[String: Any]])
        let deck = try XCTUnwrap(actions.first { $0["id"] as? String == "act-deck" })
        XCTAssertEqual(deck["owner"] as? String, "You")
        XCTAssertEqual(deck["ownerIsUser"] as? Bool, true)
        XCTAssertEqual(deck["ownerUnclear"] as? Bool, false)
        XCTAssertEqual(deck["status"] as? String, "open")
        XCTAssertEqual(deck["dueText"] as? String, "2026-11-03")
        XCTAssertEqual(deck["dueDate"] as? String, "2026-11-03")
        let citation = try XCTUnwrap((deck["citations"] as? [[String: Any]])?.first)
        XCTAssertEqual(citation["speaker"] as? String, "Maya Chen")
        XCTAssertEqual(citation["start"] as? Double, 721.4)
        let study = try XCTUnwrap(actions.first { $0["id"] as? String == "act-study" })
        XCTAssertEqual(study["status"] as? String, "deferred", "the person's status correction is applied")
        XCTAssertEqual(study["ownerUnclear"] as? Bool, true)
        XCTAssertNil(study["owner"])
        XCTAssertEqual((meeting["decisions"] as? [[String: Any]])?.first?["text"] as? String,
                       "Ship the three-step flow behind a flag first.")
        XCTAssertEqual((meeting["openQuestions"] as? [[String: Any]])?.first?["text"] as? String,
                       "Which five customers go first?")
        let people = try XCTUnwrap(meeting["people"] as? [[String: Any]])
        XCTAssertTrue(people.contains { $0["displayName"] as? String == "Maya Chen" })
        XCTAssertTrue(people.allSatisfy { ($0["id"] as? String)?.hasPrefix("person-") == true })
        let projects = try XCTUnwrap(meeting["projects"] as? [[String: Any]])
        XCTAssertEqual(projects.first?["name"] as? String, "Onboarding")
    }

    func testTranscriptUsesDisplayNamesAndStableColors() throws {
        let transcript = try body(record(fixture.records(), .transcript, designKey))
        XCTAssertEqual(transcript["meetingId"] as? String, designKey)
        let segments = try XCTUnwrap(transcript["segments"] as? [[String: Any]])
        XCTAssertEqual(segments.map { $0["speaker"] as? String }, ["You", "Maya Chen", "Speaker 2"])
        XCTAssertEqual(segments.map { $0["colorIndex"] as? Int }, [0, 1, 2])
        XCTAssertEqual(Set(segments.flatMap(\.keys)), ["start", "end", "speaker", "colorIndex", "text"])
    }

    func testColorIndexWrapsThePaletteAndMarksUnclearVoices() {
        XCTAssertEqual(CompanionRecordBuilder.colorIndex(0, speaker: "me"), 0)
        XCTAssertEqual(CompanionRecordBuilder.colorIndex(7, speaker: "them 7"), 7)
        XCTAssertEqual(CompanionRecordBuilder.colorIndex(8, speaker: "them 8"), 1)
        XCTAssertEqual(CompanionRecordBuilder.colorIndex(3, speaker: "them unclear"), -1)
    }

    func testMergedSourcesTheSampleAndUnfinishedMeetingsAreNotShared() throws {
        let keys = Set(fixture.records().filter { $0.kind == .meeting }.map(\.key))
        XCTAssertTrue(keys.contains(fixture.mergedParent.id.uuidString.lowercased()))
        XCTAssertFalse(keys.contains(fixture.mergedSource.id.uuidString.lowercased()))
        XCTAssertFalse(keys.contains(fixture.sampleMeeting.id.uuidString.lowercased()))
    }

    func testDisabledClassesBuildNoRecords() {
        var sharing = CompanionSharing()
        sharing.dataClasses = .init(meetings: false, transcripts: true, digests: false, timeline: false,
                                    windowTitles: true, people: false, projects: false)
        XCTAssertEqual(fixture.records(sharing), [])

        sharing.dataClasses = .all
        sharing.dataClasses.transcripts = false
        sharing.dataClasses.people = false
        let records = fixture.records(sharing)
        XCTAssertFalse(records.contains { $0.kind == .transcript })
        XCTAssertFalse(records.contains { $0.kind == .person })
        XCTAssertTrue(records.contains { $0.kind == .meeting })
        XCTAssertTrue(records.contains { $0.kind == .project })
        let meeting = records.first { $0.kind == .meeting && $0.key == designKey }
        XCTAssertTrue(meeting?.bodyJSON.contains("\"hasTranscript\":false") == true)
    }

    func testHistoryWindowLeavesOlderRecordsOut() {
        let olderKey = fixture.olderMeeting.id.uuidString.lowercased()
        let olderDay = DreamDay.key(for: fixture.olderMeeting.startedAt, calendar: fixture.calendar)
        let all = fixture.records()
        XCTAssertNotNil(record(all, .meeting, olderKey))
        XCTAssertNotNil(record(all, .day, olderDay))
        let recent = fixture.records(CompanionSharing(history: .days30))
        XCTAssertNil(record(recent, .meeting, olderKey))
        XCTAssertNil(record(recent, .day, olderDay))
        XCTAssertNotNil(record(recent, .meeting, designKey))
    }

    func testDayRecordHasDigestSectionsTimelineAndScreenTimes() throws {
        let day = try body(record(fixture.records(), .day, fixture.dayKey))
        XCTAssertEqual(day["date"] as? String, fixture.dayKey)
        let digest = try XCTUnwrap(day["digest"] as? [String: Any])
        let markdown = try XCTUnwrap(digest["markdown"] as? String)
        XCTAssertFalse(markdown.contains("[screen:"), markdown)
        XCTAssertFalse(markdown.contains("Full activity log"), "the raw evidence log stays on the Mac")
        let shot = fixture.day.addingTimeInterval(2000)
        let parts = fixture.calendar.dateComponents([.hour, .minute], from: shot)
        let stamp = String(format: "screen moment at %02d:%02d", parts.hour ?? 0, parts.minute ?? 0)
        XCTAssertTrue(markdown.contains(stamp), markdown)
        XCTAssertEqual(digest["userEdited"] as? Bool, true, "a journal without generation metadata is the person's")
        let sections = try XCTUnwrap(digest["sections"] as? [String: [String]])
        XCTAssertEqual(sections["highlights"]?.count, 2)
        XCTAssertEqual(sections["tasks"], ["Send the pricing deck"])
        XCTAssertEqual(sections["decisions"], ["Ship behind a feature flag first."])
        XCTAssertEqual(sections["blockers"], ["Waiting on legal counsel."])

        let timeline = try XCTUnwrap(day["timeline"] as? [String: Any])
        let sessions = try XCTUnwrap(timeline["sessions"] as? [[String: Any]])
        XCTAssertEqual(Set(sessions.compactMap { $0["kind"] as? String }), ["work", "agent", "meeting"])
        let meetingSession = try XCTUnwrap(sessions.first { $0["meetingId"] as? String == designKey })
        XCTAssertEqual(meetingSession["kind"] as? String, "meeting")
        XCTAssertGreaterThan(timeline["trackedSeconds"] as? Double ?? 0, 0)
        let moments = try XCTUnwrap(timeline["savedMoments"] as? [[String: Any]])
        XCTAssertEqual(moments.first?["label"] as? String, "Pricing table idea")
        XCTAssertEqual((day["meetingIds"] as? [String])?.contains(designKey), true)
        let byApp = try XCTUnwrap(timeline["byApp"] as? [[String: Any]])
        XCTAssertEqual(byApp.first?["name"] as? String, "Numbers")
    }

    func testScreenCitationRewriteDropsMissingCaptures() {
        let calendar = Calendar(identifier: .gregorian)
        let time = calendar.date(from: DateComponents(year: 2026, month: 10, day: 30, hour: 14, minute: 32))!
        let text = CompanionDigestText.rewritingScreenCitations(
            "Drafted the tiers [screen:7]. Gone [screen:9]. Bare [screen].",
            time: { $0 == 7 ? time : nil }, calendar: calendar)
        XCTAssertEqual(text, "Drafted the tiers (screen moment at 14:32). Gone. Bare.")
    }

    func testEveryReleaseFixtureBuildsSchemaRecords() throws {
        let root = try XCTUnwrap(Bundle(for: Self.self).url(
            forResource: "upgrade", withExtension: nil, subdirectory: "Fixtures"))
        let versions = try FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)
            .filter { FileManager.default.fileExists(atPath: $0.appendingPathComponent("library").path) }
        XCTAssertFalse(versions.isEmpty, "no upgrade fixtures committed")
        let decoder = JSONDecoder()
        for version in versions {
            let name = version.lastPathComponent
            let library = FileManager.default.temporaryDirectory
                .appendingPathComponent("companion-upgrade-\(name)-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.copyItem(at: version.appendingPathComponent("library"), to: library)
            defer { try? FileManager.default.removeItem(at: library) }
            let loaded = CompanionLibrary.load(root: library, scope: CompanionSharing().recordScope)
            let records = CompanionRecordBuilder(
                library: loaded,
                activity: ActivityStore(databaseURL: library.appendingPathComponent("lokalbotv3.sqlite"),
                                        readOnly: true)).allRecords()
            let meetings = records.filter { $0.kind == .meeting }
            XCTAssertFalse(meetings.isEmpty, name)
            XCTAssertEqual(meetings.count, loaded.meetings.count, name)
            for record in records {
                let data = Data(record.bodyJSON.utf8)
                switch record.kind {
                case .meeting: XCTAssertNoThrow(try decoder.decode(CompanionMeetingBody.self, from: data), name)
                case .transcript: XCTAssertNoThrow(try decoder.decode(CompanionTranscriptBody.self, from: data), name)
                case .day: XCTAssertNoThrow(try decoder.decode(CompanionDayBody.self, from: data), name)
                case .person: XCTAssertNoThrow(try decoder.decode(CompanionPersonBody.self, from: data), name)
                case .project: XCTAssertNoThrow(try decoder.decode(CompanionProjectBody.self, from: data), name)
                case .manifest: XCTFail("the manifest is published on its own")
                }
                XCTAssertFalse(record.bodyJSON.contains(":null"), "\(name) \(record.kind.rawValue) has a null field")
                XCTAssertFalse(record.bodyJSON.contains("[screen:"), "\(name) \(record.kind.rawValue) has a screen id")
            }
        }
    }

    func testPeopleAndProjectsCarryNamesWorkAndMeetings() throws {
        let records = fixture.records()
        let people = records.filter { $0.kind == .person }
        let maya = try XCTUnwrap(people.first { $0.bodyJSON.contains("\"displayName\":\"Maya Chen\"") })
        let mayaBody = try body(maya)
        XCTAssertEqual(mayaBody["id"] as? String, maya.key)
        XCTAssertTrue((mayaBody["meetingIds"] as? [String])?.contains(designKey) == true)

        let projectKey = fixture.projectID.uuidString.lowercased()
        let project = try body(record(records, .project, projectKey))
        XCTAssertEqual(project["name"] as? String, "Onboarding")
        let standing = try XCTUnwrap(project["whereItStands"] as? String)
        XCTAssertEqual(standing, "- Three steps agreed.")
        XCTAssertTrue((project["meetingIds"] as? [String])?.contains(designKey) == true)
        let recentWork = try XCTUnwrap(project["recentWork"] as? [[String: Any]])
        XCTAssertTrue(recentWork.contains { $0["kind"] as? String == "agent" })

        var noTimeline = CompanionSharing()
        noTimeline.dataClasses.timeline = false
        noTimeline.dataClasses.digests = false
        let restricted = try body(record(fixture.records(noTimeline), .project, projectKey))
        XCTAssertNil(restricted["recentWork"])
    }

    func testLegacyProjectSummaryWithoutCitationsKeepsItsProseOffDevices() throws {
        let legacy = Data("""
        {
          "projectID": "7A1D0C55-2B8F-4F3A-A6C4-5E6F7A8B9C01",
          "overview": "Private overnight review",
          "points": [],
          "openQuestions": ["Private review question?"],
          "meetingIDs": [],
          "evidenceFingerprint": "legacy",
          "generatedAt": "2026-12-10T12:00:00Z",
          "engineName": "Fixture",
          "location": "this Mac"
        }
        """.utf8)
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        let summary = try decoder.decode(ProjectStatusSummary.self, from: legacy)
        XCTAssertNil(CompanionRecordBuilder.whereItStands(summary, classes: .all))
    }

    func testWhereItStandsRespectsSourceConsentAndExcludesMomentsAndReviews() {
        let summary = ProjectStatusSummary(
            projectID: UUID(),
            overview: "Steady progress from screen secret.",
            points: [
                .init(text: "Meeting point", meetingID: UUID(), meetingTitle: "Sync", meetingDate: nil, sourceKind: .meeting),
                .init(text: "Digest point", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .digest, dayKey: "2026-10-30"),
                .init(text: "Agent point", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .agent, dayKey: "2026-10-30"),
                .init(text: "Timeline title point", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .timeline, dayKey: "2026-10-30"),
                .init(text: "Moment secret", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .moment, dayKey: "2026-10-30"),
                .init(text: "Dream review secret", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .review),
            ],
            openQuestions: ["Screen-derived question?"],
            meetingIDs: [],
            sourceDayKeys: ["2026-10-30"],
            evidenceSources: [.meeting, .digest, .agent, .timeline, .moment, .review],
            evidenceFingerprint: "fp",
            generatedAt: Date(),
            engineName: "Test",
            location: "on this Mac")

        let all = CompanionRecordBuilder.whereItStands(summary, classes: .all) ?? ""
        XCTAssertFalse(all.contains("Steady progress from screen secret."))
        XCTAssertFalse(all.contains("Screen-derived question?"))
        XCTAssertTrue(all.contains("Meeting point"))
        XCTAssertTrue(all.contains("Digest point"))
        XCTAssertTrue(all.contains("Agent point"))
        XCTAssertTrue(all.contains("Timeline title point"))
        XCTAssertFalse(all.contains("Moment secret"))
        XCTAssertFalse(all.contains("Dream review secret"))

        var noWindowTitles = CompanionSharing.DataClasses.all
        noWindowTitles.windowTitles = false
        let withoutTitles = CompanionRecordBuilder.whereItStands(summary, classes: noWindowTitles) ?? ""
        XCTAssertTrue(withoutTitles.contains("Meeting point"))
        XCTAssertTrue(withoutTitles.contains("Agent point"))
        XCTAssertFalse(withoutTitles.contains("Timeline title point"))

        var noTimeline = CompanionSharing.DataClasses.all
        noTimeline.timeline = false
        let withoutTimeline = CompanionRecordBuilder.whereItStands(summary, classes: noTimeline) ?? ""
        XCTAssertTrue(withoutTimeline.contains("Meeting point"))
        XCTAssertTrue(withoutTimeline.contains("Digest point"))
        XCTAssertFalse(withoutTimeline.contains("Agent point"))
        XCTAssertFalse(withoutTimeline.contains("Timeline title point"))

        let safeSummary = ProjectStatusSummary(
            projectID: UUID(),
            overview: "Clean overview.",
            points: [
                .init(text: "Meeting point", meetingID: UUID(), meetingTitle: "Sync", meetingDate: nil, sourceKind: .meeting),
                .init(text: "Timeline point", meetingID: nil, meetingTitle: nil, meetingDate: nil, sourceKind: .timeline, dayKey: "2026-10-30"),
            ],
            openQuestions: ["Ship on Friday?"],
            meetingIDs: [],
            sourceDayKeys: ["2026-10-30"],
            evidenceSources: [.meeting, .timeline],
            evidenceFingerprint: "fp2",
            generatedAt: Date(),
            engineName: "Test",
            location: "on this Mac")
        let withTitles = CompanionRecordBuilder.whereItStands(safeSummary, classes: .all) ?? ""
        XCTAssertTrue(withTitles.contains("Clean overview."))
        XCTAssertTrue(withTitles.contains("Timeline point"))
        XCTAssertTrue(withTitles.contains("Ship on Friday?"))

        let hidingTitles = CompanionRecordBuilder.whereItStands(safeSummary, classes: noWindowTitles) ?? ""
        XCTAssertFalse(hidingTitles.contains("Clean overview."))
        XCTAssertFalse(hidingTitles.contains("Ship on Friday?"))
        XCTAssertFalse(hidingTitles.contains("Timeline point"))
        XCTAssertTrue(hidingTitles.contains("Meeting point"))

        var noMeetings = CompanionSharing.DataClasses.all
        noMeetings.meetings = false
        let hidingMeetings = CompanionRecordBuilder.whereItStands(safeSummary, classes: noMeetings) ?? ""
        XCTAssertFalse(hidingMeetings.contains("Clean overview."))
        XCTAssertFalse(hidingMeetings.contains("Ship on Friday?"))
        XCTAssertFalse(hidingMeetings.contains("Meeting point"))
        XCTAssertTrue(hidingMeetings.contains("Timeline point"))
    }

    func testPeopleAndProjectsRespectMeetingsAndTimelineOffIsolation() throws {
        let projectKey = fixture.projectID.uuidString.lowercased()
        let fullProject = try body(record(fixture.records(), .project, projectKey))
        XCTAssertGreaterThan(fullProject["timeThisWeekSeconds"] as? Double ?? 0, 0)

        var noMeetings = CompanionSharing()
        noMeetings.dataClasses.meetings = false
        noMeetings.dataClasses.people = true
        noMeetings.dataClasses.projects = true
        let withoutMeetings = fixture.records(noMeetings)
        XCTAssertFalse(withoutMeetings.contains { $0.kind == .meeting })
        let maya = try body(withoutMeetings.first {
            $0.kind == .person && $0.bodyJSON.contains("\"displayName\":\"Maya Chen\"")
        })
        XCTAssertNil(maya["lastMetAt"])
        XCTAssertEqual((maya["openWork"] as? [[String: Any]])?.count, 0)
        XCTAssertEqual((maya["decisionsTogether"] as? [[String: Any]])?.count, 0)
        XCTAssertEqual((maya["meetingIds"] as? [String])?.count, 0)

        let projectNoMeetings = try body(record(withoutMeetings, .project, projectKey))
        XCTAssertNil(projectNoMeetings["whereItStands"])
        XCTAssertEqual((projectNoMeetings["yourActions"] as? [[String: Any]])?.count, 0)
        XCTAssertEqual((projectNoMeetings["waitingOnOthers"] as? [[String: Any]])?.count, 0)
        XCTAssertEqual((projectNoMeetings["decisions"] as? [[String: Any]])?.count, 0)
        XCTAssertEqual((projectNoMeetings["meetingIds"] as? [String])?.count, 0)

        var noTimeline = CompanionSharing()
        noTimeline.dataClasses.timeline = false
        noTimeline.dataClasses.projects = true
        let projectNoTimeline = try body(record(fixture.records(noTimeline), .project, projectKey))
        XCTAssertEqual(projectNoTimeline["timeThisWeekSeconds"] as? Double, 0)
    }

    func testSharedProtocolFixturesDecodeAndRoundTrip() throws {
        var root = URL(filePath: #filePath)
        for _ in 0..<4 { root.deleteLastPathComponent() }
        let fixtures = root.appending(path: "Companion/protocol/fixtures")

        func assertRecordBodiesDecode(_ records: [[String: Any]]) throws {
            let decoder = JSONDecoder()
            for envelope in records {
                let kind = try XCTUnwrap(envelope["kind"] as? String)
                let bodyObj = try XCTUnwrap(envelope["body"])
                let data = try JSONSerialization.data(withJSONObject: bodyObj)
                let reencoded: String
                switch kind {
                case "manifest":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionManifestBody.self, from: data))
                case "meeting":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionMeetingBody.self, from: data))
                case "transcript":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionTranscriptBody.self, from: data))
                case "day":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionDayBody.self, from: data))
                case "person":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionPersonBody.self, from: data))
                case "project":
                    reencoded = try CompanionJSON.encode(try decoder.decode(CompanionProjectBody.self, from: data))
                default:
                    XCTFail("Unknown kind \(kind)")
                    return
                }
                XCTAssertFalse(reencoded.contains(":null"), "optional fields must be omitted for \(kind)")
            }
        }

        let sampleData = try Data(contentsOf: fixtures.appending(path: "sample-library.json"))
        let sampleRecords = try XCTUnwrap(try JSONSerialization.jsonObject(with: sampleData) as? [[String: Any]])
        XCTAssertGreaterThanOrEqual(sampleRecords.count, 19)
        try assertRecordBodiesDecode(sampleRecords)

        let edgeData = try Data(contentsOf: fixtures.appending(path: "schema-edge-cases.json"))
        let edge = try XCTUnwrap(try JSONSerialization.jsonObject(with: edgeData) as? [String: Any])
        let edgeRecords = try XCTUnwrap(edge["records"] as? [[String: Any]])
        XCTAssertEqual(edgeRecords.count, 8)
        try assertRecordBodiesDecode(edgeRecords)

        let decoder = JSONDecoder()
        let dayWithoutGeneratedAt = try XCTUnwrap(edgeRecords.first { ($0["kind"] as? String) == "day" && ($0["key"] as? String) == "2026-10-31" })
        let decodedDay = try decoder.decode(
            CompanionDayBody.self,
            from: try JSONSerialization.data(withJSONObject: try XCTUnwrap(dayWithoutGeneratedAt["body"])))
        XCTAssertNotNil(decodedDay.digest)
        XCTAssertNil(decodedDay.digest?.generatedAt)

        let askRequests = try decoder.decode(
            [CompanionAskRequest].self,
            from: try JSONSerialization.data(withJSONObject: try XCTUnwrap(edge["askRequests"])))
        XCTAssertEqual(askRequests.count, 2)
        XCTAssertNil(askRequests[0].scope)
        XCTAssertEqual(askRequests[1].scope?.day, "2026-10-30")

        let askResults = try decoder.decode(
            [CompanionAskResult].self,
            from: try JSONSerialization.data(withJSONObject: try XCTUnwrap(edge["askResults"])))
        XCTAssertEqual(askResults.map(\.location), ["mac", "remote", "cloud-relay"])

        let ops = try decoder.decode(
            [CompanionSetStatusOp].self,
            from: try JSONSerialization.data(withJSONObject: try XCTUnwrap(edge["setStatusOps"])))
        XCTAssertEqual(ops.count, 1)
        XCTAssertEqual(ops[0].type, CompanionSetStatusOp.typeName)
    }
}
