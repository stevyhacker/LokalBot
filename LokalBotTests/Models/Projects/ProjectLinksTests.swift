import XCTest
@testable import LokalBot

final class ProjectLinksTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_780_000_000)

    private func meeting(_ title: String, daysAgo: Double) -> Meeting {
        Meeting(id: UUID(), title: title, appName: "Meet",
                startedAt: now.addingTimeInterval(-daysAgo * 86_400),
                endedAt: now.addingTimeInterval(-daysAgo * 86_400 + 1_800),
                relativePath: "meetings/\(UUID().uuidString)")
    }

    private func memory(_ names: [String]) -> DreamMemory {
        var memory = DreamMemory(updatedAt: now)
        memory.activeProjects = names.map {
            .init(name: $0, status: "In progress", lastActiveDay: "2026-05-27")
        }
        return memory
    }

    private func tracking(_ names: [String], hidden: [String] = []) -> ProjectCuration {
        var curation = ProjectCuration()
        curation.tracked = names.map { .init(id: UUID(), name: $0, otherNames: [], createdAt: now) }
        curation.hiddenNames = hidden
        return curation
    }

    private func projection(_ meeting: Meeting, _ actions: [MeetingOutcomes.ActionItem],
                            decisions: [String] = []) -> MeetingOutcomeProjection {
        let outcomes = MeetingOutcomes(actionItems: actions, decisions: decisions)
        return .init(meeting: meeting, outcomes: outcomes, state: MeetingOutcomeState(),
                     followUp: FollowUpDraft.seeded(for: meeting, outcomes: outcomes))
    }

    private func vireoMeetings() -> (meetings: [Meeting], summaries: [UUID: String]) {
        let meetings = (1...3).map { meeting("Google Chrome meeting", daysAgo: Double($0)) }
        var summaries: [UUID: String] = [:]
        for (index, meeting) in meetings.enumerated() {
            summaries[meeting.id] = """
                # Synthetic sync
                **Duration:** 30 min
                ## Key Points
                - The Vireo pool migration moved ahead with Mila reviewing it in Chrome.
                - Mila shared the synthetic dashboard \(index).
                """
        }
        return (meetings, summaries)
    }

    func testSignificantTermsDropGenericWords() {
        XCTAssertEqual(ProjectLinks.significantTerms("Orion launch"), ["orion"])
        XCTAssertEqual(ProjectLinks.significantTerms("Postgres migration"), ["postgres"])
        XCTAssertEqual(ProjectLinks.significantTerms("Q3 release"), ["q3", "release"])
        XCTAssertTrue(ProjectLinks.matches(["orion"], in: "Orion: pricing review"))
        XCTAssertFalse(ProjectLinks.matches(["orion"], in: "Orionids meteor notes"))
        XCTAssertTrue(ProjectLinks.matches([["kestrel"], ["orion"]], in: "Orion pricing"))
    }

    func testTrackedProjectLinksMeetingsActionsTimeAndPeople() throws {
        let named = meeting("Orion pricing review", daysAgo: 2)
        let bySummary = meeting("Weekly sync", daysAgo: 1)
        let unrelated = meeting("Hiring loop", daysAgo: 1.5)
        let fromNamedMeeting = MeetingOutcomes.ActionItem(text: "Send the synthetic price sheet", owner: "Me")
        let mentioning = MeetingOutcomes.ActionItem(text: "Draft the Orion synthetic FAQ", owner: "Me")
        let other = MeetingOutcomes.ActionItem(text: "Schedule the synthetic panel interviews", owner: "Me")
        let activity = [
            ActivityBlock(id: 1, app: "Keynote", title: "Orion deck.key",
                          start: now.addingTimeInterval(-3_600), end: now.addingTimeInterval(-1_800)),
            ActivityBlock(id: 2, app: "Safari", title: "Orion roadmap - Google Chrome",
                          start: now.addingTimeInterval(-86_400), end: now.addingTimeInterval(-86_400 + 600)),
            ActivityBlock(id: 3, app: "Mail", title: "Inbox",
                          start: now.addingTimeInterval(-600), end: now),
            ActivityBlock(id: 4, app: "Keynote", title: "Orion deck.key",
                          start: now.addingTimeInterval(-30 * 86_400), end: now.addingTimeInterval(-30 * 86_400 + 600)),
        ]
        let person = PersonProfile(
            id: "p", name: "Mila Novak", otherNames: [],
            meetings: [.init(id: named.id, title: named.title, startedAt: named.startedAt)],
            theirActions: [], myActions: [], decisions: [])

        let projects = ProjectLinks.build(.init(
            curation: tracking(["Orion launch", "Unrelated effort"]),
            meetings: [named, bySummary, unrelated],
            summaries: [bySummary.id: "## TL;DR\nThe Orion beta slips a week."],
            projections: [projection(named, [fromNamedMeeting]),
                          projection(unrelated, [mentioning, other])],
            activity: activity,
            people: [person]), now: now)

        let orion = try XCTUnwrap(projects.first { $0.name == "Orion launch" })
        XCTAssertTrue(orion.isTracked)
        XCTAssertEqual(orion.meetings.map(\.id), [bySummary.id, unrelated.id, named.id])
        XCTAssertEqual(orion.meetings.first?.mention?.text, "The Orion beta slips a week.")
        XCTAssertEqual(Set(orion.myActions.map(\.text)),
                       ["Send the synthetic price sheet", "Draft the Orion synthetic FAQ"])
        XCTAssertEqual(orion.trackedSeconds, 2_400, accuracy: 1)
        XCTAssertEqual(orion.windows.first?.title, "Orion deck.key")
        XCTAssertEqual(orion.windowCount, 2, "every window in the reviewed days is counted once")
        XCTAssertEqual(orion.days.map(\.seconds), [1_800, 600], "newest day first, only days with time")
        XCTAssertEqual(orion.people, ["Mila Novak"])
        XCTAssertEqual(orion.lastActive, Calendar.current.startOfDay(for: now))
        let unrelatedProject = try XCTUnwrap(projects.first { $0.name == "Unrelated effort" })
        XCTAssertTrue(unrelatedProject.meetings.isEmpty)
        XCTAssertEqual(unrelatedProject.trackedSeconds, 0)
        XCTAssertNil(unrelatedProject.lastActive)
    }

    func testRecurringTopicsAndReviewProjectsAreSuggestions() throws {
        let (meetings, summaries) = vireoMeetings()
        let outcomes = projection(meetings[0], [.init(text: "Ship the Vireo synthetic oracle", owner: "Me")],
                                  decisions: ["Keep Vireo on the synthetic testnet"])

        let projects = ProjectLinks.build(.init(
            meetings: meetings, summaries: summaries, projections: [outcomes],
            excludedTopicWords: ["mila"]), now: now)

        XCTAssertEqual(projects.map(\.name), ["Vireo"])
        let vireo = try XCTUnwrap(projects.first)
        XCTAssertEqual(vireo.kind, .suggestedTopic)
        XCTAssertEqual(vireo.meetings.count, 3)
        XCTAssertEqual(vireo.meetings.first?.mention?.text,
                       "The Vireo pool migration moved ahead with Mila reviewing it in Chrome.")
        XCTAssertEqual(vireo.myActions.map(\.text), ["Ship the Vireo synthetic oracle"])
        XCTAssertEqual(vireo.decisions.map(\.text), ["Keep Vireo on the synthetic testnet"])

        let reviewed = ProjectLinks.build(.init(
            memory: memory(["Vireo pool"]), meetings: meetings, summaries: summaries, projections: [outcomes],
            excludedTopicWords: ["mila"]), now: now)
        XCTAssertEqual(reviewed.map(\.name), ["Vireo pool"])
        XCTAssertEqual(reviewed.first?.kind, .suggestedReview)
        XCTAssertEqual(reviewed.first?.reviewNotes.map(\.status), ["In progress"])
    }

    func testTrackedProjectAbsorbsItsSuggestionAndReviewNotes() throws {
        let (meetings, summaries) = vireoMeetings()
        let projects = ProjectLinks.build(.init(
            curation: tracking(["Vireo"]), memory: memory(["Vireo pool", "Kestrel audit"]),
            meetings: meetings, summaries: summaries, excludedTopicWords: ["mila"]), now: now)

        XCTAssertEqual(projects.map(\.name), ["Vireo", "Kestrel audit"])
        let vireo = try XCTUnwrap(projects.first)
        XCTAssertTrue(vireo.isTracked)
        XCTAssertEqual(vireo.reviewNotes.map(\.name), ["Vireo pool"])
        XCTAssertEqual(vireo.meetings.count, 3)
        XCTAssertEqual(projects.last?.kind, .suggestedReview)
    }

    func testHiddenSuggestionsAreNotOffered() {
        let (meetings, summaries) = vireoMeetings()
        let projects = ProjectLinks.build(.init(
            curation: tracking([], hidden: ["vireo", "kestrel audit"]), memory: memory(["Kestrel audit"]),
            meetings: meetings, summaries: summaries, excludedTopicWords: ["mila"]), now: now)
        XCTAssertTrue(projects.isEmpty)
    }

    func testSpeakerLabelledMentionKeepsTheNewestMeeting() throws {
        let older = (2...4).map { meeting("Product Standup", daysAgo: Double($0)) }
        let newest = meeting("Product Standup", daysAgo: 1)
        var summaries: [UUID: String] = [:]
        for meeting in older {
            summaries[meeting.id] = "## Key Points\n- Work continues on the Larkspur synthetic pilot this week."
        }
        summaries[newest.id] = """
            ## Key Points
            - **Them 4:** Larkspur pilot passed the synthetic review; pricing talks continue. — [00:13:35]
            """

        let topics = ProjectTopicDetector.topics(meetings: older + [newest], summaries: summaries,
                                                 projections: [], excludedWords: [])
        XCTAssertEqual(topics.first?.name, "Larkspur")
        XCTAssertEqual(topics.first?.meetingIDs.count, 4)

        let projects = ProjectLinks.build(.init(meetings: older + [newest], summaries: summaries), now: now)
        let larkspur = try XCTUnwrap(projects.first { $0.name == "Larkspur" })
        XCTAssertEqual(larkspur.meetings.first?.id, newest.id)
        XCTAssertEqual(larkspur.meetings.first?.mention?.text,
                       "Larkspur pilot passed the synthetic review; pricing talks continue.")
        XCTAssertEqual(larkspur.lastActive, newest.startedAt)
    }

    func testWholeSummariesAndTranscriptsLinkATrackedProject() throws {
        let long = meeting("Demo Day", daysAgo: 3)
        let spoken = meeting("Product Standup", daysAgo: 2)
        let filler = String(repeating: "- The synthetic vault accounting moved ahead with more checks.\n", count: 90)
        let summaries = [long.id: "## Key Points\n" + filler + "- Drafting the Larkspur synthetic rollout plan."]
        XCTAssertGreaterThan(summaries[long.id]?.count ?? 0, 5_000)
        let transcript = ProjectLinks.TranscriptText(markdown: """
            **[00:05:10] Them 2:** Morning everyone.

            **[00:05:13] Them 3:** We finished the synthetic Larkspur checklist.

            **[00:05:16] Them 3:** Next is the risk engine.
            """)

        let projects = ProjectLinks.build(.init(
            curation: tracking(["Larkspur"]), meetings: [long, spoken], summaries: summaries,
            transcripts: [spoken.id: transcript]), now: now)

        let larkspur = try XCTUnwrap(projects.first)
        XCTAssertEqual(larkspur.meetings.map(\.id), [spoken.id, long.id])
        let mention = try XCTUnwrap(larkspur.meetings.first?.mention)
        XCTAssertEqual(mention.seek, 313)
        XCTAssertTrue(mention.text.hasPrefix("We finished the synthetic Larkspur checklist."))
        XCTAssertEqual(larkspur.meetings.last?.mention?.text, "Drafting the Larkspur synthetic rollout plan.")
    }

    func testExcerptKeepsTheNameInView() {
        let line = String(repeating: "The team scoped the synthetic withdrawal gate and pause policy. ", count: 10)
            + "Larkspur collateral lending stays out of scope for now, pending a partner."
        let excerpt = ProjectLinks.excerpt(line, around: [["larkspur"]])
        XCTAssertLessThanOrEqual(excerpt.count, ProjectLinks.maximumMentionCharacters)
        XCTAssertTrue(excerpt.hasPrefix("…"))
        XCTAssertTrue(excerpt.contains("Larkspur collateral lending"))
        XCTAssertFalse(excerpt.dropFirst().hasPrefix(" "))
        XCTAssertEqual(ProjectLinks.excerpt("Short Larkspur line.", around: [["larkspur"]]), "Short Larkspur line.")
    }

    func testOthersActionsAgeOutButTheUsersStay() throws {
        let recent = meeting("Larkspur sync", daysAgo: 3)
        let old = meeting("Larkspur sync", daysAgo: 40)
        let projects = ProjectLinks.build(.init(
            curation: tracking(["Larkspur"]), meetings: [recent, old],
            projections: [
                projection(recent, [.init(text: "Review the synthetic Larkspur spike", owner: "Mila")]),
                projection(old, [
                    .init(text: "Send the synthetic Larkspur guide", owner: "Them 8"),
                    .init(text: "Book the synthetic Larkspur audit", owner: "Ana", due: "2026-06-10"),
                    .init(text: "Write the synthetic Larkspur memo", owner: "Me"),
                ]),
            ]), now: now)

        let larkspur = try XCTUnwrap(projects.first)
        XCTAssertEqual(larkspur.myActions.map(\.text), ["Write the synthetic Larkspur memo"])
        XCTAssertEqual(Set(larkspur.othersActions.map(\.text)),
                       ["Review the synthetic Larkspur spike", "Book the synthetic Larkspur audit"])
        XCTAssertEqual(larkspur.olderOthersActions.map(\.text), ["Send the synthetic Larkspur guide"])
        XCTAssertEqual(larkspur.openActionCount, 3)
    }

    func testMentionDropsTranscriptMarkers() {
        let summary = """
            # Vireo sync
            - Them 5: Merged the first **Vireo** pull request, with polish still on top. — [00:06:46]
            """
        XCTAssertEqual(ProjectLinks.mention(of: ["vireo"], in: summary),
                       "Merged the first Vireo pull request, with polish still on top.")
        XCTAssertEqual(ProjectLinks.mention(of: ["vireo"], in: "[00:52:13] Vireo ships to auditors on Friday."),
                       "Vireo ships to auditors on Friday.")
        XCTAssertEqual(ProjectLinks.mention(of: ["vireo"], in: "- [ ] Mila: Check the Vireo ticket tonight."),
                       "Mila: Check the Vireo ticket tonight.")
        XCTAssertEqual(ProjectLinks.mention(of: ["vireo"], in: "- **Them 4 · source 2:** Vireo strategy is underway."),
                       "Vireo strategy is underway.")
    }

    func testTranscriptLinesKeepTimesAndDropSpeakers() {
        let lines = ProjectLinks.transcriptLines(fromMarkdown: """
            **[00:13:21] Them 3:** yeah. What about Larkspur?

            **[01:02:03] Me:** Passed review.

            not a transcript line
            """)
        XCTAssertEqual(lines, [
            .init(start: 801, text: "yeah. What about Larkspur?"),
            .init(start: 3_723, text: "Passed review."),
        ])
    }

    func testTopicDetectorSkipsCommonWordsAndRareTerms() {
        let meetings = (1...4).map { meeting("Weekly sync", daysAgo: Double($0)) }
        var summaries: [UUID: String] = [:]
        for (index, meeting) in meetings.enumerated() {
            summaries[meeting.id] = "The Launch timing was discussed. We agreed the launch waits for the launch checklist."
                + (index < 2 ? " Then Kestrel came up briefly." : "")
        }
        XCTAssertTrue(ProjectTopicDetector.topics(
            meetings: meetings, summaries: summaries, projections: [], excludedWords: []).isEmpty)
    }

    func testNearSpellingsOfPeopleAndCompanySuffixesAreNotTopics() {
        let meetings = (1...4).map { meeting("Weekly sync", daysAgo: Double($0)) }
        var summaries: [UUID: String] = [:]
        for meeting in meetings {
            summaries[meeting.id] = "## Notes\n- The risk model follows what Milana said about Kestrel and Corvid Labs."
        }
        let topics = ProjectTopicDetector.topics(meetings: meetings, summaries: summaries, projections: [],
                                                 excludedWords: ["milena"])
        XCTAssertEqual(topics.map(\.name), ["Corvid", "Kestrel"])
        XCTAssertTrue(ProjectTopicDetector.withinOneEdit("milena", "milana"))
        XCTAssertTrue(ProjectTopicDetector.withinOneEdit("milena", "milenas"))
        XCTAssertFalse(ProjectTopicDetector.withinOneEdit("milena", "malina"))
    }

    func testSentenceStartsAloneNeverMakeATopic() {
        let meetings = (1...4).map { meeting("Weekly sync", daysAgo: Double($0)) }
        var summaries: [UUID: String] = [:]
        for meeting in meetings {
            summaries[meeting.id] = "## Notes\n- Overall the synthetic rollout went fine.\n- Additionally we reviewed costs."
        }
        XCTAssertTrue(ProjectTopicDetector.topics(
            meetings: meetings, summaries: summaries, projections: [], excludedWords: []).isEmpty)
    }

    func testProjectsAggregateTimelineDigestsAgentWorkMomentsAndAssignedSessions() throws {
        let atlasID = UUID()
        let start = now.addingTimeInterval(-7_200)
        let end = now.addingTimeInterval(-3_600)
        let todayKey = ProjectLinks.dayKey(now, calendar: .current)
        var curation = ProjectCuration()
        curation.tracked = [.init(id: atlasID, name: "Atlas", otherNames: [], createdAt: now)]
        curation.assignments = [
            .init(id: UUID(), projectID: atlasID, dayKey: todayKey, start: start, end: end, createdAt: now),
        ]
        curation.rules = [
            .init(id: UUID(), projectID: atlasID, kind: .agentProject, value: "atlas-backend", app: nil, createdAt: now),
        ]
        let activity = [
            ActivityBlock(id: 1, app: "Figma", title: "Wireframes v3", start: start, end: end),
        ]
        let agentBurst = CodingAgentBurst(
            agent: .claudeCode,
            sessionID: "s1",
            title: "Webhook retry fix",
            project: "atlas-backend",
            branch: "feat/retry",
            start: start,
            end: start.addingTimeInterval(1_800),
            activeDuration: 1_800,
            prompts: ["Add exponential backoff for webhook retries"],
            promptCount: 1,
            finalReply: "Added retry loop and unit tests.",
            changedFiles: ["retry.swift"],
            changedFileCount: 1,
            actions: [.commit(message: "Add webhook retry"), .openedPullRequest(title: "Webhook retry")],
            pullRequests: ["https://github.com/example/atlas-backend/pull/9"],
            toolCallCount: 4)
        let otherBurst = CodingAgentBurst(
            agent: .codex,
            sessionID: "s2",
            title: "CLI parser",
            project: "standalone-cli",
            branch: "main",
            start: now.addingTimeInterval(-18_000),
            end: now.addingTimeInterval(-16_200),
            activeDuration: 1_800,
            prompts: ["Implement CLI flags"],
            promptCount: 1,
            finalReply: nil,
            changedFiles: [],
            changedFileCount: 0,
            actions: [],
            pullRequests: [],
            toolCallCount: 1)
        let digest = ProjectLinks.DayDigestInput(
            dayKey: todayKey,
            date: now,
            markdown: """
            ## At a Glance
            - Wrapped up Atlas webhook retries before handoff.

            ## Focus Blocks
            - **Webhook retries** (09:00–10:00) · Completed: Finished Atlas retry loop.

            ## Decisions
            - Keep Atlas backoff capped at 30 seconds.

            ## Blockers
            - Waiting on Atlas staging credentials.
            """)
        let saved = ActivityStore.SavedMoment(
            snapshotID: 42, ts: start.addingTimeInterval(300), path: "", app: "Figma",
            windowTitle: "Wireframes v3", trigger: "manual", note: "Approved checkout layout", createdAt: now)
        let excerpt = ProjectProfile.ScreenMomentRef(
            id: 99, dayKey: todayKey, timestamp: start.addingTimeInterval(600),
            app: "Chrome", windowTitle: "Atlas Dashboard", excerpt: "Atlas error rate dropped to 0.1%", isSaved: false)

        let projects = ProjectLinks.build(.init(
            curation: curation,
            meetings: [],
            activity: activity,
            agentBursts: [agentBurst, otherBurst],
            digests: [digest],
            savedMoments: [saved],
            screenExcerpts: [atlasID: [excerpt]]), now: now)

        let atlas = try XCTUnwrap(projects.first { $0.trackedID == atlasID })
        XCTAssertFalse(ProjectPagePresentation.isEmpty(atlas))
        XCTAssertEqual(atlas.trackedSeconds, 3_600, accuracy: 0.1)
        XCTAssertEqual(atlas.workSessions.count, 1)
        XCTAssertTrue(atlas.workSessions.first?.isAssigned == true)
        XCTAssertEqual(atlas.agentWork.count, 1)
        XCTAssertEqual(atlas.agentWork.first?.commits, 1)
        XCTAssertEqual(atlas.agentWork.first?.openedPullRequests, ["Webhook retry"])
        XCTAssertFalse(atlas.digestEntries.isEmpty)
        XCTAssertEqual(atlas.screenMoments.count, 2)
        XCTAssertTrue(atlas.screenMoments.first?.isSaved == true)

        let suggested = projects.first { $0.name == "standalone-cli" }
        XCTAssertEqual(suggested?.kind, .suggestedWork)
    }

    func testOneBuildSharesActivityAndBurstNamesBetweenProjects() {
        let names = ["atlas", "borealis", "cobalt", "dynamo", "ember"]
        let bursts = (0..<40).map { (index: Int) -> CodingAgentBurst in
            let start = now.addingTimeInterval(-3_600 * Double(index + 1))
            return CodingAgentBurst(
                agent: .claudeCode, sessionID: "session-\(index)", title: "Synthetic task \(index)",
                project: names[index % names.count], branch: "main",
                start: start, end: start.addingTimeInterval(1_800), activeDuration: 1_800,
                prompts: ["Synthetic request"], promptCount: 1, finalReply: nil, changedFiles: [],
                changedFileCount: 0, actions: [], pullRequests: [], toolCallCount: 1)
        }
        let blocks = (0..<60).map { (index: Int) -> ActivityBlock in
            let named = index % 3 == 0
            let start = now.addingTimeInterval(-2_400 * Double(index + 1))
            return ActivityBlock(id: Int64(index), app: named ? "Safari" : "Claude",
                                 title: named ? "Cobalt plan \(index)" : "",
                                 start: start, end: start.addingTimeInterval(1_200))
        }

        func build(_ tracked: [String]) -> (profiles: [ProjectProfile], counts: ProjectLinkingWork.Counts) {
            let work = ProjectLinkingWork()
            let profiles = ProjectLinkingWork.$current.withValue(work) {
                ProjectLinks.build(.init(curation: tracking(tracked), meetings: [], summaries: [:],
                                         projections: [], activity: blocks, agentBursts: bursts), now: now)
            }
            return (profiles, work.counts)
        }

        let one = build(["Atlas"])
        let five = build(["Atlas", "Borealis", "Cobalt", "Dynamo", "Ember"])
        XCTAssertEqual(one.counts.shareComputations, 2 * blocks.count,
                       "once for the work sessions, once for tracked time")
        XCTAssertEqual(five.counts, one.counts, "more projects ask for no more work")
        XCTAssertEqual(five.counts.nameLookups, names.count)

        let attribution = TimelineProjectAttribution(
            bursts: bursts, curation: tracking(["Atlas", "Borealis", "Cobalt", "Dynamo", "Ember"]))
        let tracked = five.profiles.filter(\.isTracked)
        XCTAssertEqual(tracked.count, names.count)
        for profile in tracked {
            var expected: TimeInterval = 0
            for block in blocks {
                expected += attribution.shares(for: block).first { $0.project == profile.name }?.seconds ?? 0
            }
            XCTAssertGreaterThan(expected, 0)
            XCTAssertEqual(profile.trackedSeconds, expected, accuracy: 0.001)
        }
    }

    func testABurstOutsideTheBuildStillResolvesItsProject() {
        let attribution = TimelineProjectAttribution(bursts: [], curation: tracking(["Atlas"]))
        let burst = CodingAgentBurst(
            agent: .codex, sessionID: "session", title: "Synthetic task", project: "atlas", branch: nil,
            start: now, end: now.addingTimeInterval(60), activeDuration: 60, prompts: [], promptCount: 0,
            finalReply: nil, changedFiles: [], changedFileCount: 0, actions: [], pullRequests: [], toolCallCount: 0)
        XCTAssertEqual(attribution.canonicalProject(for: burst), "Atlas")
    }
}
