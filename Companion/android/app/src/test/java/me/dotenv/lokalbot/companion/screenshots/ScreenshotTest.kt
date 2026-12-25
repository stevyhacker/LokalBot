package me.dotenv.lokalbot.companion.screenshots

import androidx.activity.ComponentActivity
import androidx.compose.material3.adaptive.HingeInfo
import androidx.compose.material3.adaptive.Posture
import androidx.compose.material3.adaptive.WindowAdaptiveInfo
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.window.core.layout.WindowSizeClass
import androidx.window.core.layout.computeWindowSizeClass
import com.github.takahirom.roborazzi.captureRoboImage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import me.dotenv.lokalbot.companion.FakeCapture
import me.dotenv.lokalbot.companion.PairedTestLibrary
import me.dotenv.lokalbot.companion.TestLibrary
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.data.DeviceRecording
import me.dotenv.lokalbot.companion.data.FixtureRepository
import me.dotenv.lokalbot.companion.data.RecordingState
import me.dotenv.lokalbot.companion.data.UploadProgress
import me.dotenv.lokalbot.companion.data.model.ActionStatus
import me.dotenv.lokalbot.companion.recording.MeetingRecorder
import me.dotenv.lokalbot.companion.recording.RecorderProblem
import me.dotenv.lokalbot.companion.recording.RecorderState
import me.dotenv.lokalbot.companion.ui.LokalBotApp
import me.dotenv.lokalbot.companion.ui.navigation.AppNavigator
import me.dotenv.lokalbot.companion.ui.navigation.Destination
import me.dotenv.lokalbot.companion.ui.onboarding.WelcomeScreen
import me.dotenv.lokalbot.companion.ui.recording.RecordingContent
import me.dotenv.lokalbot.companion.ui.settings.SettingsActions
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "en-rGB-w411dp-h891dp-hdpi")
class ScreenshotTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val repository: FixtureRepository = TestLibrary.repository()

    private fun windowInfo(widthDp: Int, heightDp: Int, posture: Posture = Posture()) =
        WindowAdaptiveInfo(WindowSizeClass.BREAKPOINTS_V1.computeWindowSizeClass(widthDp.toFloat(), heightDp.toFloat()), posture)

    private fun show(
        name: String,
        navigator: AppNavigator,
        widthDp: Int = 411,
        heightDp: Int = 891,
        dark: Boolean = false,
        posture: Posture = Posture(),
        library: CompanionRepository = repository,
        recorder: MeetingRecorder? = null,
        before: () -> Unit = {},
    ) {
        compose.setContent {
            Themed(dark) {
                LokalBotApp(library, SettingsActions(versionName = "0.1.0"), adaptiveInfo = windowInfo(widthDp, heightDp, posture), navigator = navigator, recorder = recorder)
            }
        }
        compose.waitForIdle()
        before()
        compose.waitForIdle()
        compose.onRoot().captureRoboImage("src/test/screenshots/$name.png")
    }

    @Composable
    private fun Themed(dark: Boolean, content: @Composable () -> Unit) = LokalBotTheme(darkTheme = dark, reduceMotion = true, content = content)

    @Test
    fun phoneToday() = show("phone_today_light", AppNavigator(Destination.Today))

    @Test
    fun phoneTodayDark() = show("phone_today_dark", AppNavigator(Destination.Today), dark = true)

    @Test
    fun phoneMeetings() = show("phone_meetings_list", AppNavigator(Destination.Meetings))

    @Test
    fun phoneMeetingSummary() = show("phone_meeting_summary", AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) })

    @Test
    fun phoneMeetingTranscriptDark() = show(
        "phone_meeting_transcript_dark",
        AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW, at = 721.4) },
        dark = true,
    )

    @Test
    fun phoneActions() = show("phone_actions_light", AppNavigator(Destination.Actions))

    @Test
    fun phoneActionsDark() = show("phone_actions_dark", AppNavigator(Destination.Actions), dark = true)

    @Test
    fun phoneActionPending() {
        runBlocking { repository.setActionStatus(TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c", ActionStatus.Done) }
        show("phone_action_detail_pending", AppNavigator(Destination.Actions).apply { openAction(TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c") })
    }

    @Test
    fun phoneTimeline() = show("phone_timeline", AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.yesterday.toString()) })

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h915dp-hdpi")
    fun phoneTallTimelineDark() = show(
        "phone_tall_timeline_dark",
        AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.yesterday.toString()) },
        411,
        915,
        dark = true,
    )

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h915dp-hdpi")
    fun phoneTimelineSessionsDark() = show(
        "phone_timeline_sessions_dark",
        AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.today.toString()) },
        411,
        915,
        dark = true,
    )

    @Test
    fun phoneAsk() = show("phone_ask_answer", AppNavigator(Destination.Ask)) {
        compose.onNodeWithText("What did Maya Chen ask me to do?").performClick()
    }

    @Test
    fun phoneAskEmptyDark() = show("phone_ask_empty_dark", AppNavigator(Destination.Ask), dark = true)

    @Test
    fun phoneMore() = show("phone_more", AppNavigator(Destination.More))

    @Test
    fun phoneSettings() = show("phone_settings_sample", AppNavigator(Destination.Settings))

    @Test
    fun phonePerson() = show("phone_person", AppNavigator(Destination.People).apply { openPerson("person:maya-chen") })

    @Test
    fun phoneWelcome() {
        compose.setContent { Themed(dark = false) { WelcomeScreen(onPair = {}, onTrySample = {}, onRecord = {}) } }
        compose.onRoot().captureRoboImage("src/test/screenshots/phone_welcome.png")
    }

    @Test
    fun phoneWelcomeDark() {
        compose.setContent { Themed(dark = true) { WelcomeScreen(onPair = {}, onTrySample = {}, onRecord = {}) } }
        compose.onRoot().captureRoboImage("src/test/screenshots/phone_welcome_dark.png")
    }

    @Test
    @Config(qualifiers = "en-rGB-w891dp-h411dp-hdpi")
    fun phoneLandscapeMeetings() = show(
        "phone_landscape_meetings",
        AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) },
        891,
        411,
    )

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h891dp-hdpi", fontScale = 1.6f)
    fun phoneLargeText() = show("phone_today_large_text", AppNavigator(Destination.Today))

    @Test
    @Config(qualifiers = "ar-w411dp-h891dp-hdpi")
    fun phoneArabic() = show("phone_today_arabic", AppNavigator(Destination.Today))

    @Test
    @Config(qualifiers = "ar-w411dp-h891dp-hdpi")
    fun phoneRightToLeft() = show("phone_actions_rtl", AppNavigator(Destination.Actions).apply { openAction(TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c") })

    @Test
    @Config(qualifiers = "de-w411dp-h891dp-hdpi")
    fun phoneGerman() = show("phone_meeting_german", AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) })

    @Test
    @Config(qualifiers = "b+sr+Latn-w411dp-h891dp-hdpi")
    fun phoneSerbian() = show("phone_timeline_serbian", AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.yesterday.toString()) })

    private fun pairedLibrary() = PairedTestLibrary(
        rows = listOf(
            deviceRecording("recording", RecordingState.Recording, minutesAgo = 12, durationSeconds = null),
            deviceRecording("waiting", RecordingState.Waiting, minutesAgo = 90, title = "Site visit"),
            deviceRecording("held-up", RecordingState.Waiting, minutesAgo = 150, message = "This computer isn't accepting recordings. Turn on \"Accept recordings from my devices\" in its settings."),
            deviceRecording("sending", RecordingState.Waiting, minutesAgo = 240),
            deviceRecording("processing", RecordingState.Uploaded, minutesAgo = 300, title = "Call with the builders"),
            deviceRecording("failed", RecordingState.Failed, minutesAgo = 1500, message = "This recording has no audio in it."),
        ),
    ).apply { uploadProgress.value = UploadProgress("sending", 42, 100) }

    private fun recorder(library: CompanionRepository) =
        MeetingRecorder(CoroutineScope(Dispatchers.Unconfined), library = { library }, newCapture = { FakeCapture() }, elapsedMillis = { 0 })

    private fun deviceRecording(id: String, state: RecordingState, minutesAgo: Long, title: String = "", durationSeconds: Double? = 1834.0, message: String? = null) =
        DeviceRecording(id, title, state, TestLibrary.now.minusSeconds(minutesAgo * 60).toString(), durationSeconds, message = message)

    @Test
    fun phoneMeetingsFromThisDevice() {
        val library = pairedLibrary()
        show("phone_meetings_from_this_device", AppNavigator(Destination.Meetings), library = library, recorder = recorder(library))
    }

    @Test
    fun phoneMeetingsFromThisDeviceDark() {
        val library = pairedLibrary()
        show("phone_meetings_from_this_device_dark", AppNavigator(Destination.Meetings), dark = true, library = library, recorder = recorder(library))
    }

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletMeetingsFromThisDevice() {
        val library = pairedLibrary()
        show(
            "tablet_meetings_from_this_device",
            AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.STANDUP) },
            1280,
            800,
            library = library,
            recorder = recorder(library),
        )
    }

    private fun showRecording(name: String, state: RecorderState = RecorderState.Recording("r", "", 0), elapsedSeconds: Long = 754, dark: Boolean = false) {
        compose.setContent {
            Themed(dark) {
                RecordingContent(state, elapsedSeconds, level = 0.62f, onTitleChange = {}, onStop = {}, onDiscard = {}, onHide = {}, onDismissProblem = {})
            }
        }
        compose.waitForIdle()
        compose.onRoot().captureRoboImage("src/test/screenshots/$name.png")
    }

    @Test
    fun phoneRecording() = showRecording("phone_recording")

    @Test
    fun phoneRecordingDark() = showRecording("phone_recording_dark", dark = true)

    @Test
    fun phoneRecordingProblem() = showRecording("phone_recording_problem", RecorderState.Failed(RecorderProblem.CouldNotStart))

    @Test
    @Config(qualifiers = "en-rGB-w891dp-h411dp-hdpi")
    fun phoneLandscapeRecording() = showRecording("phone_landscape_recording")

    @Test
    @Config(qualifiers = "en-rGB-w411dp-h891dp-hdpi", fontScale = 1.6f)
    fun phoneRecordingLargeText() = showRecording("phone_recording_large_text", elapsedSeconds = 7384)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletRecording() = showRecording("tablet_recording")

    @Test
    @Config(qualifiers = "en-rGB-w673dp-h841dp-hdpi")
    fun mediumMeetings() = show("medium_meetings_light", AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) }, 673, 841)

    @Test
    @Config(qualifiers = "en-rGB-w673dp-h841dp-hdpi")
    fun mediumMeetingsDark() = show("medium_meetings_dark", AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.DESIGN_REVIEW) }, 673, 841, dark = true)

    @Test
    @Config(qualifiers = "en-rGB-w673dp-h841dp-hdpi")
    fun mediumTimeline() = show("medium_timeline", AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.yesterday.toString()) }, 673, 841)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletToday() = show("tablet_today_light", AppNavigator(Destination.Today), 1280, 800)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletTodayDark() = show("tablet_today_dark", AppNavigator(Destination.Today), 1280, 800, dark = true)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletMeetings() = show("tablet_meetings", AppNavigator(Destination.Meetings).apply { openMeeting(TestLibrary.STANDUP) }, 1280, 800)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletTimeline() = show("tablet_timeline", AppNavigator(Destination.Timeline).apply { openDay(TestLibrary.yesterday.toString()) }, 1280, 800)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletProject() = show("tablet_project", AppNavigator(Destination.Projects).apply { openProject(TestLibrary.ONBOARDING) }, 1280, 800)

    @Test
    @Config(qualifiers = "en-rGB-w1280dp-h800dp-mdpi")
    fun tabletAskDark() = show("tablet_ask_dark", AppNavigator(Destination.Ask), 1280, 800, dark = true) {
        compose.onNodeWithText("What's overdue?").performClick()
    }

    @Test
    @Config(qualifiers = "en-rGB-w841dp-h701dp-hdpi")
    fun foldableBookActions() {
        val density = RuntimeEnvironment.getApplication().resources.displayMetrics.density
        val hingeX = 841 / 2f * density
        val hinge = HingeInfo(
            bounds = Rect(hingeX, 0f, hingeX, 701 * density),
            isFlat = false,
            isVertical = true,
            isSeparating = true,
            isOccluding = false,
        )
        show(
            "foldable_book_actions",
            AppNavigator(Destination.Actions).apply { openAction(TestLibrary.DESIGN_REVIEW, "act-1f2e3d4c") },
            841,
            701,
            posture = Posture(isTabletop = false, hingeList = listOf(hinge)),
        )
    }

    @Test
    @Config(qualifiers = "en-rGB-w701dp-h841dp-hdpi")
    fun foldableTabletopAsk() {
        val density = RuntimeEnvironment.getApplication().resources.displayMetrics.density
        val hingeY = 841 / 2f * density
        val hinge = HingeInfo(
            bounds = Rect(0f, hingeY, 701 * density, hingeY),
            isFlat = false,
            isVertical = false,
            isSeparating = true,
            isOccluding = false,
        )
        show("foldable_tabletop_ask", AppNavigator(Destination.Ask), 701, 841, posture = Posture(isTabletop = true, hingeList = listOf(hinge))) {
            compose.onNodeWithText("What's overdue?").performClick()
        }
    }
}
