package me.dotenv.lokalbot.companion.pairing

import java.net.URLDecoder
import java.security.MessageDigest
import java.time.Instant
import java.util.Base64
import kotlinx.serialization.Serializable
import me.dotenv.lokalbot.companion.data.model.RecordJson

private const val EXPIRY_GRACE_SECONDS = 120L

@Serializable
data class PairingPayload(
    val v: Int = 1,
    val macName: String,
    val macKey: String,
    val addrs: List<String> = emptyList(),
    val port: Int = 17890,
    val pid: String,
    val psk: String,
    val exp: Long,
) {
    fun isExpired(now: Instant): Boolean = now.epochSecond > exp + EXPIRY_GRACE_SECONDS

    val fingerprint: String get() = keyFingerprint(Base64.getUrlDecoder().decode(macKey))
}

sealed interface PairingLinkResult {
    data class Valid(val payload: PairingPayload, val link: String) : PairingLinkResult
    data object NotALink : PairingLinkResult
    data object Unsupported : PairingLinkResult
    data object Expired : PairingLinkResult
    data object DisallowedAddress : PairingLinkResult
}

object PairingLink {
    private const val PREFIX = "lokalbot://pair"

    fun extractLink(text: String): String? {
        val trimmed = text.trim()
        val start = trimmed.indexOf(PREFIX, ignoreCase = true)
        if (start < 0) return null
        val tail = trimmed.substring(start + PREFIX.length).takeWhile { !it.isWhitespace() }
        return PREFIX + tail
    }

    fun parse(text: String, now: Instant): PairingLinkResult {
        val link = extractLink(text) ?: return PairingLinkResult.NotALink
        val data = link.substringAfter('?', "").split('&')
            .firstOrNull { it.startsWith("d=") }?.removePrefix("d=")
            ?.let { runCatching { URLDecoder.decode(it, "UTF-8") }.getOrNull() }
            ?: return PairingLinkResult.NotALink
        val payload = runCatching {
            RecordJson.decodeFromString(PairingPayload.serializer(), String(Base64.getUrlDecoder().decode(data), Charsets.UTF_8))
        }.getOrNull() ?: return PairingLinkResult.NotALink
        if (payload.v != 1) return PairingLinkResult.Unsupported
        val validKeys = runCatching {
            Base64.getUrlDecoder().decode(payload.macKey).size == 32 &&
                Base64.getUrlDecoder().decode(payload.psk).size == 32 &&
                Base64.getUrlDecoder().decode(payload.pid).size == 16
        }.getOrDefault(false)
        if (!validKeys) return PairingLinkResult.NotALink
        if (payload.addrs.any { !isAllowedAddress(it) }) return PairingLinkResult.DisallowedAddress
        if (payload.isExpired(now)) return PairingLinkResult.Expired
        return PairingLinkResult.Valid(payload, link)
    }

    fun isAllowedAddress(address: String): Boolean {
        val host = extractHost(address) ?: return false
        val bare = if (host.endsWith('.')) host.dropLast(1) else host
        if (bare.isEmpty() || bare.endsWith('.')) return false
        parseIpv4(bare)?.let { return isAllowedIpv4(it) }
        parseIpv6(bare)?.let { return isAllowedIpv6(it) }
        return isAllowedLocalHostname(bare)
    }

    private fun extractHost(address: String): String? {
        val trimmed = address.trim()
        if (trimmed.isEmpty()) return null
        if (trimmed.startsWith('[')) {
            val close = trimmed.indexOf(']')
            if (close <= 1) return null
            val host = trimmed.substring(1, close)
            if (parseIpv6(host) == null) return null
            val rest = trimmed.substring(close + 1)
            if (rest.isNotEmpty()) {
                if (!rest.startsWith(':') || rest.substring(1).toUShortOrNull() == null) return null
            }
            return host
        }
        if (parseIpv4(trimmed) != null || parseIpv6(trimmed) != null) return trimmed
        val colon = trimmed.lastIndexOf(':')
        if (colon >= 0) {
            val host = trimmed.substring(0, colon)
            val port = trimmed.substring(colon + 1)
            if (host.isEmpty() || ':' in host || port.toUShortOrNull() == null) return null
            return host
        }
        return trimmed
    }

    private fun parseIpv4(host: String): IntArray? {
        val parts = host.split('.')
        if (parts.size != 4) return null
        val octets = IntArray(4)
        for (i in 0 until 4) {
            val part = parts[i]
            if (part.isEmpty() || part.length > 3 || (part.length > 1 && part[0] == '0')) return null
            if (!part.all { it in '0'..'9' }) return null
            val value = part.toIntOrNull() ?: return null
            if (value !in 0..255) return null
            octets[i] = value
        }
        return octets
    }

