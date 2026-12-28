package me.dotenv.lokalbot.companion.data

import java.time.LocalDate
import java.time.ZoneId

internal class ReloadGate(day: LocalDate, zone: ZoneId) {
    private var shown = day to zone
    private var owed = false

    fun syncFailed() {
        owed = true
    }

    fun syncSucceeded(changed: Boolean, day: LocalDate, zone: ZoneId): Boolean {
        val reload = changed || owed || shown != day to zone
        shown = day to zone
        owed = false
        return reload
    }
}
