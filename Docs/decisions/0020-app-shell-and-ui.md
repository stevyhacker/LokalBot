# 0020. App shell and UI

- Status: Accepted
- Date: 2026-11-20

## Context

The app shell covers how the Mac app launches, lives in the menu bar and the Dock, and manages its main window, its window sizes and split panes, shared controls, Quick Recall, and how interface text is translated, laid out and drawn. The Windows and Linux app's matching pieces live in the `lokalbot-app` and `lokalbot-i18n` crates. These decisions were moved here from code comments when the code stopped carrying comments ([ADR 0001](0001-code-carries-no-comments.md)).

## Launch, Dock and the main window

### Only a login launch starts menu-bar-only; a manual open shows the window

Only a login auto-start (the "Launch at login" item firing) comes up silent in the menu bar; a manual open from Finder, Launchpad, the Dock or `open` shows the main window. `applicationWillFinishLaunching` already set `.accessory` to avoid a window flash, so a manual open explicitly brings the window back as a regular, Dock-visible app, and `wasLaunchedAtLogin` is only reliable in `applicationDidFinishLaunching`. `lokalbot-cli` starting the app for a terminal request counts as a background launch: the person asked for a setting, not a window.

Where: `LokalBot/AppLifecycle.swift` (`AppDelegate.applicationDidFinishLaunching`).

### Window restoration is turned off before SwiftUI launches when starting menu-bar-only

The process entry point parses any headless subcommand before SwiftUI exists and, when starting menu-bar-only, disables AppKit window restoration before SwiftUI launches. `applicationWillFinishLaunching` runs after AppKit has already read the flag, so a previously open window would be restored and force the Dock icon back on; setting it pre-launch is the only reliable point.

Where: `LokalBot/LokalBotApp.swift` (`LokalBotMain`).

### Windows macOS restores after a menu-bar-only launch are evicted until the first explicit open

From a menu-bar-only launch until the first user-initiated open, any titled window on screen was restored or auto-opened by macOS and is evicted. `.accessory` and `ApplePersistenceIgnoreState` don't reliably stop that restore, so this is the deterministic backstop; `WindowAccess.open` ends it.

Where: `LokalBot/AppLifecycle.swift` (`DockPolicy.evictRestoredWindows`).

### Closing the last window leaves the app running

