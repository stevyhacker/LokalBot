package me.dotenv.lokalbot.companion.security

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import java.io.File
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.delay

class DeviceKeyVault(
    private val file: File,
    private val alias: String = "me.dotenv.lokalbot.device-key-wrap",
    private val keyProvider: (() -> SecretKey)? = null,
    private val keyEraser: (() -> Unit)? = null,
    private val keyGenerator: ((Boolean) -> SecretKey)? = null,
) {
    internal class UnreadableKey(cause: Throwable) : Exception("Device key cannot be recovered", cause)
    private class InvalidEnvelope(message: String) : IllegalArgumentException(message)

    private val lock = Any()

    internal suspend fun loadIdentity(generate: () -> ByteArray): ByteArray {
        var retried = false
        while (true) {
            try {
                return loadOrCreate(generate)
            } catch (e: Exception) {
                when (e) {
                    is InvalidEnvelope, is AEADBadTagException, is KeyPermanentlyInvalidatedException ->
                        throw UnreadableKey(e)
                    is ProviderException, is GeneralSecurityException -> {
                        if (retried) throw e
                        retried = true
                        delay(250)
                    }
                    else -> throw e
                }
            }
        }
    }

    fun loadOrCreate(generate: () -> ByteArray): ByteArray = synchronized(lock) {
        loadUnlocked()?.let { return it }
        val key = generate()
        storeUnlocked(key)
        return key
    }

    fun load(): ByteArray? = synchronized(lock) {
        loadUnlocked()
    }

    fun store(privateKey: ByteArray) = synchronized(lock) {
        storeUnlocked(privateKey)
    }

    fun erase() = synchronized(lock) {
        file.delete()
        val eraser = keyEraser
        if (eraser != null) {
            runCatching { eraser() }
        } else {
            runCatching { keyStore().deleteEntry(alias) }
        }
    }

    private fun loadUnlocked(): ByteArray? {
        if (!file.exists()) return null
        val (iv, ciphertext) = unpackEnvelope(file.readBytes())
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, wrappingKey(), GCMParameterSpec(128, iv))
        return cipher.doFinal(ciphertext)
    }

    private fun storeUnlocked(privateKey: ByteArray) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, wrappingKey())
        val iv = cipher.iv
        val sealed = cipher.doFinal(privateKey)
        val parent = file.parentFile
        parent?.mkdirs()
        val temp = File.createTempFile("${file.name}.", ".tmp", parent)
        try {
            temp.writeBytes(packEnvelope(iv, sealed))
            try {
                Files.move(
                    temp.toPath(),
                    file.toPath(),
                    StandardCopyOption.REPLACE_EXISTING,
                    StandardCopyOption.ATOMIC_MOVE,
                )
            } catch (_: AtomicMoveNotSupportedException) {
                Files.move(temp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
        } catch (error: Throwable) {
            temp.delete()
            throw error
        }
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    private fun wrappingKey(): SecretKey {
        keyProvider?.let { return it() }
        val customGenerator = keyGenerator
        if (customGenerator != null) {
            return generateWithStrongBoxFallback(customGenerator)
        }
        (keyStore().getKey(alias, null) as? SecretKey)?.let { return it }
        return generateWithStrongBoxFallback(::generateWrappingKey)
    }

    private fun generateWithStrongBoxFallback(generate: (Boolean) -> SecretKey): SecretKey = try {
        generate(true)
    } catch (_: StrongBoxUnavailableException) {
        generate(false)
    } catch (_: ProviderException) {
        generate(false)
    }

    private fun generateWrappingKey(strongBox: Boolean): SecretKey {
        val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)
            .setIsStrongBoxBacked(strongBox)
            .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE).run {
            init(spec)
            generateKey()
        }
    }

    internal companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val FORMAT: Byte = 1

        fun packEnvelope(iv: ByteArray, ciphertext: ByteArray): ByteArray {
            require(iv.isNotEmpty() && iv.size <= 255) { "Invalid device key IV length" }
            require(ciphertext.isNotEmpty()) { "Empty device key ciphertext" }
            return byteArrayOf(FORMAT, iv.size.toByte()) + iv + ciphertext
        }

        fun unpackEnvelope(bytes: ByteArray): Pair<ByteArray, ByteArray> {
            if (bytes.size <= 2 || bytes[0] != FORMAT) throw InvalidEnvelope("Unknown device key format")
            val ivLength = bytes[1].toInt() and 0xFF
            if (ivLength == 0 || 2 + ivLength >= bytes.size) throw InvalidEnvelope("Corrupt device key envelope")
            return bytes.copyOfRange(2, 2 + ivLength) to bytes.copyOfRange(2 + ivLength, bytes.size)
        }
    }
}
