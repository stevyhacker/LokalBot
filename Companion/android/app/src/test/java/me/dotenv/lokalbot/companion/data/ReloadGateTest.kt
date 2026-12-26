package me.dotenv.lokalbot.companion.data

import com.google.common.truth.Truth.assertThat
import java.time.LocalDate
import java.time.ZoneId
import org.junit.Test

class ReloadGateTest {
    private val day = LocalDate.of(2026, 11, 10)
    private val zone = ZoneId.of("Europe/Podgorica")
    private val gate = ReloadGate(day, zone)

    @Test
    fun `syncs that change nothing never reload`() {
        repeat(20) { assertThat(gate.syncSucceeded(changed = false, day, zone)).isFalse() }
    }

    @Test
    fun `a sync that changed something reloads`() {
        assertThat(gate.syncSucceeded(changed = true, day, zone)).isTrue()
    }

    @Test
    fun `the first sync after a failed one reloads once`() {
        gate.syncFailed()
        assertThat(gate.syncSucceeded(changed = false, day, zone)).isTrue()
        assertThat(gate.syncSucceeded(changed = false, day, zone)).isFalse()
    }

    @Test
    fun `a new day reloads once`() {
        assertThat(gate.syncSucceeded(changed = false, day.plusDays(1), zone)).isTrue()
        assertThat(gate.syncSucceeded(changed = false, day.plusDays(1), zone)).isFalse()
    }

    @Test
    fun `a new time zone reloads once`() {
        val tokyo = ZoneId.of("Asia/Tokyo")
        assertThat(gate.syncSucceeded(changed = false, day, tokyo)).isTrue()
        assertThat(gate.syncSucceeded(changed = false, day, tokyo)).isFalse()
    }
}
