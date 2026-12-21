package me.dotenv.lokalbot.companion.ui.meetings

import androidx.activity.ComponentActivity
import androidx.compose.material3.adaptive.Posture
import androidx.compose.material3.adaptive.WindowAdaptiveInfo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.window.core.layout.WindowSizeClass
import androidx.window.core.layout.computeWindowSizeClass
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.ui.LokalBotApp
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
class MeetingDetailTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun `a meeting rename can be cancelled or saved only with a new title`() {
        val library = TestLibrary.repository()
        val navigator = AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) }
        compose.setContent {
            LokalBotTheme(darkTheme = false, reduceMotion = true) {
                LokalBotApp(
                    library,
                    SettingsActions(versionName = "0.1.0"),
                    adaptiveInfo = WindowAdaptiveInfo(WindowSizeClass.BREAKPOINTS_V1.computeWindowSizeClass(411f, 891f), Posture()),
                    navigator = navigator,
                )
            }
        }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Rename meeting").performClick()
        compose.onNodeWithText("Save").assertIsNotEnabled()
        compose.onNode(hasSetTextAction()).performTextReplacement("  ")
        compose.onNodeWithText("Save").assertIsNotEnabled()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Design review — onboarding").assertIsDisplayed()
        compose.onNodeWithContentDescription("Rename meeting").performClick()
        compose.onNode(hasSetTextAction()).performTextReplacement("Project Zircon")
        compose.onNodeWithText("Save").performClick()
        compose.onNodeWithText("Project Zircon").assertIsDisplayed()
    }
}
