package me.dotenv.lokalbot.companion.ui.onboarding

import com.google.common.truth.Truth.assertThat
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import java.time.Instant
import java.util.Base64
import java.util.Random
import me.dotenv.lokalbot.companion.pairing.PairingLink
import me.dotenv.lokalbot.companion.pairing.PairingLinkResult
import org.junit.Test

class QrFrameDecoderTest {
    private val decoder = QrFrameDecoder()
    private val now = Instant.parse("2026-10-31T10:00:00Z")

    private fun samplePairingLink(): String {
        val key = Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(32) { it.toByte() })
        val json = """{"v":1,"macName":"Stevan's MacBook Pro","macKey":"$key","addrs":["192.168.1.20","100.101.102.103","macbook.tail1234.ts.net"],"port":17890,"pid":"AAECAwQFBgcICQoLDA0ODw","psk":"$key","exp":${now.epochSecond + 300}}"""
        return "lokalbot://pair?d=" + Base64.getUrlEncoder().withoutPadding().encodeToString(json.toByteArray(Charsets.UTF_8))
    }

    private fun renderQrLuma(
        payload: String,
        frameWidth: Int = 360,
        frameHeight: Int = 360,
        qrSize: Int = 300,
        inverted: Boolean = false,
    ): ByteArray {
        val matrix = QRCodeWriter().encode(
            payload,
            BarcodeFormat.QR_CODE,
            qrSize,
            qrSize,
            mapOf(EncodeHintType.CHARACTER_SET to "UTF-8", EncodeHintType.MARGIN to 4),
        )
        val background = if (inverted) 16.toByte() else 240.toByte()
        val foreground = if (inverted) 240.toByte() else 16.toByte()
        val frame = ByteArray(frameWidth * frameHeight) { background }
        val offsetX = (frameWidth - matrix.width) / 2
        val offsetY = (frameHeight - matrix.height) / 2
        for (y in 0 until matrix.height) {
            val rowOffset = (offsetY + y) * frameWidth + offsetX
            for (x in 0 until matrix.width) {
                if (matrix.get(x, y)) {
                    frame[rowOffset + x] = foreground
                }
            }
        }
        return frame
    }

    private fun addRowPadding(
        tight: ByteArray,
        width: Int,
        height: Int,
        rowStride: Int,
        omitLastRowPadding: Boolean = false,
    ): ByteArray {
        val totalSize = if (omitLastRowPadding) {
            (height - 1) * rowStride + width
        } else {
            height * rowStride
        }
        val padded = ByteArray(totalSize) { 0x55 }
        for (y in 0 until height) {
            System.arraycopy(tight, y * width, padded, y * rowStride, width)
        }
        return padded
    }

    private fun rotateClockwise(src: ByteArray, width: Int, height: Int, degrees: Int): Triple<ByteArray, Int, Int> {
        val normalized = QrFrameDecoder.normalizeLuma(src, width, height, width, degrees)
        return Triple(normalized.bytes, normalized.width, normalized.height)
    }

    @Test
    fun `decodes an upright pairing QR code and parses cleanly`() {
        val link = samplePairingLink()
        val luma = renderQrLuma(link)

        val decoded = decoder.decodeLuma(luma, width = 360, height = 360, rowStride = 360, rotationDegrees = 0)

        assertThat(decoded).isEqualTo(link)
        val parsed = PairingLink.parse(decoded!!, now)
        assertThat(parsed).isInstanceOf(PairingLinkResult.Valid::class.java)
    }

    @Test
    fun `decodes frames with rowStride greater than width including tight last row`() {
        val link = samplePairingLink()
        val tight = renderQrLuma(link, frameWidth = 360, frameHeight = 320, qrSize = 280)

        val fullPadded = addRowPadding(tight, width = 360, height = 320, rowStride = 416, omitLastRowPadding = false)
        assertThat(decoder.decodeLuma(fullPadded, width = 360, height = 320, rowStride = 416, rotationDegrees = 0))
            .isEqualTo(link)

        val trimmedLastRow = addRowPadding(tight, width = 360, height = 320, rowStride = 416, omitLastRowPadding = true)
        assertThat(decoder.decodeLuma(trimmedLastRow, width = 360, height = 320, rowStride = 416, rotationDegrees = 0))
            .isEqualTo(link)
    }

    @Test
    fun `normalizeLuma restores exact pixel positions for 90 180 and 270 degree rotations on non-square padded frames`() {
        val uprightWidth = 4
        val uprightHeight = 3
        val upright = ByteArray(uprightWidth * uprightHeight) { (it + 1).toByte() }

        for (sensorRotationNeeded in listOf(0, 90, 180, 270)) {
            val inverseRotation = (360 - sensorRotationNeeded) % 360
            val (sensorTight, sensorW, sensorH) = rotateClockwise(upright, uprightWidth, uprightHeight, inverseRotation)
            val sensorPadded = addRowPadding(sensorTight, sensorW, sensorH, rowStride = sensorW + 3, omitLastRowPadding = true)

            val restored = QrFrameDecoder.normalizeLuma(
                sensorPadded,
                width = sensorW,
                height = sensorH,
                rowStride = sensorW + 3,
                rotationDegrees = sensorRotationNeeded,
            )

            assertThat(restored.width).isEqualTo(uprightWidth)
            assertThat(restored.height).isEqualTo(uprightHeight)
            assertThat(restored.bytes).isEqualTo(upright)
        }
    }

    @Test
    fun `decodes pairing QR codes rotated by 90 180 270 and negative angles with row padding`() {
        val link = samplePairingLink()
        val uprightWidth = 340
        val uprightHeight = 400
        val upright = renderQrLuma(link, frameWidth = uprightWidth, frameHeight = uprightHeight, qrSize = 300)

        for (rotationDegrees in listOf(90, 180, 270, -90, 360)) {
            val normalizedRot = ((rotationDegrees % 360) + 360) % 360
            val inverseRot = (360 - normalizedRot) % 360
            val (sensorTight, sensorW, sensorH) = rotateClockwise(upright, uprightWidth, uprightHeight, inverseRot)
            val rowStride = sensorW + 48
            val sensorPadded = addRowPadding(sensorTight, sensorW, sensorH, rowStride = rowStride, omitLastRowPadding = true)

            val decoded = decoder.decodeLuma(
                sensorPadded,
                width = sensorW,
                height = sensorH,
                rowStride = rowStride,
                rotationDegrees = rotationDegrees,
            )

            assertThat(decoded).isEqualTo(link)
        }
    }

    @Test
    fun `decodes dark-mode inverted white-on-black QR codes`() {
        val link = samplePairingLink()
        val inverted = renderQrLuma(link, frameWidth = 360, frameHeight = 360, qrSize = 300, inverted = true)

        val decoded = decoder.decodeLuma(inverted, width = 360, height = 360, rowStride = 360, rotationDegrees = 0)

        assertThat(decoded).isEqualTo(link)

        val (rotated, rotW, rotH) = rotateClockwise(inverted, 360, 360, 270)
        val decodedRotated = decoder.decodeLuma(rotated, width = rotW, height = rotH, rowStride = rotW, rotationDegrees = 90)
        assertThat(decodedRotated).isEqualTo(link)
    }

    @Test
    fun `returns null without throwing on blank noise and malformed buffers`() {
        val blankWhite = ByteArray(320 * 240) { 255.toByte() }
        assertThat(decoder.decodeLuma(blankWhite, 320, 240, 320, 0)).isNull()

        val blankBlack = ByteArray(320 * 240) { 0 }
        assertThat(decoder.decodeLuma(blankBlack, 320, 240, 320, 90)).isNull()

        val noise = ByteArray(320 * 240)
        Random(42L).nextBytes(noise)
        assertThat(decoder.decodeLuma(noise, 320, 240, 320, 180)).isNull()

        assertThat(decoder.decodeLuma(ByteArray(0), 0, 0, 0, 0)).isNull()
        assertThat(decoder.decodeLuma(ByteArray(100), 10, 10, 8, 0)).isNull()
        assertThat(decoder.decodeLuma(ByteArray(50), 10, 10, 10, 0)).isNull()
        assertThat(decoder.decodeLuma(ByteArray(100), -1, 10, 10, 0)).isNull()
    }

    @Test
    fun `decodes UTF-8 payloads and reuses a single decoder across mixed frames`() {
        val utf8Payload = "lokalbot://pair?name=Stevan-ČĆŽŠĐ-日本語"
        val upright = renderQrLuma(utf8Payload, frameWidth = 320, frameHeight = 320, qrSize = 260)
        val inverted = renderQrLuma(utf8Payload, frameWidth = 320, frameHeight = 320, qrSize = 260, inverted = true)
        val blank = ByteArray(320 * 320) { 200.toByte() }

        val sharedDecoder = QrFrameDecoder()
        assertThat(sharedDecoder.decodeLuma(blank, 320, 320, 320, 0)).isNull()
        assertThat(sharedDecoder.decodeLuma(upright, 320, 320, 320, 0)).isEqualTo(utf8Payload)
        assertThat(sharedDecoder.decodeLuma(blank, 320, 320, 320, 90)).isNull()
        assertThat(sharedDecoder.decodeLuma(inverted, 320, 320, 320, 0)).isEqualTo(utf8Payload)
        assertThat(sharedDecoder.decodeLuma(upright, 320, 320, 320, 180)).isEqualTo(utf8Payload)
    }
}
