package me.dotenv.lokalbot.companion.ui.recording

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import me.dotenv.lokalbot.sync.PhoneDictation

internal class DictationCapture {
    private val stopping = AtomicBoolean()

    fun stop() = stopping.set(true)

    suspend fun listen(
        context: Context,
        path: String,
        language: String,
        vocabulary: String,
        onPreview: (String) -> Unit,
    ): String = withContext(Dispatchers.IO) {
        PhoneDictation(path, language, vocabulary).use { job ->
            currentCoroutineContext().ensureActive()
            if (stopping.get()) return@withContext ""
            check(ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
            val channels = AudioFormat.CHANNEL_IN_MONO
            val encoding = AudioFormat.ENCODING_PCM_16BIT
            val minimum = AudioRecord.getMinBufferSize(16000, channels, encoding)
            check(minimum > 0)
            val mic = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, 16000, channels, encoding, maxOf(minimum, 16000))
            try {
                check(mic.state == AudioRecord.STATE_INITIALIZED)
                currentCoroutineContext().ensureActive()
                mic.startRecording()
                check(mic.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                withContext(Dispatchers.Main) { onPreview("") }
                val buffer = ByteArray(3200)
                while (!stopping.get()) {
                    currentCoroutineContext().ensureActive()
                    val read = mic.read(buffer, 0, buffer.size)
                    check(read > 0)
                    check(job.pushPcm16(if (read == buffer.size) buffer else buffer.copyOf(read)))
                    val preview = job.preview()
                    withContext(Dispatchers.Main) { onPreview(preview) }
                }
            } finally {
                try {
                    if (mic.recordingState == AudioRecord.RECORDSTATE_RECORDING) mic.stop()
                } finally {
                    mic.release()
                }
            }
            currentCoroutineContext().ensureActive()
            job.finish()
        }
    }
}
