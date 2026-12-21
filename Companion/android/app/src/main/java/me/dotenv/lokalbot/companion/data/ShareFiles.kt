package me.dotenv.lokalbot.companion.data

import android.content.Context
import android.os.SystemClock
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import java.io.File
import java.util.UUID
import java.util.concurrent.TimeUnit

private const val LifetimeMillis = 15 * 60 * 1000L

internal enum class ShareFiles(private val capacity: Int) {
    Attachments(8),
    Exports(1);

    data class Snapshot(val id: String, val file: File)

    private fun root(context: Context) = File(context.cacheDir, "sharing/$name")

    @Synchronized
    fun stage(context: Context, filename: String, text: String): Snapshot {
        require(filename.isNotBlank() && filename != "." && filename != ".." && File(filename).name == filename)
        val existing = active(context)
        val id = UUID.randomUUID().toString()
        val created = System.currentTimeMillis()
        val elapsed = SystemClock.elapsedRealtimeNanos()
        val dir = File(root(context), "$created.$elapsed.$id")
        check(dir.mkdirs())
        try {
            val file = File(dir, filename)
            file.writeText(text)
            val cleanup = OneTimeWorkRequestBuilder<ShareCleanupWorker>()
                .setInitialDelay(LifetimeMillis, TimeUnit.MILLISECONDS)
                .build()
            WorkManager.getInstance(context).enqueue(cleanup)
            existing.drop(capacity - 1).forEach { it.file.parentFile?.deleteRecursively() }
            return Snapshot(id, file)
        } catch (error: Throwable) {
            dir.deleteRecursively()
            throw error
        }
    }

    @Synchronized
    fun find(context: Context, id: String): Snapshot? = active(context).firstOrNull { it.id == id }

    @Synchronized
    fun remove(context: Context, id: String) {
        find(context, id)?.file?.parentFile?.deleteRecursively()
    }

    @Synchronized
    fun clear(context: Context) {
        root(context).deleteRecursively()
    }

    @Synchronized
    fun active(context: Context): List<Snapshot> {
        val now = System.currentTimeMillis()
        val elapsed = SystemClock.elapsedRealtimeNanos()
        return root(context).listFiles().orEmpty().mapNotNull { dir ->
            val parts = dir.name.split('.')
            val created = parts.getOrNull(0)?.toLongOrNull()
            val started = parts.getOrNull(1)?.toLongOrNull()
            val file = dir.listFiles()?.singleOrNull()
            if (parts.size != 3 || created == null || started == null || file == null || !file.isFile ||
                now - created !in 0 until LifetimeMillis ||
                elapsed - started !in 0 until TimeUnit.MILLISECONDS.toNanos(LifetimeMillis)
            ) {
                dir.deleteRecursively()
                null
            } else {
                started to Snapshot(parts.last(), file)
            }
        }.sortedByDescending { it.first }.map { it.second }
    }
}

class ShareCleanupWorker(context: Context, params: WorkerParameters) : Worker(context, params) {
    override fun doWork(): Result {
        ShareFiles.entries.forEach { it.active(applicationContext) }
        return Result.success()
    }
}
