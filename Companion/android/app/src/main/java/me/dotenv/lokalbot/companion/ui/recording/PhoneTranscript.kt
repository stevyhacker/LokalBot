package me.dotenv.lokalbot.companion.ui.recording

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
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
import me.dotenv.lokalbot.sync.PhonePackSource
import me.dotenv.lokalbot.sync.PhonePackStatus
import me.dotenv.lokalbot.sync.PhoneSpeechLanguage
import me.dotenv.lokalbot.sync.defaultPhoneLanguage
import me.dotenv.lokalbot.sync.installPhonePack
import me.dotenv.lokalbot.sync.phonePackStatus
import me.dotenv.lokalbot.sync.phoneTranscript
import me.dotenv.lokalbot.sync.removePhonePack
import me.dotenv.lokalbot.sync.transcribeOnDevice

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

private data class SpeechState(val pack: PhonePackStatus? = null, val text: String = "")

@Composable
private fun PhoneTranscript(recording: DeviceRecording?, onDismiss: () -> Unit) {
    val context = LocalContext.current.applicationContext
    var task by remember { mutableStateOf<SpeechTask?>(SpeechTask.Load) }
    var state by remember { mutableStateOf(SpeechState()) }
    var error by remember { mutableStateOf<Int?>(null) }
    val preferences = remember { context.getSharedPreferences("speech", Context.MODE_PRIVATE) }
    var language by remember {
        val locale = context.resources.configuration.locales[0].toLanguageTag()
        mutableStateOf(preferences.getString("language", null) ?: defaultPhoneLanguage(locale))
    }
    var removing by remember { mutableStateOf(false) }
    var token by remember { mutableStateOf<CancelToken?>(null) }

    DisposableEffect(Unit) { onDispose { token?.cancel() } }
    LaunchedEffect(task) {
        val work = task ?: return@LaunchedEffect
        val cancel = CancelToken()
        token = cancel
        error = null
        val path = File(context.noBackupFilesDir, "recordings/TinyASR").absolutePath
        try {
            val result = withContext(Dispatchers.IO) {
                val text = when (work) {
                    SpeechTask.Download -> {
                        downloadPack(context, path, language, requireNotNull(state.pack).sources, cancel)
                        state.text
                    }
                    SpeechTask.Remove -> {
                        removePhonePack(path, language)
                        state.text
                    }
                    SpeechTask.Transcribe -> transcribeOnDevice(
                        path, requireNotNull(recording).filePath, language, cancel,
                    )
                    SpeechTask.Load -> recording?.filePath?.let { phoneTranscript(it) }.orEmpty()
                }
                SpeechState(phonePackStatus(path, language), text)
            }
            if (work == SpeechTask.Transcribe && result.text.isBlank()) {
                error = R.string.asr_silence
            } else {
                state = result
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            val current = withContext(Dispatchers.IO) { runCatching { phonePackStatus(path, language) }.getOrNull() }
            state = state.copy(pack = current)
            error = R.string.asr_failure
        } finally {
            token = null
            cancel.close()
            task = null
        }
    }

    val pack = state.pack
    if (removing && pack != null) {
        AlertDialog(
            onDismissRequest = { removing = false },
            title = { Text(stringResource(R.string.asr_remove)) },
            text = { Text(pack.contents.joinToString(" · ")) },
            confirmButton = {
                TextButton(onClick = {
                    removing = false
                    task = SpeechTask.Remove
                }) {
                    Text(stringResource(R.string.asr_remove), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { removing = false }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }

    Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.asr_title), style = MaterialTheme.typography.titleLarge)
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            recording?.let { Text(it.title.ifBlank { stringResource(R.string.recording_default_title) }, style = LokalBotType.body) }
            Text(stringResource(R.string.asr_privacy), style = LokalBotType.secondary, color = LokalBotTheme.supportingText)
            if (pack != null) {
                LanguageMenu(pack.languages, language, task == null) { code ->
                    preferences.edit().putString("language", code).apply()
                    language = code
                    task = SpeechTask.Load
                }
                if (pack.contents.size > 1) {
                    Text(pack.contents.joinToString(" · "), style = LokalBotType.caption, color = LokalBotTheme.supportingText)
                }
            }
            when (task) {
                SpeechTask.Load, SpeechTask.Remove -> LinearProgressIndicator()
                SpeechTask.Download, SpeechTask.Transcribe -> {
                    Text(stringResource(if (task == SpeechTask.Download) R.string.asr_downloading else R.string.asr_transcribing))
                    LinearProgressIndicator()
                }
                null -> when {
                    pack == null -> Unit
                    pack.sources.isNotEmpty() -> Button(onClick = { task = SpeechTask.Download }) {
                        Text(stringResource(R.string.asr_download, pack.downloadMib.toInt()))
                    }
                    recording != null -> Button(onClick = { task = SpeechTask.Transcribe }) {
                        Text(stringResource(R.string.asr_start))
                    }
                    else -> Text(stringResource(R.string.asr_downloaded))
                }
            }
            error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
            if (state.text.isNotEmpty()) TranscriptText(state.text)
            if (task == null && pack?.removable == true) {
                TextButton(onClick = { removing = true }) {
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
private fun LanguageMenu(
    languages: List<PhoneSpeechLanguage>,
    selection: String,
    enabled: Boolean,
    onSelect: (String) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Column {
        Text(stringResource(R.string.asr_language), style = LokalBotType.caption)
        TextButton(enabled = enabled, onClick = { open = true }) {
            Text((languages.firstOrNull { it.code == selection }?.name ?: selection) + " ▾")
        }
    }
    if (!open) return
    var query by remember { mutableStateOf("") }
    val matches = remember(languages, query) {
        val search = query.trim()
        languages.filter {
            it.name.contains(search, ignoreCase = true) || it.english.contains(search, ignoreCase = true) ||
                it.code.contains(search, ignoreCase = true)
        }
    }
    AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(stringResource(R.string.asr_language)) },
        text = {
            Column {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    label = { Text(stringResource(R.string.asr_find_language)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (matches.isEmpty()) Text(stringResource(R.string.asr_empty))
                LazyColumn(Modifier.heightIn(max = 360.dp)) {
                    items(matches, key = { it.code }) { option ->
                        Row(
                            modifier = Modifier.fillMaxWidth().selectable(
                                selected = option.code == selection,
                                role = Role.RadioButton,
                                onClick = {
                                    open = false
                                    onSelect(option.code)
                                },
                            ).padding(vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            RadioButton(selected = option.code == selection, onClick = null)
                            Column(Modifier.weight(1f)) {
                                Text(option.name, style = LokalBotType.body)
                                if (option.name != option.english) {
                                    Text(option.english, style = LokalBotType.caption)
                                }
                            }
                            if (option.downloaded) {
                                Text(
                                    stringResource(R.string.asr_downloaded),
                                    style = LokalBotType.caption,
                                    color = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.weight(0.9f, fill = false),
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { open = false }) { Text(stringResource(R.string.cancel)) }
        },
    )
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

private fun downloadPack(
    context: Context,
    directory: String,
    language: String,
    sources: List<PhonePackSource>,
    cancel: CancelToken,
) {
    val files = mutableListOf<File>()
    try {
        for (source in sources) {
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
        installPhonePack(directory, language, files.map { it.absolutePath }, cancel)
    } finally {
        files.forEach { it.delete() }
    }
}
