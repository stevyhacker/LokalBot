package me.dotenv.lokalbot.companion.ui.components

import android.content.ClipData
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import java.io.File
import java.io.FileNotFoundException
import me.dotenv.lokalbot.companion.data.ShareFiles
import me.dotenv.lokalbot.sync.MeetingShareContent

internal const val InlineShareLimit = 100_000

internal val MeetingShareContent.attachmentName: String?
    get() = filename ?: "meeting.txt".takeIf { text.length > InlineShareLimit }

private fun mimeType(filename: String?) = when (filename?.substringAfterLast('.')) {
    "md" -> "text/markdown"
    "html" -> "text/html"
    else -> "text/plain"
}

internal val MeetingShareContent.mimeType: String
    get() = mimeType(filename)

private fun ShareFiles.Snapshot.uri(context: Context): Uri =
    Uri.Builder().scheme("content").authority(context.packageName + ".share")
        .appendPath(id).appendPath(file.name).build()

internal fun MeetingShareContent.sendIntent(context: Context): Intent {
    val name = attachmentName
    return Intent(Intent.ACTION_SEND).apply {
        type = mimeType
        if (name == null) {
            putExtra(Intent.EXTRA_TEXT, text)
        } else {
            val uri = ShareFiles.Attachments.stage(context, name, text).uri(context)
            putExtra(Intent.EXTRA_STREAM, uri)
            clipData = ClipData.newRawUri(name, uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }
}

class ShareContentProvider : ContentProvider() {
    private fun attachment(uri: Uri): File? {
        val context = context ?: return null
        val id = uri.pathSegments.firstOrNull() ?: return null
        return ShareFiles.Attachments.find(context, id)?.takeIf { it.uri(context) == uri }?.file
    }

    override fun onCreate() = true

    override fun getType(uri: Uri) = attachment(uri)?.let { mimeType(it.name) }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): MatrixCursor? {
        val file = attachment(uri) ?: return null
        val allowed = arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val columns = projection?.filter { it in allowed }?.toTypedArray() ?: allowed
        return MatrixCursor(columns).apply {
            addRow(columns.map { if (it == OpenableColumns.SIZE) file.length() else file.name })
        }
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw FileNotFoundException()
        val file = attachment(uri) ?: throw FileNotFoundException()
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = throw UnsupportedOperationException()
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = throw UnsupportedOperationException()
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = throw UnsupportedOperationException()
}
