package me.dotenv.lokalbot.companion.ui.common

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

internal inline fun <R> runCatchingNonCancellation(block: () -> R): Result<R> = try {
    Result.success(block())
} catch (e: CancellationException) {
    throw e
} catch (e: Throwable) {
    Result.failure(e)
}

internal suspend fun <T> blockingCancellable(
    dispatcher: CoroutineDispatcher,
    onCancel: () -> Unit,
    block: () -> T,
): T = coroutineScope {
    val call = async(dispatcher) { block() }
    try {
        call.await()
    } catch (e: CancellationException) {
        onCancel()
        throw e
    }
}
