package me.dotenv.lokalbot.companion.ui.recording

import android.os.SystemClock
import androidx.annotation.Keep
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import com.sun.jna.Callback
import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.recording.SummaryModelFiles
import java.io.File
import java.io.IOException
import java.net.URL
import java.security.MessageDigest
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext

@Keep
private fun interface Cancelled : Callback {
    fun invoke(): Int
}

@Keep
private interface SummaryLibrary : Library {
    fun lb_summary_size(): Long
    fun lb_summary_url(): String
    fun lb_summary_digest(): String
    fun lb_cleanup_run(path: String, transcript: String, cancelled: Cancelled): Pointer?
    fun lb_summary_run(path: String, transcript: String, cancelled: Cancelled): Pointer?
    fun lb_draft_count(draft: Pointer): Int
    fun lb_draft_source(draft: Pointer, index: Int): String
    fun lb_draft_text(draft: Pointer, index: Int): String
    fun lb_draft_free(draft: Pointer)
}

private val library by lazy { Native.load("lb_summary", SummaryLibrary::class.java) }
private data class DraftPassage(val text: String, val source: String)
private class DamagedModel : IOException()

private suspend fun verify(model: File) {
    if (model.length() != library.lb_summary_size()) throw DamagedModel()
    val hash = MessageDigest.getInstance("SHA-256")
    model.inputStream().use { input ->
        val buffer = ByteArray(256 * 1024)
        while (true) {
            currentCoroutineContext().ensureActive()
            val n = input.read(buffer)
            if (n < 0) break
            hash.update(buffer, 0, n)
        }
    }
    val digest = hash.digest().joinToString("") { "%02x".format(it) }
    if (digest != library.lb_summary_digest()) throw DamagedModel()
}

private suspend fun download(files: SummaryModelFiles, progress: (Int) -> Unit) {
    val temp = files.stagingFile()
    try {
        val connection = URL(library.lb_summary_url()).openConnection() as HttpsURLConnection
        try {
            connection.connectTimeout = 15000
            connection.readTimeout = 30000
            connection.useCaches = false
            connection.setRequestProperty("Accept-Encoding", "identity")
            check(connection.responseCode == 200 && connection.url.protocol == "https")
            connection.inputStream.use { input ->
                temp.outputStream().buffered(256 * 1024).use { output ->
                    val buffer = ByteArray(128 * 1024)
                    val size = library.lb_summary_size()
                    var received = 0L
                    var previous = 0
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        val n = input.read(buffer)
                        if (n < 0) break
                        received += n
                        check(received <= size)
                        output.write(buffer, 0, n)
                        val pct = (100 * received / size).toInt()
                        if (pct != previous) progress(pct)
                        previous = pct
                    }
                }
            }
        } finally {
            connection.disconnect()
        }
        verify(temp)
        currentCoroutineContext().ensureActive()
        check(temp.renameTo(files.model))
    } finally {
        temp.delete()
    }
}

private suspend fun generate(model: File, transcript: String, cleanup: Boolean): List<DraftPassage> {
    verify(model)
    val context = currentCoroutineContext()
    val cancel = Cancelled { if (context.isActive) 0 else 1 }
    val result = checkNotNull(
        if (cleanup) library.lb_cleanup_run(model.absolutePath, transcript, cancel)
        else library.lb_summary_run(model.absolutePath, transcript, cancel),
    )
    try {
        return List(library.lb_draft_count(result)) { index ->
            DraftPassage(library.lb_draft_text(result, index).trim(), library.lb_draft_source(result, index))
        }
    } finally {
        library.lb_draft_free(result)
    }
}

private enum class SummaryWork { Download, Generate, Remove }

@Composable
internal fun PhoneSummaryButton(transcript: String, applyCleanup: ((String) -> Unit)? = null) {
    var visible by remember(transcript) { mutableStateOf(false) }
    TextButton(onClick = { visible = true }) {
        val label = when {
            applyCleanup != null -> R.string.model_cleanup
            transcript.isBlank() -> R.string.model_title
            else -> R.string.model_summarize
        }
        Text(stringResource(label))
    }
    if (visible) {
        Dialog(onDismissRequest = { visible = false }) {
            Surface(shape = MaterialTheme.shapes.extraLarge) {
                PhoneSummary(transcript, applyCleanup) { visible = false }
            }
        }
    }
}

