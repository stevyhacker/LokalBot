package me.dotenv.lokalbot.companion.ui.theme

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

data class LokalBotPalette(
    val accentFill: Color,
    val accentText: Color,
    val accentWash: Color,
    val attention: Color,
    val attentionText: Color,
    val attentionWash: Color,
    val success: Color,
    val successText: Color,
    val recording: Color,
    val recordingFill: Color,
    val recordingText: Color,
    val window: Color,
    val sidebar: Color,
    val elevated: Color,
    val textPrimary: Color,
    val textSupporting: Color,
    val separator: Color,
    val groupFill: Color,
    val groupStroke: Color,
    val chipFill: Color,
    val speakers: List<Color>,
)

object LokalBotTokens {
    val Light = LokalBotPalette(
        accentFill = Color(0xFF0C8275),
        accentText = Color(0xFF075F55),
        accentWash = Color(0x1F0C8275),
        attention = Color(0xFFFF9500),
        attentionText = Color(0xFF984C00),
        attentionWash = Color(0x1FFF9500),
        success = Color(0xFF28CD41),
        successText = Color(0xFF176F2C),
        recording = Color(0xFFFF3B30),
        recordingFill = Color(0xFFD70015),
        recordingText = Color(0xFFB60012),
        window = Color(0xFFFFFFFF),
        sidebar = Color(0xFFF2F2F3),
        elevated = Color(0xFFFFFFFF),
        textPrimary = Color(0xFF1D1D1F),
        textSupporting = Color(0xFF575757),
        separator = Color(0x1A000000),
        groupFill = Color(0x09000000),
        groupStroke = Color(0x12000000),
        chipFill = Color(0x0F000000),
        speakers = listOf(Color(0xFF075F55), Color(0xFF007AFF), Color(0xFFAF52DE), Color(0xFFFF2D55), Color(0xFFD9A400), Color(0xFF5856D6), Color(0xFFA2845E), Color(0xFF32ADE6)),
    )
    val Dark = LokalBotPalette(
        accentFill = Color(0xFF0C8275),
        accentText = Color(0xFF6EF2DC),
        accentWash = Color(0x1F6EF2DC),
        attention = Color(0xFFFF9F0A),
        attentionText = Color(0xFFFFB84D),
        attentionWash = Color(0x24FF9F0A),
        success = Color(0xFF30D158),
        successText = Color(0xFF4BDC71),
        recording = Color(0xFFFF453A),
        recordingFill = Color(0xFFD70015),
        recordingText = Color(0xFFFF9C95),
        window = Color(0xFF1E1E1F),
        sidebar = Color(0xFF262628),
        elevated = Color(0xFF2A2A2C),
        textPrimary = Color(0xE0FFFFFF),
        textSupporting = Color(0xFFC2C2C2),
        separator = Color(0x1AFFFFFF),
        groupFill = Color(0x0DFFFFFF),
        groupStroke = Color(0x0FFFFFFF),
        chipFill = Color(0x14FFFFFF),
        speakers = listOf(Color(0xFF6EF2DC), Color(0xFF0A84FF), Color(0xFFBF5AF2), Color(0xFFFF375F), Color(0xFFFFD60A), Color(0xFF5E5CE6), Color(0xFFAC8E68), Color(0xFF64D2FF)),
    )

    const val NAME_COLOR_SATURATION = 0.55f
    const val NAME_COLOR_BRIGHTNESS = 0.78f

    object Radius {
        val tab = 7.dp
        val row = 8.dp
        val control = 10.dp
        val panel = 10.dp
        val card = 10.dp
        val composer = 18.dp
        val chip = 999.dp
    }

    object Spacing {
        val detailPadding = 28.dp
        val sectionSpacing = 22.dp
        val headerToContent = 8.dp
        val panelPadding = 14.dp
        val cardPadding = 14.dp
        val rowVerticalPadding = 10.dp
        val readingMaxWidth = 720.dp
        val timelineDrawerBreakpoint = 820.dp
    }

    object Motion {
        const val selection = 140
        const val disclosure = 160
        const val drawer = 180
        const val tabs = 220
        const val milestone = 250
    }
}