    private fun parseIpv6(host: String): ByteArray? {
        if (host.isEmpty() || '%' in host || ':' !in host) return null
        val doubleColon = host.indexOf("::")
        if (doubleColon >= 0 && host.indexOf("::", doubleColon + 2) >= 0) return null
        val leftPart = if (doubleColon >= 0) host.substring(0, doubleColon) else host
        val rightPart = if (doubleColon >= 0) host.substring(doubleColon + 2) else null
        val leftTokens = if (leftPart.isEmpty()) emptyList() else leftPart.split(':')
        val rightTokens = if (rightPart.isNullOrEmpty()) emptyList() else rightPart.split(':')
        val leftGroups = mutableListOf<Int>()
        val rightGroups = mutableListOf<Int>()

        fun appendGroups(tokens: List<String>, target: MutableList<Int>, allowIpv4Tail: Boolean): Boolean {
            for ((idx, token) in tokens.withIndex()) {
                if (token.isEmpty()) return false
                if ('.' in token) {
                    if (!allowIpv4Tail || idx != tokens.lastIndex) return false
                    val v4 = parseIpv4(token) ?: return false
                    target += (v4[0] shl 8) or v4[1]
                    target += (v4[2] shl 8) or v4[3]
                } else {
                    if (token.length > 4 || !token.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) return false
                    target += token.toInt(16)
                }
            }
            return true
        }

        if (!appendGroups(leftTokens, leftGroups, allowIpv4Tail = rightPart == null)) return null
        if (!appendGroups(rightTokens, rightGroups, allowIpv4Tail = true)) return null

        val total = leftGroups.size + rightGroups.size
        val missing = if (doubleColon >= 0) {
            if (total >= 8) return null
            8 - total
        } else {
            if (total != 8) return null
            0
        }
        val bytes = ByteArray(16)
        var offset = 0
        for (group in leftGroups) {
            bytes[offset++] = (group ushr 8).toByte()
            bytes[offset++] = (group and 0xff).toByte()
        }
        offset += missing * 2
        for (group in rightGroups) {
            bytes[offset++] = (group ushr 8).toByte()
            bytes[offset++] = (group and 0xff).toByte()
        }
        return bytes
    }

    private fun isAllowedIpv4(octets: IntArray): Boolean {
        val a = octets[0]
        val b = octets[1]
        return a == 127 ||
            a == 10 ||
            (a == 172 && b in 16..31) ||
            (a == 192 && b == 168) ||
            (a == 169 && b == 254) ||
            (a == 100 && (b and 0xc0) == 64)
    }

    private fun isAllowedIpv6(bytes: ByteArray): Boolean {
        val isIpv4Mapped = (0 until 10).all { bytes[it].toInt() == 0 } &&
            (bytes[10].toInt() and 0xff) == 0xff &&
            (bytes[11].toInt() and 0xff) == 0xff
        if (isIpv4Mapped) {
            return isAllowedIpv4(
                intArrayOf(
                    bytes[12].toInt() and 0xff,
                    bytes[13].toInt() and 0xff,
                    bytes[14].toInt() and 0xff,
                    bytes[15].toInt() and 0xff,
                ),
            )
        }
        if ((0 until 15).all { bytes[it].toInt() == 0 } && bytes[15].toInt() == 1) return true
        val firstWord = ((bytes[0].toInt() and 0xff) shl 8) or (bytes[1].toInt() and 0xff)
        return (firstWord and 0xffc0) == 0xfe80 || (firstWord and 0xfe00) == 0xfc00
    }

    private fun isValidDnsLabel(label: String): Boolean =
        label.isNotEmpty() &&
            label.length <= 63 &&
            !label.startsWith('-') &&
            !label.endsWith('-') &&
            label.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' }

    private fun isAllowedLocalHostname(host: String): Boolean {
        if (host.length > 253) return false
        val lower = host.lowercase()
        if (lower == "localhost") return true
        val prefix = when {
            lower.endsWith(".local") -> lower.dropLast(".local".length)
            lower.endsWith(".ts.net") -> lower.dropLast(".ts.net".length)
            lower.endsWith(".home.arpa") -> lower.dropLast(".home.arpa".length)
            else -> return false
        }
        return prefix.isNotEmpty() && prefix.split('.').all(::isValidDnsLabel)
    }
}

fun keyFingerprint(publicKey: ByteArray): String =
    MessageDigest.getInstance("SHA-256").digest(publicKey).joinToString("") { "%02x".format(it) }.take(16)
