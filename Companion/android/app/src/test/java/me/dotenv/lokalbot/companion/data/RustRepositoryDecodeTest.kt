package me.dotenv.lokalbot.companion.data

import com.google.common.truth.Truth.assertThat
import java.io.File
import java.nio.file.Files
import java.time.Instant
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import me.dotenv.lokalbot.companion.data.model.ActionRow
import me.dotenv.lokalbot.companion.data.model.AskRequest
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.data.model.Person
import me.dotenv.lokalbot.companion.data.model.Project
import me.dotenv.lokalbot.sync.SyncException
import org.junit.Assert.assertThrows
import org.junit.Test

class RustRepositoryDecodeTest {

    private val validMeetingJson = """
        {"id":"m1","title":"Design review","startedAt":"2026-11-10T09:00:00Z","day":"2026-11-10","durationSeconds":1800,"actions":[],"decisions":[],"hasTranscript":false}
    """.trimIndent()

    private val secondMeetingJson = """
        {"id":"m2","title":"Weekly sync","startedAt":"2026-11-09T09:00:00Z","day":"2026-11-09","durationSeconds":900,"actions":[],"decisions":[],"hasTranscript":false}
    """.trimIndent()

    private val validActionRowJson = """
        {"meetingId":"m1","meetingTitle":"Design review","meetingStartedAt":"2026-11-10T09:00:00Z","action":{"id":"a1","text":"Ship fix"},"pending":false}
    """.trimIndent()

    @Test
    fun `decodeAll skips corrupt and truncated rows instead of failing the screen`() {
        val meetings = RustRepository.decodeAll(
            listOf(validMeetingJson, "{not-json", """{"id":"missing-fields"}""", secondMeetingJson),
            Meeting.serializer(),
        )
        assertThat(meetings.map { it.id }).containsExactly("m1", "m2").inOrder()

        val actions = RustRepository.decodeAll(
            listOf("{broken", validActionRowJson, """{"meetingId":123}"""),
            ActionRow.serializer(),
        )
        assertThat(actions.map { it.action.id }).containsExactly("a1")
    }

    @Test
    fun `newestMeetingsPage keeps valid rows and preserves hasMore when one row is malformed`() {
        val page = RustRepository.newestMeetingsPage(
            listOf(validMeetingJson, "{corrupt", secondMeetingJson),
            limit = 2,
        )
        assertThat(page.meetings.map { it.id }).containsExactly("m1")
        assertThat(page.hasMore).isTrue()

        val lastPage = RustRepository.newestMeetingsPage(
            listOf(validMeetingJson, "{corrupt"),
            limit = 2,
        )
        assertThat(lastPage.meetings.map { it.id }).containsExactly("m1")
        assertThat(lastPage.hasMore).isFalse()
    }

    @Test
    fun `decodeOrNull returns null for corrupt single records`() {
        assertThat(RustRepository.decodeOrNull("{bad", Meeting.serializer())).isNull()
        assertThat(RustRepository.decodeOrNull("{}", Person.serializer())).isNull()
        assertThat(RustRepository.decodeOrNull("[]", Project.serializer())).isNull()
        assertThat(RustRepository.decodeOrNull(validMeetingJson, Meeting.serializer())?.title).isEqualTo("Design review")
    }

    @Test
    fun `drainQueuedQuestions propagates revocation instead of swallowing it`() = runBlocking {
        val requests = listOf(
            AskRequest(requestId = "q1", conversationId = "c1", question = "First?"),
            AskRequest(requestId = "q2", conversationId = "c1", question = "Second?"),
        )
        val inFlight = mutableSetOf<String>()
        val asked = mutableListOf<String>()
        var revokedSeen: SyncException? = null

        val revoked = RustRepository.drainQueuedQuestions(
            queued = requests,
            answeredIds = emptySet(),
            inFlightIds = inFlight,
            askOne = { req ->
                asked += req.requestId
                throw SyncException.Revoked("Removed by Mac")
            },
            onAnswered = { _, _ -> error("should not answer after revocation") },
            onRevokedException = { revokedSeen = it },
        )

        assertThat(revoked).isTrue()
        assertThat(revokedSeen).isInstanceOf(SyncException.Revoked::class.java)
        assertThat(asked).containsExactly("q1")
        assertThat(inFlight).isEmpty()
    }

    @Test
    fun `drainQueuedQuestions stops on unreachable without revoking and rethrows cancellation`() {
        runBlocking {
            val request = AskRequest(requestId = "q1", conversationId = "c1", question = "Offline?")
            var revokedCalled = false
            val revoked = RustRepository.drainQueuedQuestions(
                queued = listOf(request),
                answeredIds = emptySet(),
                inFlightIds = mutableSetOf(),
                askOne = { throw SyncException.Unreachable("Offline") },
                onAnswered = { _, _ -> },
                onRevokedException = { revokedCalled = true },
            )
            assertThat(revoked).isFalse()
            assertThat(revokedCalled).isFalse()
        }

        assertThrows(CancellationException::class.java) {
            runBlocking {
                val request = AskRequest(requestId = "q1", conversationId = "c1", question = "Cancel?")
                RustRepository.drainQueuedQuestions(
                    queued = listOf(request),
                    answeredIds = emptySet(),
                    inFlightIds = mutableSetOf(),
                    askOne = { throw CancellationException("cancelled") },
                    onAnswered = { _, _ -> },
                    onRevokedException = {},
                )
            }
        }
    }

