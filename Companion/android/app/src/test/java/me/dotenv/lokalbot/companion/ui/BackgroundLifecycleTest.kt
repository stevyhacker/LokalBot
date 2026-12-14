package me.dotenv.lokalbot.companion.ui

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.ListenableWorker
import com.google.common.truth.Truth.assertThat
import java.io.File
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import me.dotenv.lokalbot.companion.PairedTestLibrary
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.data.AskEvent
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.data.MeetingsPage
import me.dotenv.lokalbot.companion.data.UnpairedRecordingsStore
import me.dotenv.lokalbot.companion.data.UploadOutcome
import me.dotenv.lokalbot.companion.data.model.AskRequest
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.sync.SyncWorker
import me.dotenv.lokalbot.companion.sync.UploadWorker
import me.dotenv.lokalbot.companion.ui.ask.AskViewModel
import me.dotenv.lokalbot.companion.ui.ask.TurnPhase
import me.dotenv.lokalbot.companion.ui.common.LibraryViewModel
import me.dotenv.lokalbot.companion.ui.common.blockingCancellable
import me.dotenv.lokalbot.companion.ui.common.runCatchingNonCancellation
import me.dotenv.lokalbot.companion.ui.meetings.MeetingDetailViewModel
import me.dotenv.lokalbot.companion.ui.meetings.MeetingsViewModel
import me.dotenv.lokalbot.companion.ui.timeline.TimelineViewModel
import org.junit.After
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class BackgroundLifecycleTest {
    private class TrackingViewModel : ViewModel() {
        var cleared = false

        override fun onCleared() {
            cleared = true
        }
    }

    private fun trackedIn(store: androidx.lifecycle.ViewModelStore, key: String): TrackingViewModel =
        ViewModelProvider(
            store,
            object : ViewModelProvider.Factory {
                @Suppress("UNCHECKED_CAST")
                override fun <T : ViewModel> create(modelClass: Class<T>): T = TrackingViewModel() as T
            },
        )[key, TrackingViewModel::class.java]

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun `detail entry scopes clear previous entry view models on switch and clear`() {
        val scopes = DetailEntryScopes()
        val firstStore = scopes.storeFor("meeting-1")
        val firstVm = trackedIn(firstStore, "meeting-1")
        assertThat(scopes.storeFor("meeting-1")).isSameInstanceAs(firstStore)
        assertThat(firstVm.cleared).isFalse()

        val secondStore = scopes.storeFor("meeting-2")
        assertThat(secondStore).isNotSameInstanceAs(firstStore)
        assertThat(firstVm.cleared).isTrue()

        val secondVm = trackedIn(secondStore, "meeting-2")
        scopes.clear()
        assertThat(secondVm.cleared).isTrue()
    }

    @Test
    fun `library scopes clear active store when library becomes null`() {
        val scopes = LibraryScopes()
        val library = PairedTestLibrary()
        val store = scopes.storeFor(library)
        val vm = trackedIn(store, "library-vm")

        scopes.clear()
        assertThat(vm.cleared).isTrue()
        assertThat(scopes.storeFor(library)).isNotSameInstanceAs(store)
    }

    @Test
    fun `library and meetings flows stay idle without subscribers and stop after timeout`() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        val revision = MutableStateFlow(0L)
        val meetingLoads = AtomicInteger(0)
        val listLoads = AtomicInteger(0)
        val base = TestLibrary.repository()
        val tracked = object : CompanionRepository by base {
            override val revision: StateFlow<Long> = revision

            override suspend fun meeting(id: String): Meeting? {
                meetingLoads.incrementAndGet()
                return base.meeting(id)
            }

            override suspend fun newestMeetings(limit: Int): MeetingsPage {
                listLoads.incrementAndGet()
                return base.newestMeetings(limit)
            }
        }

        val detail = MeetingDetailViewModel(tracked, TestLibrary.DESIGN_REVIEW)
        val list = MeetingsViewModel(tracked)
        runCurrent()
        assertThat(meetingLoads.get()).isEqualTo(0)
        assertThat(listLoads.get()).isEqualTo(0)

        val detailJob = launch(dispatcher) { detail.state.collect {} }
        val listJob = launch(dispatcher) { list.state.collect {} }
        runCurrent()
        assertThat(meetingLoads.get()).isEqualTo(1)
        assertThat(listLoads.get()).isEqualTo(1)

        detailJob.cancel()
        listJob.cancel()
        advanceTimeBy(LibraryViewModel.STOP_TIMEOUT_MILLIS + 1)
        runCurrent()

        revision.value = 1L
        runCurrent()
        assertThat(meetingLoads.get()).isEqualTo(1)
        assertThat(listLoads.get()).isEqualTo(1)
    }

    @Test
    fun `timeline bounds days limit instead of requesting Int MAX_VALUE`() = runTest {
        val base = TestLibrary.repository()
        var requestedLimit = 0
        val bounded = object : CompanionRepository by base {
            override suspend fun days(limit: Int): List<String> {
                requestedLimit = limit
                return base.days(limit)
            }
        }
        val viewModel = TimelineViewModel(bounded)
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { viewModel.state.collect {} }
        assertThat(requestedLimit).isEqualTo(TimelineViewModel.MAX_DAYS)
        assertThat(requestedLimit).isLessThan(Int.MAX_VALUE)
    }

    @Test
    fun `upload and sync workers use non-cancelling policies and honor stop`() = runTest {
        assertThat(UploadWorker.WORK_POLICY).isEqualTo(ExistingWorkPolicy.APPEND_OR_REPLACE)
        assertThat(SyncWorker.PERIODIC_POLICY).isEqualTo(ExistingPeriodicWorkPolicy.KEEP)

        var syncRan = false
        val stoppedSync = SyncWorker.runSyncWork(
            isStopped = { true },
            isNetworkAllowed = { true },
            sync = { syncRan = true },
        )
        assertThat(stoppedSync).isEqualTo(ListenableWorker.Result.success())
        assertThat(syncRan).isFalse()

        var uploadRan = false
        val stoppedUpload = UploadWorker.runUploadWork(
            isStopped = { true },
            isNetworkAllowed = { true },
            upload = {
                uploadRan = true
                UploadOutcome.Finished(0, 0, 0)
            },
        )
        assertThat(stoppedUpload).isEqualTo(ListenableWorker.Result.retry())
        assertThat(uploadRan).isFalse()

        var stopped = false
        val stoppedMidUpload = UploadWorker.runUploadWork(
            isStopped = { stopped },
            isNetworkAllowed = { true },
            upload = {
                stopped = true
                UploadOutcome.Finished(1, 0, 0)
            },
        )
        assertThat(stoppedMidUpload).isEqualTo(ListenableWorker.Result.retry())

        var cancelled = false
        val job = launch(UnconfinedTestDispatcher(testScheduler)) {
            try {
                SyncWorker.runSyncWork(
                    isStopped = { false },
                    isNetworkAllowed = { true },
                    sync = { awaitCancellation() },
                )
            } catch (e: CancellationException) {
                cancelled = true
                throw e
            }
        }
        job.cancel()
        assertThat(cancelled).isTrue()
    }

    @Test
    fun `ask stop cancels the active ask flow and marks the turn failed`() = runTest {
        var flowCancelled = false
        val base = TestLibrary.repository()
        val slow = object : CompanionRepository by base {
            override fun ask(request: AskRequest): Flow<AskEvent> = callbackFlow {
                trySend(AskEvent.Delta("Working..."))
                awaitClose { flowCancelled = true }
            }
        }

        val viewModel = AskViewModel(slow)
        viewModel.ask("What happened?")
        assertThat(viewModel.state.value.busy).isTrue()
        assertThat(flowCancelled).isFalse()

        viewModel.stop()
        assertThat(flowCancelled).isTrue()
        assertThat(viewModel.state.value.busy).isFalse()
        assertThat(viewModel.state.value.turns.single().phase).isEqualTo(TurnPhase.Failed)
    }

    @Test
    fun `runCatchingNonCancellation rethrows cancellation and catches ordinary errors`() {
        val caught = runCatchingNonCancellation { throw IllegalStateException("boom") }
        assertThat(caught.isFailure).isTrue()

        var rethrown = false
        try {
            runCatchingNonCancellation { throw CancellationException("stop") }
        } catch (_: CancellationException) {
            rethrown = true
        }
        assertThat(rethrown).isTrue()
    }

    @Test
    fun `a blocking call is told to stop when its coroutine is cancelled`() = runBlocking {
        val executor = Executors.newSingleThreadExecutor()
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val stops = AtomicInteger(0)
        try {
            val dispatcher = executor.asCoroutineDispatcher()
            assertThat(blockingCancellable(dispatcher, onCancel = { stops.incrementAndGet() }) { 42 }).isEqualTo(42)
            assertThat(stops.get()).isEqualTo(0)

            val job = launch(Dispatchers.Default) {
                blockingCancellable(
                    dispatcher,
                    onCancel = {
                        stops.incrementAndGet()
                        release.countDown()
                    },
                ) {
                    started.countDown()
                    release.await()
                }
            }
            assertThat(started.await(5, TimeUnit.SECONDS)).isTrue()
            withTimeout(5_000) { job.cancelAndJoin() }
            assertThat(job.isCancelled).isTrue()
            assertThat(stops.get()).isEqualTo(1)
        } finally {
            release.countDown()
            executor.shutdownNow()
        }
    }

    @Test
    fun `unpaired recordings store avoids disk IO in init and dispatches work off caller thread`() = runBlocking {
        val dir = Files.createTempDirectory("lokalbot-unpaired-io").toFile()
        val ioThreadName = AtomicReference<String?>(null)
        val executor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "unpaired-io-worker")
        }
        try {
            val seed = UnpairedRecordingsStore(dir, now = { TestLibrary.now })
            val first = seed.beginRecording("Saved earlier")
            File(first.filePath).writeBytes(byteArrayOf(1, 2, 3))
            assertThat(seed.finishRecording(first.id, 10.0)).isTrue()

            val dispatcher = executor.asCoroutineDispatcher()
            val reopened = UnpairedRecordingsStore(
                dir,
                now = {
                    ioThreadName.set(Thread.currentThread().name)
                    TestLibrary.now
                },
                io = dispatcher,
            )
            assertThat(reopened.recordings.value).isEmpty()

            assertThat(reopened.recoverRecordings()).isEqualTo(0)
            assertThat(reopened.recordings.value).hasSize(1)

            reopened.beginRecording("Second")
            assertThat(ioThreadName.get()).startsWith("unpaired-io-worker")
        } finally {
            executor.shutdownNow()
            dir.deleteRecursively()
        }
    }
}
