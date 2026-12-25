package me.dotenv.lokalbot.companion.ui.format

import android.app.Application
import android.content.res.Configuration
import android.content.res.Resources
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.google.common.truth.Truth.assertThat
import com.google.common.truth.Truth.assertWithMessage
import java.text.Bidi
import java.time.LocalDate
import java.time.ZoneOffset
import java.util.Locale
import me.dotenv.lokalbot.companion.R
import me.dotenv.lokalbot.companion.ui.inAppScript
import org.junit.Test
import org.junit.runner.RunWith
import org.xmlpull.v1.XmlPullParser

@RunWith(AndroidJUnit4::class)
class LocalizationTest {
    private val application = ApplicationProvider.getApplicationContext<Application>()
    private val argument = Regex("%(?:(\\d+)\\$)?([sd])")

    private fun resources(language: String): Resources {
        val configuration = Configuration(application.resources.configuration)
        configuration.setLocale(Locale.forLanguageTag(language))
        return application.createConfigurationContext(configuration).resources
    }

    private fun offeredLanguages(): List<String> = buildList {
        val parser = application.resources.getXml(R.xml.locales_config)
        while (parser.next() != XmlPullParser.END_DOCUMENT) {
            if (parser.eventType == XmlPullParser.START_TAG && parser.name == "locale") add(parser.getAttributeValue(0))
        }
    }

    private fun ids(type: Class<*>): Map<String, Int> = type.fields.associate { it.name to it.getInt(null) }

    private fun sampleArguments(text: String): Array<Any> {
        val kinds = argument.findAll(text).associate { (it.groupValues[1].toIntOrNull() ?: 1) to it.groupValues[2] }
        return Array(kinds.keys.maxOrNull() ?: 0) { index -> if (kinds[index + 1] == "d") 1234 + index else "Ana$index" }
    }

    private fun assertFills(label: String, raw: String, filled: String) {
        assertWithMessage("$label: $filled").that(argument.containsMatchIn(filled)).isFalse()
        for (value in sampleArguments(raw).filterIsInstance<String>()) assertWithMessage(label).that(filled).contains(value)
    }

    @Test
    fun `every offered language fills in every text`() {
        val languages = offeredLanguages()
        assertThat(languages).hasSize(23)
        for (language in languages) {
            val resources = resources(language)
            for ((name, id) in ids(R.string::class.java)) {
                val raw = resources.getString(id)
                assertFills("$language $name", raw, resources.getString(id, *sampleArguments(raw)))
            }
            for ((name, id) in ids(R.plurals::class.java)) for (count in listOf(0, 1, 2, 3, 5, 11, 21, 100, 1_000_000)) {
                val raw = resources.getQuantityString(id, count)
                assertFills("$language $name $count", raw, resources.getQuantityString(id, count, *sampleArguments(raw)))
            }
        }
    }

    @Test
    fun `phones find their language, and the rest read English`() {
        fun today(language: String) = resources(language).getString(R.string.nav_today)
        assertThat(today("de-AT")).isEqualTo("Heute")
        assertThat(today("id-ID")).isEqualTo("Hari ini")
        assertThat(today("zh-TW")).isEqualTo(today("zh-Hant"))
        assertThat(today("zh-CN")).isEqualTo(today("zh-Hans"))
        assertThat(today("ar-EG")).isEqualTo(today("ar"))
        assertThat(today("fi-FI")).isEqualTo("Today")
    }

    @Test
    fun `Serbian and Montenegrin phones read Latin script, dates included`() {
        for (tag in listOf("sr-Latn-ME", "sr-Latn-RS", "sr-RS", "sr-Cyrl-RS")) {
            assertWithMessage(tag).that(resources(tag).getString(R.string.nav_today)).isEqualTo("Danas")
            val formats = Formats(Locale.forLanguageTag(tag).inAppScript(), ZoneOffset.UTC)
            assertWithMessage(tag).that(formats.shortDay("2026-10-30")).contains("pet")
            assertWithMessage(tag).that(formats.shortDay("2026-10-30")).contains("okt")
        }
    }

    @Test
    fun `Arabic and Urdu texts read from the right, even when they start with a name`() {
        for (language in listOf("ar", "ur")) {
            val resources = resources(language)
            for ((name, id) in ids(R.string::class.java)) {
                val text = resources.getString(id).let { resources.getString(id, *sampleArguments(it)) }
                val bidi = Bidi(text, Bidi.DIRECTION_DEFAULT_LEFT_TO_RIGHT)
                val rightToLeft = text.any { Character.getDirectionality(it) == Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC }
                if (rightToLeft) assertWithMessage("$language $name: $text").that(bidi.baseIsLeftToRight()).isFalse()
            }
        }
    }

    @Test
    fun `dates and counts use the same digits`() {
        val locale = Locale.forLanguageTag("ar-EG")
        val formats = Formats(locale, ZoneOffset.UTC)
        val digits = formats.dayNumber(LocalDate.of(2026, 10, 30))
        assertThat(digits).isEqualTo(String.format(locale, "%d", 30))
    }

    @Test
    fun `counts use the plural form of the language`() {
        fun meetings(language: String, count: Int) = resources(language).getQuantityString(R.plurals.meetings_count, count, count)
        assertThat(listOf(1, 3, 5, 21).map { meetings("sr-Latn", it) }).containsExactly("1 sastanak", "3 sastanka", "5 sastanaka", "21 sastanak").inOrder()
        assertThat(listOf(1, 3, 5, 21).map { meetings("ru", it) }).containsExactly("1 встреча", "3 встречи", "5 встреч", "21 встреча").inOrder()
    }
}
