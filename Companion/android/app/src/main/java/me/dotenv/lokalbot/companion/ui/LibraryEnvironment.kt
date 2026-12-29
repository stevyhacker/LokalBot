package me.dotenv.lokalbot.companion.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalResources
import java.time.ZoneId
import java.util.Locale
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.ui.format.FormatWords
import me.dotenv.lokalbot.companion.ui.format.Formats

val LocalFormats = staticCompositionLocalOf<Formats> { error("Formats not provided") }

@Composable
fun rememberFormats(zone: ZoneId): Formats {
    val locale = LocalConfiguration.current.locales[0].inAppScript()
    val resources = LocalResources.current
    return remember(locale, zone, resources) {
        Formats(
            locale = locale,
            zone = zone,
            words = FormatWords(
                today = resources.getString(R.string.day_today),
                yesterday = resources.getString(R.string.day_yesterday),
                tomorrow = resources.getString(R.string.day_tomorrow),
                justNow = resources.getString(R.string.time_just_now),
                minutesAgo = { resources.getString(R.string.time_minutes_ago, it) },
                hoursAgo = { resources.getString(R.string.time_hours_ago, it) },
                underMinute = resources.getString(R.string.duration_under_minute),
                minutes = { resources.getString(R.string.duration_minutes, it) },
                hoursMinutes = { hours, minutes -> resources.getString(R.string.duration_hours_minutes, hours, minutes) },
                meetingMinutes = { resources.getString(R.string.meeting_duration_minutes, it) },
                meetingHours = { resources.getString(R.string.meeting_duration_hours, it) },
                meetingHoursMinutes = { hours, minutes ->
                    resources.getString(R.string.meeting_duration_hours_minutes, hours, minutes)
                },
            ),
        )
    }
}

internal fun Locale.inAppScript(): Locale =
    if (language == "sr") Locale.Builder().setLocale(this).setScript("Latn").build() else this
