package me.dotenv.lokalbot.companion.ui.components

import android.app.Activity
import android.content.Context
import android.net.Uri
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.ShareFiles
import me.dotenv.lokalbot.companion.ui.common.runCatchingNonCancellation
import me.dotenv.lokalbot.sync.MeetingShareContent

internal val LocalDocumentExport = staticCompositionLocalOf<suspend (MeetingShareContent) -> Unit> {
    { error("No document picker registered") }
}

internal class DocumentExport(private val state: SavedStateHandle) : ViewModel() {
    private var preparing = false

    private suspend fun start(context: Context, output: MeetingShareContent, launch: (String) -> Unit) {
        check(!preparing && !state.contains(Pending))
        val filename = checkNotNull(output.attachmentName)
        preparing = true
        try {
            val snapshot = withContext(Dispatchers.IO) {
                ShareFiles.Exports.stage(context, filename, output.text)
            }
            state[Pending] = snapshot.id
            try {
                launch(filename)
            } catch (error: Exception) {
                finish(context, null)
                throw error
            }
        } finally {
            preparing = false
        }
    }

    private fun finish(context: Context, uri: Uri?) {
        val id = state.remove<String>(Pending)
        viewModelScope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatchingNonCancellation {
                    val snapshot = ShareFiles.Exports.find(context, checkNotNull(id))
                    try {
                        if (uri != null) {
                            checkNotNull(snapshot).file.inputStream().use { source ->
                                checkNotNull(context.contentResolver.openOutputStream(uri)).use { source.copyTo(it) }
                            }
                        }
                    } finally {
                        ShareFiles.Exports.remove(context, id)
                    }
                }
            }
            if (uri != null) {
                val message = if (result.isSuccess) R.string.share_saved else R.string.share_failed
                Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
            }
        }
    }

    companion object {
        private const val Pending = "pendingDocumentExport"

        fun register(activity: ComponentActivity): suspend (MeetingShareContent) -> Unit {
            val owner = ViewModelProvider(activity)[DocumentExport::class.java]
            val context = activity.applicationContext
            val picker = activity.activityResultRegistry.register(
                Pending, activity, ActivityResultContracts.StartActivityForResult(),
            ) { result ->
                owner.finish(context, result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK })
            }
            return { output ->
                owner.start(context, output) { name ->
                    picker.launch(ActivityResultContracts.CreateDocument(output.mimeType).createIntent(context, name))
                }
            }
        }
    }
}
