package me.dotenv.lokalbot.companion.ui.meetings

import android.content.Context
import android.content.Intent
import android.os.Looper
import android.provider.OpenableColumns
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.work.Configuration
import androidx.work.WorkManager
import com.google.common.truth.Truth.assertThat
import java.io.FileNotFoundException
import java.time.Duration
import kotlinx.coroutines.runBlocking
import me.dotenv.lokalbot.companion.CompanionApp
import me.dotenv.lokalbot.companion.data.ShareFiles
import me.dotenv.lokalbot.companion.data.model.ActionStatus
import me.dotenv.lokalbot.companion.data.model.Citation
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.data.model.MeetingAction
import me.dotenv.lokalbot.companion.data.model.Transcript
import me.dotenv.lokalbot.companion.data.model.TranscriptSegment
import me.dotenv.lokalbot.companion.ui.components.InlineShareLimit
import me.dotenv.lokalbot.companion.ui.components.ShareContentProvider
import me.dotenv.lokalbot.companion.ui.components.sendIntent
import me.dotenv.lokalbot.sync.MeetingShareContent
import me.dotenv.lokalbot.sync.ShareFormat
import me.dotenv.lokalbot.sync.ShareStatus
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf

@RunWith(AndroidJUnit4::class)
class MeetingShareTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val meeting = Meeting(
        id = "design",
        title = "Design review",
        startedAt = "2026-03-01T10:00:00Z",
        day = "2026-03-01",
        summaryMarkdown = "## Recap\nAgreed",
        notesMarkdown = "Private notes",
        hasTranscript = true,
        actions = listOf(
            MeetingAction("key", "Send the plan", owner = "Maya", dueDate = "2026-03-03",
                citations = listOf(Citation(excerpt = "private quote")), status = ActionStatus.Done, pending = true),
        ),
    )
    private val transcript = Transcript(meeting.id, listOf(TranscriptSegment(13.0, text = "Private turn", speaker = "Sam")))

    @Before
    fun startCleanupScheduler() {
        if (!WorkManager.isInitialized()) WorkManager.initialize(context, Configuration.Builder().build())
    }

    @Test
    fun availableFormatsNeedActualContentAndAMatchingSharedTranscript() {
        val formats = meeting.shareFormats(transcript)
        assertThat(formats).containsExactly(ShareFormat.RECAP, ShareFormat.SUMMARY, ShareFormat.NOTES,
            ShareFormat.TRANSCRIPT, ShareFormat.MARKDOWN, ShareFormat.HTML).inOrder()
        assertThat(meeting.shareFormats(null)).doesNotContain(ShareFormat.TRANSCRIPT)
        assertThat(meeting.shareFormats(transcript.copy(meetingId = "other"))).doesNotContain(ShareFormat.TRANSCRIPT)
        val empty = meeting.copy(hasTranscript = false, actions = emptyList(), notesMarkdown = null, summaryMarkdown = " \n")
        assertThat(empty.shareFormats(transcript)).isEmpty()
        assertThat(empty.copy(actions = listOf(meeting.actions.single().copy(status = ActionStatus.Open))).shareFormats(null))
            .contains(ShareFormat.ACTIONS)
    }

    @Test
    fun notesAndTranscriptNeedExplicitSelectionAndNeverCarryAcrossFormats() {
        val document = ShareSelection(ShareFormat.HTML)
        val input = document.input(meeting, transcript, meeting.day, "42 min")
        assertThat(input.notes).isNull()
        assertThat(input.transcript).isEmpty()
        assertThat(input.actions.single().status).isEqualTo(ShareStatus.DONE)
        assertThat(input.actions.single().due).isEqualTo("2026-03-03")
        val full = document.copy(notes = true, transcript = true)
        val all = full.input(meeting, transcript, meeting.day, "42 min")
        assertThat(all.notes).isEqualTo(meeting.notesMarkdown)
        assertThat(all.transcript.single().text).isEqualTo("Private turn")
        assertThat(full.input(meeting.copy(hasTranscript = false), transcript, meeting.day, "42 min").transcript).isEmpty()
        assertThat(full.input(meeting, transcript.copy(meetingId = "other"), meeting.day, "42 min").transcript).isEmpty()
        val recap = full.copy(format = ShareFormat.RECAP).input(meeting, transcript, meeting.day, "42 min")
        assertThat(recap.notes).isNull()
        assertThat(recap.transcript).isEmpty()
    }

    @Test
    fun shortTextUsesTheChooserPayloadAndLongTextUsesAReadOnlyAttachment() {
        val text = MeetingShareContent("Plain text", null, null)
        val send = text.sendIntent(context)
        assertThat(send.type).isEqualTo("text/plain")
        assertThat(send.getStringExtra(Intent.EXTRA_TEXT)).isEqualTo(text.text)
        assertThat(send.hasExtra(Intent.EXTRA_STREAM)).isFalse()
        val long = text.copy(text = "A".repeat(InlineShareLimit + 1)).sendIntent(context)
        assertThat(long.hasExtra(Intent.EXTRA_TEXT)).isFalse()
        assertThat(long.clipData!!.getItemAt(0).uri.lastPathSegment).isEqualTo("meeting.txt")
        assertThat(long.flags).isEqualTo(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }

    @Test
    fun fileShareHasANarrowExpiringUriAndNeverCarriesPreviewText() {
        val output = MeetingShareContent("<h1>Møting</h1>", "preview", "meeting.html")
        val send = output.sendIntent(context)
        assertThat(send.action).isEqualTo(Intent.ACTION_SEND)
        assertThat(send.type).isEqualTo("text/html")
        assertThat(send.hasExtra(Intent.EXTRA_TEXT)).isFalse()
        assertThat(send.flags).isEqualTo(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        val uri = send.clipData!!.getItemAt(0).uri
        assertThat(uri.scheme).isEqualTo("content")
        val resolver = context.contentResolver
        assertThat(resolver.getType(uri)).isEqualTo("text/html")
        resolver.query(uri, null, null, null, null)!!.use {
            assertThat(it.moveToFirst()).isTrue()
            assertThat(it.getString(it.getColumnIndexOrThrow(OpenableColumns.DISPLAY_NAME))).isEqualTo("meeting.html")
            assertThat(it.getInt(it.getColumnIndexOrThrow(OpenableColumns.SIZE))).isEqualTo(output.text.toByteArray().size)
        }
        val provider = requireNotNull(org.robolectric.shadows.ShadowContentResolver.getProvider(uri))
        assertThrows(FileNotFoundException::class.java) { provider.openFile(uri, "w") }
        val received = resolver.openInputStream(uri)!!.bufferedReader().use { it.readText() }
        assertThat(received).isEqualTo(output.text)
        val staged = ShareFiles.Attachments.active(context).single().file
        assertThat(staged.readText()).isEqualTo(output.text)
        val restarted = Robolectric.setupContentProvider(ShareContentProvider::class.java, uri.authority!!)
        android.os.ParcelFileDescriptor.AutoCloseInputStream(restarted.openFile(uri, "r")).bufferedReader().use {
            assertThat(it.readText()).isEqualTo(output.text)
        }
        assertThat(resolver.getType(uri.buildUpon().appendPath("other").build())).isNull()
        assertThat(restarted.getType(uri.buildUpon().query("other").build())).isNull()
        assertThat(restarted.getType(uri.buildUpon().path("/" + uri.pathSegments.first() + "/other.html").build())).isNull()
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMinutes(16))
        assertThat(resolver.getType(uri)).isNull()
        assertThrows(FileNotFoundException::class.java) { restarted.openFile(uri, "r") }
        assertThat(staged.exists()).isFalse()
    }

    @Test
    fun onlyTheEightNewestSharesAreAvailableAndExportsAreSeparate() {
        val snapshot = ShareFiles.Exports.stage(context, "draft.md", "Never attached")
        val attachments = (1..9).map { index ->
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(1))
            MeetingShareContent("Text $index", null, "meeting.md").sendIntent(context).clipData!!.getItemAt(0).uri
        }
        val resolver = context.contentResolver
        assertThat(resolver.getType(attachments.first())).isNull()
        for (uri in attachments.drop(1)) assertThat(resolver.getType(uri)).isEqualTo("text/markdown")
        val draft = attachments.last().buildUpon().path("/" + snapshot.id + "/draft.md").build()
        assertThat(resolver.getType(draft)).isNull()
        assertThat(snapshot.file.readText()).isEqualTo("Never attached")
        assertThrows(IllegalArgumentException::class.java) { ShareFiles.Attachments.stage(context, "../draft.md", "Oops") }
    }

    @Test
    fun removingTheLibraryClearsBothKindsOfTemporaryCopy() {
        val attachment = ShareFiles.Attachments.stage(context, "meeting.md", "Shared")
        val pending = ShareFiles.Exports.stage(context, "digest.md", "Pending")
        runBlocking { (context as CompanionApp).container.removeLibrary() }
        assertThat(attachment.file.exists()).isFalse()
        assertThat(pending.file.exists()).isFalse()
    }
}
