use crate::i18n::h_flex;
use crate::ui::controls::ControlHeight as _;
use crate::updates;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use lokalbot_core::settings::{AppTheme, TextSize};

use super::{Section, SettingsPage, catalog};
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::{Ico, settings_row};

const THEMES: [AppTheme; 3] = [AppTheme::System, AppTheme::Light, AppTheme::Dark];
const SIZES: [TextSize; 5] = [
    TextSize::Small,
    TextSize::Standard,
    TextSize::Large,
    TextSize::Larger,
    TextSize::Largest,
];
pub const REPOSITORY: &str = "https://github.com/stevyhacker/LokalBot";

impl SettingsPage {
    pub(super) fn general_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let settings = self.data.read(cx).settings.clone();
        let data = self.data.clone();
        let theme_index = THEMES
            .iter()
            .position(|t| *t == settings.app_theme)
            .unwrap_or(0);
        let size_index = SIZES
            .iter()
            .position(|t| *t == settings.text_size)
            .unwrap_or(1);

        let general = Section::new(lokalbot_i18n::tr("General"))
            .row(
                "settings.launchAtLogin",
                self.toggle(
                    "settings.launchAtLogin",
                    lokalbot_i18n::tr("Launch LokalBot at login"),
                    Some(lokalbot_i18n::tr("Start automatically so it's ready to catch meetings.")),
                    settings.launch_at_login,
                    |s, v| s.launch_at_login = v,
                    cx,
                ),
            )
            .row(
                "settings.runInTray",
                self.toggle(
                    "settings.runInTray",
                    lokalbot_i18n::tr("Keep LokalBot running in the system tray"),
                    Some(lokalbot_i18n::tr("Closing the window keeps LokalBot running in the system tray, ready to catch meetings. Quit from the tray menu.")),
                    settings.run_in_tray,
                    |s, v| s.run_in_tray = v,
                    cx,
                ),
            );

