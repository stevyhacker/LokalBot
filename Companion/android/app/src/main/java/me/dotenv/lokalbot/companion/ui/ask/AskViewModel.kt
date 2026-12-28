package me.dotenv.lokalbot.companion.ui.ask

import androidx.lifecycle.viewModelScope
import java.time.Instant
import java.util.UUID
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import me.dotenv.lokalbot.companion.data.AskEvent
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.data.SearchHit
import me.dotenv.lokalbot.companion.data.SyncState
import me.dotenv.lokalbot.companion.data.model.AskExchange
import me.dotenv.lokalbot.companion.data.model.AskRequest
import me.dotenv.lokalbot.companion.data.model.AskResult
import me.dotenv.lokalbot.companion.data.model.AskScope
import me.dotenv.lokalbot.companion.data.model.AskTurn
import me.dotenv.lokalbot.companion.ui.common.LibraryViewModel
import me.dotenv.lokalbot.companion.ui.common.runCatchingNonCancellation
import me.dotenv.lokalbot.companion.ui.text.Citations

enum class TurnPhase { Streaming, Done, Failed, MacUnreachable, Queued, Waiting }

data class AskTurnState(
    val request: AskRequest,
    val askedAt: Instant,
    val answer: String = "",
    val result: AskResult? = null,
    val phase: TurnPhase = TurnPhase.Streaming,
    val error: String? = null,
    val localHits: List<SearchHit>? = null,
    val interrupted: Boolean = false,
    val restartText: Boolean = false,
)

data class Conversation(
    val id: String,
    val title: String,
    val lastAt: String?,
    val exchanges: List<AskExchange>,
    val queued: List<AskRequest> = emptyList(),
)

data class AskSubjects(val project: String? = null, val person: String? = null)

data class AskState(
    val conversationId: String,
    val turns: List<AskTurnState> = emptyList(),
    val conversations: List<Conversation> = emptyList(),
    val scope: AskScope? = null,
    val scopeMeetingTitle: String? = null,
) {
    val busy: Boolean get() = turns.any { it.phase == TurnPhase.Streaming }
}

class AskViewModel(repository: CompanionRepository) : LibraryViewModel(repository) {
    private val _state = MutableStateFlow(AskState(conversationId = newId()))
    val state: StateFlow<AskState> = _state.asStateFlow()
    val syncState: StateFlow<SyncState> = repository.syncState
    val isSample: Boolean get() = repository.isSample
    private var job: Job? = null
    private val historyGeneration = AtomicLong(0L)

    val subjects: StateFlow<AskSubjects> = library(AskSubjects()) {
        val people = repository.people()
        AskSubjects(
            project = shortened(repository.projects().firstOrNull()?.name),
            person = shortened((people.firstOrNull { person -> person.openWork.any { !it.theirs } } ?: people.firstOrNull())?.displayName),
        )
    }

    init {
        refreshHistory()
        viewModelScope.launch {
            repository.revision.collect {
                completeWaitingFromHistory()
                refreshHistory()
            }
        }
    }

    fun ask(question: String) {
        val text = question.trim()
        if (text.isEmpty() || _state.value.busy) return
        val previous = _state.value.turns.filter { it.phase == TurnPhase.Done }.takeLast(MAX_HISTORY_TURNS)
        val request = AskRequest(
            requestId = newId(),
            conversationId = _state.value.conversationId,
            question = text,
            history = previous.flatMap {
                listOf(
                    AskTurn("user", it.request.question),
                    AskTurn("assistant", Citations.plainText(it.answer)),
                )
            },
            scope = _state.value.scope,
        )
        _state.update { it.copy(turns = it.turns + AskTurnState(request, repository.now())) }
        run(request)
    }

    fun retry(requestId: String) {
        if (_state.value.busy) return
        val turn = _state.value.turns.firstOrNull { it.request.requestId == requestId } ?: return
        updateTurn(requestId) {
            it.copy(
                answer = "",
                result = null,
                phase = TurnPhase.Streaming,
                error = null,
                localHits = null,
                interrupted = false,
                restartText = false,
            )
        }
        run(turn.request)
    }

    fun resumeWaiting() {
        if (_state.value.busy) return
        val waiting = _state.value.turns.lastOrNull { it.phase == TurnPhase.Waiting } ?: return
        updateTurn(waiting.request.requestId) { it.copy(phase = TurnPhase.Streaming, restartText = true) }
        run(waiting.request)
    }

    private fun run(request: AskRequest) {
        job?.cancel()
        job = viewModelScope.launch {
            repository.ask(request).collect { event ->
                updateTurn(request.requestId) { turn ->
                    when (event) {
                        is AskEvent.Delta -> turn.copy(
                            answer = if (turn.restartText) event.text else turn.answer + event.text,
                            restartText = false,
                        )
                        is AskEvent.Done -> turn.copy(answer = event.result.answer, result = event.result, phase = TurnPhase.Done)
                        is AskEvent.Failed -> if (event.macUnreachable && turn.interrupted) {
                            turn.copy(phase = TurnPhase.Waiting)
                        } else {
                            turn.copy(
                                phase = if (event.macUnreachable) TurnPhase.MacUnreachable else TurnPhase.Failed,
                                error = event.message,
                            )
                        }
                        AskEvent.Interrupted -> turn.copy(phase = TurnPhase.Waiting, interrupted = true)
                    }
                }
            }
            refreshHistory()
        }
    }