@Composable
private fun PhoneSummary(transcript: String, applyCleanup: ((String) -> Unit)?, close: () -> Unit) {
    val context = LocalContext.current
    val files = remember { SummaryModelFiles(context.noBackupFilesDir) }
    val model = files.model
    var installed by remember { mutableStateOf(model.isFile) }
    var work by remember { mutableStateOf<SummaryWork?>(null) }
    var removing by remember { mutableStateOf(false) }
    var progress by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<Int?>(null) }
    var draft by remember { mutableStateOf(emptyList<DraftPassage>()) }
    var elapsed by remember { mutableLongStateOf(0L) }
    LaunchedEffect(work) {
        val action = work ?: return@LaunchedEffect
        error = null
        progress = 0
        val before = SystemClock.elapsedRealtime()
        try {
            val parts = withContext(Dispatchers.IO) {
                when (action) {
                    SummaryWork.Download -> download(files) { progress = it }
                    SummaryWork.Generate -> return@withContext generate(model, transcript, applyCleanup != null)
                    SummaryWork.Remove -> check(model.delete())
                }
                emptyList()
            }
            if (action == SummaryWork.Generate) {
                elapsed = SystemClock.elapsedRealtime() - before
                draft = parts
            }
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: DamagedModel) {
            error = R.string.model_damaged
        } catch (_: Exception) {
            error = R.string.model_failure
        } catch (_: LinkageError) {
            error = R.string.model_unavailable
        } finally {
            installed = model.isFile
            if (isActive) work = null
        }
    }
    Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(if (applyCleanup == null) R.string.model_summary else R.string.model_cleanup), style = MaterialTheme.typography.titleLarge)
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("Qwen3.5 2B · LokalBot v4", style = MaterialTheme.typography.titleMedium)
            when {
                work == SummaryWork.Download -> {
                    Text(stringResource(R.string.asr_downloading) + " $progress%")
                    LinearProgressIndicator(progress = { progress / 100f }, modifier = Modifier.fillMaxWidth())
                }
                work != null -> {
                    Text(stringResource(if (work == SummaryWork.Remove) R.string.model_removing else R.string.model_writing))
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                !installed -> {
                    Text(stringResource(R.string.model_privacy))
                    Button(onClick = { work = SummaryWork.Download }) { Text(stringResource(R.string.model_download)) }
                }
                transcript.isBlank() -> Text(stringResource(R.string.asr_downloaded))
                draft.isEmpty() -> Button(onClick = { work = SummaryWork.Generate }) { Text(stringResource(R.string.model_generate)) }
            }
            error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
            Text(
                stringResource(if (applyCleanup != null) R.string.model_cleanup_hint else R.string.model_summary_hint),
                style = MaterialTheme.typography.bodySmall,
            )
            draft.forEachIndexed { index, part ->
                key(index) {
                    var expanded by remember { mutableStateOf(false) }
                    HorizontalDivider()
                    val suffix = if (draft.size == 1) "" else " · ${index + 1}/${draft.size}"
                    Text(stringResource(R.string.model_draft) + suffix, style = MaterialTheme.typography.titleMedium)
                    SelectionContainer { Text(part.text) }
                    TextButton(onClick = { expanded = !expanded }) {
                        Text(stringResource(if (expanded) R.string.model_hide_source else R.string.model_source))
                    }
                    if (expanded) SelectionContainer { Text(part.source) }
                }
            }
            if (applyCleanup != null && draft.size == 1 && draft.first().text.isNotBlank()) {
                Button(onClick = { applyCleanup(draft.first().text); close() }) { Text(stringResource(R.string.model_apply)) }
            }
            if (draft.isNotEmpty()) {
                val seconds = String.format(LocalConfiguration.current.locales[0], "%.1f", elapsed / 1000.0)
                Text(stringResource(R.string.model_elapsed, seconds), style = MaterialTheme.typography.bodySmall)
            }
            if (work == null && installed) {
                TextButton(onClick = { removing = true }) {
                    Text(stringResource(R.string.model_remove) + " (1.29 GB)", color = MaterialTheme.colorScheme.error)
                }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = close) { Text(stringResource(if (work == null) R.string.done else R.string.cancel)) }
        }
    }
    if (removing) {
        AlertDialog(
            onDismissRequest = { removing = false },
            title = { Text(stringResource(R.string.model_confirm)) },
            confirmButton = {
                TextButton(onClick = { removing = false; work = SummaryWork.Remove }) { Text(stringResource(R.string.model_remove)) }
            },
            dismissButton = { TextButton(onClick = { removing = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}
