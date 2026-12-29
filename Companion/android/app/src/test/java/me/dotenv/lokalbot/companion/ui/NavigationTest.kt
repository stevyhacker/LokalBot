package me.dotenv.lokalbot.companion.ui

import androidx.activity.ComponentActivity
import androidx.compose.material3.adaptive.Posture
import androidx.compose.material3.adaptive.WindowAdaptiveInfo
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.window.core.layout.WindowSizeClass
import androidx.window.core.layout.computeWindowSizeClass
import com.google.common.truth.Truth.assertThat
import kotlinx.coroutines.runBlocking
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.data.ActionFilter
import me.dotenv.lokalbot.companion.data.model.ActionStatus
import me.dotenv.lokalbot.companion.data.model.AskScope
import me.dotenv.lokalbot.companion.ui.navigation.AppNavigator
import me.dotenv.lokalbot.companion.ui.navigation.Destination
import me.dotenv.lokalbot.companion.ui.settings.SettingsActions
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "en-rGB-w411dp-h891dp-hdpi")
class NavigationTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val repository = TestLibrary.repository()

    private fun show(navigator: AppNavigator, widthDp: Float = 411f, heightDp: Float = 891f) {
        compose.setContent {
            LokalBotTheme(darkTheme = false, reduceMotion = true) {
                LokalBotApp(
                    repository,
                    SettingsActions(versionName = "0.1.0"),
                    adaptiveInfo = WindowAdaptiveInfo(WindowSizeClass.BREAKPOINTS_V1.computeWindowSizeClass(widthDp, heightDp), Posture()),
                    navigator = navigator,
                )
            }
        }
        compose.waitForIdle()
    }

    private fun tab(label: String) = compose.onNode(hasText(label) and isSelectable())

    @Test
    fun `More leads to the sections without a tab, and Back returns to it`() {
        val navigator = AppNavigator(Destination.Today)
        show(navigator)
        tab("More").performClick()
        compose.onNodeWithText("Projects").performClick()
        assertThat(navigator.destination).isEqualTo(Destination.Projects)
        tab("More").assertIsSelected()
        compose.onNodeWithContentDescription("Back").performClick()
        assertThat(navigator.destination).isEqualTo(Destination.More)

        compose.onNodeWithText("Settings").performClick()
        compose.waitForIdle()
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
        assertThat(navigator.destination).isEqualTo(Destination.More)
    }

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun `a wide screen lists every section and needs no More`() {
        show(AppNavigator(Destination.More), 1280f, 800f)
        tab("Timeline").assertIsSelected()
        compose.onAllNodesWithText("More").assertCountEquals(0)
    }

    @Test
    fun `marking an action done can be undone`() {
        fun openActions() = runBlocking { repository.actions(ActionFilter(status = ActionStatus.Open)).map { it.action.id }.toSet() }
        val before = openActions()
        show(AppNavigator(Destination.Actions))
        compose.onAllNodesWithContentDescription("Mark as done").onFirst().performClick()
        compose.waitForIdle()
        assertThat(before - openActions()).hasSize(1)
        compose.onNodeWithText("Marked done").assertIsDisplayed()
        compose.onNodeWithText("Undo").performClick()
        compose.waitForIdle()
        assertThat(openActions()).isEqualTo(before)
    }

    @Test
    fun `the action toggle is large enough to tap`() {
        show(AppNavigator(Destination.Actions))
        compose.onAllNodesWithContentDescription("Mark as done").onFirst().assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
    }

    @Test
    fun `Today asks about today`() {
        val navigator = AppNavigator(Destination.Today)
        show(navigator)
        compose.onNodeWithContentDescription("Ask about today").performClick()
        compose.waitForIdle()
        assertThat(navigator.destination).isEqualTo(Destination.Ask)
        compose.onNodeWithText("Asking about", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Summarize it").performClick()
        compose.waitForIdle()
        val asked = runBlocking { repository.askHistory() }.single().request
        assertThat(asked.scope).isEqualTo(AskScope(day = TestLibrary.today.toString()))
    }
}
