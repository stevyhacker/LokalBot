package me.dotenv.lokalbot.companion.ui.components

import android.content.ClipData
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.database.MatrixCursor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.OpenableColumns
import java.io.FileNotFoundException
import java.io.IOException
import java.util.UUID
import me.dotenv.lokalbot.sync.MeetingShareContent

internal const val InlineShareLimit = 100_000

internal val MeetingShareContent.attachmentName: String?
    get() = filename ?: "meeting.txt".takeIf { text.length > InlineShareLimit }

internal val MeetingShareContent.mimeType: String
    get() = when (filename?.substringAfterLast('.')) {
        "md" -> "text/markdown"
        "html" -> "text/html"
        else -> "text/plain"
    }

internal fun MeetingShareContent.sendIntent(context: Context): Intent {
    val name = attachmentName
    return Intent(Intent.ACTION_SEND).apply {
        type = mimeType
        if (name == null) {
            putExtra(Intent.EXTRA_TEXT, text)
        } else {
            val uri = ShareContentProvider.publish(context, name, mimeType, text.toByteArray())
            putExtra(Intent.EXTRA_STREAM, uri)
            clipData = ClipData.newRawUri(name, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }
}

class ShareContentProvider : ContentProvider() {
    private data class Attachment(val type: String, val bytes: ByteArray, val expires: Long)

    companion object {
        private const val Lifetime = 15 * 60 * 1000L
        private val files = linkedMapOf<Uri, Attachment>()

        internal fun publish(context: Context, name: String, type: String, bytes: ByteArray): Uri {
            val uri = Uri.Builder().scheme("content").authority(context.packageName + ".share")
                .appendPath(UUID.randomUUID().toString()).appendPath(name).build()
            synchronized(files) {
                if (files.size >= 8) files.remove(files.keys.first())
                files[uri] = Attachment(type, bytes, SystemClock.elapsedRealtime() + Lifetime)
            }
            Handler(Looper.getMainLooper()).postDelayed({ synchronized(files) { files.remove(uri) } }, Lifetime)
            return uri
        }
    }

    private fun attachment(uri: Uri) = synchronized(files) {
        files[uri]?.takeIf { SystemClock.elapsedRealtime() < it.expires }
    }

    override fun onCreate() = true

    override fun getType(uri: Uri) = attachment(uri)?.type

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): MatrixCursor? {
        val file = attachment(uri) ?: return null
        val allowed = arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val columns = projection?.filter { it in allowed }?.toTypedArray() ?: allowed
        return MatrixCursor(columns).apply {
            addRow(columns.map { if (it == OpenableColumns.SIZE) file.bytes.size else uri.lastPathSegment })
        }
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val file = attachment(uri)?.takeIf { mode == "r" } ?: throw FileNotFoundException()
        return openPipeHelper(uri, file.type, null, file.bytes) { output, _, _, _, bytes ->
            try {
                ParcelFileDescriptor.AutoCloseOutputStream(output).use { it.write(bytes) }
            } catch (_: IOException) {
                return@openPipeHelper
            }
        }
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = throw UnsupportedOperationException()
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = throw UnsupportedOperationException()
}