        let theme_data = data.clone();
        let size_data = data.clone();
        let appearance = Section::new(lokalbot_i18n::tr("Appearance"))
            .row(
                "settings.appLanguage",
                settings_row::row(
                    "settings.appLanguage",
                    lokalbot_i18n::tr("App language"),
                    None,
                    crate::i18n::language_picker("settings-language", cx),
                    self.is_focused("settings.appLanguage"),
                    cx,
                ),
            )
            .row(
                "settings.appTheme",
                settings_row::row(
                    "settings.appTheme",
                    lokalbot_i18n::tr("Theme"),
                    Some(
                        lokalbot_i18n::tr("Use light or dark windows regardless of the system setting, or follow it.")
                            .into(),
                    ),
                    settings_row::segmented(
                        "settings-theme",
                        &THEMES.map(catalog::theme_label),
                        theme_index,
                        move |index, _, cx| {
                            let theme = THEMES[index];
                            theme_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.app_theme = theme, cx)
                            });
                        },
                        cx,
                    ),
                    self.is_focused("settings.appTheme"),
                    cx,
                ),
            )
            .row(
                "settings.textSize",
                settings_row::row(
                    "settings.textSize",
                    lokalbot_i18n::tr("Text size"),
                    Some(lokalbot_i18n::tr("Scales text across LokalBot's windows.").into()),
                    settings_row::segmented(
                        "settings-text-size",
                        &SIZES.map(catalog::text_size_label),
                        size_index,
                        move |index, _, cx| {
                            let size = SIZES[index];
                            size_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.text_size = size, cx)
                            });
                        },
                        cx,
                    ),
                    self.is_focused("settings.textSize"),
                    cx,
                ),
            )
            .row(
                "settings.textPreview",
                settings_row::content_row(
                    "settings.textPreview",
                    div()
                        .text_size(ty::BODY)
                        .text_color(cx.lb().text_secondary)
                        .child(crate::ui::text::paragraph(lokalbot_i18n::tr("Meeting notes, transcripts, and actions will look like this."))),
                    false,
                    cx,
                ),
            );

        let updates = self.updates_section(&settings, cx);
        let about = Section::new(lokalbot_i18n::tr("About"))
            .row(
                "settings.githubStar",
                settings_row::row(
                    "settings.githubStar",
                    lokalbot_i18n::tr("Open source"),
                    Some(
                        lokalbot_i18n::tr("LokalBot is free and built by one person. A GitHub star helps others find it.")
                            .into(),
                    ),
                    Button::new("settings-github-star")
                        .outline()
                        .control_height()
                        .icon(Icon::new(Ico::Star))
                        .label(lokalbot_i18n::tr("Star on GitHub"))
                        .on_click(|_, _, cx| cx.open_url(REPOSITORY))
                        .into_any_element(),
                    false,
                    cx,
                ),
            );

        vec![general, appearance, updates, about]
    }

    pub(super) fn ask_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let settings = self.data.read(cx).settings.clone();
        let data = self.data.clone();
        let shortcut_help: SharedString = lokalbot_i18n::format("Press {0} in any app to search your work memory or ask a question. LokalBot registers only this shortcut and never reads other keystrokes.", &[("0", settings.quick_recall_shortcut.to_string())])
        .into();
        let shortcut_data = data.clone();
        let shortcut = Section::new(lokalbot_i18n::tr("Shortcut"))
            .row(
                "settings.quickRecallEnabled",
                settings_row::row(
                    "settings.quickRecallEnabled",
                    lokalbot_i18n::tr("Enable the system-wide Ask shortcut"),
                    Some(shortcut_help),
                    settings_row::switch(
                        "settings.quickRecallEnabled",
                        settings.quick_recall_enabled,
                        move |on, _, cx| {
                            shortcut_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.quick_recall_enabled = on, cx)
                            })
                        },
                    ),
                    self.is_focused("settings.quickRecallEnabled"),
                    cx,
                ),
            )
            .row(
                "settings.quickRecallShortcut",
                settings_row::row(
                    "settings.quickRecallShortcut",
                    lokalbot_i18n::tr("Ask shortcut"),
                    None,
                    self.quick_recall_shortcut.clone(),
                    self.is_focused("settings.quickRecallShortcut"),
                    cx,
                ),
            );

        let selection_help: SharedString = lokalbot_i18n::format("Select text in any app and press {0} to rewrite, translate, summarize, or answer it with your Think model. Actions marked “with my memory” also search your meetings. LokalBot reads the selection only when you press the shortcut, skips excluded apps and password fields, and keeps nothing. Apps that hide their selection from accessibility tools are copied with Ctrl+C, then your clipboard is restored. Terminals are never sent Ctrl+C.", &[("0", settings.selection_actions_shortcut.to_string())])
        .into();
        let selection_data = data.clone();
        let mut selection_actions = Section::new(lokalbot_i18n::tr("Selection actions"))
            .row(
                "settings.selectionActionsEnabled",
                settings_row::row(
                    "settings.selectionActionsEnabled",
                    lokalbot_i18n::tr("Enable the selection actions shortcut"),
                    Some(selection_help),
                    settings_row::switch(
                        "settings.selectionActionsEnabled",
                        settings.selection_actions_enabled,
                        move |on, _, cx| {
                            selection_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.selection_actions_enabled = on, cx)
                            })
                        },
                    ),
                    self.is_focused("settings.selectionActionsEnabled"),
                    cx,
                ),
            )
            .row(
                "settings.selectionActionsShortcut",
                settings_row::row(
                    "settings.selectionActionsShortcut",
                    lokalbot_i18n::tr("Selection actions shortcut"),
                    None,
                    self.selection_actions_shortcut.clone(),
                    self.is_focused("settings.selectionActionsShortcut"),
                    cx,
                ),
            );
        if let Some(limitation) = lokalbot_platform::selection::limitation() {
            selection_actions = selection_actions.row(
                "settings.selectionActionsLimitation",
                settings_row::content_row(
                    "settings.selectionActionsLimitation",
                    settings_row::help(lokalbot_i18n::tr(limitation).to_string(), cx),
                    false,
                    cx,
                ),
            );
        }

        let sources = self.ask_sources_section(&settings, cx);
        let mut shadow = Section::new(lokalbot_i18n::tr("Local Shadow"));
        let wayland = lokalbot_platform::session::is_wayland();
        let apps = if cfg!(windows) {
            "Word, LibreOffice Writer, Notepad"
        } else {
            "LibreOffice Writer, Evince, Mousepad, gedit"
        };
        for (id, title, help, enabled, update) in [
            (
                "settings.shadowLocalEnabled",
                "Use Local Shadow",
                if wayland {
                    lokalbot_i18n::tr("Local Shadow requires X11 on Linux.").to_string()
                } else if settings.shadow_live_enabled {
                    format!("Ctrl+Alt+J · {} {apps}", lokalbot_i18n::tr("Press once and speak in English."))
                } else {
                    format!(
                        "Ctrl+Alt+J · {} {} {apps}",
                        lokalbot_i18n::tr("Tap to type. Hold to speak. Use English commands."),
                        lokalbot_i18n::tr("No screenshots or cloud requests.")
                    )
                },
                settings.shadow_local_enabled,
                (|s: &mut lokalbot_core::Settings, on| {
                    s.shadow_local_enabled = on;
                }) as fn(&mut lokalbot_core::Settings, bool),
            ),
            (
                "settings.shadowLiveEnabled",
                "Hands-free session",
                lokalbot_i18n::tr("Listen and read the active window until you say “Stop”. Audio and frames stay in memory.").to_string(),
                settings.shadow_live_enabled,
                (|s: &mut lokalbot_core::Settings, on| {
                    s.shadow_live_enabled = on;
                }) as fn(&mut lokalbot_core::Settings, bool),
            ),
            (
                "settings.shadowControlEnabled",
                "Allow document changes",
                lokalbot_i18n::tr("Format text, zoom or insert reviewed text.").to_string(),
                settings.shadow_control_enabled,
                (|s: &mut lokalbot_core::Settings, on| {
                    s.shadow_control_enabled = on;
                }) as fn(&mut lokalbot_core::Settings, bool),
            ),
            (
                "settings.shadowMeetingsEnabled",
                "Allow meeting drafts",
                format!(
                    "{} “Draft from meeting Northwind”",
                    lokalbot_i18n::tr("Draft from the notes of one named meeting.")
                ),
                settings.shadow_meetings_enabled,
                (|s: &mut lokalbot_core::Settings, on| {
                    s.shadow_meetings_enabled = on;
                }) as fn(&mut lokalbot_core::Settings, bool),
            ),
        ] {
            let data = data.clone();
            shadow = shadow.row(
                id,
                settings_row::row(
                    id,
                    lokalbot_i18n::tr(title),
                    Some(help.into()),
                    settings_row::switch(id, enabled, move |on, _, cx| {
                        data.update(cx, |data, cx| data.update_settings(|s| update(s, on), cx))
                    })
                    .disabled(
                        !enabled
                            && (wayland
                                || (id == "settings.shadowLiveEnabled" && !settings.shadow_local_enabled)
                                || (id == "settings.shadowMeetingsEnabled"
                                    && !settings.shadow_control_enabled)),
                    ),
                    self.is_focused(id),
                    cx,
                ),
            );
        }
        if settings.shadow_live_enabled && !wayland {
            use lokalbot_ai::catalog::LivePair;
            use lokalbot_core::settings::ShadowLiveModel;
            const MODES: [ShadowLiveModel; 3] = [
                ShadowLiveModel::Automatic,
                ShadowLiveModel::Compact,
                ShadowLiveModel::Qwen4,
            ];
            let model_id = "settings.shadowLiveModel";
            let target = data.clone();
            shadow = shadow.row(
                model_id,
                settings_row::row(
                    model_id,
                    lokalbot_i18n::tr("Model"),
                    (settings.shadow_live_model == ShadowLiveModel::Automatic)
                        .then(|| lokalbot_i18n::tr("Automatic chooses an installed model based on memory and response time.").into()),
                    settings_row::segmented(
                        model_id,
                        &MODES.map(catalog::shadow_model_label),
                        MODES
                            .iter()
                            .position(|m| *m == settings.shadow_live_model)
                            .unwrap_or(0),
                        move |index, _, cx| {
                            target.update(cx, |data, cx| {
                                data.update_settings(|s| s.shadow_live_model = MODES[index], cx)
                            });
                        },
                        cx,
                    ),
                    self.is_focused(model_id),
                    cx,
                ),
            );
            let state = data.read(cx);
            let pair = LivePair::select(
                settings.shadow_live_model,
                || {
                    cx.try_global::<crate::bridge::EngineHandle>()
                        .is_some_and(|engine| engine.0.runtime().large_live_model_ready())
                },
                |entry| state.models.installed.iter().any(|id| id == entry.id),
            );
            let models = pair.unwrap_or(LivePair::Compact).entries();
            let needed: Vec<_> = models
                .into_iter()
                .filter(|entry| !state.models.installed.iter().any(|id| id == entry.id))
                .collect();
            let progress = needed
                .iter()
                .find_map(|entry| state.downloads.get(entry.id).filter(|d| d.error.is_none()));
            let id = "settings.shadowVisionModel";
            let control = if needed.is_empty() {
                settings_row::value(lokalbot_i18n::tr("Ready"), cx).into_any_element()
            } else if let Some(download) = progress {
                settings_row::value(
                    lokalbot_i18n::format(
                        "Downloading · {0}%",
                        &[("0", format!("{}", (download.fraction() * 100.).round()))],
                    ),
                    cx,
                )
                .into_any_element()
            } else {
                let total = needed.iter().map(|entry| entry.size_bytes).sum();
                let data = data.clone();
                Button::new(id)
                    .control_height()
                    .outline()
                    .label(lokalbot_i18n::format(
                        "Download · {size}",
                        &[("size", super::models::size_label(total))],
                    ))
                    .on_click(move |_, _, cx| {
                        data.update(cx, |data, cx| {
                            for entry in &needed {
                                data.request(
                                    crate::state::AppEvent::DownloadModel(entry.id.into()),
                                    cx,
                                );
                            }
                        })
                    })
                    .into_any_element()
            };
            shadow = shadow.row(
                id,
                settings_row::row(
                    id,
                    format!("{} · {}", models[0].display_name, lokalbot_i18n::tr("Vision")),
                    (settings.shadow_live_model == ShadowLiveModel::Automatic)
                        .then(|| lokalbot_i18n::tr("Optional for pictures and colors. Without it, answers use visible text.").into()),
                    control,
                    false,
                    cx,
                ),
            );
        }
        vec![shortcut, selection_actions, shadow, sources]
    }

    fn ask_sources_section(
        &mut self,
        settings: &lokalbot_core::Settings,
        cx: &mut Context<Self>,
    ) -> Section {
        let on_off = |on: bool| if on { "On" } else { "Off" };
        let rows = [
            (
                "settings.askSources",
                crate::state::SettingsCategory::Meetings,
                "Meetings",
                "On",
            ),
            (
                "settings.askSources.dayMemory",
                crate::state::SettingsCategory::DayMemory,
                "Screen & activity",
                on_off(
                    settings.screen_context_capture_mode
                        != lokalbot_core::ScreenContextMode::ActivityOnly,
                ),
            ),
            (
                "settings.askSources.files",
                crate::state::SettingsCategory::Files,
                "Files",
                on_off(settings.file_search_enabled),
            ),
            (
                "settings.askSources.personalContext",
                crate::state::SettingsCategory::PersonalContext,
                "About you",
                on_off(settings.ask_memory_enabled),
            ),
        ];
        let mut section = Section::new(lokalbot_i18n::tr("What Ask can search"));
        for (id, category, title, value) in rows {
            let page = cx.entity();
            section = section.row(
                id,
                settings_row::row(
                    id,
                    lokalbot_i18n::tr(title),
                    None,
                    settings_row::link_button(
                        id,
                        lokalbot_i18n::tr(value),
                        move |window, cx| {
                            page.update(cx, |page, cx| page.select_category(category, window, cx))
                        },
                        cx,
                    ),
                    self.is_focused(id),
                    cx,
                ),
            );
        }
        section
    }

    fn updates_section(
        &mut self,
        settings: &lokalbot_core::Settings,
        cx: &mut Context<Self>,
    ) -> Section {
        let Some(entity) = updates::global(cx) else {
            return Section::new(lokalbot_i18n::tr("Updates"));
        };
        let updates = entity.read(cx);
        let enabled = updates.enabled();
        let busy = updates.status.busy();
        let status = updates::status_text(updates);
        let offer = updates.status.release().cloned().map(|release| {
            (
                updates::offer_text(updates, &release),
                updates.route(&release),
                release,
            )
        });
        let mut section = Section::new(lokalbot_i18n::tr("Updates"));
        if enabled {
            section = section.row(
                "settings.checkForUpdates",
                self.toggle(
                    "settings.checkForUpdates",
                    lokalbot_i18n::tr("Check for updates automatically"),
                    Some(lokalbot_i18n::tr("Checks GitHub when LokalBot starts and once a day. Nothing is downloaded until you choose to install.")),
                    settings.check_for_updates,
                    |s, v| s.check_for_updates = v,
                    cx,
                ),
            );
        }
        let check = entity.clone();
        section = section.row(
            "settings.currentVersion",
            settings_row::row(
                "settings.currentVersion",
                lokalbot_i18n::tr("Current version"),
                Some(status),
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(settings_row::value(env!("CARGO_PKG_VERSION"), cx))
                    .when(enabled, |row| {
                        row.child(
                            Button::new("settings-check-updates")
                                .outline()
                                .control_height()
                                .label(lokalbot_i18n::tr("Check for updates…"))
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    check.update(cx, |updates, cx| updates.check(true, cx))
                                }),
                        )
                    })
                    .child(settings_row::link_button(
                        "settings-releases",
                        lokalbot_i18n::tr("Releases"),
                        |_, cx| cx.open_url(&format!("{REPOSITORY}/releases")),
                        cx,
                    )),
                self.is_focused("settings.currentVersion"),
                cx,
            ),
        );
        if let Some((help, route, release)) = offer {
            let install = entity.clone();
            let notes = release.feed.release_notes_url.clone();
            let action = match route {
                updates::Route::Install => Some(
                    Button::new("settings-install-update")
                        .primary()
                        .control_height()
                        .label(lokalbot_i18n::tr("Install and relaunch"))
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            install.update(cx, |updates, cx| updates.install(cx))
                        }),
                ),
                updates::Route::Download => Some(
                    Button::new("settings-download-update")
                        .outline()
                        .control_height()
                        .label(lokalbot_i18n::tr("Download"))
                        .on_click(|_, _, cx| updates::open_release_page(cx)),
                ),
                updates::Route::PackageManager => None,
            };
            section = section.row(
                "settings.updateAvailable",
                settings_row::row(
                    "settings.updateAvailable",
                    lokalbot_i18n::format(
                        "LokalBot {version} is available",
                        &[("version", release.version.to_string())],
                    ),
                    Some(help),
                    h_flex().gap(px(10.)).items_center().children(action).child(
                        settings_row::link_button(
                            "settings-release-notes",
                            lokalbot_i18n::tr("Release Notes"),
                            move |_, cx| cx.open_url(&notes),
                            cx,
                        ),
                    ),
                    self.is_focused("settings.updateAvailable"),
                    cx,
                ),
            );
        }
        section
    }
}
