package me.dotenv.lokalbot.companion.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationDrawerItemDefaults
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.WindowAdaptiveInfo
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.movableContentOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.res.stringResource
import me.dotenv.lokalbot.companion.data.CompanionRepository
import me.dotenv.lokalbot.companion.recording.MeetingRecorder
import me.dotenv.lokalbot.companion.ui.actions.ActionsScreen
import me.dotenv.lokalbot.companion.ui.adaptive.LocalWindowLayout
import me.dotenv.lokalbot.companion.ui.adaptive.WidthClass
import me.dotenv.lokalbot.companion.ui.adaptive.WindowLayout
import me.dotenv.lokalbot.companion.ui.ask.AskScreen
import me.dotenv.lokalbot.companion.ui.components.LocalActionUndo
import me.dotenv.lokalbot.companion.ui.components.LocalBackToMore
import me.dotenv.lokalbot.companion.ui.components.rememberActionUndo
import me.dotenv.lokalbot.companion.ui.meetings.MeetingsScreen
import me.dotenv.lokalbot.companion.ui.more.MoreScreen
import me.dotenv.lokalbot.companion.ui.navigation.AppNavigator
import me.dotenv.lokalbot.companion.ui.navigation.Destination
import me.dotenv.lokalbot.companion.ui.navigation.rememberAppNavigator
import me.dotenv.lokalbot.companion.ui.people.PeopleScreen
import me.dotenv.lokalbot.companion.ui.projects.ProjectsScreen
import me.dotenv.lokalbot.companion.ui.recording.LocalRecordAction
import me.dotenv.lokalbot.companion.ui.recording.RecordIconButton
import me.dotenv.lokalbot.companion.ui.recording.RecordingHost
import me.dotenv.lokalbot.companion.ui.settings.SettingsActions
import me.dotenv.lokalbot.companion.ui.settings.SettingsScreen
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTheme
import me.dotenv.lokalbot.companion.ui.theme.LokalBotTokens
import me.dotenv.lokalbot.companion.ui.timeline.TimelineScreen
import me.dotenv.lokalbot.companion.ui.today.TodayScreen

val LocalAppNavigator = staticCompositionLocalOf<AppNavigator> { error("AppNavigator not provided") }

@Composable
fun LokalBotApp(
    repository: CompanionRepository,
    settingsActions: SettingsActions,
    modifier: Modifier = Modifier,
    adaptiveInfo: WindowAdaptiveInfo = currentWindowAdaptiveInfoV2(),
    navigator: AppNavigator = rememberAppNavigator(),
    recorder: MeetingRecorder? = null,
) {
    val layout = remember(adaptiveInfo) { WindowLayout.from(adaptiveInfo) }
    val libraryRecorder = recorder?.takeIf { repository.canRecord }
    val heightDp = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() }
    val suiteType = when {
        layout.widthClass == WidthClass.Compact -> NavigationSuiteType.NavigationBar
        layout.widthClass == WidthClass.Medium || layout.bookHinge != null || layout.heightCompact -> NavigationSuiteType.NavigationRail
        else -> NavigationSuiteType.NavigationDrawer
    }
    val showsAll = suiteType == NavigationSuiteType.NavigationDrawer ||
        (suiteType == NavigationSuiteType.NavigationRail && heightDp >= 640.dp)
    val shown = if (showsAll) Destination.everywhere else Destination.entries.filter { it.primary }
    val palette = LokalBotTheme.palette
    val undo = rememberActionUndo()
    val pages = remember {
        movableContentOf<CompanionRepository, SettingsActions, AppNavigator, Boolean> { library, settings, pageNavigator, everywhere ->
            Pages(library, settings, pageNavigator, everywhere)
        }
    }

    CompositionLocalProvider(
        LocalWindowLayout provides layout,
        LocalFormats provides rememberFormats(repository.zone()),
        LocalAppNavigator provides navigator,
        LocalActionUndo provides undo,
    ) {
        RecordingHost(libraryRecorder, isPaired = !repository.isSample) {
            if (suiteType == NavigationSuiteType.NavigationDrawer) {
                Row(modifier.fillMaxSize().background(palette.window)) {
                    Sidebar(shown, navigator)
                    Box(Modifier.weight(1f)) { pages(repository, settingsActions, navigator, showsAll) }
                }
            } else {
                val itemColors = barItemColors()
                NavigationSuiteScaffold(
                    modifier = modifier,
                    layoutType = suiteType,
                    containerColor = palette.window,
                    navigationSuiteColors = NavigationSuiteDefaults.colors(
                        navigationBarContainerColor = palette.sidebar,
                        navigationRailContainerColor = palette.sidebar,
                    ),
                    navigationSuiteItems = {
                        shown.forEach { destination ->
                            item(
                                selected = navigator.destination == destination ||
                                    (destination == Destination.More && navigator.destination.underMore),
                                onClick = { navigator.go(destination) },
                                icon = { Icon(destination.icon, contentDescription = null) },
                                label = { NavLabel(stringResource(destination.label)) },
                                colors = itemColors,
                            )
                        }
                    },
                ) {
                    pages(repository, settingsActions, navigator, showsAll)
                }
            }
        }
    }
}

