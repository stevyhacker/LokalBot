package me.dotenv.lokalbot.companion.ui.components

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Looper
import android.os.Parcel
import androidx.activity.ComponentActivity
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.work.Configuration
import androidx.work.WorkManager
import com.google.common.truth.Truth.assertThat
import java.io.ByteArrayOutputStream
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.ShareFiles
import me.dotenv.lokalbot.sync.MeetingShareContent
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowToast

@RunWith(AndroidJUnit4::class)
class DocumentExportTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()

    @Before
    fun startCleanupScheduler() {
        if (!WorkManager.isInitialized()) WorkManager.initialize(context, Configuration.Builder().build())
    }

    private fun exportAcrossRecreation(output: MeetingShareContent, cancel: Boolean = false, evict: Boolean = false) {
        val first = Robolectric.buildActivity(ComponentActivity::class.java).create()
        val export = DocumentExport.register(first.get())
        first.start().resume()
        runBlocking { export(output) }
        val request = shadowOf(first.get()).nextStartedActivityForResult
        assertThat(request.intent.action).isEqualTo(Intent.ACTION_CREATE_DOCUMENT)
        assertThat(request.intent.type).isEqualTo(output.mimeType)
        assertThat(request.intent.getStringExtra(Intent.EXTRA_TITLE)).isEqualTo(output.filename)
        val snapshot = ShareFiles.Exports.active(context).single().file
        assertThat(snapshot.readText()).isEqualTo(output.text)
        val state = Bundle()
        first.pause().stop().saveInstanceState(state).destroy()
        val parcel = Parcel.obtain()
        val restored = try {
            parcel.writeBundle(state)
            assertThat(parcel.dataSize()).isLessThan(64 * 1024)
            parcel.setDataPosition(0)
            checkNotNull(parcel.readBundle(javaClass.classLoader))
        } finally {
            parcel.recycle()
        }
        if (evict) ShareFiles.Exports.clear(context)
        val second = Robolectric.buildActivity(ComponentActivity::class.java).create(restored)
        DocumentExport.register(second.get())
        second.start().resume()
        val destination = Uri.parse("content://documents/export")
        val bytes = ByteArrayOutputStream()
        shadowOf(context.contentResolver).registerOutputStreamSupplier(destination) { bytes }
        val status = if (cancel) Activity.RESULT_CANCELED else Activity.RESULT_OK
        assertThat(second.get().activityResultRegistry.dispatchResult(request.requestCode, status, Intent().setData(destination))).isTrue()
        runBlocking {
            withTimeout(5_000) {
                while (snapshot.exists() || (!cancel && ShadowToast.getTextOfLatestToast() == null)) {
                    shadowOf(Looper.getMainLooper()).idle()
                    delay(5)
                }
            }
        }
        assertThat(bytes.toString(Charsets.UTF_8.name())).isEqualTo(if (cancel || evict) "" else output.text)
        if (!cancel) {
            val notice = if (evict) R.string.share_failed else R.string.share_saved
            assertThat(ShadowToast.getTextOfLatestToast()).isEqualTo(context.getString(notice))
        }
        second.pause().stop().destroy()
    }

    @Test
    fun aLargeMeetingUsesOnlyTheReviewedBytesAfterRestoringThePicker() {
        exportAcrossRecreation(MeetingShareContent("<p>Reviewed text</p>".repeat(100_000), "Preview", "meeting.html"))
    }

    @Test
    fun aDayDigestIsSavedWhenItsDialogIsGone() {
        exportAcrossRecreation(MeetingShareContent("# Digest\nMøting", null, "2026-03-01.md"))
    }

    @Test
    fun cancellingDiscardsThePrivateCopyWithoutWriting() {
        exportAcrossRecreation(MeetingShareContent("Digest", null, "2026-03-01.md"), cancel = true)
    }

    @Test
    fun losingTheSnapshotReportsFailureAndDoesNotOpenTheDestination() {
        exportAcrossRecreation(MeetingShareContent("Digest", null, "2026-03-01.md"), evict = true)
    }
}
