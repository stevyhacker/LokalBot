import Foundation
import Testing
@testable import LokalBotCompanionKit

@MainActor
@Suite("Screens repair a failed read")
struct FailedReadTests {
    enum Screen: String, CaseIterable, Sendable {
        case today, meetings, search, meeting, actions, timeline, day, people, person, projects, project, ask
    }

    let store = RefreshStubStore(paired: true)
    let session: CompanionSession

    init() async throws {
        session = CompanionSession(store: store)
        session.referenceDateOverride = SampleLibrary.referenceDate
        let fixture = try FixtureStore.sampleLibrary(configuration: .init(now: { SampleLibrary.referenceDate }))
        let meetings = await fixture.meetings(fromDay: nil, toDay: nil, limit: 100)
        await store.edit {
            $0.fixture = fixture
            $0.meetings = meetings
        }
        await store.onSync { store in await store.finish() }
        await session.start()
        await session.syncNow()
    }

    private func failReads(_ fail: Bool) async { await store.edit { $0.readsFail = fail } }

    private func syncReloading(_ load: () async -> Void) async -> Int {
        let before = session.revision
        await session.syncNow()
        if session.revision != before { await load() }
        return session.revision - before
    }

    private func screen(_ screen: Screen) async throws -> (load: () async -> Void, filled: () -> Bool) {
        let session = session
        let fixture = try #require(await store.library.fixture)
        switch screen {
        case .today:
            let model = TodayModel()
            return ({ await model.load(session) }, { !model.attention.isEmpty && !model.meetings.isEmpty && model.digestRecord != nil })
        case .meetings:
            let model = MeetingsModel()
            return ({ await model.load(session) }, { !model.groups.isEmpty })
        case .search:
            let model = MeetingsModel()
            model.query = "onboarding"
            return ({ await model.load(session) }, { !model.hits.isEmpty })
        case .meeting:
            let model = MeetingDetailModel(meetingID: LibraryModelTests.designReview)
            return ({ await model.load(session) }, { model.meeting != nil && model.transcript != nil })
        case .actions:
            let model = ActionsModel()
            return ({ await model.load(session) }, { !model.rows.isEmpty })
        case .timeline:
            let model = TimelineModel()
            return ({ await model.load(session) }, { model.record != nil && !model.recordedDays.isEmpty && !model.meetings.isEmpty })
        case .day:
            let model = TimelineModel()
            let today = session.today
            await model.load(session)
            return ({ await model.select(today, session: session) }, { model.record != nil })
        case .people:
            let model = PeopleModel()
            return ({ await model.load(session) }, { !model.people.isEmpty })
        case .person:
            let model = PersonDetailModel(personID: try #require(await fixture.people().first).id)
            return ({ await model.load(session) }, { model.person != nil && !model.meetings.isEmpty })
        case .projects:
            let model = ProjectsModel()
            return ({ await model.load(session) }, { !model.projects.isEmpty })
        case .project:
            let model = ProjectDetailModel(projectID: try #require(await fixture.projects().first).id)
            return ({ await model.load(session) }, { model.project != nil && !model.meetings.isEmpty })
        case .ask:
            let model = AskModel()
            return ({ await model.loadSubjects(session) }, { model.subjects.person != nil && model.subjects.project != nil })
        }
    }

    @Test(arguments: Screen.allCases)
    func theNextSyncRepairsAFailedReadOnce(_ kind: Screen) async throws {
        let (load, filled) = try await screen(kind)
        await failReads(true)
        await load()
        #expect(!filled())
        await failReads(false)
        #expect(await syncReloading(load) == 1)
        #expect(filled())
        #expect(await syncReloading(load) == 0)
    }

    @Test(arguments: Screen.allCases)
    func aHealthyReadCausesNoReload(_ kind: Screen) async throws {
        let (load, filled) = try await screen(kind)
        await load()
        #expect(filled())
        for _ in 0..<3 { #expect(await syncReloading(load) == 0) }
    }

    @Test(arguments: [true, false])
    func aFailedReadAfterARemovalRecoversWithoutTheRemovedMeeting(dropped: Bool) async throws {
        let model = MeetingsModel()
        let shown = { model.groups.flatMap(\.meetings).map(\.id) }
        let load = { [session] in await model.load(session) }
        await load()
        let removed = try #require(await store.library.meetings.first).id
        let stored = shown().count - 1
        await store.onSync { store in
            await store.edit { $0.meetings.removeFirst() }
            if dropped { throw CompanionStoreError.unreachable }
            return await store.finish(deleted: 1)
        }
        if dropped {
            #expect(await syncReloading(load) == 0)
            await store.onSync { store in await store.finish() }
        }
        await failReads(true)
        #expect(await syncReloading(load) == 1)
        #expect(shown().isEmpty)
        await failReads(false)
        await store.onSync { store in await store.finish() }
        #expect(await syncReloading(load) == 1)
        #expect(shown().count == stored && !shown().contains(removed))
        #expect(await syncReloading(load) == 0)
    }

    @Test func aReadThatFailsAfterASyncClearedTheFlagStillReloads() async throws {
        let model = MeetingsModel()
        let gate = AsyncStream<Void>.makeStream()
        await store.edit { $0.pageGate = gate.stream }
        let slow = Task { await model.load(session) }
        await Task.yield()
        session.reloadAfterNextSync()
        await failReads(true)
        let before = session.revision
        await session.syncNow()
        #expect(session.revision == before + 1)
        #expect(!model.loaded)
        gate.continuation.finish()
        await slow.value
        #expect(model.groups.isEmpty)
        await failReads(false)
        await store.edit { $0.pageGate = nil }
        #expect(await syncReloading { await model.load(session) } == 1)
        #expect(!model.groups.isEmpty)
    }

    @Test(arguments: [true, false])
    func pullToRefreshAlwaysReloads(reachable: Bool) async {
        await store.onSync { store in
            if !reachable { throw CompanionStoreError.unreachable }
            return await store.finish()
        }
        let before = session.revision
        await session.pullToRefresh()
        #expect(session.revision == before + 1)
    }
}