@Composable
private fun Pages(repository: CompanionRepository, settingsActions: SettingsActions, navigator: AppNavigator, everywhere: Boolean) {
    LaunchedEffect(everywhere) {
        if (everywhere && navigator.destination == Destination.More) navigator.go(Destination.Timeline)
    }
    val backToMore = { navigator.go(Destination.More) }.takeIf { !everywhere && navigator.destination.underMore }
    BackHandler(enabled = backToMore != null) { navigator.go(Destination.More) }
    val saveableState = rememberSaveableStateHolder()
    Box(Modifier.fillMaxSize()) {
        CompositionLocalProvider(LocalBackToMore provides backToMore) {
            saveableState.SaveableStateProvider(navigator.destination.name) {
                when (navigator.destination) {
                    Destination.Today -> TodayScreen(repository)
                    Destination.Meetings -> MeetingsScreen(repository)
                    Destination.Actions -> ActionsScreen(repository)
                    Destination.Timeline -> TimelineScreen(repository)
                    Destination.People -> PeopleScreen(repository)
                    Destination.Projects -> ProjectsScreen(repository)
                    Destination.Ask -> AskScreen(repository)
                    Destination.Settings -> SettingsScreen(repository, settingsActions)
                    Destination.More -> MoreScreen(repository)
                }
            }
        }
        LocalActionUndo.current?.let { undo ->
            SnackbarHost(undo.snackbar, Modifier.align(Alignment.BottomCenter).widthIn(max = 560.dp))
        }
    }
}

@Composable
private fun Sidebar(destinations: List<Destination>, navigator: AppNavigator) {
    val palette = LokalBotTheme.palette
    val colors = NavigationDrawerItemDefaults.colors(
        selectedContainerColor = palette.accentWash,
        unselectedContainerColor = Color.Transparent,
        selectedIconColor = palette.accentText,
        unselectedIconColor = LokalBotTheme.supportingText,
        selectedTextColor = palette.textPrimary,
        unselectedTextColor = palette.textPrimary,
    )
    PermanentDrawerSheet(Modifier.width(SidebarWidth), drawerContainerColor = palette.sidebar) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            destinations.forEach { destination ->
                NavigationDrawerItem(
                    label = { Text(stringResource(destination.label), maxLines = 1) },
                    selected = navigator.destination == destination,
                    onClick = { navigator.go(destination) },
                    icon = { Icon(destination.icon, contentDescription = null) },
                    shape = RoundedCornerShape(LokalBotTokens.Radius.control),
                    colors = colors,
                    modifier = Modifier.height(48.dp),
                )
            }
        }
    }
}

private val SidebarWidth = 240.dp

@Composable
private fun barItemColors() = NavigationSuiteDefaults.itemColors(
    navigationBarItemColors = NavigationBarItemDefaults.colors(
        selectedIconColor = LokalBotTheme.palette.accentText,
        selectedTextColor = LokalBotTheme.palette.textPrimary,
        indicatorColor = LokalBotTheme.palette.accentWash,
        unselectedIconColor = LokalBotTheme.supportingText,
        unselectedTextColor = LokalBotTheme.supportingText,
    ),
    navigationRailItemColors = NavigationRailItemDefaults.colors(
        selectedIconColor = LokalBotTheme.palette.accentText,
        selectedTextColor = LokalBotTheme.palette.textPrimary,
        indicatorColor = LokalBotTheme.palette.accentWash,
        unselectedIconColor = LokalBotTheme.supportingText,
        unselectedTextColor = LokalBotTheme.supportingText,
    ),
)

@Composable
private fun NavLabel(text: String) {
    val style = LocalTextStyle.current
    BasicText(
        text,
        style = style.copy(color = LocalContentColor.current),
        maxLines = 1,
        autoSize = TextAutoSize.StepBased(minFontSize = 9.sp, maxFontSize = style.fontSize),
    )
}

@Composable
fun HeaderRecordButton() {
    LocalRecordAction.current?.let { RecordIconButton(it) }
}
