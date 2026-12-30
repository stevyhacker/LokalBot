package me.dotenv.lokalbot.companion.ui.recording

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import java.io.File
import java.net.URL
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.DeviceRecording
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import me.dotenv.lokalbot.companion.ui.theme.LokalBotType
import me.dotenv.lokalbot.sync.CancelToken
import me.dotenv.lokalbot.sync.installPhonePack
import me.dotenv.lokalbot.sync.phonePackReady
import me.dotenv.lokalbot.sync.phonePackSources
import me.dotenv.lokalbot.sync.phoneTranscript
import me.dotenv.lokalbot.sync.removePhonePack
import me.dotenv.lokalbot.sync.transcribeOnDevice

private val languages = linkedMapOf(
    "sr_latn" to "Srpski (latinica)",
    "hr" to "Hrvatski",
    "bs" to "Bosanski",
    "cnr" to "Crnogorski (Bosanski)",
    "sl" to "Slovenščina",
    "mk" to "Македонски",
    "bg" to "Български",
)

private enum class SpeechTask { Load, Download, Remove, Transcribe }

@Composable
internal fun PhoneTranscriptButton(recording: DeviceRecording? = null) {
    var visible by remember(recording?.filePath) { mutableStateOf(false) }
    TextButton(onClick = { visible = true }) {
        Text(stringResource(R.string.asr_title))
    }
    if (visible) {
        Dialog(onDismissRequest = { visible = false }) {
            Surface(shape = MaterialTheme.shapes.extraLarge) {
                PhoneTranscript(recording) { visible = false }
            }
        }
    }
}

private data class SpeechState(val ready: Boolean = false, val files: Boolean = false, val text: String = "")

@Composable
private fun PhoneTranscript(recording: DeviceRecording?, onDismiss: () -> Unit) {
    val context = LocalContext.current.applicationContext
    var task by remember { mutableStateOf<SpeechTask?>(SpeechTask.Load) }
    var state by remember { mutableStateOf(SpeechState()) }
    var error by remember { mutableStateOf<Int?>(null) }
    var language by remember { mutableStateOf("sr_latn") }
    var token by remember { mutableStateOf<CancelToken?>(null) }

    DisposableEffect(Unit) { onDispose { token?.cancel() } }
    LaunchedEffect(task) {
        val work = task ?: return@LaunchedEffect
        val cancel = CancelToken()
        token = cancel
        error = null
        try {
            val result = withContext(Dispatchers.IO) {
                val dir = File(context.noBackupFilesDir, "recordings/TinyASR")
                val path = dir.absolutePath
                val text = when (work) {
                    SpeechTask.Download -> {
                        downloadPack(context, path, cancel)
                        state.text
                    }
                    SpeechTask.Remove -> {
                        removePhonePack(path)
                        state.text
                    }
                    SpeechTask.Transcribe -> transcribeOnDevice(
                        path, requireNotNull(recording).filePath, if (language == "cnr") "bs" else language, cancel,
                    )
                    SpeechTask.Load -> recording?.filePath?.let { phoneTranscript(it) }.orEmpty()
                }
                SpeechState(phonePackReady(path), !dir.list().isNullOrEmpty(), text)
            }
            if (work == SpeechTask.Transcribe && result.text.isBlank()) {
                error = R.string.asr_silence
            } else {
                state = result
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            error = R.string.asr_failure
        } finally {
            token = null
            cancel.close()
            task = null
        }
    }

    Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.asr_title), style = MaterialTheme.typography.titleLarge)
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            recording?.let { Text(it.title.ifBlank { stringResource(R.string.recording_default_title) }, style = LokalBotType.body) }
            Text(stringResource(R.string.asr_privacy), style = LokalBotType.secondary, color = LokalBotTheme.supportingText)
            if (recording != null) {
                LanguageMenu(language, task == null) { language = it }
            } else {
                Text(languages.values.joinToString(" · "))
            }
            when (task) {
                SpeechTask.Load, SpeechTask.Remove -> LinearProgressIndicator()
                SpeechTask.Download, SpeechTask.Transcribe -> {
                    Text(stringResource(if (task == SpeechTask.Download) R.string.asr_downloading else R.string.asr_transcribing))
                    LinearProgressIndicator()
                }
                null -> when {
                    !state.ready -> Button(onClick = { task = SpeechTask.Download }) {
                        Text(stringResource(R.string.asr_download))
                    }
                    recording != null -> Button(onClick = { task = SpeechTask.Transcribe }) {
                        Text(stringResource(R.string.asr_start))
                    }
                    else -> Text("✓ TinyASR")
                }
            }
            error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
            if (state.text.isNotEmpty()) TranscriptText(state.text)
            if (task == null && state.files) {
                TextButton(onClick = { task = SpeechTask.Remove }) {
                    Text(stringResource(R.string.asr_remove), color = MaterialTheme.colorScheme.error)
                }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = onDismiss) { Text(stringResource(if (task == null) R.string.done else R.string.cancel)) }
        }
    }
}

@Composable
private fun LanguageMenu(selection: String, enabled: Boolean, onSelect: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Column {
        Text(stringResource(R.string.asr_language), style = LokalBotType.caption)
        Box {
            TextButton(enabled = enabled, onClick = { open = true }) {
                Text(languages.getValue(selection) + " ▾")
            }
            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                languages.forEach { (key, name) ->
                    DropdownMenuItem(text = { Text(name) }, onClick = {
                        onSelect(key)
                        open = false
                    })
                }
            }
        }
    }
}

@Composable
private fun TranscriptText(text: String) {
    var query by remember(text) { mutableStateOf("") }
    Text(stringResource(R.string.meeting_tab_transcript), style = LokalBotType.body)
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        label = { Text(stringResource(R.string.asr_search)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
    val matches = remember(text, query) {
        text.lineSequence().filter { it.contains(query, ignoreCase = true) }.toList()
    }
    if (matches.isEmpty()) Text(stringResource(R.string.asr_empty))
    SelectionContainer {
        Column { matches.forEach { Text(it) } }
    }
}

private fun downloadPack(context: Context, directory: String, cancel: CancelToken) {
    val files = mutableListOf<File>()
    try {
        for (source in phonePackSources()) {
            val file = File.createTempFile("speech", ".gz", context.cacheDir)
            files.add(file)
            val connection = URL(source.url).openConnection() as HttpsURLConnection
            try {
                connection.connectTimeout = 15000
                connection.readTimeout = 30000
                connection.useCaches = false
                connection.setRequestProperty("Accept-Encoding", "identity")
                check(connection.responseCode == 200 && connection.url.protocol == "https")
                connection.inputStream.use { input ->
                    file.outputStream().use { output ->
                        val buffer = ByteArray(32768)
                        var remaining = source.bytes.toLong()
                        while (remaining > 0) {
                            if (cancel.isCancelled()) throw CancellationException()
                            val count = input.read(buffer)
                            check(count > 0 && count <= remaining)
                            output.write(buffer, 0, count)
                            remaining -= count
                        }
                        check(input.read() == -1)
                    }
                }
            } finally {
                connection.disconnect()
            }
        }
        installPhonePack(directory, files.map { it.absolutePath }, cancel)
    } finally {
        files.forEach { it.delete() }
    }
}
