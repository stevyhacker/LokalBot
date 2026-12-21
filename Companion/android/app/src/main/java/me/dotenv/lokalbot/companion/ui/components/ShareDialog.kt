package me.dotenv.lokalbot.companion.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.PersistableBundle
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.BasicAlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import me.dotenv.lokalbot.companion.ui.theme.LokalBotType
import me.dotenv.lokalbot.sync.MeetingShareContent
import me.dotenv.lokalbot.sync.ShareFormat

@Composable
internal fun ShareDialog(
    label: String,
    output: MeetingShareContent?,
    onDismiss: () -> Unit,
    failed: Boolean = false,
    format: ShareFormat = ShareFormat.MARKDOWN,
    picker: @Composable () -> Unit = {},
    options: LazyListScope.() -> Unit = {},
) {
    BasicAlertDialog(onDismissRequest = onDismiss, modifier = Modifier.padding(horizontal = 12.dp)) {
        Surface(shape = MaterialTheme.shapes.extraLarge, tonalElevation = 6.dp) {
            Column(Modifier.heightIn(max = 640.dp).padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.ask_share), modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                    picker()
                    IconButton(onClick = onDismiss) {
                        Icon(Icons.Outlined.Close, contentDescription = stringResource(R.string.done))
                    }
                }
                val lines = remember(output) {
                    output?.preview?.split("\n\n") ?: if (format == ShareFormat.RECAP || format == ShareFormat.ACTIONS) {
                        output?.text?.split("\n\n")
                    } else {
                        output?.text?.lines()
                    }.orEmpty()
                }
                key(format) {
                    LazyColumn(
                        Modifier.weight(1f, fill = false).fillMaxWidth().groupedSurface().padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        options()
                        when {
                            failed -> item { Text(stringResource(R.string.share_failed), color = LokalBotTheme.palette.attentionText) }
                            output == null -> item { CircularProgressIndicator() }
                            output.text.isEmpty() -> item { Text(stringResource(R.string.meeting_share_empty)) }
                            else -> items(lines.size) { index ->
                                if (output.preview != null) {
                                    MarkdownText(lines[index], modifier = Modifier.fillMaxWidth(), style = LokalBotType.body)
                                } else {
                                    Text(lines[index], modifier = Modifier.fillMaxWidth().padding(vertical = 3.dp), style = LokalBotType.body)
                                }
                            }
                        }
                    }
                }
                if (output != null && output.text.isNotEmpty()) {
                    ShareControls(output, label)
                }
            }
        }
    }
}

@Composable
private fun ShareControls(output: MeetingShareContent, label: String) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var copied by remember(output) { mutableStateOf(false) }
    val filename = output.attachmentName
    fun notice(message: Int) = Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
    fun perform(block: suspend () -> Unit) {
        scope.launch {
            try {
                block()
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                notice(R.string.share_failed)
            }
        }
    }

    if (filename != null) {
        Text(filename, style = LokalBotType.caption, color = LokalBotTheme.supportingText)
    }
    FlowRow(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        if (output.mimeType != "text/html" && output.text.length <= InlineShareLimit) {
            TextButton(onClick = {
                perform {
                    val clip = ClipData.newPlainText(label, output.text)
                    clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
                    checkNotNull(context.getSystemService(ClipboardManager::class.java)).setPrimaryClip(clip)
                    copied = true
                }
            }) { Text(stringResource(if (copied) R.string.ask_copied else R.string.ask_copy)) }
        }
        if (filename != null) {
            val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(output.mimeType)) { uri ->
                if (uri != null) {
                    perform {
                        withContext(Dispatchers.IO) {
                            checkNotNull(context.contentResolver.openOutputStream(uri)).bufferedWriter().use { it.write(output.text) }
                        }
                        notice(R.string.share_saved)
                    }
                }
            }
            TextButton(onClick = { perform { save.launch(filename) } }) { Text(stringResource(R.string.share_export)) }
        }
        Button(onClick = {
            perform {
                val intent = withContext(Dispatchers.IO) { output.sendIntent(context) }
                context.startActivity(Intent.createChooser(intent, label))
            }
        }) { Text(stringResource(R.string.ask_share)) }
    }
}
