package me.dotenv.lokalbot.companion.ui.onboarding

import android.util.Size
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.view.CameraController
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

internal class NormalizedLuma(
    val bytes: ByteArray,
    val width: Int,
    val height: Int,
)

internal class QrFrameDecoder {
    private val reader = QRCodeReader()
    private val hints: Map<DecodeHintType, Any> = mapOf(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
        DecodeHintType.TRY_HARDER to true,
        DecodeHintType.CHARACTER_SET to "UTF-8",
    )

    fun decodeImageProxy(imageProxy: ImageProxy): String? {
        if (imageProxy.planes.isEmpty()) return null
        val plane = imageProxy.planes[0]
        val width = imageProxy.width
        val height = imageProxy.height
        val rowStride = plane.rowStride
        val pixelStride = plane.pixelStride
        val rotationDegrees = imageProxy.imageInfo.rotationDegrees
        if (width <= 0 || height <= 0 || rowStride < width || pixelStride <= 0) return null

        val buffer = plane.buffer.duplicate()
        buffer.rewind()
        val raw = ByteArray(buffer.remaining())
        buffer.get(raw)

        if (pixelStride == 1) {
            return decodeLuma(raw, width, height, rowStride, rotationDegrees)
        }
        val minRowStride = (width - 1).toLong() * pixelStride + 1L
        val required = (height - 1).toLong() * rowStride + minRowStride
        if (rowStride.toLong() < minRowStride || raw.size.toLong() < required) return null
        val tight = ByteArray(width * height)
        for (y in 0 until height) {
            val rowOffset = y * rowStride
            val dstOffset = y * width
            for (x in 0 until width) {
                tight[dstOffset + x] = raw[rowOffset + x * pixelStride]
            }
        }
        return decodeLuma(tight, width, height, width, rotationDegrees)
    }

    fun decodeLuma(
        yPlane: ByteArray,
        width: Int,
        height: Int,
        rowStride: Int = width,
        rotationDegrees: Int = 0,
    ): String? {
        if (width <= 0 || height <= 0 || rowStride < width) return null
        val required = (height - 1).toLong() * rowStride + width.toLong()
        if (yPlane.size.toLong() < required) return null

        val normalized = normalizeLuma(yPlane, width, height, rowStride, rotationDegrees)
        val source = PlanarYUVLuminanceSource(
            normalized.bytes,
            normalized.width,
            normalized.height,
            0,
            0,
            normalized.width,
            normalized.height,
            false,
        )
        return decodeSource(source) ?: decodeSource(source.invert())
    }

    private fun decodeSource(source: LuminanceSource): String? =
        try {
            reader.decode(BinaryBitmap(HybridBinarizer(source)), hints).text?.takeIf { it.isNotBlank() }
        } catch (_: ReaderException) {
            null
        } finally {
            reader.reset()
        }

    internal companion object {
        fun normalizeLuma(
            yPlane: ByteArray,
            width: Int,
            height: Int,
            rowStride: Int,
            rotationDegrees: Int,
        ): NormalizedLuma {
            val rotation = ((rotationDegrees % 360) + 360) % 360
            return when (rotation) {
                90 -> {
                    val out = ByteArray(width * height)
                    for (y in 0 until height) {
                        val rowOffset = y * rowStride
                        val dstX = height - 1 - y
                        for (x in 0 until width) {
                            out[x * height + dstX] = yPlane[rowOffset + x]
                        }
                    }
                    NormalizedLuma(out, height, width)
                }
                180 -> {
                    val out = ByteArray(width * height)
                    for (y in 0 until height) {
                        val rowOffset = y * rowStride
                        val dstRowOffset = (height - 1 - y) * width
                        for (x in 0 until width) {
                            out[dstRowOffset + (width - 1 - x)] = yPlane[rowOffset + x]
                        }
                    }
                    NormalizedLuma(out, width, height)
                }
                270 -> {
                    val out = ByteArray(width * height)
                    for (y in 0 until height) {
                        val rowOffset = y * rowStride
                        for (x in 0 until width) {
                            out[(width - 1 - x) * height + y] = yPlane[rowOffset + x]
                        }
                    }
                    NormalizedLuma(out, height, width)
                }
                else -> {
                    if (rowStride == width) {
                        NormalizedLuma(yPlane, width, height)
                    } else {
                        val out = ByteArray(width * height)
                        for (y in 0 until height) {
                            System.arraycopy(yPlane, y * rowStride, out, y * width, width)
                        }
                        NormalizedLuma(out, width, height)
                    }
                }
            }
        }
    }
}

@Composable
fun QrScanner(onCode: (String) -> Unit, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val latestOnCode = rememberUpdatedState(onCode)
    val mainExecutor = remember(context) { ContextCompat.getMainExecutor(context) }
    val analysisExecutor = remember(context, lifecycleOwner) { Executors.newSingleThreadExecutor() }
    val decoder = remember(context, lifecycleOwner) { QrFrameDecoder() }
    val active = remember(context, lifecycleOwner) { AtomicBoolean(true) }
    val controller = remember(context, lifecycleOwner) {
        LifecycleCameraController(context).apply {
            setEnabledUseCases(CameraController.IMAGE_ANALYSIS)
            imageAnalysisBackpressureStrategy = ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST
            imageAnalysisResolutionSelector = ResolutionSelector.Builder()
                .setResolutionStrategy(
                    ResolutionStrategy(
                        Size(1280, 720),
                        ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
                    ),
                )
                .build()
            setImageAnalysisAnalyzer(analysisExecutor) { imageProxy ->
                try {
                    if (!active.get()) return@setImageAnalysisAnalyzer
                    val code = decoder.decodeImageProxy(imageProxy)
                    if (!code.isNullOrBlank() && active.get()) {
                        mainExecutor.execute {
                            if (active.get()) {
                                latestOnCode.value(code)
                            }
                        }
                    }
                } finally {
                    imageProxy.close()
                }
            }
        }
    }
    DisposableEffect(lifecycleOwner, controller, analysisExecutor) {
        controller.bindToLifecycle(lifecycleOwner)
        onDispose {
            active.set(false)
            controller.clearImageAnalysisAnalyzer()
            controller.unbind()
            analysisExecutor.shutdown()
        }
    }
    AndroidView(
        factory = { viewContext ->
            PreviewView(viewContext).apply {
                scaleType = PreviewView.ScaleType.FILL_CENTER
                this.controller = controller
            }
        },
        update = { previewView ->
            previewView.controller = controller
        },
        modifier = modifier,
    )
}
