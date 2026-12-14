package me.dotenv.lokalbot.companion.security

import android.security.keystore.StrongBoxUnavailableException
import com.google.common.truth.Truth.assertThat
import java.io.File
import java.nio.file.Files
import java.security.ProviderException
import java.util.concurrent.Callable
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import javax.crypto.AEADBadTagException
import javax.crypto.spec.SecretKeySpec
import org.junit.Assert.assertThrows
import org.junit.Test

class DeviceKeyVaultTest {

    private fun testKey(): SecretKeySpec = SecretKeySpec(ByteArray(32) { (it + 1).toByte() }, "AES")

    @Test
    fun `loadOrCreate generates once then reloads the same private key`() {
        val dir = Files.createTempDirectory("device-key-vault").toFile()
        try {
            val file = File(dir, "device.key")
            val key = testKey()
            var erased = false
            val vault = DeviceKeyVault(file, keyProvider = { key }, keyEraser = { erased = true })

            assertThat(vault.load()).isNull()
            val expected = ByteArray(32) { (0xA0 + it).toByte() }
            var calls = 0
            val created = vault.loadOrCreate {
                calls += 1
                expected
            }
            assertThat(created).isEqualTo(expected)
            assertThat(calls).isEqualTo(1)
            assertThat(file.exists()).isTrue()

            val reloaded = vault.loadOrCreate {
                calls += 1
                ByteArray(32)
            }
            assertThat(reloaded).isEqualTo(expected)
            assertThat(calls).isEqualTo(1)

            vault.erase()
            assertThat(erased).isTrue()
            assertThat(file.exists()).isFalse()
            assertThat(vault.load()).isNull()
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `tampered ciphertext is rejected by GCM tag verification`() {
        val dir = Files.createTempDirectory("device-key-vault-tamper").toFile()
        try {
            val file = File(dir, "device.key")
            val key = testKey()
            val vault = DeviceKeyVault(file, keyProvider = { key })
            vault.store(ByteArray(32) { it.toByte() })

            val corrupted = file.readBytes()
            corrupted[corrupted.lastIndex] = (corrupted.last().toInt() xor 0xFF).toByte()
            file.writeBytes(corrupted)

            assertThrows(AEADBadTagException::class.java) {
                vault.load()
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `envelope handles high-bit iv lengths and rejects malformed headers`() {
        val longIv = ByteArray(130) { it.toByte() }
        val body = byteArrayOf(1, 2, 3, 4)
        val packed = DeviceKeyVault.packEnvelope(longIv, body)
        val (unpackedIv, unpackedBody) = DeviceKeyVault.unpackEnvelope(packed)
        assertThat(unpackedIv).isEqualTo(longIv)
        assertThat(unpackedBody).isEqualTo(body)

        assertThrows(IllegalArgumentException::class.java) {
            DeviceKeyVault.unpackEnvelope(byteArrayOf(1, 12))
        }
        assertThrows(IllegalArgumentException::class.java) {
            DeviceKeyVault.unpackEnvelope(byteArrayOf(9, 12) + ByteArray(20))
        }
        assertThrows(IllegalArgumentException::class.java) {
            DeviceKeyVault.unpackEnvelope(byteArrayOf(1, 0, 5, 6))
        }
        assertThrows(IllegalArgumentException::class.java) {
            DeviceKeyVault.unpackEnvelope(byteArrayOf(1, 20) + ByteArray(10))
        }
        assertThrows(IllegalArgumentException::class.java) {
            DeviceKeyVault.unpackEnvelope(byteArrayOf(1, 4, 1, 2, 3, 4))
        }
    }

    @Test
    fun `strongbox fallback handles ProviderException as well as StrongBoxUnavailableException`() {
        val dir = Files.createTempDirectory("device-key-vault-strongbox").toFile()
        try {
            val attempts = mutableListOf<Boolean>()
            val key = testKey()
            val providerVault = DeviceKeyVault(
                File(dir, "provider.key"),
                keyGenerator = { strongBox ->
                    attempts += strongBox
                    if (strongBox) throw ProviderException("StrongBox HAL rejected keygen")
                    key
                },
            )
            val secret = ByteArray(32) { (it + 3).toByte() }
            assertThat(providerVault.loadOrCreate { secret }).isEqualTo(secret)
            assertThat(attempts).containsExactly(true, false).inOrder()
            assertThat(providerVault.load()).isEqualTo(secret)

            attempts.clear()
            val unavailableVault = DeviceKeyVault(
                File(dir, "unavailable.key"),
                keyGenerator = { strongBox ->
                    attempts += strongBox
                    if (strongBox) throw StrongBoxUnavailableException("No StrongBox")
                    key
                },
            )
            assertThat(unavailableVault.loadOrCreate { secret }).isEqualTo(secret)
            assertThat(attempts).containsExactly(true, false).inOrder()
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `concurrent loadOrCreate and store serialize cleanly without leaving temp files`() {
        val dir = Files.createTempDirectory("device-key-vault-concurrent").toFile()
        val pool = Executors.newFixedThreadPool(8)
        try {
            val file = File(dir, "device.key")
            val key = testKey()
            val vault = DeviceKeyVault(file, keyProvider = { key })
            val gate = CountDownLatch(1)
            val calls = java.util.concurrent.atomic.AtomicInteger(0)
            val futures = (0 until 8).map { idx ->
                pool.submit(
                    Callable {
                        gate.await()
                        vault.loadOrCreate {
                            calls.incrementAndGet()
                            ByteArray(32) { (idx + it).toByte() }
                        }
                    },
                )
            }
            gate.countDown()
            val results = futures.map { it.get() }
            assertThat(calls.get()).isEqualTo(1)
            results.forEach { assertThat(it).isEqualTo(results.first()) }

            val storeGate = CountDownLatch(1)
            val storeFutures = (0 until 8).map { idx ->
                pool.submit {
                    storeGate.await()
                    repeat(10) { iter ->
                        vault.store(ByteArray(32) { (idx * 17 + iter + it).toByte() })
                    }
                }
            }
            storeGate.countDown()
            storeFutures.forEach { it.get() }

            assertThat(vault.load()).hasLength(32)
            assertThat(dir.listFiles()?.map { it.name }).containsExactly("device.key")
        } finally {
            pool.shutdownNow()
            dir.deleteRecursively()
        }
    }
}
