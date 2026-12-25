package me.dotenv.lokalbot.companion.ui.meetings

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowDropDown
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.model.ActionStatus
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.data.model.Transcript
import me.dotenv.lokalbot.companion.data.parseDayOrNull
import me.dotenv.lokalbot.companion.ui.LocalFormats
import me.dotenv.lokalbot.companion.ui.components.ShareDialog
import me.dotenv.lokalbot.companion.ui.theme.LokalBotType
import me.dotenv.lokalbot.sync.MeetingShare
import me.dotenv.lokalbot.sync.MeetingShareContent
import me.dotenv.lokalbot.sync.ShareAction
import me.dotenv.lokalbot.sync.ShareFormat
import me.dotenv.lokalbot.sync.ShareStatus
import me.dotenv.lokalbot.sync.ShareTurn
import me.dotenv.lokalbot.sync.renderMeetingShare

private fun Meeting.allowedTranscript(transcript: Transcript?) =
    transcript?.takeIf { hasTranscript && it.meetingId == id }?.segments.orEmpty()

internal fun Meeting.shareFormats(transcript: Transcript?): List<ShareFormat> = buildList {
    val hasActions = actions.any { it.text.isNotBlank() && it.status != ActionStatus.Done }
    if (!summaryMarkdown.isNullOrBlank() || hasActions || decisions.any { it.text.isNotBlank() } || openQuestions.any { it.text.isNotBlank() }) {
        add(ShareFormat.RECAP)
    }
    if (hasActions) add(ShareFormat.ACTIONS)
    if (!summaryMarkdown.isNullOrBlank()) add(ShareFormat.SUMMARY)
    if (!notesMarkdown.isNullOrBlank()) add(ShareFormat.NOTES)
    if (allowedTranscript(transcript).any { it.text.isNotBlank() }) add(ShareFormat.TRANSCRIPT)
    if (isNotEmpty() || actions.any { it.text.isNotBlank() }) {
        add(ShareFormat.MARKDOWN)
        add(ShareFormat.HTML)
    }
}

internal data class ShareSelection(
    val format: ShareFormat,
    val notes: Boolean = false,
    val transcript: Boolean = false,
    val attribution: Boolean = false,
) {
    val document get() = format == ShareFormat.MARKDOWN || format == ShareFormat.HTML

    fun input(meeting: Meeting, record: Transcript?, date: String, duration: String) = MeetingShare(
        title = meeting.title,
        date = date,
        duration = duration,
        appName = meeting.appName,
        summary = meeting.summaryMarkdown,
        decisions = meeting.decisions.map { it.text },
        actions = meeting.actions.map { action ->
            val status = when (action.status) {
                ActionStatus.Open -> ShareStatus.OPEN
                ActionStatus.Deferred -> ShareStatus.DEFERRED
                ActionStatus.Done -> ShareStatus.DONE
            }
            val owner = if (action.ownerIsUser) "Me" else action.owner.takeUnless { action.ownerUnclear }
            ShareAction(action.text, owner, action.dueDate ?: action.dueText, status)
        },
        openQuestions = meeting.openQuestions.map { it.text },
        notes = meeting.notesMarkdown.takeIf { format == ShareFormat.NOTES || (document && notes) },
        transcript = if (format == ShareFormat.TRANSCRIPT || (document && transcript)) {
            meeting.allowedTranscript(record).map { ShareTurn(it.start, it.speaker, it.text) }
        } else {
            emptyList()
        },
    )
}

private val ShareFormat.label get() = when (this) {
    ShareFormat.RECAP -> R.string.meeting_recap
    ShareFormat.ACTIONS -> R.string.meeting_action_items
    ShareFormat.SUMMARY -> R.string.meeting_tab_summary
    ShareFormat.NOTES -> R.string.meeting_notes_title
    ShareFormat.TRANSCRIPT -> R.string.meeting_tab_transcript
    ShareFormat.MARKDOWN -> R.string.meeting_share_markdown
    ShareFormat.HTML -> R.string.meeting_share_html
}

@Composable
internal fun MeetingShareDialog(meeting: Meeting, transcript: Transcript?, formats: List<ShareFormat>, onDismiss: () -> Unit) {
    val formatter = LocalFormats.current
    val date = remember(meeting, formatter) {
        listOf(parseDayOrNull(meeting.day)?.let(formatter::fullDate) ?: meeting.day, formatter.meetingTime(meeting))
            .filter { it.isNotBlank() }.joinToString(" · ")
    }
    val duration = remember(meeting, formatter) { formatter.meetingDuration(meeting.durationSeconds).orEmpty() }
    var selection by remember(meeting, transcript) {
        mutableStateOf(ShareSelection(if (ShareFormat.RECAP in formats) ShareFormat.RECAP else ShareFormat.MARKDOWN))
    }
    var output by remember(meeting, transcript, selection) { mutableStateOf<MeetingShareContent?>(null) }
    var failed by remember(meeting, transcript, selection) { mutableStateOf(false) }
    LaunchedEffect(meeting, transcript, selection) {
        val request = selection
        try {
            output = withContext(Dispatchers.Default) {
                renderMeetingShare(request.input(meeting, transcript, date, duration), request.format, request.attribution)
            }
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            failed = true
        }
    }

    ShareDialog(
        label = stringResource(R.string.meeting_share),
        output = output,
        onDismiss = onDismiss,
        failed = failed,
        format = selection.format,
        picker = {
            var expanded by remember { mutableStateOf(false) }
            Box {
                OutlinedButton(onClick = { expanded = true }) {
                    Text(stringResource(selection.format.label))
                    Icon(Icons.Outlined.ArrowDropDown, contentDescription = null)
                }
                DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                    formats.forEach { format ->
                        DropdownMenuItem(
                            text = { Text(stringResource(format.label)) },
                            onClick = {
                                expanded = false
                                selection = selection.copy(format = format)
                            },
                        )
                    }
                }
            }
        },
        options = {
            if (selection.document && ShareFormat.NOTES in formats) {
                item { ShareToggle(R.string.meeting_notes_title, selection.notes) { selection = selection.copy(notes = it) } }
            }
            if (selection.document && ShareFormat.TRANSCRIPT in formats) {
                item { ShareToggle(R.string.meeting_share_transcript, selection.transcript) { selection = selection.copy(transcript = it) } }
            }
            if (selection.document || selection.format == ShareFormat.RECAP) {
                item { ShareToggle(R.string.meeting_share_attribution, selection.attribution) { selection = selection.copy(attribution = it) } }
            }
        },
    )
}

@Composable
private fun ShareToggle(label: Int, checked: Boolean, change: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().toggleable(checked, role = Role.Checkbox, onValueChange = change),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked, onCheckedChange = null, modifier = Modifier.padding(10.dp))
        Text(stringResource(label), style = LokalBotType.secondary)
    }
}