    private suspend fun seedWaitingRecording(
        store: UnpairedRecordingsStore,
        title: String,
    ): DeviceRecording {
        val draft = store.beginRecording(title)
        File(draft.filePath).writeBytes(byteArrayOf(0xFF.toByte(), 0xF1.toByte(), 0x50, 0x80.toByte()))
        assertThat(store.finishRecording(draft.id, 15.0)).isTrue()
        return store.waitingForMigration().first { it.id == draft.id }
    }

    @Test
    fun `migrateLocalRecordings stops between items on same-dispatcher cancellation and discards committed item`(): Unit = runBlocking {
        val dir = Files.createTempDirectory("lokalbot-migrate-cancel-same").toFile()
        val executor = Executors.newSingleThreadExecutor()
        val dispatcher = executor.asCoroutineDispatcher()
        try {
            var tick = Instant.parse("2026-12-30T10:00:00Z")
            val store = UnpairedRecordingsStore(dir, now = { tick }, io = dispatcher)
            val first = seedWaitingRecording(store, "First")
            tick = tick.plusSeconds(60)
            val second = seedWaitingRecording(store, "Second")
            tick = tick.plusSeconds(60)
            val third = seedWaitingRecording(store, "Third")

            val imported = mutableListOf<String>()
            val job = launch(dispatcher) {
                RustRepository.migrateLocalRecordings(store) { item, _, onCommitted ->
                    imported += item.id
                    if (item.id == first.id) {
                        currentCoroutineContext().cancel()
                    }
                    onCommitted()
                    true
                }
            }
            job.join()

            assertThat(job.isCancelled).isTrue()
            assertThat(imported).containsExactly(first.id)
            assertThat(store.waitingForMigration().map { it.id }).containsExactly(second.id, third.id).inOrder()

            val remaining = RustRepository.migrateLocalRecordings(store) { item, _, onCommitted ->
                imported += item.id
                onCommitted()
                true
            }
            assertThat(remaining).isEqualTo(2)
            assertThat(imported).containsExactly(first.id, second.id, third.id).inOrder()
            assertThat(store.waitingForMigration()).isEmpty()
        } finally {
            executor.shutdownNow()
            dir.deleteRecursively()
        }
    }

    @Test
    fun `migrateLocalRecordings discards committed item when cross-dispatcher cancellation throws after commit`(): Unit = runBlocking {
        val dir = Files.createTempDirectory("lokalbot-migrate-cancel-cross").toFile()
        val executor = Executors.newSingleThreadExecutor()
        val ioDispatcher = executor.asCoroutineDispatcher()
        val started = CountDownLatch(1)
        val allowCommit = CountDownLatch(1)
        try {
            var tick = Instant.parse("2026-12-30T10:00:00Z")
            val store = UnpairedRecordingsStore(dir, now = { tick }, io = ioDispatcher)
            val first = seedWaitingRecording(store, "First")
            tick = tick.plusSeconds(60)
            val second = seedWaitingRecording(store, "Second")

            val imported = mutableListOf<String>()
            val job = launch(Dispatchers.Default) {
                RustRepository.migrateLocalRecordings(store) { item, _, onCommitted ->
                    withContext(ioDispatcher) {
                        imported += item.id
                        started.countDown()
                        allowCommit.await(5, TimeUnit.SECONDS)
                        onCommitted()
                        true
                    }
                }
            }

            assertThat(started.await(5, TimeUnit.SECONDS)).isTrue()
            job.cancel()
            allowCommit.countDown()
            withTimeout(5_000) { job.cancelAndJoin() }

            assertThat(job.isCancelled).isTrue()
            assertThat(imported).containsExactly(first.id)
            assertThat(store.waitingForMigration().map { it.id }).containsExactly(second.id)
        } finally {
            allowCommit.countDown()
            executor.shutdownNow()
            dir.deleteRecursively()
        }
    }

    @Test
    fun `migrateLocalRecordings preserves item in store when cancelled before commit`() {
        val dir = Files.createTempDirectory("lokalbot-migrate-cancel-pre").toFile()
        try {
            var tick = Instant.parse("2026-12-30T10:00:00Z")
            val store = UnpairedRecordingsStore(dir, now = { tick })
            val first = runBlocking { seedWaitingRecording(store, "First") }
            tick = tick.plusSeconds(60)
            val second = runBlocking { seedWaitingRecording(store, "Second") }
            val attempted = mutableListOf<String>()

            assertThrows(CancellationException::class.java) {
                runBlocking {
                    RustRepository.migrateLocalRecordings(store) { item, _, _ ->
                        attempted += item.id
                        throw CancellationException("stopped before copy")
                    }
                }
            }

            assertThat(attempted).containsExactly(first.id)
            assertThat(store.waitingForMigration().map { it.id }).containsExactly(first.id, second.id).inOrder()
        } finally {
            dir.deleteRecursively()
        }
    }
}