The main scene is a single SwiftUI `Window`, and SwiftUI quits the app when it closes unless the app delegate answers otherwise; closing the main window used to quit LokalBot, menu-bar-only included (issue #248). LokalBot keeps capturing in the background, so it keeps running: `DockPolicy.sync()` drops to the menu bar when menu-bar-only, and a Dock click reopens the window otherwise.

Where: `LokalBot/AppLifecycle.swift` (`AppDelegate.applicationShouldTerminateAfterLastWindowClosed`), `LokalBotTests/AppDelegateLifecycleTests.swift` (`AppDelegateLifecycleTests.testClosingTheLastWindowKeepsTheAppRunning`).

### The main window is found by its scene identifier, not its title

`navigationTitle` retitles the window per tab (for example "Timeline"), so matching on the title silently stops finding it. Window scenes are closed by identifier too.

Where: `LokalBot/AppLifecycle.swift` (`WindowAccess.visibleMainWindow`).

### Whether the menu bar panel is open comes from its window's visibility

The menu bar extra keeps its panel's views after the panel closes, so appearing and disappearing do not say whether it is open; the window's own on-screen state does.

Where: `LokalBot/Views/Window/MenuBarRows.swift` (`WindowVisibilityReader`).

### Menu bar rows fix their vertical size after `frame(minHeight:)`

SwiftUI's `.frame(minHeight:)` reports `minHeight` as the view's minimum height even when its child is taller, and a `.window`-style `MenuBarExtra` sizes its panel to its minimum height. Without `.fixedSize(horizontal: false, vertical: true)` outside `.frame(minHeight:)` on the rows and panel, a two-line row such as **Copy last dictation** (or a single-line row at larger text sizes) shrinks to `MenuBarMetric.rowHeight` (26 pt) and clips its text against the highlight pill.

Where: `LokalBot/Views/Window/MenuBarRows.swift` (`MenuBarRowChrome`, `MenuBarSwitchRow`), `LokalBot/Views/Window/MenuBarView.swift` (`MenuBarPanel`), `LokalBotTests/Views/Window/MenuBarRowLayoutTests.swift` (`MenuBarRowLayoutTests`).

### Dock policy caches `menuBarOnly` instead of decoding settings on every window event

`NSWindow.didBecomeKeyNotification` and `NSWindow.willCloseNotification` call `DockPolicy.sync()` on the main thread. Decoding the full `AppSettings` JSON blob from `UserDefaults` on every focus or close event burned main-thread work. `DockPolicy` reads `AppDelegate.appState?.settings.menuBarOnly` directly once `AppState` exists, caches the decoded boolean during early launch or standalone calls, updates on `SettingsStore` changes, and invalidates the cache on `AppSettings.save` to standard defaults.

Where: `LokalBot/AppLifecycle.swift` (`DockPolicy`), `LokalBot/Services/App/SettingsStore.swift` (`SettingsStore`), `LokalBot/Models/Settings/AppSettings.swift` (`AppSettings.save`), `LokalBotTests/AppDelegateLifecycleTests.swift`.

### Quit stops only instantiated services and cancels tracked tasks

`AppState.prepareForTermination()` runs inside the 10-second `TerminationDeadline` budget. Touching `lazy var` services unconditionally during quit instantiated subsystems that were never used during the session (SQLite stores, schedulers, hotkeys, and coordinators) just to call `stop()`. Lazy services stopped on quit now use explicit optional backing storage via `cached(_:make:)` so quit stops only what was created, and `AppDelegate.applicationShouldTerminate` checks `prepareRecordingForTermination()` without constructing `RecordingController`. Tracked long-running tasks (`libraryLoadTask`, `outcomeRefreshTask`, `meetingRadarFinishTask`, `modelChecksRefreshTask`, `completionHintTask`, `recordingImportTask`, `speakerVoiceLearning`, `searchIndexEnqueueTask`, `notesEmbeddingDebounce`, embedding tasks, and `agentInstaller`) are cancelled on quit. One task drains recording imports in order so quit can cancel the active import and discard queued work. A timed-out or stopped companion bridge leaves phone edits unacknowledged so the phone retries on the next sync. Only a completed decision can remove a queued edit.

Where: `LokalBot/AppState.swift` (`AppState.prepareForTermination`, `AppState.prepareRecordingForTermination`), `LokalBot/AppLifecycle.swift` (`AppDelegate.applicationShouldTerminate`), `LokalBotTests/AppStateFanOutTests.swift`.

## Redraws and observation

### Published state is assigned only when it changes

Every `@Published` assignment re-renders all `AppState` observers, equal value or not, so a Settings category click assigns only what changes.

Where: `LokalBot/AppState.swift` (`AppState.selectSettingsTab`).

### `AppState` forwards recording lifecycle changes but not the one-second tick

`AppState` forwards `RecordingController`'s lifecycle changes but not its one-second `now` tick; timer labels observe the controller directly. Rebroadcasting that tick through `AppState` invalidated the entire window hierarchy.

Where: `LokalBot/AppState.swift` (`AppState.init`).

### The App observes `AppSceneState`, not `AppState`

`LokalBotApp` reads window titles, the root text size, the menu commands' titles and enablement, and the status item's glyph (recording, day memory paused, something needs attention) from `AppSceneState`. Observing `AppState` there re-ran the App body, rebuilt every menu and re-evaluated every scene on each `AppState` change, background ones such as processing progress included. The values are read again after each `AppState` change and published only when one of them differs.

Where: `LokalBot/Support/AppSceneState.swift` (`AppSceneState`).

### Settings status uses an `@Observable` model instead of a `Color.clear` bridge view

`SettingsView` previously attached a `Color.clear` `SettingsStatusObserver` view holding nine `@ObservedObject` references that recomputed `SettingsStatus` during `body` and pushed updates back through `@Binding` in `onChange`, triggering a second render pass and wrapping `AppUpdateManager.shared` and `PermissionManager.shared` in `@StateObject`. `SettingsStatusModel` (`@Observable`) now subscribes directly to the nine sources via Combine, coalesces updates onto one main-queue turn, updates `DownloadTimeEstimator` in the same pass, and writes `status` only when the value changes. `SettingsView` observes the two singletons with `@ObservedObject`.

Where: `LokalBot/Views/Settings/SettingsPageHeader.swift` (`SettingsStatusModel`), `LokalBot/Views/Settings/SettingsView.swift` (`SettingsView`), `LokalBotTests/Models/Settings/SettingsStatusTests.swift`.

### Incremental migration plan from `AppState` (`ObservableObject`) to `@Observable` and Swift 6

Migrating the 3,500-line `AppState` and all SwiftUI views to `@Observable` and Swift 6 in one change carries too much regression risk. Move in four small stages:

1. Convert leaf view models and status aggregators to `@Observable` first, following `SettingsStatusModel`: `AppSceneState`, `PowerSourceMonitor`, `AppUpdateManager`, `PermissionManager`, `ResourceMonitorViewModel`, `ModelCheckController`, `AgentRuntimeInstaller`, and `RecallWorkspace`. Replace any remaining `@StateObject` wrappers around shared singletons with `@ObservedObject` before converting each type.
2. Extract the highest-churn UI state out of `AppState` into small `@Observable` stores passed through `.environment(...)`:
   - `NavigationState`: `navSection`, `settingsTab`, `focusedSettingID`, `selectedMeetingIDs`, `actionSelection`, `selectedPersonID`, `selectedProjectID`, `meetingWorkspaceTabs`, `presentedMeetingSearchID`, `meetingPageSearchRequestRevision`, `evidenceMeetingID`, `evidenceReturnSection`, `askMode`, `askDateScope`, `quickRecallOpenedFromMainWindow`.
   - `WorkspaceStatusState`: `lastError`, `textRecognitionStalled`, `micRecoveryNeeded`, `dayMemoryPaused`, `importingRecordings`, `embeddingBackfill`, `libraryReady`.
   - `LibraryStore`: `meetings`, `latestDreamReport`, `dreamMemory`, `actionCompletionHints`, `followUpDraftMeeting`, `followThroughSession`.
3. Convert the forwarded service controllers (`RecordingController`, `ProcessingPipeline`, `DictationCoordinator`, `OutcomeIndex`, `AudioSourceMonitor`, `EventKitCalendarEventProvider`, `ModelRoles`, `NavigationHandoff`) to `@Observable` and have views observe them directly, then remove the `objectWillChange.sink` forwarders in `AppState.init`.
4. Move `SettingsStore` behind `@Observable` (or scoped settings slices so changing one preference stops invalidating unrelated pages), replace remaining `@unchecked Sendable` semaphore bridges with structured concurrency or dedicated queues, turn on `-strict-concurrency=targeted` and then `complete`, and switch the app target to Swift 6 mode last.

### Settings reads health data outside drawing

The Windows and Linux Settings page keeps database reads in `refresh_health` rather than running them while drawing.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/health.rs` (`SettingsPage::refresh_health`).

### Windows and Linux bridge events coalesce per frame and notify only on change

Engine events enter `EventInbox`, which collapses consecutive high-frequency updates in place (audio levels while preserving `last_recovery`, dictation listening ticks, Ask stream progress, download byte progress, repeated `LibraryChanged`, and full-snapshot status events) while preserving lifecycle boundaries and `Models`/`ScreenText` ordering. The GPUI task flushes immediately when idle and caps bursts to one `AppData` update per 16 ms frame, notifying `AppData` at most once per batch and only when an `AppData` field actually changed.

Where: `LinuxWindows/crates/lokalbot-app/src/bridge.rs` (`EventInbox`, `apply_batch`).

### Windows and Linux settings writes are serialized, latest-wins, and skipped when unchanged

`SettingsWriter` serializes `settings.json` persistence through a single pending slot so rapid toggles or slider drags cannot spawn racing background writes where an older snapshot overwrites a newer one. Identical serialized snapshots are skipped. A failed save stays pending until a newer edit replaces it or a retry succeeds. On exit, `quit.rs` waits for an in-flight save and retries a pending failure once within the same two-second budget. `SettingsPage::on_data_changed` gates form syncing on `settings_revision` and redraws on `settings_ui_revision`, avoiding full `Settings` clones and redraws when unrelated `AppData` fields change.

Where: `LinuxWindows/crates/lokalbot-app/src/state.rs` (`SettingsWriter`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/mod.rs` (`SettingsPage::on_data_changed`), `LinuxWindows/crates/lokalbot-app/src/quit.rs` (`finish_recording_on_exit`).

### Hot streaming fields live in their own GPUI entities, and the dictation HUD is event-driven

The four highest-frequency engine streams live in dedicated entities held by `AppData`: `RecordingMeters` (5 Hz audio levels and elapsed seconds, observed by `TodayPage`, `MeetingsPage`, and `Workspace` at 1 Hz for the sidebar timer), `DictationLive` (12.5 Hz dictation level, elapsed timer, and live transcript, observed by `Hud` with coarse `DictationPhase` kept on `AppData`), `AskStreamState` (token streaming, observed by `AskPage` and Quick Recall), and `LivePreview` (live recording transcript chunks, observed by `MeetingsPage`). Because `Hud` observes `DictationLive` directly and gates on `settings_revision`, it no longer runs a 12.5 Hz polling timer.

Where: `LinuxWindows/crates/lokalbot-app/src/state.rs` (`RecordingMeters`, `DictationLive`, `DictationPhase`, `AskStreamState`), `LinuxWindows/crates/lokalbot-app/src/hud.rs` (`Hud`).

### Plan for splitting `AppData` further on Windows and Linux

Splitting out the four hottest streaming entities removes per-frame broadcast storms without rewriting every page. The remaining `AppData` fields can be split incrementally into five domain entities:

1. `NavigationState` (`section`, `settings_category`, `settings_window_open`, `settings_focus`, `meeting_focus`, `timeline_focus`, `person_focus`, `project_focus`, `evidence_return`, `ask_request`, `agent_request`, `meeting_find_requested`, `follow_up_request`, `ask_screen`, `ask_screens`, `ask_sources`, `ask_open_conversation`, `attached_asks`, `toast`) so window routing and toasts stop waking background-data pages.
2. `SettingsState` (`settings`, `settings_writer`, `inference_label`, `remote_hosts`, `privacy`, `audio_inputs`, `access`, `shortcut_recording`, `dictation_shortcut_inactive`) so `SettingsPage`, `Desktop` shortcuts, and `AgentModel` observe settings directly without revision counters.
3. `LibraryState` (`library`, `meetings`, `meetings_loaded`, `revision`, `open_action_count`, `importing`, `processing`, `digest_running`, `project_notes_running`, `follow_up`, `meeting_preparations`, `calendar`) for workspace pages (`Today`, `Meetings`, `Actions`, `Timeline`, `People`, `Projects`, `Ask`).
4. `ModelDownloadState` (`models`, `downloads`, `cancelled_downloads`, `model_checks`, `connection_check`, `sample_setup`, `speech`) so model download progress only wakes Settings, Onboarding, and Meetings.
5. `BackgroundServicesState` (`background`, `day_memory_paused`, `screen`, `files`, `agent_notes`, `dream`, `routines`, `retention`, `companion`, `pairing_prompt`, `recent_dictations`, `last_dictation`, `last_dictation_details`, `selection_actions`, `recording`, `recording_statuses`, `capture_warnings`, `last_audio_recovery`) for infrequent background status panels and tray/status readouts.

Where: `LinuxWindows/crates/lokalbot-app/src/state.rs` (`AppData`).

## Window sizes and split panes on macOS 26

### The workspace minimum height subtracts the doubled toolbar

`NavigationSplitView` counts the 52 pt titlebar and toolbar in its own minimum, and the full-size-content window's root hosting view adds it again, so a 600 pt minimum kept the window at least 704 pt tall. Subtracting the second count makes the window's minimum the workspace plus one toolbar.

Where: `LokalBot/Support/DesignSystem.swift` (`View.workspaceMinimumHeight`), `LokalBotTests/Views/Window/MainWindowMinimumSizeTests.swift` (`MainWindowMinimumSizeTests`).

### A detail split states its panes' real minimum width

The minimum width of an `HSplitView` in the main window's detail column is its visible panes' minimums plus their 1 pt dividers. From macOS 26 the detail column runs under the sidebar, an AppKit split adds the sidebar's width to its own minimum, and `NavigationSplitView` adds the sidebar again, so Meetings could not shrink below about 1,100 pt. Stating the real minimum keeps the window resizable down to sidebar plus panes; `MainWindowMinimumSizeTests` checks both minimums by hosting the split structure in an off-screen full-size-content window with no autosaved split.

Where: `LokalBot/Support/SplitPaneAccessibility.swift` (`View.detailSplitMinimumWidth`), `LokalBotTests/Views/Window/MainWindowMinimumSizeTests.swift` (`MainWindowMinimumSizeTests`).

### Agent has no nested `NavigationSplitView`

The main window already owns navigation. A second, nested `NavigationSplitView` lets its inferred detail minimum grow with the transcript and can prevent the window shrinking.

Where: `LokalBot/Views/Agent/AgentView.swift` (`AgentView.body`).

### Pane widths are measured without the part under the sidebar

From macOS 26 the detail column runs under the sidebar, so the pane beside it is wider than what shows, and AppKit reports the hidden part as the pane's safe-area inset; widths are chosen, held and compared as the person sees them. Without this, on hosted macOS 26 the Projects list opened at its minimum width and selecting a project widened it to its maximum. The test saves no divider position, so it writes nothing to the preferences.

Where: `LokalBot/Support/SplitPaneAccessibility.swift` (`PaneAnchor.coveredWidth`), `LokalBotTests/Views/Window/SplitPaneBesideSidebarTests.swift` (`SplitPaneBesideSidebarTests`).

### Only a divider drag changes a split pane's width

SwiftUI can re-divide an `HSplitView` when the sibling pane's content changes: the Timeline swapping its day column for a selection's details widened the sessions rail to its maximum, so a settled pane keeps its width and any other resize is put back. A drag is told apart by the mouse event being handled, not by the resize notification, which from macOS 26 at least names a divider on plain layout passes too. A click is not a drag, so selecting a row never counts, and the drag's last step can land on its mouse-up.

Where: `LokalBot/Support/SplitPaneAccessibility.swift` (`HeldPaneWidth`, `DividerDragDetector`).

### On macOS 26 splits stay left-to-right and their panes take the interface's direction

macOS 26 mirrors the main window's `NavigationSplitView` for a right-to-left interface with the detail's toolbar squeezed into the sidebar's strip, and a split view that then appears in the detail never finishes updating its constraints: AppKit throws, and on hosted macOS 26 opening Settings after launching in Arabic, Egyptian Arabic or Urdu quit the app. A split built left-to-right has neither problem and is what changing the language in a running app leaves, so on macOS 26 the splits stay left-to-right and every pane's content takes the interface's direction back.

Where: `LokalBot/Support/SplitPaneAccessibility.swift` (`SplitStructureDirection`), `LokalBotTests/Views/Window/SplitStructureDirectionTests.swift` (`SplitStructureDirectionTests`).

## Controls, focus and input

### Workspace disclosures are a custom control with a full-width hit target

SwiftUI's native macOS `DisclosureGroup` can expose a large accessibility frame whose activation point does not toggle reliably. `WorkspaceDisclosure` keeps the same visual hierarchy and makes mouse, keyboard and UI-test activation deterministic.

Where: `LokalBot/Support/DesignSystem.swift` (`WorkspaceDisclosure`).

### Timeline's day picker keeps its relative-day label inside the toolbar button

Putting a bare `Text` (`Today` / `Yesterday`) beside the day-picker `Button` inside a single `.navigation` `ToolbarItem` `HStack` lets AppKit wrap the stack in a Liquid Glass pill with zero trailing inset, pushing the relative-day label flush against the pill edge while the leading side gets the button's native inset. Hosting the relative-day label inside the `Button` label itself gives the pill symmetric toolbar-button padding and one full-pill hit target aligned with the other toolbar items in the row.

Where: `LokalBot/Views/ScreenMemory/CaptureView.swift` (`TimelineContentView.toolbar`), `LokalBotTests/Views/Window/TimelineToolbarLayoutTests.swift` (`TimelineToolbarLayoutTests`).

### Workspace menus are native pull-down menus with explicit accessibility actions

SwiftUI's macOS 15 `Menu` proxy omits Press/Show Menu on these workspace controls.

Where: `LokalBot/Support/WorkspaceMenu.swift` (`WorkspaceMenu`).

### Focus on appear waits one turn of the main queue

From macOS 26 a focus request made inside `onAppear` is dropped while the window's content is first being installed, so `focusOnAppear`, used for windows that open ready for typing, makes its request one main-queue turn later.

Where: `LokalBot/Support/FocusOnAppear.swift` (`View.focusOnAppear`).

### Onboarding reads the title bar inset from AppKit

The geometry SwiftUI reported for the title bar was zero on macOS 26, which left the stepper in a bar of its own below the traffic lights and the window a title bar too tall. AppKit knows the inset on every system.

Where: `LokalBot/Views/Onboarding/OnboardingView.swift` (`WindowTitleBarReader`).

### A settings switch moved into the header keeps the old switch's confirmations

On Windows and Linux a header switch runs on every flip and does exactly what the page's own switch did before, confirmations included: moving a control never skips one.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/header.rs` (`HeaderSwitch.on_change`).

### Long pickers are built with `with_menu_items()`

The language list is taller than onboarding's window, and GPUI only enables scrolling automatically for `with_menu_items()`.

Where: `LinuxWindows/crates/lokalbot-app/src/ui/settings_row.rs` (`picker`).

## Look and wording

### Titles, buttons and links use sentence case; menu bar commands keep title case

Section titles, panel titles, buttons, links and window titles read as sentences on every platform ("Needs attention", "Hand off"). The Mac's menu bar and the iPad's menu commands keep title case, because the system's own commands beside them do. Feature names (Day Digest, Agent Mode, Quick Recall, Live Radar, Shadow Mode, Personal Context) are names and stay capitalised. Windows and Linux share the Mac's strings, so a label that differs only in case would become a second key to translate.

Where: `LokalBot/Resources/en.lproj/Localizable.strings`, `LinuxWindows/crates/lokalbot-i18n/src/catalogs.rs`.

### Three surfaces: list, page, raised panel

Lists and side columns sit on the window colour, what you open sits on the page colour, and a panel is lighter than the page in both themes, so it reads as raised; its footers and bands are recessed. Every selected row uses one neutral grey (`selection`), which leaves teal for links and for what LokalBot found. On iPad and Android tablets the row open beside its details has the light accent wash instead, and its text keeps its own colours: the system's solid accent fill turns only the title white and leaves the second line unreadable. Panel header icons are neutral for the same reason. A row's meeting link is neutral until the pointer is over it (`quietLink`), so a page of meetings isn't a page of teal.

Where: `LokalBot/Support/DesignTokens.swift` (`Palette`), `LokalBot/Views/Components/SectionPanel.swift`, `LinuxWindows/crates/lokalbot-app/src/theme.rs` (test `panels_are_raised_above_the_page`).

### A highlighted row's colours are picked when it is drawn

A focused list fills the selected row with solid teal, so a teal icon or an orange "Paused" has to turn white on it. SwiftUI sets `backgroundProminence` inside the row's cell: a row view that reads it itself gets the list's value, never sees the highlight, and draws teal on teal. `selectableRow(_:)` is a shape style, so it reads the value where the icon is drawn.

Where: `LokalBot/Support/DesignSystem.swift` (`SelectableRowStyle`, test `SelectableRowStyleTests`).

### A list column's group titles are rows

Meetings, People, Projects, Ask and Agent draw "Today" or "Tracked" as an ordinary row with `SectionHeader`, not as a native section header. On macOS 26 the first row to appear in an empty list under a native header keeps the table's default height of 24 points, which cut the second line off every new Agent task. A task is listed once it has a name, a draft, an attachment or a conversation; until then the column says where tasks will appear.

Where: `LokalBot/Views/Agent/AgentTaskSidebar.swift`, `LokalBot/Agent/AgentSessionTabs.swift` (`isUntouched`, UI test `testStarterOnlyPrefillsAndRuntimeWaitsForExplicitSend`), `LinuxWindows/crates/lokalbot-app/src/pages/agent/sidebar.rs` (`task_rows`).

### An icon says what a click does

A play triangle appears only where clicking plays audio; evidence that opens its source has the quote icon. Evidence times sit at the right end of the title row. Ask buttons use the sparkle magnifier (on Windows and Linux, whose icon set has none, the plain magnifier), and a sparkle alone marks Ask, LokalBot's answers and text LokalBot wrote, never a sample, an upgrade or a promotion. A menu opened by a symbol has no chevron; one opened by text has.

Where: `LokalBot/Views/Components/WorkspacePageBlocks.swift` (`EvidenceTimeButton`), `LokalBot/Support/WorkspaceMenu.swift` (`WorkspaceMenu`), `LinuxWindows/crates/lokalbot-app/src/ui/action_row.rs`.

### A due date is worded in one place

The Actions page, a meeting, Today and find-in-page all say "Due tomorrow" or "Was due Mon, Dec 21" from one function. The phrase it came from ("tomorrow") is in the details and the tooltip, because beside the date it reads as a second, different date.

Where: `LokalBot/Models/Actions/ActionsListPresentation.swift` (`ActionListWording.dueLabel`), `LinuxWindows/crates/lokalbot-app/src/pages/actions/model.rs` (`DueLabel::of_thread`).

### A settings page's header does not repeat its name or say Off

The title bar names the page, so the header card holds the icon, the description, the switch and the status lines, and a section titled like the page hides its title. A switch that is off already says so; only Autocomplete and Dictation add a line, because it says what stops working. Each missing model has its own line and the first one carries **Download**. Settings content is at most 960 points wide, like the other pages, instead of a narrow centred column.

Where: `LokalBot/Views/Settings/SettingsPageHeader.swift`, `LokalBot/Models/Settings/SettingsStatus.swift` (`missingLines`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/status.rs`.

### A retention change that deletes nothing is not reviewed

The review sheet exists to confirm a deletion. When nothing is past the new limit the change applies at once and says "Nothing needed to be deleted."; otherwise the sheet lists only the kinds of record it removes, without rows of zeros. What gets deleted, and the check that the scope hasn't grown since the review, are unchanged.

Where: `LokalBot/Views/Settings/RetentionSettingsControls.swift` (`loadReview`), `LokalBot/Models/ScreenMemory/RetentionReview.swift` (`isEmpty`, `rows`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/retention_review.rs`.

### A Windows or Linux window always has something focused

GPUI looks up Tab in the focused element's key context, so in a window where nothing has focus Tab does nothing: at launch, and after the focused element disappears with its page. `HomeFocus` keeps an invisible starting point, focuses it when the window opens and returns to it when focus is lost. Clickable elements go through `Pressable`, which makes them tab stops with a visible ring.

Where: `LinuxWindows/crates/lokalbot-app/src/ui/home_focus.rs`, `LinuxWindows/crates/lokalbot-app/src/ui/mod.rs` (`Pressable`).

## Quick Recall

### One AppKit responder owns the Quick Recall field's typing and list keys

Combining SwiftUI's text-field bridge with ancestor `onKeyPress` handlers can deliver the same printable key through two input paths on macOS, so a typed character arrived twice. One AppKit responder owns both text insertion and the keys that move through the list, as the ⌘K palette's field did.

Where: `LokalBot/Views/Ask/QuickRecallTextField.swift` (`QuickRecallTextField`).

### Return never runs a command that matches only inside a word

Commands that hold the typed words only inside a word come last and are never preselected; when nothing else is listed, no row is selected, so Return never runs one ("cord" must not start a recording). The arrow keys still reach them.

Where: `LinuxWindows/crates/lokalbot-app/src/windows/quick_recall/model.rs` (`selectable_rows`).

## Languages, text and fonts

### Translation applies to interface copy only

Translation lookup is never applied to user content, model prompts, serialized values, paths or protocol identifiers.

Where: `LinuxWindows/crates/lokalbot-i18n/src/lib.rs`.

### Arguments are substituted once, after translation

Named and numbered fields are replaced once, after translation; argument text is never looked up or interpreted as another template, braces included.

Where: `LinuxWindows/crates/lokalbot-i18n/src/lib.rs` (`format_in`).

### Right-to-left phrases start with the right-to-left mark

GPUI drops a number that starts a right-to-left shaped line ("39م" shows as "م", "3ح 57م" as "ح 57م"); an invisible right-to-left mark at the start keeps it. Phrases whose own text reads left to right, which is all of them in a left-to-right interface, are returned unchanged.

Where: `LinuxWindows/crates/lokalbot-i18n/src/lib.rs` (`directional`).

### Interface paragraphs break lines in logical order before shaping

GPUI 0.3.9 wraps an already-shaped line in glyph order, which is not logical text order for Arabic and Urdu and can produce overflowing, reversed rows. Plain interface paragraphs break at Unicode opportunities before shaping each display line; the source string, input editors and dependency pins are left intact, and single-line or truncated controls keep GPUI's native text element.

Where: `LinuxWindows/crates/lokalbot-app/src/ui/text.rs`.

### The interface font is Geist, with Inter for Hausa

Geist (Vercel with basement.studio, SIL OFL 1.1) is the open family that Claude Desktop's Anthropic Sans credits ("BSPK x Geist x Anthropic"); Anthropic's own fonts have no license to ship. Geist draws the letters of every interface language except Hausa's hooked ɓ ɗ ƙ, so a Hausa interface stays on Inter.

Where: `LinuxWindows/crates/lokalbot-app/src/theme.rs` (`FONT_FAMILY`).

### String tables are bundled as binary

SwiftUI resolves every label through the injected app-language locale, and Foundation re-reads the table on each such lookup; UTF-16 text tables made switching Settings categories take seconds.

Where: `LokalBotTests/Models/App/AppLanguageTests.swift` (`AppLanguageTests.testBundledStringTablesAreBinary`).

### Timeline list times use a hand-built 12-hour pattern

A Timeline list row shows "9:10" on a 12-hour clock, without AM or PM (the list sits under Morning, Afternoon and Evening) and without a leading zero; a 24-hour clock keeps its locale's own form. The pattern is built by hand because `Date.FormatStyle` with the day period omitted pads the hour ("09:10") on macOS 15 and 26.

Where: `LokalBot/Models/Timeline/TimelineDayList.swift` (`TimelineListClock`).

### On Windows and Linux, a page rebuilds the library only while it shows

Every new activity block and stored capture advances `AppData.revision`. People, Projects and Timeline used to reload on each one even when another page was showing, and People and Projects each re-read every transcript, summary and outcome file, which cost seconds of processor time per window switch in a large library. They now reload only when they show and are out of date, as Actions does. On the Mac, views exist only while they show, so there is nothing to gate.

People and Projects share one build (`LibraryProfiles`). One build runs at a time; changes that arrive meanwhile cause a single later build. It is preloaded once, three seconds after the library first loads, so opening either page shows its last contents at once and replaces them when the new build arrives.

An explicit deletion drops the old contents of all three pages at once, whether they are showing or hidden, and a build that started before the deletion is thrown away. The next time one of them opens it says it is loading. `evidence::removals` counts deletions per library: meetings, screen moments, time ranges, retention, coding-agent sessions, saved moments and cleared work memory. It is separate from `AppData.revision`, which also advances for every new activity block.

Because a page can now open with older contents, an edit to people or projects must not write back the copy on screen: that would overwrite a project assignment made from Timeline. Each edit is saved as a change applied to the file as it is on disk at that moment, under the library lock, never as a copy of the whole file from the page. So nothing the page has not seen yet can be lost, whether it came from Timeline, an earlier edit or a save of the other file. Saves run in the order the edits were made. A project's generated note is removed only after the edit that merged or untracked it has been saved.

A minimized window keeps its page, so People or Projects still rebuild there if one of them was showing.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/library_profiles.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/timeline/mod.rs` (`TimelinePage.on_data_changed`), `LinuxWindows/crates/lokalbot-core/src/evidence.rs` (`removals`).

### On the Mac, People and Projects are built before they are opened

People, Projects and the links in Actions come from one build (`WorkMemoryConnections`). It used to start when one of those pages opened, and nothing showed until the whole build finished, about four seconds with 140 meetings and a month of Timeline. It is now loaded three seconds after the library and its outcomes are ready, as on Windows and Linux, so a page shows its last contents at once and replaces them when the new build arrives.

One build runs at a time, and changes that arrive meanwhile cause a single later build. A change used to cancel the build in progress and start over, so steady changes could hold the first contents back. If a page opens before the first build finishes, the people list shows as soon as it is ready, a small part of the work, and notes and projects follow. Later builds replace everything together, so notes on screen don't disappear and return.

A deletion (`EvidenceChange.removal`), scheduled retention and cleared work memory drop the contents and the build in progress at once, whichever page is showing. An edit keeps the last contents until the next build.

Where: `LokalBot/Services/People/WorkMemoryConnections.swift` (`refresh`, `discard`), `LokalBot/AppState.swift` (`preloadConnections`, `discardConnections`).

## Consequences

- A menu-bar-only launch must show no window and closing the window must not quit; changes to the launch path have to keep window restoration off before SwiftUI starts and the eviction backstop in place.
- Changing the main window's split structure needs checking on macOS 26 for minimum sizes, pane widths and right-to-left layouts; `MainWindowMinimumSizeTests`, `SplitPaneBesideSidebarTests` and `SplitStructureDirectionTests` cover the known failures.
- Observation is expensive: assign `@Published` values only on change, keep fast ticks off `AppState`, give the App scene its values through `AppSceneState`, and on Windows and Linux coalesce engine events per frame, keep streaming state in dedicated entities, serialize settings writes, and keep database reads out of drawing.
