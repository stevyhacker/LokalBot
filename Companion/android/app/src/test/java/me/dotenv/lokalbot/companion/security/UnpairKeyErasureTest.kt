package me.dotenv.lokalbot.companion.security

import androidx.test.core.app.ApplicationProvider
import com.google.common.truth.Truth.assertThat
import java.io.File
import java.nio.file.Files
import java.security.GeneralSecurityException
import java.security.ProviderException
import javax.crypto.AEADBadTagException
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import me.dotenv.lokalbot.companion.AppContainer
import me.dotenv.lokalbot.companion.AppPreferences
import me.dotenv.lokalbot.companion.LibraryMode
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class UnpairKeyErasureTest {

    private fun testKey(): SecretKeySpec = SecretKeySpec(ByteArray(32) { (it + 7).toByte() }, "AES")

    @Test
    fun `revocation with held recordings still erases key vault and resets device id`() = runBlocking {
        val dir = Files.createTempDirectory("unpair-held").toFile()
        try {
            val preferences = AppPreferences(ApplicationProvider.getApplicationContext())
            preferences.setMode(LibraryMode.Paired)
            val originalId = preferences.deviceId()

            val keyFile = File(dir, "device-key.bin")
            val dbFile = File(dir, "companion.sqlite").apply { writeText("held-recording-db") }
            val recordingsDir = File(dir, "recordings").apply {
                mkdirs()
                File(this, "unsent.aac").writeBytes(byteArrayOf(1, 2, 3))
            }
            var keystoreErased = false
            val vault = DeviceKeyVault(keyFile, keyProvider = { testKey() }, keyEraser = { keystoreErased = true })
            val originalKey = ByteArray(32) { (it + 1).toByte() }
            vault.store(originalKey)

            AppContainer.eraseAfterRevocation(
                hasHeldRecordings = true,
                keyVault = vault,
                preferences = preferences,
                databaseFile = dbFile,
                recordingsDir = recordingsDir,
            )

            assertThat(keystoreErased).isTrue()
            assertThat(keyFile.exists()).isFalse()
            assertThat(vault.load()).isNull()
            assertThat(preferences.mode.first()).isEqualTo(LibraryMode.None)
            assertThat(preferences.deviceId()).isNotEqualTo(originalId)
            assertThat(dbFile.exists()).isTrue()
            assertThat(File(recordingsDir, "unsent.aac").exists()).isTrue()
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `revocation without held recordings erases database, recordings, key vault and device id`() = runBlocking {
        val dir = Files.createTempDirectory("unpair-empty").toFile()
        try {
            val preferences = AppPreferences(ApplicationProvider.getApplicationContext())
            preferences.setMode(LibraryMode.Paired)
            val originalId = preferences.deviceId()

            val keyFile = File(dir, "device-key.bin")
            val dbFile = File(dir, "companion.sqlite").apply { writeText("db") }
            val walFile = File(dir, "companion.sqlite-wal").apply { writeText("wal") }
            val recordingsDir = File(dir, "recordings").apply { mkdirs() }
            val vault = DeviceKeyVault(keyFile, keyProvider = { testKey() }, keyEraser = {})
            vault.store(ByteArray(32) { 5 })

            AppContainer.eraseAfterRevocation(
                hasHeldRecordings = false,
                keyVault = vault,
                preferences = preferences,
                databaseFile = dbFile,
                recordingsDir = recordingsDir,
            )

            assertThat(keyFile.exists()).isFalse()
            assertThat(dbFile.exists()).isFalse()
            assertThat(walFile.exists()).isFalse()
            assertThat(recordingsDir.exists()).isFalse()
            assertThat(preferences.mode.first()).isEqualTo(LibraryMode.None)
            assertThat(preferences.deviceId()).isNotEqualTo(originalId)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `transient vault failures preserve identity and allow a later retry`() = runBlocking {
        val dir = Files.createTempDirectory("paired-retry").toFile()
        try {
            val file = File(dir, "device-key.bin")
            val secret = ByteArray(32) { 17 }
            DeviceKeyVault(file, keyProvider = { testKey() }).store(secret)
            val before = file.readBytes()
            for (failure in listOf(ProviderException("busy"), GeneralSecurityException("locked"), IllegalArgumentException())) {
                val blocked = DeviceKeyVault(file, keyProvider = { throw failure })
                val result = runCatching { blocked.loadIdentity { error("must not replace") } }
                assertThat(result.exceptionOrNull()).isSameInstanceAs(failure)
                assertThat(file.readBytes()).isEqualTo(before)
            }
            var calls = 0
            val vault = DeviceKeyVault(file, keyProvider = {
                if (++calls == 1) throw ProviderException("busy")
                testKey()
            })
            assertThat(vault.loadIdentity { error("must not replace") }).isEqualTo(secret)
            assertThat(calls).isEqualTo(2)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun `corrupted device key triggers recovery instead of bricking paired mode`() = runBlocking {
        val dir = Files.createTempDirectory("unpair-corrupt").toFile()
        try {
            val preferences = AppPreferences(ApplicationProvider.getApplicationContext())
            preferences.setMode(LibraryMode.Paired)
            val originalId = preferences.deviceId()

            val keyFile = File(dir, "device-key.bin")
            val dbFile = File(dir, "companion.sqlite").apply { writeText("db") }
            val recordingsDir = File(dir, "recordings").apply { mkdirs() }
            val vault = DeviceKeyVault(keyFile, keyProvider = { testKey() }, keyEraser = {})
            vault.store(ByteArray(32) { 9 })

            val tampered = keyFile.readBytes()
            tampered[tampered.lastIndex] = (tampered.last().toInt() xor 0xFF).toByte()
            keyFile.writeBytes(tampered)

            val thrown = runCatching { vault.loadIdentity { error("must not replace") } }.exceptionOrNull()
            assertThat(thrown).isInstanceOf(DeviceKeyVault.UnreadableKey::class.java)
            assertThat(thrown?.cause).isInstanceOf(AEADBadTagException::class.java)
            keyFile.writeBytes(byteArrayOf(1, 0))
            val malformed = runCatching { vault.loadIdentity { error("must not replace") } }.exceptionOrNull()
            assertThat(malformed).isInstanceOf(DeviceKeyVault.UnreadableKey::class.java)

            AppContainer.eraseAfterRevocation(
                hasHeldRecordings = false,
                keyVault = vault,
                preferences = preferences,
                databaseFile = dbFile,
                recordingsDir = recordingsDir,
            )

            assertThat(preferences.mode.first()).isEqualTo(LibraryMode.None)
            assertThat(preferences.deviceId()).isNotEqualTo(originalId)
            val freshKey = ByteArray(32) { 42 }
            assertThat(vault.loadOrCreate { freshKey }).isEqualTo(freshKey)
        } finally {
            dir.deleteRecursively()
        }
    }
}