    fun stop() {
        job?.cancel()
        job = null
        _state.update { state -> state.copy(turns = state.turns.map { if (it.phase == TurnPhase.Streaming) it.copy(phase = TurnPhase.Failed) else it }) }
    }

    fun searchThisDevice(requestId: String) {
        val turn = _state.value.turns.firstOrNull { it.request.requestId == requestId } ?: return
        viewModelScope.launch {
            val hits = repository.search(turn.request.question, limit = 12)
            updateTurn(requestId) { it.copy(localHits = hits) }
        }
    }

    fun askWhenMacIsBack(requestId: String) {
        val turn = _state.value.turns.firstOrNull { it.request.requestId == requestId } ?: return
        viewModelScope.launch {
            repository.queueQuestion(turn.request)
            updateTurn(requestId) { it.copy(phase = TurnPhase.Queued) }
            refreshHistory()
        }
    }

    fun newConversation(scope: AskScope? = null) {
        job?.cancel()
        job = null
        _state.update { it.copy(conversationId = newId(), turns = emptyList(), scope = scope, scopeMeetingTitle = null) }
        nameScope(scope)
    }

    fun clearScope() = _state.update { it.copy(scope = null, scopeMeetingTitle = null) }

    private fun nameScope(scope: AskScope?) {
        val meetingId = scope?.meetingId ?: return
        viewModelScope.launch {
            val title = repository.meeting(meetingId)?.title
            _state.update { if (it.scope == scope) it.copy(scopeMeetingTitle = title) else it }
        }
    }

    fun openConversation(id: String) {
        val conversation = _state.value.conversations.firstOrNull { it.id == id } ?: return
        job?.cancel()
        job = null
        val scope = (conversation.queued.lastOrNull() ?: conversation.exchanges.lastOrNull()?.request)?.scope
        val answeredTurns = conversation.exchanges.map { exchange ->
            AskTurnState(
                request = exchange.request,
                askedAt = exchange.result.answeredAt?.let { at -> runCatchingNonCancellation { Instant.parse(at) }.getOrNull() } ?: repository.now(),
                answer = exchange.result.answer,
                result = exchange.result,
                phase = TurnPhase.Done,
            )
        }
        val queuedTurns = conversation.queued.map { request ->
            AskTurnState(
                request = request,
                askedAt = repository.now(),
                phase = TurnPhase.Queued,
            )
        }
        _state.update {
            it.copy(
                scope = scope,
                scopeMeetingTitle = null,
                conversationId = id,
                turns = answeredTurns + queuedTurns,
            )
        }
        nameScope(scope)
        if (queuedTurns.isNotEmpty()) {
            viewModelScope.launch { completeWaitingFromHistory() }
        }
    }

    private fun refreshHistory() {
        val generation = historyGeneration.incrementAndGet()
        viewModelScope.launch {
            val queuedRaw = repository.queuedQuestions()
            val history = repository.askHistory(200)
            val savedIds = history.map { it.request.requestId }.toSet()
            val queued = queuedRaw.filterNot { it.requestId in savedIds }
            val exchangesByConversation = history.groupBy { it.request.conversationId }
            val queuedByConversation = queued.groupBy { it.conversationId }
            val ids = LinkedHashSet<String>().apply {
                addAll(queuedByConversation.keys)
                addAll(exchangesByConversation.keys)
            }
            val conversations = ids.mapNotNull { id ->
                val exchanges = exchangesByConversation[id].orEmpty()
                val ordered = exchanges.reversed()
                val pending = queuedByConversation[id].orEmpty()
                val title = ordered.firstOrNull()?.request?.question
                    ?: pending.firstOrNull()?.question
                    ?: return@mapNotNull null
                Conversation(
                    id = id,
                    title = title,
                    lastAt = exchanges.firstOrNull()?.result?.answeredAt,
                    exchanges = ordered,
                    queued = pending,
                )
            }
            if (generation == historyGeneration.get()) {
                _state.update { it.copy(conversations = conversations) }
            }
        }
    }

    private val AskTurnState.awaitsAnswer: Boolean get() = phase == TurnPhase.Waiting || phase == TurnPhase.Queued

    private suspend fun completeWaitingFromHistory() {
        val waiting = _state.value.turns.filter { it.awaitsAnswer }.map { it.request.requestId }.toSet()
        if (waiting.isEmpty()) return
        val answered = repository.askHistory(200).filter { it.request.requestId in waiting }
        for (exchange in answered) {
            updateTurn(exchange.request.requestId) { turn ->
                if (!turn.awaitsAnswer) turn
                else turn.copy(answer = exchange.result.answer, result = exchange.result, phase = TurnPhase.Done)
            }
        }
        if (answered.isNotEmpty()) refreshHistory()
    }

    private fun updateTurn(requestId: String, change: (AskTurnState) -> AskTurnState) {
        _state.update { state -> state.copy(turns = state.turns.map { if (it.request.requestId == requestId) change(it) else it }) }
    }

    private companion object {
        const val LONGEST_SUBJECT = 60
        const val MAX_HISTORY_TURNS = 6

        fun newId() = UUID.randomUUID().toString()

        fun shortened(name: String?): String? = name?.trim()?.takeIf { it.isNotEmpty() }?.let {
            if (it.length > LONGEST_SUBJECT) it.take(LONGEST_SUBJECT - 1).trimEnd() + "…" else it
        }
    }
}
