package me.dotenv.lokalbot.companion.ui.theme

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import com.google.common.truth.Truth.assertWithMessage
import org.junit.Test

class ContrastTest {
    private val themes = mapOf("light" to LokalBotTokens.Light, "dark" to LokalBotTokens.Dark)

    private fun contrast(text: Color, surface: Color): Float {
        val front = text.compositeOver(surface).luminance()
        val back = surface.luminance()
        return (maxOf(front, back) + 0.05f) / (minOf(front, back) + 0.05f)
    }

    private fun assertReadable(name: String, text: Color, surface: Color) =
        assertWithMessage(name).that(contrast(text, surface)).isAtLeast(4.5f)

    @Test
    fun `text buttons and links are readable on every surface`() {
        themes.forEach { (name, palette) ->
            val colors = lokalBotColorScheme(palette, dark = name == "dark")
            for (surface in listOf(palette.window, palette.sidebar, palette.elevated)) {
                assertReadable("$name primary", colors.primary, surface)
                assertReadable("$name primary on a panel", colors.primary, palette.groupFill.compositeOver(surface))
            }
            assertReadable("$name text on primary", colors.onPrimary, colors.primary)
        }
    }

    @Test
    fun `white is readable on filled buttons`() {
        themes.forEach { (name, palette) ->
            assertReadable("$name accent button", Color.White, palette.accentFill)
            assertReadable("$name Stop recording", Color.White, palette.recordingFill)
        }
    }
}
