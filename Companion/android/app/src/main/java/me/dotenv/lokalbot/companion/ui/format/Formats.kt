package me.dotenv.lokalbot.companion.ui.format

import android.text.format.DateFormat
import java.text.NumberFormat
import java.time.Duration
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.DecimalStyle
import java.time.temporal.ChronoUnit
import java.util.Locale
import me.dotenv.lokalbot.companion.data.formatOffset
import me.dotenv.lokalbot.companion.data.model.Meeting
import me.dotenv.lokalbot.companion.data.parseDayOrNull

data class FormatWords(
    val today: String = "Today",
    val yesterday: String = "Yesterday",
    val tomorrow: String = "Tomorrow",
    val justNow: String = "just now",
    val minutesAgo: (Long) -> String = { "$it min ago" },
    val hoursAgo: (Long) -> String = { "$it h ago" },
    val underMinute: String = "<1m",
    val minutes: (Long) -> String = { "${it}m" },
    val hoursMinutes: (Long, Long) -> String = { hours, minutes -> "${hours}h ${minutes}m" },
    val meetingMinutes: (Long) -> String = { "$it min" },
    val meetingHours: (Long) -> String = { "$it hr" },
    val meetingHoursMinutes: (Long, Long) -> String = { hours, minutes -> "$hours hr $minutes min" },
)

class Formats(
    val locale: Locale,
    val zone: ZoneId,
    private val words: FormatWords = FormatWords(),
) {
    private fun pattern(skeleton: String): DateTimeFormatter =
        DateTimeFormatter.ofPattern(DateFormat.getBestDateTimePattern(locale, skeleton), locale)
            .withDecimalStyle(DecimalStyle.of(locale))

    private val timeFormat by lazy { pattern("jmm") }
    private val longDayFormat by lazy { pattern("EEEEdMMMM") }
    private val longDayYearFormat by lazy { pattern("EEEEdMMMMy") }
    private val shortDayFormat by lazy { pattern("EEEdMMM") }
    private val weekdayFormat by lazy { pattern("EEE") }
    private val dayNumberFormat by lazy { pattern("d") }
    private val monthYearFormat by lazy { pattern("MMMMy") }

    private val numberFormat by lazy { NumberFormat.getIntegerInstance(locale) }

    fun number(value: Int): String = numberFormat.format(value)

    fun duration(seconds: Double): String {
        if (seconds > 0 && seconds < 60) return words.underMinute
        val minutes = (seconds / 60).toLong()
        return if (minutes >= 60) words.hoursMinutes(minutes / 60, minutes % 60) else words.minutes(minutes)
    }

    fun meetingDuration(seconds: Double): String? {
        if (seconds <= 0) return null
        val minutes = ((seconds + 30) / 60).toLong().coerceAtLeast(1)
        val rest = minutes % 60
        return when {
            minutes < 60 -> words.meetingMinutes(minutes)
            rest == 0L -> words.meetingHours(minutes / 60)
            else -> words.meetingHoursMinutes(minutes / 60, rest)
        }
    }

    fun time(instant: Instant, zone: ZoneId = this.zone): String = timeFormat.format(instant.atZone(zone))

    fun time(iso: String?, zone: ZoneId = this.zone): String = iso?.let(::parseInstant)?.let { time(it, zone) }.orEmpty()

    fun timeRange(start: String, end: String): String = "${time(start)}–${time(end)}"

    fun meetingTime(meeting: Meeting): String =
        time(meeting.startedAt, ZoneOffset.ofTotalSeconds(meeting.timeZoneOffsetMinutes * 60))

    fun dayLabel(date: LocalDate, today: LocalDate): String = when (date) {
        today -> words.today
        today.minusDays(1) -> words.yesterday
        else -> (if (date.year == today.year) longDayFormat else longDayYearFormat).format(date)
    }

    fun dayLabel(day: String, today: LocalDate): String = parseDayOrNull(day)?.let { dayLabel(it, today) } ?: day

    fun fullDate(date: LocalDate): String = longDayYearFormat.format(date)

    fun longDay(date: LocalDate): String = longDayFormat.format(date)

    fun shortDay(date: LocalDate): String = shortDayFormat.format(date)

    fun shortDay(day: String): String = parseDayOrNull(day)?.let(::shortDay) ?: day

    fun weekday(date: LocalDate): String = weekdayFormat.format(date)

    fun dayNumber(date: LocalDate): String = dayNumberFormat.format(date)

    fun monthYear(date: LocalDate): String = monthYearFormat.format(date)

    fun dueDay(day: String, today: LocalDate): String {
        val date = parseDayOrNull(day) ?: return day
        return when (date) {
            today -> words.today
            today.plusDays(1) -> words.tomorrow
            today.minusDays(1) -> words.yesterday
            else -> shortDay(date)
        }
    }

    fun meetingMeta(meeting: Meeting): String =
        listOfNotNull(meetingTime(meeting), meetingDuration(meeting.durationSeconds), meeting.appName).joinToString(" · ")

    fun recordingMeta(startedAt: String, durationSeconds: Double?, today: LocalDate): String {
        val start = parseInstant(startedAt)?.atZone(zone)
        val date = start?.toLocalDate()
        return listOfNotNull(
            date?.let {
                when (it) {
                    today -> words.today
                    today.minusDays(1) -> words.yesterday
                    else -> shortDay(it)
                }
            },
            start?.let { time(it.toInstant()) },
            durationSeconds?.let(::meetingDuration),
        ).joinToString(" · ")
    }

    fun ago(then: Instant, now: Instant): String {
        val elapsed = Duration.between(then, now)
        return when {
            elapsed.toMinutes() < 1 -> words.justNow
            elapsed.toMinutes() < 60 -> words.minutesAgo(elapsed.toMinutes())
            elapsed.toHours() < 12 -> words.hoursAgo(elapsed.toHours())
            else -> {
                val thenDay = then.atZone(zone).toLocalDate()
                val today = now.atZone(zone).toLocalDate()
                when {
                    thenDay == today -> time(then)
                    ChronoUnit.DAYS.between(thenDay, today) == 1L -> words.yesterday
                    else -> shortDay(thenDay)
                }
            }
        }
    }

    companion object {
        fun parseInstant(iso: String): Instant? = runCatching { Instant.parse(iso) }.getOrNull()

        fun offset(seconds: Double): String = formatOffset(seconds)

        fun isolated(text: String): String = "\u2068$text\u2069"
    }
}
