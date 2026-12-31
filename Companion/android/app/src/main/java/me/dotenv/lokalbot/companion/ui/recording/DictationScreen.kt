package me.dotenv.lokalbot.companion.ui.recording

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import androidx.core.net.toUri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.companion.BuildConfig
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.sync.CancelToken
import me.dotenv.lokalbot.sync.PhoneSpeechSetup
import me.dotenv.lokalbot.sync.defaultPhoneLanguage
import me.dotenv.lokalbot.sync.phoneSpeechSetup

@Composable
internal fun DictationButton(icon: Boolean = false, initial: String = "", insert: ((String) -> Unit)? = null) {
    var showing by remember { mutableStateOf(false) }
    val available = !LocalMeetingRecording.current
    val title = stringResource(R.string.dictate)
    if (icon) {
        IconButton(onClick = { showing = true }, enabled = available) {
            Icon(Icons.Outlined.GraphicEq, contentDescription = title)
        }
    } else {
        TextButton(onClick = { showing = true }, enabled = available) { Text(title) }
    }
    if (showing) {
        Dialog(onDismissRequest = { showing = false }) {
            Surface(shape = MaterialTheme.shapes.extraLarge) {
                DictationScreen(initial, insert) { showing = false }
            }
        }
    }
}

private enum class PackWork { Load, Download }

@Composable
private fun DictationScreen(initial: String, insert: ((String) -> Unit)?, close: () -> Unit) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val preferences = remember { context.getSharedPreferences("speech", Context.MODE_PRIVATE) }
    val path = remember { File(context.noBackupFilesDir, "recordings/TinyASR").absolutePath }
    val label = stringResource(R.string.dictate)
    val locale = LocalConfiguration.current.locales[0].toLanguageTag()
    var language by remember(locale) {
        mutableStateOf(preferences.getString("language", null) ?: defaultPhoneLanguage(locale))
    }
    var setup by remember { mutableStateOf<PhoneSpeechSetup?>(null) }
    var work by remember { mutableStateOf<PackWork?>(PackWork.Load) }
    var capture by remember { mutableStateOf<DictationCapture?>(null) }
    var preview by remember { mutableStateOf<String?>(null) }
    var finishing by remember { mutableStateOf(false) }
    var vocabulary by remember { mutableStateOf("") }
    var text by remember { mutableStateOf(initial) }
    var error by remember { mutableStateOf<Int?>(null) }
    var token by remember { mutableStateOf<CancelToken?>(null) }
    val recording = LocalMeetingRecording.current
    val busy = work != null || capture != null
    val pack = setup?.pack

    DisposableEffect(Unit) {
        onDispose {
            token?.cancel()
            capture?.stop()
        }
    }
    LaunchedEffect(work) {
        val action = work ?: return@LaunchedEffect
        val cancel = CancelToken()
        token = cancel
        error = null
        try {
            setup = withContext(Dispatchers.IO) {
                if (action == PackWork.Download && pack != null) {
                    downloadPack(context, path, pack.code, pack.sources, cancel)
                }
                phoneSpeechSetup(path, language, null, cancel)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            setup = null
            error = R.string.asr_failure
        } finally {
            token = null
            cancel.close()
            if (isActive) work = null
        }
    }

    fun interrupt() {
        if (capture != null) {
            capture?.stop()
            capture = null
            preview = null
            finishing = false
            error = R.string.asr_failure
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { interrupt() }
    LaunchedEffect(recording) { if (recording) interrupt() }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && !recording && lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) {
            capture = DictationCapture()
        } else {
            error = R.string.recording_mic_blocked_title
        }
    }
    LaunchedEffect(capture) {
        val active = capture ?: return@LaunchedEffect
        error = null
        try {
            val result = active.listen(context, path, checkNotNull(pack).code, vocabulary) {
                if (capture === active) preview = it
            }
            if (capture !== active) return@LaunchedEffect
            if (result.isBlank()) error = R.string.asr_silence
            else text = listOf(text, result).filter { it.isNotEmpty() }.joinToString(" ")
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            error = if (preview == null) R.string.recording_problem_start else R.string.asr_failure
        } finally {
            if (capture === active) {
                preview = null
                finishing = false
                capture = null
            }
        }
    }

    Column(Modifier.fillMaxWidth().imePadding().padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(label, style = MaterialTheme.typography.titleLarge)
        Column(
            Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            setup?.let {
                LanguageMenu(it.languages, pack?.code, detecting = false, enabled = !busy) { selected ->
                    preferences.edit { putString("language", selected) }
                    language = selected
                    work = PackWork.Load
                }
            }
            OutlinedTextField(
                value = vocabulary,
                onValueChange = { vocabulary = it },
                enabled = !busy,
                singleLine = true,
                placeholder = { Text(stringResource(R.string.dictation_terms)) },
                modifier = Modifier.fillMaxWidth(),
            )
            Text(stringResource(R.string.dictation_privacy), style = MaterialTheme.typography.bodySmall)
            when {
                work == PackWork.Download -> Text(stringResource(R.string.asr_downloading))
                work != null -> LinearProgressIndicator()
                setup == null -> TextButton(onClick = { work = PackWork.Load }) { Text(stringResource(R.string.recording_retry)) }
                pack == null -> Unit
                pack.sources.isNotEmpty() -> Button(onClick = { work = PackWork.Download }) {
                    Text(stringResource(R.string.asr_download, pack.downloadMib.toInt()))
                }
                capture == null -> Button(enabled = !recording, onClick = {
                    focus.clearFocus()
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        capture = DictationCapture()
                    } else {
                        request.launch(Manifest.permission.RECORD_AUDIO)
                    }
                }) { Text(stringResource(R.string.dictation_start)) }
                finishing -> Text(stringResource(R.string.asr_transcribing))
                preview == null -> Text(stringResource(R.string.recording_starting))
                else -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Button(
                        onClick = {
                            finishing = true
                            capture?.stop()
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error),
                    ) { Text(stringResource(R.string.recording_stop)) }
                    Text(stringResource(R.string.dictation_listening))
                }
            }
            error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
            if (error == R.string.recording_mic_blocked_title) {
                TextButton(onClick = {
                    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, ("package:" + context.packageName).toUri()))
                }) { Text(stringResource(R.string.recording_mic_open_settings)) }
            }
            OutlinedTextField(
                value = listOfNotNull(text, preview).filter { it.isNotEmpty() }.joinToString(" "),
                onValueChange = { text = it },
                readOnly = capture != null,
                modifier = Modifier.fillMaxWidth(),
                minLines = 4,
                maxLines = 10,
            )
            if (!busy && text.isNotBlank()) {
                Row {
                    TextButton(onClick = {
                        val clip = ClipData.newPlainText(label, text)
                        context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(clip)
                    }) { Text(stringResource(R.string.ask_copy)) }
                    TextButton(onClick = {
                        val share = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
                        context.startActivity(Intent.createChooser(share, null))
                    }) { Text(stringResource(R.string.ask_share)) }
                }
                if (BuildConfig.PHONE_SUMMARY) PhoneSummaryButton(text) { text = it }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            TextButton(onClick = close) { Text(stringResource(R.string.dismiss)) }
            if (insert != null && !busy && text.isNotBlank()) {
                Button(onClick = { insert(text); close() }) { Text(stringResource(R.string.dictation_use)) }
            }
        }
    }
}
