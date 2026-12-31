package me.dotenv.lokalbot.companion.ui.recording

import android.content.Context
import me.dotenv.lokalbot.companion.BuildConfig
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
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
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
import me.dotenv.lokalbot.sync.PhoneLanguageScan
import me.dotenv.lokalbot.sync.PhonePackSource
import me.dotenv.lokalbot.sync.PhonePackStatus
import me.dotenv.lokalbot.sync.PhoneSpeechLanguage
import me.dotenv.lokalbot.sync.PhoneSpeechSetup
import me.dotenv.lokalbot.sync.defaultPhoneLanguage
import me.dotenv.lokalbot.sync.installPhonePack
import me.dotenv.lokalbot.sync.phoneSpeechSetup
import me.dotenv.lokalbot.sync.phoneTranscript
import me.dotenv.lokalbot.sync.removePhonePack
import me.dotenv.lokalbot.sync.scanPhoneLanguages
import me.dotenv.lokalbot.sync.transcribeOnDevice

private enum class SpeechTask { Load, Scan, Download, DownloadDetector, Remove, RemoveDetector, Transcribe }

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

private data class LanguageChanges(
    val scan: PhoneLanguageScan,
    val names: List<String>,
    val missing: PhonePackStatus?,
)

private data class SpeechState(
    val setup: PhoneSpeechSetup? = null,
    val text: String = "",
    val changes: LanguageChanges? = null,
)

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
    var automatic by remember { mutableStateOf(preferences.getBoolean("automatic", false)) }
    val detecting = automatic && recording != null
    fun setDetection(enabled: Boolean) {
        preferences.edit().putBoolean("automatic", enabled).apply()
        automatic = enabled
    }
    var removing by remember { mutableStateOf<SpeechTask?>(null) }
    var token by remember { mutableStateOf<CancelToken?>(null) }

    val changes = state.changes
    val pack = if (changes == null) state.setup?.pack else changes.missing
    DisposableEffect(changes?.scan) { onDispose { changes?.scan?.close() } }
    DisposableEffect(Unit) { onDispose { token?.cancel() } }
    LaunchedEffect(task) {
        val work = task ?: return@LaunchedEffect
        val cancel = CancelToken()
        token = cancel
        error = null
        val path = File(context.noBackupFilesDir, "recordings/TinyASR").absolutePath
        val detectorTask = work == SpeechTask.DownloadDetector || work == SpeechTask.RemoveDetector
        val target = if (detectorTask) state.setup?.detector else pack
        val code = if (work == SpeechTask.Load || detectorTask) language else target?.code ?: language
        val detectFile = if (detecting && (work == SpeechTask.Load || work == SpeechTask.DownloadDetector)) {
            recording.filePath
        } else {
            null
        }
        try {
            val result = withContext(Dispatchers.IO) {
                val text = when (work) {
                    SpeechTask.Download, SpeechTask.DownloadDetector -> {
                        val model = requireNotNull(target)
                        downloadPack(context, path, model.code, model.sources, cancel)
                        state.text
                    }
                    SpeechTask.Remove, SpeechTask.RemoveDetector -> {
                        removePhonePack(path, requireNotNull(target).code)
                        state.text
                    }
                    SpeechTask.Transcribe -> changes?.scan?.transcribe(cancel) ?: transcribeOnDevice(
                        path, requireNotNull(recording).filePath, requireNotNull(target).code, cancel,
                    )
                    SpeechTask.Load -> recording?.filePath?.let { phoneTranscript(it) }.orEmpty()
                    SpeechTask.Scan -> state.text
                }
                if (work == SpeechTask.Scan || changes != null) {
                    val scan = changes?.scan ?: scanPhoneLanguages(path, requireNotNull(recording).filePath, language, cancel)
                    state.copy(text = text, changes = LanguageChanges(scan, scan.languages(), scan.nextPack(cancel)))
                } else {
                    SpeechState(phoneSpeechSetup(path, code, detectFile, cancel), text)
                }
            }
            if (work == SpeechTask.RemoveDetector) setDetection(false)
            if (work == SpeechTask.Transcribe && result.text.isBlank()) {
                error = R.string.asr_silence
            } else {
                state = result
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            error = R.string.asr_failure
            if (work == SpeechTask.Scan || changes != null) return@LaunchedEffect
            state = withContext(Dispatchers.IO) {
                val current = if (work == SpeechTask.Load) null else runCatching {
                    phoneSpeechSetup(path, code, detectFile, cancel)
                }.getOrNull()
                SpeechState(current, recording?.filePath?.let { phoneTranscript(it) }.orEmpty())
            }
        } finally {
            token = null
            cancel.close()
            task = null
        }
    }

    val setup = state.setup
    removing?.let { action ->
        val label = stringResource(if (action == SpeechTask.RemoveDetector) R.string.asr_remove_detector else R.string.asr_remove)
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(label) },
            text = if (action == SpeechTask.Remove && pack != null) {
                { Text(pack.contents.joinToString(" · ")) }
            } else {
                null
            },
            confirmButton = {
                TextButton(onClick = {
                    removing = null
                    task = action
                }) {
                    Text(label, color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { removing = null }) { Text(stringResource(R.string.cancel)) }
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
            SpeechSwitch(R.string.asr_auto, automatic, task == null) {
                state = state.copy(changes = null)
                setDetection(it)
                task = SpeechTask.Load
            }
            if (setup != null && task != SpeechTask.Load) {
                if (automatic && setup.detector.sources.isNotEmpty()) {
                    if (task == null) {
                        Button(onClick = { task = SpeechTask.DownloadDetector }) {
                            Text(stringResource(R.string.asr_detector_download, setup.detector.downloadMib.toInt()))
                        }
                    }
                } else if (automatic && recording == null) {
                    Text(stringResource(R.string.asr_downloaded))
                }
                if (detecting && setup.detector.sources.isEmpty()) {
                    val multiple = changes != null || task == SpeechTask.Scan
                    SpeechSwitch(R.string.asr_multiple, multiple, task == null) { enabled ->
                        state = state.copy(changes = null)
                        task = if (enabled) SpeechTask.Scan else SpeechTask.Load
                    }
                    if (multiple) {
                        Text(stringResource(R.string.asr_multiple_hint), style = LokalBotType.caption, color = LokalBotTheme.supportingText)
                    }
                }
                if (changes != null) {
                    if (changes.names.isEmpty()) {
                        Text(stringResource(R.string.asr_uncertain), color = LokalBotTheme.supportingText)
                    } else {
                        LanguageList(R.string.asr_detected_languages, changes.names)
                        if (pack != null) LanguageList(R.string.asr_next_pack, pack.contents)
                    }
                } else if (task != SpeechTask.Scan && (pack != null || setup.detector.sources.isEmpty())) {
                    LanguageMenu(setup.languages, pack?.code, detecting, task == null) { chosen ->
                        if (recording != null) setDetection(false)
                        preferences.edit().putString("language", chosen).apply()
                        language = chosen
                        task = SpeechTask.Load
                    }
                    if (pack == null) {
                        Text(stringResource(R.string.asr_uncertain), color = LokalBotTheme.supportingText)
                    } else if (pack.contents.size > 1) {
                        Text(pack.contents.joinToString(" · "), style = LokalBotType.caption, color = LokalBotTheme.supportingText)
                    }
                }
            }
            when (task) {
                SpeechTask.Load, SpeechTask.Scan, SpeechTask.Remove, SpeechTask.RemoveDetector -> {
                    if (task == SpeechTask.Scan || (task == SpeechTask.Load && detecting)) Text(stringResource(R.string.asr_detecting))
                    LinearProgressIndicator()
                }
                SpeechTask.Download, SpeechTask.DownloadDetector, SpeechTask.Transcribe -> {
                    Text(stringResource(if (task == SpeechTask.Transcribe) R.string.asr_transcribing else R.string.asr_downloading))
                    LinearProgressIndicator()
                }
                null -> when {
                    pack == null && changes?.names.isNullOrEmpty() -> Unit
                    pack != null && pack.sources.isNotEmpty() -> Button(onClick = { task = SpeechTask.Download }) {
                        Text(stringResource(R.string.asr_download, pack.downloadMib.toInt()))
                    }
                    recording != null -> Button(onClick = { task = SpeechTask.Transcribe }) {
                        Text(stringResource(R.string.asr_start))
                    }
                    else -> Text(stringResource(R.string.asr_downloaded))
                }
            }
            error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
            if (BuildConfig.PHONE_SUMMARY && task == null && (recording == null || state.text.isNotEmpty())) {
                PhoneSummaryButton(state.text)
            }
            if (state.text.isNotEmpty()) TranscriptText(state.text)
            if (task == null && changes == null && pack?.removable == true) {
                TextButton(onClick = { removing = SpeechTask.Remove }) {
                    Text(stringResource(R.string.asr_remove), color = MaterialTheme.colorScheme.error)
                }
            }
            if (recording == null && task == null && setup?.detector?.removable == true) {
                TextButton(onClick = { removing = SpeechTask.RemoveDetector }) {
                    Text(stringResource(R.string.asr_remove_detector), color = MaterialTheme.colorScheme.error)
                }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = onDismiss) { Text(stringResource(if (task == null) R.string.done else R.string.cancel)) }
        }
    }
}

@Composable
private fun SpeechSwitch(title: Int, checked: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().toggleable(
            value = checked,
            role = Role.Switch,
            enabled = enabled,
            onValueChange = onChange,
        ),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(stringResource(title), modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = null, enabled = enabled)
    }
}

@Composable
private fun LanguageList(title: Int, names: List<String>) {
    Column {
        Text(stringResource(title), style = LokalBotType.caption, color = LokalBotTheme.supportingText)
        Text(names.joinToString(" · "), style = LokalBotType.body)
    }
}

@Composable
internal fun LanguageMenu(
    languages: List<PhoneSpeechLanguage>,
    selection: String?,
    detecting: Boolean,
    enabled: Boolean,
    onSelect: (String) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Column {
        val title = if (detecting && selection != null) R.string.asr_detected else R.string.asr_language
        Text(stringResource(title), style = LokalBotType.caption)
        TextButton(enabled = enabled, onClick = { open = true }) {
            Text((languages.firstOrNull { it.code == selection }?.name ?: stringResource(R.string.asr_choose)) + " ▾")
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

internal fun downloadPack(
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
