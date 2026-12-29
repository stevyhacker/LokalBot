package me.dotenv.lokalbot.companion.ui.timeline

import android.content.ClipboardManager
import androidx.activity.ComponentActivity
import androidx.compose.material3.adaptive.HingeInfo
import androidx.compose.material3.adaptive.Posture
import androidx.compose.material3.adaptive.WindowAdaptiveInfo
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.window.core.layout.WindowSizeClass
import androidx.window.core.layout.computeWindowSizeClass
import com.google.common.truth.Truth.assertThat
import kotlin.math.abs
import kotlinx.coroutines.runBlocking
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.ui.LokalBotApp
import me.dotenv.lokalbot.companion.ui.navigation.AppNavigator
import me.dotenv.lokalbot.companion.ui.navigation.Destination
import me.dotenv.lokalbot.companion.ui.settings.SettingsActions
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "en-rGB-w411dp-h891dp-hdpi")
class TimelineScreenTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val verticalScrollable = SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange)

    private fun showTimeline(
        widthDp: Int,
        heightDp: Int,
        posture: Posture = Posture(),
        day: String = TestLibrary.yesterday.toString(),
    ) {
        val adaptiveInfo = WindowAdaptiveInfo(
            WindowSizeClass.BREAKPOINTS_V1.computeWindowSizeClass(widthDp.toFloat(), heightDp.toFloat()),
            posture,
        )
        compose.setContent {
            LokalBotTheme(darkTheme = false, reduceMotion = true) {
                LokalBotApp(
                    TestLibrary.repository(),
                    SettingsActions(versionName = "0.1.0"),
                    adaptiveInfo = adaptiveInfo,
                    navigator = AppNavigator(Destination.Timeline).apply { openDay(day) },
                )
            }
        }
        compose.waitForIdle()
    }

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h915dp-hdpi")
    fun `tall phone keeps timeline in one vertical scroll without splitting panes`() {
        showTimeline(411, 915)

        val scrollables = compose.onAllNodes(verticalScrollable)
        scrollables.assertCountEquals(1)
        compose.onNodeWithText("Show 6 sessions").assertDoesNotExist()
        compose.onNodeWithText("Day Digest").assertIsDisplayed()

        scrollables[0].performScrollToNode(hasText("Onboarding prototype"))
        compose.onNodeWithText("Sessions").assertIsDisplayed()
        compose.onNodeWithText("Onboarding prototype").assertIsDisplayed()
    }

    @Test
    fun digestOffersTheSyncedMarkdownOnly() {
        showTimeline(411, 891)
        compose.onNodeWithContentDescription("Share Day Digest").performClick()
        compose.onNodeWithText("${TestLibrary.yesterday}.md").assertIsDisplayed()
        compose.onNodeWithText("Copy").performClick()
        compose.onNodeWithText("Copied").assertIsDisplayed()
        val expected = runBlocking { TestLibrary.repository().day(TestLibrary.yesterday.toString())?.digest?.markdown }
        val clipboard = compose.activity.getSystemService(ClipboardManager::class.java)
        assertThat(clipboard.primaryClip!!.getItemAt(0).text.toString()).isEqualTo(expected)
        compose.onNodeWithText("Export").assertIsDisplayed()
        compose.onNodeWithContentDescription("Done").performClick()
        compose.onNodeWithText("Export").assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h915dp-hdpi")
    fun `tall phone shows sessions directly under overview when day has no digest`() {
        showTimeline(411, 915, day = TestLibrary.today.toString())

        compose.onAllNodes(verticalScrollable).assertCountEquals(1)
        compose.onNodeWithText("Sessions").assertIsDisplayed()
        compose.onNodeWithText("Export PR review").assertIsDisplayed()
        compose.onNodeWithContentDescription("Share Day Digest").assertDoesNotExist()
    }

    @Test
    fun `compact phone renders sessions inline in the single timeline scroll`() {
        showTimeline(411, 891)

        val scrollables = compose.onAllNodes(verticalScrollable)
        scrollables.assertCountEquals(1)
        compose.onNodeWithText("Show 6 sessions").assertDoesNotExist()

        scrollables[0].performScrollToNode(hasText("Onboarding prototype"))
        compose.onNodeWithText("Sessions").assertIsDisplayed()
        compose.onNodeWithText("Onboarding prototype").assertIsDisplayed()
    }

    @Test
    fun `compact tabletop posture keeps timeline in one vertical scroll`() {
        val density = RuntimeEnvironment.getApplication().resources.displayMetrics.density
        val hingeY = 891 / 2f * density
        val hinge = HingeInfo(
            bounds = Rect(0f, hingeY, 411 * density, hingeY),
            isFlat = false,
            isVertical = false,
            isSeparating = true,
            isOccluding = false,
        )
        showTimeline(411, 891, posture = Posture(isTabletop = true, hingeList = listOf(hinge)))

        compose.onAllNodes(verticalScrollable).assertCountEquals(1)
    }

    @Test
    @Config(qualifiers = "en-rGB-w673dp-h841dp-hdpi")
    fun `medium width keeps day pane and sessions rail side by side`() {
        showTimeline(673, 841)

        val scrollables = compose.onAllNodes(verticalScrollable)
        scrollables.assertCountEquals(2)
        val bounds = listOf(
            scrollables[0].fetchSemanticsNode().boundsInRoot,
            scrollables[1].fetchSemanticsNode().boundsInRoot,
        ).sortedBy { it.left }
        assertThat(bounds[0].right).isAtMost(bounds[1].left + 2f)
        assertThat(abs(bounds[0].top - bounds[1].top)).isLessThan(20f)
        compose.onNodeWithText("Day Digest").assertIsDisplayed()
        compose.onNodeWithText("Onboarding prototype").assertIsDisplayed()
    }
}
