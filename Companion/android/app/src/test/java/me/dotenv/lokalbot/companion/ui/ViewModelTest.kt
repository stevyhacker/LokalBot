package me.dotenv.lokalbot.companion.ui

import com.google.common.truth.Truth.assertThat
import java.time.LocalDate
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import me.dotenv.lokalbot.companion.PairOutcome
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.data.ActionFilter
import me.dotenv.lokalbot.companion.data.ActionOrdering
import me.dotenv.lokalbot.companion.data.AskEvent
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.data.FixtureRepository
import me.dotenv.lokalbot.companion.data.model.ActionRow
import me.dotenv.lokalbot.companion.data.model.ActionStatus
import me.dotenv.lokalbot.companion.data.model.AskRequest
import me.dotenv.lokalbot.companion.data.model.AskScope
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.data.model.Person
import me.dotenv.lokalbot.companion.data.model.Project
import me.dotenv.lokalbot.companion.data.model.SyncNote
import me.dotenv.lokalbot.companion.ui.actions.ActionDetailViewModel
import me.dotenv.lokalbot.companion.ui.actions.ActionsViewModel
import me.dotenv.lokalbot.companion.ui.actions.OwnerFilter
import me.dotenv.lokalbot.companion.ui.ask.AskSubjects
import me.dotenv.lokalbot.companion.ui.ask.AskViewModel
import me.dotenv.lokalbot.companion.ui.ask.TurnPhase
import me.dotenv.lokalbot.companion.ui.meetings.MeetingDetailViewModel
import me.dotenv.lokalbot.companion.ui.meetings.MeetingsViewModel
import me.dotenv.lokalbot.companion.ui.onboarding.LinkProblem
import me.dotenv.lokalbot.companion.ui.onboarding.PairingStep
import me.dotenv.lokalbot.companion.ui.onboarding.PairingViewModel
import me.dotenv.lokalbot.companion.ui.timeline.TimelineViewModel
import me.dotenv.lokalbot.companion.ui.today.TodayViewModel
import org.junit.After
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ViewModelTest {
    private lateinit var repository: FixtureRepository

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        repository = TestLibrary.repository()
    }

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun <T> TestScope.observe(flow: StateFlow<T>): StateFlow<T> {
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { flow.collect {} }
        return flow
    }

    @Test
    fun `today shows yesterday's digest until today's exists`() = runTest {
        val state = observe(TodayViewModel(repository).state).value
        assertThat(state.loaded).isTrue()
        assertThat(state.digestDay?.date).isEqualTo(TestLibrary.yesterday.toString())
        assertThat(state.digestIsYesterday).isTrue()
        assertThat(state.meetings.map { it.title }).containsExactly("Product standup")
        assertThat(state.needsAttention.first().action.id).isEqualTo("act-1f2e3d4c")
        assertThat(state.todayRecord?.timeline?.trackedSeconds).isEqualTo(5580.0)
    }

    @Test
    fun `toggling an action on Today reloads it as pending`() = runTest {
        val viewModel = TodayViewModel(repository)
        observe(viewModel.state)
        val row = viewModel.state.value.needsAttention.first()
        viewModel.setStatus(row, ActionStatus.Done)
        assertThat(viewModel.state.value.needsAttention.map { it.action.id }).doesNotContain(row.action.id)
    }

    @Test
    fun `action filters toggle back to everyone and all statuses`() = runTest {
        val viewModel = ActionsViewModel(repository)
        observe(viewModel.state)
        assertThat(viewModel.state.value.count).isEqualTo(3)
        viewModel.setOwner(OwnerFilter.Mine)
        assertThat(viewModel.state.value.filters.owner).isEqualTo(OwnerFilter.Everyone)
        assertThat(viewModel.state.value.count).isEqualTo(7)
        viewModel.setStatus(ActionStatus.Open)
        assertThat(viewModel.state.value.count).isEqualTo(10)
        assertThat(viewModel.state.value.groups.last().first).isEqualTo(ActionOrdering.Group.Closed)
        viewModel.setOwner(OwnerFilter.Unclear)
        assertThat(viewModel.state.value.groups.single().second.single().action.id).isEqualTo("act-91b0d3f5")
    }

    @Test
    fun `owner filters count the actions they would show`() = runTest {
        val viewModel = ActionsViewModel(repository)
        observe(viewModel.state)
        val counts = viewModel.state.value.ownerCounts
        for (owner in listOf(OwnerFilter.Others, OwnerFilter.Unclear)) {
            viewModel.setOwner(owner)
            assertThat(viewModel.state.value.count).isEqualTo(counts[owner])
        }
        assertThat(counts[OwnerFilter.Mine]).isEqualTo(3)
        assertThat(counts[OwnerFilter.Everyone]).isEqualTo(7)
    }

    @Test
    fun `Ask suggests people and projects from the library it reads`() = runTest {
        val subjects = observe(AskViewModel(repository).subjects).value
        assertThat(subjects.person).isEqualTo("Maya Chen")
        assertThat(repository.projects().map { it.name }).contains(subjects.project)

        val nobody = object : CompanionRepository by repository {
            override suspend fun people(): List<Person> = emptyList()
            override suspend fun projects(): List<Project> = emptyList()
        }
        assertThat(observe(AskViewModel(nobody).subjects).value).isEqualTo(AskSubjects())
    }

    @Test
    fun `asking about a day sends that day until the scope is cleared`() = runTest {
        val asked = mutableListOf<AskRequest>()
        val listening = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> = repository.ask(request).also { asked += request }
        }
        val viewModel = AskViewModel(listening)
        val today = AskScope(day = TestLibrary.today.toString())
        viewModel.newConversation(today)
        viewModel.ask("What did we decide?")
        viewModel.clearScope()
        viewModel.ask("And last week?")
        assertThat(asked.map { it.scope }).containsExactly(today, null).inOrder()

        viewModel.newConversation(AskScope(meetingId = TestLibrary.STANDUP))
        assertThat(viewModel.state.value.scopeMeetingTitle).isEqualTo("Product standup")
        viewModel.newConversation()
        assertThat(viewModel.state.value.scope).isNull()
    }

    @Test
    fun `meeting search matches titles, people and transcripts`() = runTest {
        val viewModel = MeetingsViewModel(repository)
        observe(viewModel.state)
        assertThat(viewModel.state.value.days.map { it.day }).containsExactlyElementsIn(TestLibrary.meetingDays).inOrder()
        viewModel.setQuery("northwind")
        assertThat(viewModel.state.value.days.flatMap { it.meetings }.map { it.title }).contains("Call with Northwind")
        viewModel.setQuery("Priya")
        assertThat(viewModel.state.value.days.flatMap { it.meetings }.map { it.id }).containsExactly(
            TestLibrary.STANDUP, "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e05", "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e06",
        )
        viewModel.setQuery("behind a flag")
        assertThat(viewModel.state.value.days.flatMap { it.meetings }.map { it.id }).contains(TestLibrary.DESIGN_REVIEW)
    }

    @Test
    fun `a meeting and an action show a waiting change without reading every action`() = runTest {
        val library = object : CompanionRepository by repository {
            override suspend fun actions(filter: ActionFilter): List<ActionRow> = error("The meeting already says which actions wait.")
        }
        val meeting = MeetingDetailViewModel(library, TestLibrary.DESIGN_REVIEW)
        val action = ActionDetailViewModel(library, TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c")
        observe(meeting.state)
        observe(action.state)
        assertThat(meeting.state.value.loaded).isTrue()
        assertThat(meeting.state.value.pendingActionIds).isEmpty()
        assertThat(action.state.value.pending).isFalse()

        meeting.setStatus("act-1f2e3d4c", ActionStatus.Done)
        assertThat(meeting.state.value.pendingActionIds).containsExactly("act-1f2e3d4c")
        assertThat(action.state.value.pending).isTrue()
        assertThat(action.state.value.action?.status).isEqualTo(ActionStatus.Done)
    }

    @Test
    fun `an action shows that the computer didn't make a change`() {
        val note = SyncNote(
            status = "unmatched",
            requestedStatus = ActionStatus.Done,
            at = "2026-10-31T07:12:30.000Z",
            message = "This action changed on your computer. Open the meeting to update it.",
        )
        val refused = object : CompanionRepository by repository {
            override suspend fun meeting(id: String): Meeting? = repository.meeting(id)?.let { meeting ->
                meeting.copy(actions = meeting.actions.map { if (it.id == "act-1f2e3d4c") it.copy(syncNote = note) else it })
            }
        }
        val detail = ActionDetailViewModel(refused, TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c")
        runTest {
            observe(detail.state)
            assertThat(detail.state.value.pending).isFalse()
            assertThat(detail.state.value.syncNote).isEqualTo(note)
        }
    }

    @Test
    fun `timeline never moves past today`() = runTest {
        val viewModel = TimelineViewModel(repository)
        observe(viewModel.state)
        assertThat(viewModel.state.value.day).isEqualTo(TestLibrary.today)
        viewModel.step(1)
        assertThat(viewModel.state.value.day).isEqualTo(TestLibrary.today)
        viewModel.step(-1)
        assertThat(viewModel.state.value.record?.digest).isNotNull()
        assertThat(viewModel.state.value.meetings).hasSize(3)
        val earliest = LocalDate.parse(TestLibrary.days.last())
        val gap = generateSequence(earliest) { it.plusDays(1) }.first { it.toString() !in TestLibrary.days }
        viewModel.select(gap)
        assertThat(viewModel.state.value.record).isNull()
        assertThat(viewModel.state.value.recordedDays).contains(earliest.toString())
    }

    @Test
    fun `ask streams the answer and keeps the conversation`() {
        val viewModel = AskViewModel(repository)
        viewModel.ask("What did Maya ask me?")
        val turn = viewModel.state.value.turns.single()
        assertThat(turn.phase).isEqualTo(TurnPhase.Done)
        assertThat(turn.result!!.citations).isNotEmpty()
        assertThat(turn.answer).contains("[1]")
        assertThat(viewModel.state.value.conversations.single().title).isEqualTo("What did Maya ask me?")

        viewModel.ask("And what's overdue?")
        val history = runBlocking { repository.askHistory() }.first().request.history
        assertThat(history.map { it.role }).containsExactly("user", "assistant").inOrder()

        viewModel.newConversation()
        assertThat(viewModel.state.value.turns).isEmpty()
        viewModel.openConversation(viewModel.state.value.conversations.single().id)
        assertThat(viewModel.state.value.turns).hasSize(2)
    }

    @Test
    fun `an answer cut off by the lock screen is picked up on return`() {
        var attempts = 0
        val flaky = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> = when (++attempts) {
                1 -> flowOf(AskEvent.Delta("Maya asked "), AskEvent.Interrupted)
                2 -> flowOf(AskEvent.Failed("No route to the Mac", macUnreachable = true))
                3 -> flowOf(AskEvent.Delta("Maya asked about pricing"), AskEvent.Interrupted)
                else -> repository.ask(request)
            }
        }
        val viewModel = AskViewModel(flaky)
        viewModel.ask("What did Maya ask me?")
        fun turn() = viewModel.state.value.turns.single()
        assertThat(turn().phase).isEqualTo(TurnPhase.Waiting)
        assertThat(turn().answer).isEqualTo("Maya asked ")

        viewModel.resumeWaiting()
        assertThat(turn().phase).isEqualTo(TurnPhase.Waiting)
        assertThat(turn().answer).isEqualTo("Maya asked ")

        viewModel.resumeWaiting()
        assertThat(turn().answer).isEqualTo("Maya asked about pricing")

        viewModel.resumeWaiting()
        assertThat(turn().phase).isEqualTo(TurnPhase.Done)
        assertThat(turn().answer).isEqualTo(turn().result!!.answer)
        assertThat(attempts).isEqualTo(4)
        viewModel.resumeWaiting()
        assertThat(attempts).isEqualTo(4)
    }

    @Test
    fun `an unreachable Mac offers local search and a queue`() {
        val offline = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> = flowOf(AskEvent.Failed("No route to the Mac", macUnreachable = true))
        }
        val viewModel = AskViewModel(offline)
        viewModel.ask("pricing deck")
        val id = viewModel.state.value.turns.single().request.requestId
        assertThat(viewModel.state.value.turns.single().phase).isEqualTo(TurnPhase.MacUnreachable)
        viewModel.searchThisDevice(id)
        assertThat(viewModel.state.value.turns.single().localHits).isNotEmpty()
        viewModel.askWhenMacIsBack(id)
        assertThat(viewModel.state.value.turns.single().phase).isEqualTo(TurnPhase.Queued)
        assertThat(runBlocking { repository.queuedQuestions() }.single().question).isEqualTo("pricing deck")
    }

    @Test
    fun `a queued question shows its answer once the Mac has answered`() {
        val changes = MutableStateFlow(0L)
        val offline = object : CompanionRepository by repository {
            override val revision: StateFlow<Long> = changes
            override fun ask(request: AskRequest): Flow<AskEvent> = flowOf(AskEvent.Failed("No route to the Mac", macUnreachable = true))
        }
        val viewModel = AskViewModel(offline)
        viewModel.ask("What did Maya ask me?")
        val request = viewModel.state.value.turns.single().request
        viewModel.askWhenMacIsBack(request.requestId)
        assertThat(viewModel.state.value.turns.single().phase).isEqualTo(TurnPhase.Queued)

        runBlocking { repository.ask(request).collect {} }
        changes.value += 1
        val turn = viewModel.state.value.turns.single()
        assertThat(turn.phase).isEqualTo(TurnPhase.Done)
        assertThat(turn.answer).isEqualTo(turn.result!!.answer)
        assertThat(turn.result!!.citations).isNotEmpty()
    }

    @Test
    fun `ask caps conversation history to last 6 turns and strips citations`() = runTest {
        val sent = mutableListOf<AskRequest>()
        val recording = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> {
                sent += request
                val result = me.dotenv.lokalbot.companion.data.model.AskResult(
                    requestId = request.requestId,
                    answer = "Answer to ${request.question} [1][2]",
                    citations = emptyList(),
                    engineLabel = "Fixture",
                    location = me.dotenv.lokalbot.companion.data.model.AnswerLocation.Mac,
                    answeredAt = TestLibrary.now.toString(),
                )
                return flowOf(AskEvent.Done(result))
            }
        }
        val viewModel = AskViewModel(recording)
        for (i in 1..8) {
            viewModel.ask("Question $i")
        }
        val lastHistory = sent.last().history
        assertThat(lastHistory).hasSize(12)
        assertThat(lastHistory.first().text).isEqualTo("Question 2")
        assertThat(lastHistory[1].text).isEqualTo("Answer to Question 2")
        assertThat(lastHistory.none { it.text.contains("[1]") || it.text.contains("[2]") }).isTrue()
    }

    @Test
    fun `retry reuses failed turn requestId in place without duplicating turns`() = runTest {
        val sent = mutableListOf<AskRequest>()
        var failFirst = true
        val flaky = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> {
                sent += request
                return if (failFirst) {
                    failFirst = false
                    flowOf(AskEvent.Failed("Temporary failure", macUnreachable = false))
                } else {
                    repository.ask(request)
                }
            }
        }
        val viewModel = AskViewModel(flaky)
        viewModel.ask("What did Maya ask me?")
        val failed = viewModel.state.value.turns.single()
        assertThat(failed.phase).isEqualTo(TurnPhase.Failed)

        viewModel.retry(failed.request.requestId)
        assertThat(viewModel.state.value.turns).hasSize(1)
        val retried = viewModel.state.value.turns.single()
        assertThat(retried.request.requestId).isEqualTo(failed.request.requestId)
        assertThat(retried.phase).isEqualTo(TurnPhase.Done)
        assertThat(sent.map { it.requestId }).containsExactly(failed.request.requestId, failed.request.requestId)
    }

    @Test
    fun `queued questions persist in conversations across ViewModel recreation`() = runTest {
        val offline = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> =
                flowOf(AskEvent.Failed("No route to the Mac", macUnreachable = true))
        }
        val first = AskViewModel(offline)
        first.ask("What is due tomorrow?")
        val request = first.state.value.turns.single().request
        first.askWhenMacIsBack(request.requestId)

        val recreated = AskViewModel(offline)
        val conversation = recreated.state.value.conversations.firstOrNull { it.id == request.conversationId }
        assertThat(conversation).isNotNull()
        assertThat(conversation!!.title).isEqualTo("What is due tomorrow?")
        assertThat(conversation.queued.map { it.requestId }).containsExactly(request.requestId)

        recreated.openConversation(request.conversationId)
        val restored = recreated.state.value.turns.single()
        assertThat(restored.request.requestId).isEqualTo(request.requestId)
        assertThat(restored.phase).isEqualTo(TurnPhase.Queued)
    }

    @Test
    fun `retrying a non-final failed turn marks busy true and blocks new questions`() = runTest {
        val retryStream = MutableSharedFlow<AskEvent>(extraBufferCapacity = 2)
        var calls = 0
        val scripted = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> = when (++calls) {
                1 -> flowOf(AskEvent.Failed("Temporary failure", macUnreachable = false))
                2 -> flowOf(
                    AskEvent.Done(
                        me.dotenv.lokalbot.companion.data.model.AskResult(
                            requestId = request.requestId,
                            answer = "Second done",
                            citations = emptyList(),
                            engineLabel = "Fixture",
                            location = me.dotenv.lokalbot.companion.data.model.AnswerLocation.Mac,
                            answeredAt = TestLibrary.now.toString(),
                        ),
                    ),
                )
                else -> retryStream
            }
        }
        val viewModel = AskViewModel(scripted)
        viewModel.ask("First question")
        val firstId = viewModel.state.value.turns[0].request.requestId
        viewModel.ask("Second question")
        assertThat(viewModel.state.value.turns).hasSize(2)
        assertThat(viewModel.state.value.busy).isFalse()

        viewModel.retry(firstId)
        assertThat(viewModel.state.value.turns[0].phase).isEqualTo(TurnPhase.Streaming)
        assertThat(viewModel.state.value.turns[1].phase).isEqualTo(TurnPhase.Done)
        assertThat(viewModel.state.value.busy).isTrue()

        viewModel.ask("Third question while retrying")
        assertThat(viewModel.state.value.turns).hasSize(2)
        assertThat(calls).isEqualTo(3)

        retryStream.emit(
            AskEvent.Done(
                me.dotenv.lokalbot.companion.data.model.AskResult(
                    requestId = firstId,
                    answer = "First recovered",
                    citations = emptyList(),
                    engineLabel = "Fixture",
                    location = me.dotenv.lokalbot.companion.data.model.AnswerLocation.Mac,
                    answeredAt = TestLibrary.now.toString(),
                ),
            ),
        )
        assertThat(viewModel.state.value.busy).isFalse()
        assertThat(viewModel.state.value.turns[0].phase).isEqualTo(TurnPhase.Done)
    }

    @Test
    fun `reopening a conversation preserves cleared scope when latest queued question has null scope`() = runTest {
        var offline = false
        val scripted = object : CompanionRepository by repository {
            override fun ask(request: AskRequest): Flow<AskEvent> = if (offline) {
                flowOf(AskEvent.Failed("No route to the Mac", macUnreachable = true))
            } else {
                repository.ask(request)
            }
        }
        val first = AskViewModel(scripted)
        first.newConversation(AskScope(day = "2026-10-30"))
        val conversationId = first.state.value.conversationId
        first.ask("What happened on that day?")
        assertThat(first.state.value.turns.single().phase).isEqualTo(TurnPhase.Done)

        first.clearScope()
        offline = true
        first.ask("And across all meetings?")
        val queuedRequest = first.state.value.turns.last().request
        assertThat(queuedRequest.scope).isNull()
        first.askWhenMacIsBack(queuedRequest.requestId)

        val reopened = AskViewModel(scripted)
        reopened.openConversation(conversationId)
        assertThat(reopened.state.value.scope).isNull()
        assertThat(reopened.state.value.turns).hasSize(2)
    }

    @Test
    fun `refreshHistory deduplicates transitioning questions and ignores stale refresh overwrites`() = runTest {
        val changes = MutableStateFlow(0L)
        val firstGate = CompletableDeferred<Unit>()
        var queuedReads = 0
        val callOrder = mutableListOf<String>()
        val transitioningRequest = AskRequest(
            requestId = "req-transition",
            conversationId = "conv-transition",
            question = "Transitioning question",
            history = emptyList(),
        )
        val freshRequest = AskRequest(
            requestId = "req-fresh",
            conversationId = "conv-fresh",
            question = "Fresh question",
            history = emptyList(),
        )
        val staleRequest = AskRequest(
            requestId = "req-stale",
            conversationId = "conv-stale",
            question = "Stale question",
            history = emptyList(),
        )
        val transitioningExchange = me.dotenv.lokalbot.companion.data.model.AskExchange(
            request = transitioningRequest,
            result = me.dotenv.lokalbot.companion.data.model.AskResult(
                requestId = transitioningRequest.requestId,
                answer = "Answered",
                citations = emptyList(),
                engineLabel = "Fixture",
                location = me.dotenv.lokalbot.companion.data.model.AnswerLocation.Mac,
                answeredAt = TestLibrary.now.toString(),
            ),
        )
        val racingRepo = object : CompanionRepository by repository {
            override val revision: StateFlow<Long> = changes

            override suspend fun queuedQuestions(): List<AskRequest> {
                val n = ++queuedReads
                callOrder += "queued-$n"
                return if (n == 1) {
                    firstGate.await()
                    listOf(staleRequest)
                } else {
                    listOf(transitioningRequest, freshRequest)
                }
            }

            override suspend fun askHistory(limit: Int): List<me.dotenv.lokalbot.companion.data.model.AskExchange> {
                callOrder += "history-$queuedReads"
                return if (queuedReads == 1) {
                    emptyList()
                } else {
                    listOf(transitioningExchange)
                }
            }
        }

        val viewModel = AskViewModel(racingRepo)
        changes.value += 1
        assertThat(viewModel.state.value.conversations.map { it.id })
            .containsExactly("conv-fresh", "conv-transition")
        val transitionConv = viewModel.state.value.conversations.first { it.id == "conv-transition" }
        assertThat(transitionConv.exchanges).hasSize(1)
        assertThat(transitionConv.queued).isEmpty()

        firstGate.complete(Unit)
        assertThat(viewModel.state.value.conversations.map { it.id })
            .containsExactly("conv-fresh", "conv-transition")
        assertThat(callOrder.indexOf("queued-2")).isLessThan(callOrder.indexOf("history-2"))
    }

    @Test
    fun `opening a conversation reconciles queued turns that were already answered`() = runTest {
        val queuedRequest = AskRequest(
            requestId = "req-answered-before-open",
            conversationId = "conv-reconcile",
            question = "Was it already answered?",
            history = emptyList(),
        )
        val answeredExchange = me.dotenv.lokalbot.companion.data.model.AskExchange(
            request = queuedRequest,
            result = me.dotenv.lokalbot.companion.data.model.AskResult(
                requestId = queuedRequest.requestId,
                answer = "Yes, synced before open.",
                citations = emptyList(),
                engineLabel = "Fixture",
                location = me.dotenv.lokalbot.companion.data.model.AnswerLocation.Mac,
                answeredAt = TestLibrary.now.toString(),
            ),
        )
        var answered = false
        val scripted = object : CompanionRepository by repository {
            override suspend fun queuedQuestions(): List<AskRequest> =
                if (answered) emptyList() else listOf(queuedRequest)

            override suspend fun askHistory(limit: Int): List<me.dotenv.lokalbot.companion.data.model.AskExchange> =
                if (answered) listOf(answeredExchange) else emptyList()
        }

        val viewModel = AskViewModel(scripted)
        assertThat(viewModel.state.value.conversations.single().queued).containsExactly(queuedRequest)

        answered = true
        viewModel.openConversation(queuedRequest.conversationId)

        val turn = viewModel.state.value.turns.single()
        assertThat(turn.phase).isEqualTo(TurnPhase.Done)
        assertThat(turn.answer).isEqualTo("Yes, synced before open.")
    }

    @Test
    fun `pairing confirms the Mac, then waits for approval`() {
        val validLink = PairingLinkFixture.link(TestLibrary.now.epochSecond + 300)
        var approved: PairOutcome = PairOutcome.Failed("Your Mac said no.")
        var sentName: String? = null
        val viewModel = PairingViewModel(
            pair = { _, _, name -> sentName = name; approved },
            initialDeviceName = { "Google Pixel 9" },
            now = { TestLibrary.now },
        )
        assertThat(viewModel.deviceName.value).isEqualTo("Google Pixel 9")

        assertThat(viewModel.submit("hello")).isFalse()
        assertThat(viewModel.problem.value).isEqualTo(LinkProblem.NotALink)
        assertThat(viewModel.submit(validLink)).isTrue()
        assertThat((viewModel.step.value as PairingStep.Confirm).payload.macName).isEqualTo("Sample Mac")
        viewModel.confirm()
        assertThat(viewModel.step.value).isEqualTo(PairingStep.Failed("Your Mac said no."))

        approved = PairOutcome.Paired("Sample Mac")
        viewModel.restart()
        viewModel.submit(validLink)
        viewModel.setDeviceName("  Stevan's Pixel  ")
        viewModel.confirm()
        assertThat(viewModel.step.value).isEqualTo(PairingStep.Paired("Sample Mac"))
        assertThat(sentName).isEqualTo("Stevan's Pixel")

        viewModel.restart()
        viewModel.submit(PairingLinkFixture.link(TestLibrary.now.epochSecond - 600))
        assertThat(viewModel.problem.value).isEqualTo(LinkProblem.Expired)
    }
}

object PairingLinkFixture {
    fun link(exp: Long): String {
        val key = java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(32))
        val json = """{"v":1,"macName":"Sample Mac","macKey":"$key","addrs":["192.168.1.20"],"port":17890,"pid":"AAAAAAAAAAAAAAAAAAAAAA","psk":"$key","exp":$exp}"""
        return "lokalbot://pair?d=" + java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(json.toByteArray())
    }
}
