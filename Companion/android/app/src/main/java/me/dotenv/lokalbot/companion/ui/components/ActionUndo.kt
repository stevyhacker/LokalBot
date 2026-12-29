package me.dotenv.lokalbot.companion.ui.components

import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.data.model.ActionStatus

@Stable
class ActionUndo(private val scope: CoroutineScope) {
    val snackbar = SnackbarHostState()
    private var offer: Job? = null

    fun offer(message: String, label: String, undo: () -> Unit) {
        offer?.cancel()
        offer = scope.launch {
            val result = snackbar.showSnackbar(message, label, duration = SnackbarDuration.Long)
            if (result == SnackbarResult.ActionPerformed) undo()
        }
    }
}

val LocalActionUndo = staticCompositionLocalOf<ActionUndo?> { null }

@Composable
fun rememberActionUndo(): ActionUndo {
    val scope = rememberCoroutineScope()
    return remember(scope) { ActionUndo(scope) }
}

@Composable
fun undoableStatusChange(current: ActionStatus, onChange: (ActionStatus) -> Unit): (ActionStatus) -> Unit {
    val undo = LocalActionUndo.current
    val haptics = LocalHapticFeedback.current
    val label = stringResource(R.string.undo)
    val done = stringResource(R.string.action_changed_done)
    val deferred = stringResource(R.string.action_changed_deferred)
    val open = stringResource(R.string.action_changed_open)
    return { next ->
        haptics.performHapticFeedback(if (next == ActionStatus.Done) HapticFeedbackType.Confirm else HapticFeedbackType.ToggleOff)
        onChange(next)
        val message = when (next) {
            ActionStatus.Done -> done
            ActionStatus.Deferred -> deferred
            ActionStatus.Open -> open
        }
        undo?.offer(message, label) { onChange(current) }
    }
}
