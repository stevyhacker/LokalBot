use crate::i18n::h_flex;
use crate::ui::controls::ControlHeight as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Escape as InputEscape, IndentInline, Input, InputEvent, InputState, MoveRight, OutdentInline,
    Textarea, TextareaState,
};
use gpui_kit::component::slider::Slider;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    Styled as _, Subscription, Window, canvas, div, px,
};
use lokalbot_ai::autocomplete::memory;
use lokalbot_ai::autocomplete::server::{self, Route};
use lokalbot_core::Settings;
use lokalbot_core::cotyping_stats::UsageRange;
use lokalbot_core::settings::{
    AcceptGranularity, CotypingAcceptKey, CotypingAppMode, CotypingAppOverride, CotypingBackend,
    CotypingEscapeBehavior, CotypingFullAcceptKey,
};
use lokalbot_engine::{AutocompleteCommand, Command};
use lokalbot_platform::autocomplete::session::replaced_bytes;
use lokalbot_platform::autocomplete::{AcceptKeys, InterceptedKey, Support};

use super::subpage::Subpage;
use super::{Section, SettingsPage, models, writing_rehearsal, writing_server};
use crate::state::{AppEvent, SettingsCategory};
use crate::theme::UiFont as _;
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::{self, Ico, settings_row};
use lokalbot_i18n::fill;

pub const PRACTICE_OPENING: &str = "Hi Sarah, thanks for the update. I wanted to follow";

pub fn granularity_label(granularity: AcceptGranularity) -> &'static str {
    match granularity {
        AcceptGranularity::Word => lokalbot_i18n::tr("One word"),
        AcceptGranularity::Phrase => lokalbot_i18n::tr("One phrase"),
    }
}

pub fn accept_key_label(key: CotypingAcceptKey) -> &'static str {
    match key {
        CotypingAcceptKey::Tab => lokalbot_i18n::tr("Tab"),
        CotypingAcceptKey::RightArrow => lokalbot_i18n::tr("Right Arrow"),
    }
}

pub fn full_accept_key_label(key: CotypingFullAcceptKey) -> &'static str {
    match key {
        CotypingFullAcceptKey::Backtick => "`",
        CotypingFullAcceptKey::RightArrow => lokalbot_i18n::tr("Right Arrow"),
        CotypingFullAcceptKey::DoubleTap => lokalbot_i18n::tr("Double-tap accept key"),
        CotypingFullAcceptKey::Off => lokalbot_i18n::tr("Off"),
    }
}

pub fn escape_label(behavior: CotypingEscapeBehavior) -> &'static str {
    match behavior {
        CotypingEscapeBehavior::Pause => lokalbot_i18n::tr("Dismiss and pause briefly"),
        CotypingEscapeBehavior::PassThrough => {
            lokalbot_i18n::tr("Dismiss and send Escape to the app")
        }
    }
}

pub fn accept_hint(settings: &Settings) -> String {
    let key = accept_key_label(settings.cotyping_accept_key).to_string();
    let first = if settings.cotyping_accept_granularity == AcceptGranularity::Word {
        lokalbot_i18n::format("{0} accepts the next word", &[("0", key.clone())])
    } else {
        lokalbot_i18n::format("{0} accepts the next phrase", &[("0", key.clone())])
    };
    let mut parts = vec![first];
    if settings.cotyping_full_accept_key == CotypingFullAcceptKey::DoubleTap {
        parts.push(lokalbot_i18n::format(
            "Double-tap {0} accepts the rest",
            &[("0", key)],
        ));
    } else {
        let keys = AcceptKeys::from_settings(settings);
        if keys.full.is_some() {
            parts.push(lokalbot_i18n::format(
                "{0} accepts the rest",
                &[(
                    "0",
                    full_accept_key_label(settings.cotyping_full_accept_key).to_string(),
                )],
            ));
        }
    }
    parts.push(lokalbot_i18n::tr("Esc dismisses").to_string());
    parts.join(" · ")
}

const INVENTORY_LIFETIME: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Inventory {
    recent_meetings: usize,
    meeting_facts: usize,
    screen_facts: usize,
    mixed_facts: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ContextState {
    Off,
    Available(String),
    Unavailable(String),
    NothingSaved(String),
}

fn counted_meetings(count: usize) -> String {
    if count == 1 {
        lokalbot_i18n::tr("1 meeting").to_string()
    } else {
        lokalbot_i18n::format("{0} meetings", &[("0", count.to_string())])
    }
}

fn counted_facts(count: usize) -> String {
    if count == 1 {
        lokalbot_i18n::tr("1 saved fact").to_string()
    } else {
        lokalbot_i18n::format("{0} saved facts", &[("0", count.to_string())])
    }
}

fn visible_text_state(settings: &Settings, other_apps: bool) -> ContextState {
    if !settings.cotyping_use_visible_context {
        return ContextState::Off;
    }
    if !settings.cotyping_enabled {
        return ContextState::Unavailable(
            lokalbot_i18n::tr("Unavailable: autocomplete is off.").to_string(),
        );
    }
    if !other_apps {
        return ContextState::Unavailable(
            lokalbot_i18n::tr("Unavailable: this desktop does not let LokalBot read other apps.")
                .to_string(),
        );
    }
    ContextState::Available(
        lokalbot_i18n::tr("Available in apps that expose their text to accessibility.").to_string(),
    )
}

fn window_text_state(settings: &Settings, other_apps: bool, ocr_ready: bool) -> ContextState {
    if !settings.cotyping_use_window_text {
        return ContextState::Off;
    }
    if !settings.cotyping_enabled {
        return ContextState::Unavailable(
            lokalbot_i18n::tr("Unavailable: autocomplete is off.").to_string(),
        );
    }
    if !other_apps {
        return ContextState::Unavailable(
            lokalbot_i18n::tr("Unavailable: this desktop does not let LokalBot read other apps.")
                .to_string(),
        );
    }
    if !ocr_ready {
        return ContextState::Unavailable(
            lokalbot_i18n::tr("Unavailable: the text recognition model is not downloaded.")
                .to_string(),
        );
    }
    ContextState::Available(
        lokalbot_i18n::tr(
            "Available in every app except excluded apps, sites and private windows.",
        )
        .to_string(),
    )
}

fn meeting_memory_state(settings: &Settings, inventory: &Inventory) -> ContextState {
    if !settings.cotyping_use_meeting_memory {
        return ContextState::Off;
    }
    if inventory.recent_meetings == 0 && inventory.meeting_facts == 0 {
        return ContextState::NothingSaved(
            lokalbot_i18n::tr("Nothing to use yet: no meetings or meeting-derived work memory in the last 90 days.").to_string(),
        );
    }
    let mut parts = Vec::new();
    if inventory.recent_meetings > 0 {
        parts.push(counted_meetings(inventory.recent_meetings));
    }
    if inventory.meeting_facts > 0 {
        parts.push(counted_facts(inventory.meeting_facts));
    }
    ContextState::Available(lokalbot_i18n::format(
        "Available: {0} from the last 90 days.",
        &[("0", parts.join(" and "))],
    ))
}

fn screen_memory_state(settings: &Settings, inventory: &Inventory) -> ContextState {
    if !settings.cotyping_use_screen_memory {
        return ContextState::Off;
    }
    let blocked = if settings.cotyping_use_meeting_memory {
        0
    } else {
        inventory.mixed_facts
    };
    let usable = inventory.screen_facts + inventory.mixed_facts - blocked;
    if usable > 0 {
        let mut text = lokalbot_i18n::format(
            "Available: {0} from the last 90 days.",
            &[("0", counted_facts(usable))],
        );
        if blocked > 0 {
            text.push(' ');
            text.push_str(&lokalbot_i18n::format(
                "{0} more also draw on meetings and need Facts from your meetings.",
                &[("0", blocked.to_string())],
            ));
        }
        return ContextState::Available(text);
    }
    if blocked > 0 {
        return ContextState::Unavailable(if blocked == 1 {
            lokalbot_i18n::tr("Unavailable: the 1 saved fact also draws on meetings. Turn on Facts from your meetings.").to_string()
        } else {
            lokalbot_i18n::format(
                "Unavailable: the {0} saved facts also draw on meetings. Turn on Facts from your meetings.",
                &[("0", blocked.to_string())],
            )
        });
    }
    ContextState::NothingSaved(if settings.dreaming_enabled {
        lokalbot_i18n::tr(
            "Nothing to use yet: no screen-derived work memory is saved. Overnight review adds it.",
        )
        .to_string()
    } else {
        lokalbot_i18n::tr("Nothing to use yet: no screen-derived work memory is saved, and Overnight review is off, so none is being added.").to_string()
    })
}

pub struct WritingState {
    languages: Entity<InputState>,
    notes: Entity<TextareaState>,
    new_override_app: Entity<InputState>,
    selected_override_id: Option<String>,
    pub(super) server: writing_server::ServerDraft,
    pub(super) range: UsageRange,
    pub(super) chart_words: bool,
    inventory: Option<(std::time::Instant, Inventory)>,
}

impl WritingState {
    pub fn new(settings: &Settings, window: &mut Window, cx: &mut Context<SettingsPage>) -> Self {
        let languages = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::i18n::placeholder(
                    "Optional, e.g. English, German",
                    window,
                    cx,
                ))
                .default_value(settings.cotyping_languages.clone())
        });
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder(crate::i18n::placeholder(
                    "Names and jargon to keep in mind",
                    window,
                    cx,
                ))
                .default_value(settings.cotyping_extended_context.clone())
        });
        let new_override_app = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "App name or ID (e.g. code, WindowsTerminal)",
                window,
                cx,
            ))
        });
        Self {
            languages,
            notes,
            new_override_app,
            selected_override_id: None,
            server: writing_server::ServerDraft::new(settings, window, cx),
            range: UsageRange::default(),
            chart_words: true,
            inventory: None,
        }
    }

    pub fn subscribe(
        state: &WritingState,
        window: &mut Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe_in(
                &state.languages,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        this.update_settings(move |s| s.cotyping_languages = value, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &state.notes,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        this.update_settings(move |s| s.cotyping_extended_context = value, cx);
                    }
                },
            ),
        ];
        subscriptions.extend(writing_server::ServerDraft::subscribe(
            &state.server,
            window,
            cx,
        ));
        subscriptions
    }

    pub fn sync(&mut self, settings: &Settings, window: &mut Window, cx: &mut App) {
        super::sync_input(&self.languages, &settings.cotyping_languages, window, cx);
        super::sync_text(&self.notes, &settings.cotyping_extended_context, window, cx);
    }
}

impl SettingsPage {
    pub(super) fn practice_sync(&mut self, cx: &mut Context<Self>) {
        let (before, after) = {
            let state = self.practice.read(cx);
            let value = state.value();
            let cursor = state.cursor().min(value.len());
            let before = value.get(..cursor).unwrap_or(value.as_ref()).to_string();
            let after = value.get(cursor..).unwrap_or_default().to_string();
            (before, after)
        };
        if self.practice_text == (before.clone(), after.clone()) {
            return;
        }
        self.practice_text = (before.clone(), after.clone());
        cx.spawn(async move |this, cx| {
            smol::Timer::after(std::time::Duration::from_millis(32)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        if let Some(autocomplete) = crate::autocomplete::global(cx) {
            autocomplete.update(cx, |autocomplete, cx| {
                autocomplete.practice_changed(before, after, cx)
            });
        }
    }

    fn practice_key(
        &mut self,
        key: InterceptedKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = AcceptKeys::from_settings(&self.data.read(cx).settings);
        match keys.is_full(key) {
            Some(whole) => self.practice_accept(whole, window, cx),
            None => false,
        }
    }

    fn practice_accept(
        &mut self,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(autocomplete) = crate::autocomplete::global(cx) else {
            return false;
        };
        let Some(edit) = autocomplete.update(cx, |autocomplete, cx| {
            autocomplete.practice_accept(whole, cx)
        }) else {
            return false;
        };
        self.practice.update(cx, |state, cx| {
            if edit.backward == 0 && edit.forward == 0 {
                state.insert(edit.text, window, cx);
                return;
            }
            let value = state.value();
            let cursor = state.cursor().min(value.len());
            let (before, after) = value.split_at(cursor);
            let (back, forward) = replaced_bytes(before, after, edit.backward, edit.forward);
            state.set_selected_range(cursor - back..cursor + forward, cx);
            state.replace(edit.text, window, cx);
        });
        self.practice_sync(cx);
        true
    }

    fn practice_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        crate::autocomplete::global(cx).is_some_and(|autocomplete| {
            autocomplete.update(cx, |autocomplete, cx| autocomplete.practice_dismiss(cx))
        })
    }

    pub(super) fn writing_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        match self.open_subpage(SettingsCategory::Writing) {
            Some(Subpage::AutocompleteProfile) => vec![self.autocomplete_profile_section(cx)],
            Some(Subpage::AutocompleteExclusions) => {
                vec![self.autocomplete_exclusions_section(cx)]
            }
            Some(Subpage::AutocompleteUsage) => self.autocomplete_usage_sections(cx),
            Some(Subpage::AutocompleteServer) => vec![self.server_section(cx)],
            _ => self.autocomplete_main_sections(cx),
        }
    }

    fn autocomplete_notices(&mut self, cx: &mut Context<Self>) -> Option<Section> {
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        let (support, limitation, server_problem) = match crate::autocomplete::global(cx) {
            Some(autocomplete) => {
                let autocomplete = autocomplete.read(cx);
                (
                    autocomplete.support().clone(),
                    autocomplete.limitation(),
                    autocomplete.server_problem.clone(),
                )
            }
            None => (Support::Available, None, None),
        };
        let route = server::route(&settings, None);
        let uses_server = settings.cotyping_backend != CotypingBackend::OnDevice;
        let mut section = Section::new(None);
        if let Some(feedback) = self.model_setup_feedback(cx) {
            section = section.row("settings-model-switch", feedback);
        }
        let legacy_model = settings.cotyping_backend == CotypingBackend::OnDevice
            && (settings.cotyping_built_in_model_id
                == lokalbot_ai::catalog::PREVIOUS_QUALITY_AUTOCOMPLETE_ID
                || settings.cotyping_built_in_model_id
                    == lokalbot_ai::catalog::PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID);
        if legacy_model {
            let upgrade_data = self.data.clone();
            section = section.row(
                "settings.autocompleteLegacyModelUpgrade",
                settings_row::content_row(
                    "settings.autocompleteLegacyModelUpgrade",
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .child(notice(
                            Ico::Info,
                            lokalbot_i18n::tr("A faster, smaller autocomplete model (Gemma 4 E2B LokalBot v4, 3.02 GB vs 3.85 GB) is available and uses noticeably less memory."),
                            lb.text_secondary,
                            cx,
                        ))
                        .child(
                            h_flex().child(
                                Button::new("settings-autocomplete-upgrade-v4")
                                    .outline()
                                    .control_height()
                                    .label(lokalbot_i18n::tr("Switch to Gemma 4 E2B (LokalBot v4)"))
                                    .on_click(move |_, _, cx| {
                                        let target = lokalbot_ai::catalog::QUALITY_AUTOCOMPLETE_ID;
                                        upgrade_data.update(cx, |data, cx| {
                                            data.update_settings(
                                                |s| s.cotyping_built_in_model_id = target.into(),
                                                cx,
                                            );
                                        });
                                        crate::bridge::send(
                                            Command::DownloadModel(target.into()),
                                            cx,
                                        );
                                    }),
                            ),
                        ),
                    false,
                    cx,
                ),
            );
        }
        match &route {
            Route::Unavailable(problem) if uses_server => {
                section = section.row(
                    "settings.autocompleteServerSetup",
                    settings_row::content_row(
                        "settings.autocompleteServerSetup",
                        notice(
                            Ico::TriangleAlert,
                            writing_server::problem_text(problem),
                            lb.text_secondary,
                            cx,
                        ),
                        false,
                        cx,
                    ),
                );
            }
            Route::Server(endpoint) => {
                if let Some(failure) = server_problem
                    .as_ref()
                    .filter(|problem| problem.identity == endpoint.identity())
                    .map(writing_server::failure_text)
                {
                    section = section.row(
                        "settings.autocompleteServerProblem",
                        settings_row::content_row(
                            "settings.autocompleteServerProblem",
                            notice(Ico::TriangleAlert, failure, lb.attention_text, cx),
                            false,
                            cx,
                        ),
                    );
                }
            }
            _ => {}
        }
        if let Some(steps) = lokalbot_platform::autocomplete::input_source_steps() {
            let mut content = v_flex().w_full().gap(px(6.)).child(notice(
                Ico::Info,
                steps.text,
                lb.text_secondary,
                cx,
            ));
            if let Some(command) = steps.command {
                let copy = command.clone();
                let copied = self.data.clone();
                let mono = {
                    use gpui_kit::component::ActiveTheme as _;
                    cx.theme().mono_font_family.clone()
                };
                content = content.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(ty::SECONDARY)
                                .font_family(mono)
                                .text_color(lb.text_secondary)
                                .child(command),
                        )
                        .child(
                            Button::new("settings-input-source-copy")
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(Ico::Copy))
                                .label(lokalbot_i18n::tr("Copy"))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    copied.update(cx, |data, cx| {
                                        data.show_message(lokalbot_i18n::tr("Copied."), cx)
                                    });
                                }),
                        ),
                );
            }
            section = section.row(
                "settings.autocompleteInputSource",
                settings_row::content_row("settings.autocompleteInputSource", content, false, cx),
            );
        }
        if support == Support::Available
            && let Some(limitation) = limitation.filter(|_| settings.cotyping_enabled)
        {
            section = section.row(
                "settings.autocompleteLimitation",
                settings_row::content_row(
                    "settings.autocompleteLimitation",
                    notice(Ico::Info, limitation, lb.text_secondary, cx),
                    false,
                    cx,
                ),
            );
        }
        (!section.rows.is_empty()).then_some(section)
    }

    fn autocomplete_main_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let (settings, downloads, ocr_ready, usage_empty) = {
            let data = self.data.read(cx);
            (
                data.settings.clone(),
                data.downloads.clone(),
                data.models.screen_text_ready,
                crate::autocomplete::global(cx)
                    .is_none_or(|autocomplete| autocomplete.read(cx).measures.usage.is_empty()),
            )
        };
        let (support, memory_use) = match crate::autocomplete::global(cx) {
            Some(autocomplete) => {
                let autocomplete = autocomplete.read(cx);
                (
                    autocomplete.support().clone(),
                    autocomplete.memory_use.clone(),
                )
            }
            None => (Support::Available, Default::default()),
        };
        let other_apps = support == Support::Available;
        let lb = cx.lb().clone();
        let data = self.data.clone();
        let mut sections: Vec<Section> = self.autocomplete_notices(cx).into_iter().collect();

        let words = settings.cotyping_max_words.clamp(2, 50);
        let words_data = data.clone();
        let suggestions = Section::new(lokalbot_i18n::tr("Suggestions"))
            .row(
                "settings.cotypingMaxWords",
                settings_row::row(
                    "settings.cotypingMaxWords",
                    lokalbot_i18n::tr("Length"),
                    None,
                    settings_row::stepper(
                        "settings-cotyping-words",
                        if settings.cotyping_current_word_only {
                            lokalbot_i18n::tr("Current word only").to_string()
                        } else {
                            fill(
                                lokalbot_i18n::tr("Up to %lld words"),
                                &[&lokalbot_i18n::number(words as usize)],
                            )
                        },
                        !settings.cotyping_current_word_only && words > 2,
                        !settings.cotyping_current_word_only && words < 50,
                        move |step, _, cx| {
                            let next = (words as i32 + step).clamp(2, 50) as u32;
                            words_data.update(cx, |data, cx| {
                                data.update_settings(|s| s.cotyping_max_words = next, cx)
                            });
                        },
                        cx,
                    ),
                    self.is_focused("settings.cotypingMaxWords"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingCurrentWordOnly",
                self.toggle(
                    "settings.cotypingCurrentWordOnly",
                    lokalbot_i18n::tr("Current word only"),
                    Some(lokalbot_i18n::tr(
                        "Finish the word you are typing and never suggest the next word.",
                    )),
                    settings.cotyping_current_word_only,
                    |s, v| s.cotyping_current_word_only = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingDebounceMs",
                settings_row::row(
                    "settings.cotypingDebounceMs",
                    lokalbot_i18n::tr("Wait after you stop typing"),
                    Some(lokalbot_i18n::tr("Shorter shows suggestions sooner").into()),
                    h_flex()
                        .gap(px(10.))
                        .items_center()
                        .child(div().w(px(220.)).child(Slider::new(&self.debounce_slider)))
                        .child(
                            div()
                                .min_w(px(56.))
                                .text_size(ty::BODY)
                                .text_color(lb.text_secondary)
                                .flex()
                                .justify_end()
                                .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                                    "{0} ms",
                                    &[("0", format!("{}", settings.cotyping_debounce_ms))],
                                ))),
                        ),
                    self.is_focused("settings.cotypingDebounceMs"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingAcceptKey",
                self.choice(
                    "settings.cotypingAcceptKey",
                    lokalbot_i18n::tr("Accept with"),
                    None,
                    [CotypingAcceptKey::Tab, CotypingAcceptKey::RightArrow]
                        .map(|key| (key, accept_key_label(key).into()))
                        .to_vec(),
                    settings.cotyping_accept_key,
                    |s, v| s.cotyping_accept_key = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingAcceptGranularity",
                self.choice(
                    "settings.cotypingAcceptGranularity",
                    lokalbot_i18n::tr("Each press accepts"),
                    None,
                    vec![
                        (
                            AcceptGranularity::Word,
                            granularity_label(AcceptGranularity::Word).into(),
                        ),
                        (
                            AcceptGranularity::Phrase,
                            granularity_label(AcceptGranularity::Phrase).into(),
                        ),
                    ],
                    settings.cotyping_accept_granularity,
                    |s, v| s.cotyping_accept_granularity = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingFullAcceptKey",
                self.choice(
                    "settings.cotypingFullAcceptKey",
                    lokalbot_i18n::tr("Accept the rest"),
                    None,
                    [
                        CotypingFullAcceptKey::Backtick,
                        CotypingFullAcceptKey::RightArrow,
                        CotypingFullAcceptKey::DoubleTap,
                        CotypingFullAcceptKey::Off,
                    ]
                    .map(|key| (key, full_accept_key_label(key).into()))
                    .to_vec(),
                    settings.cotyping_full_accept_key,
                    |s, v| s.cotyping_full_accept_key = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingTabMovesToNextField",
                self.toggle(
                    "settings.cotypingTabMovesToNextField",
                    lokalbot_i18n::tr("Tab moves to next field"),
                    Some(lokalbot_i18n::tr("In single-line fields outside chat apps and code editors, Tab dismisses the suggestion and moves to the next field instead of accepting.")),
                    settings.cotyping_tab_moves_to_next_field,
                    |s, v| s.cotyping_tab_moves_to_next_field = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingAutoAcceptTrailingPunctuation",
                self.toggle(
                    "settings.cotypingAutoAcceptTrailingPunctuation",
                    lokalbot_i18n::tr("Include trailing punctuation"),
                    Some(lokalbot_i18n::tr("When off, trailing punctuation is left out when accepting a word or a full completion, so you can end the sentence differently.")),
                    settings.cotyping_auto_accept_trailing_punctuation,
                    |s, v| s.cotyping_auto_accept_trailing_punctuation = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingAddSpaceAfterAccept",
                self.toggle(
                    "settings.cotypingAddSpaceAfterAccept",
                    lokalbot_i18n::tr("Add a space after accepting a word"),
                    None,
                    settings.cotyping_add_space_after_accept,
                    |s, v| s.cotyping_add_space_after_accept = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingEscapeBehavior",
                self.choice(
                    "settings.cotypingEscapeBehavior",
                    lokalbot_i18n::tr("Escape on a suggestion"),
                    Some(lokalbot_i18n::tr("Pausing keeps Escape from also reaching the app and holds suggestions in that field for a few seconds. Escape is never touched when no suggestion is showing.").into()),
                    [CotypingEscapeBehavior::Pause, CotypingEscapeBehavior::PassThrough]
                        .map(|behavior| (behavior, escape_label(behavior).into()))
                        .to_vec(),
                    settings.cotyping_escape_behavior,
                    |s, v| s.cotyping_escape_behavior = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingMultiLine",
                self.toggle(
                    "settings.cotypingMultiLine",
                    lokalbot_i18n::tr("Suggestions longer than one line"),
                    None,
                    settings.cotyping_multi_line,
                    |s, v| s.cotyping_multi_line = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingForceActivateEnabled",
                self.toggle(
                    "settings.cotypingForceActivateEnabled",
                    lokalbot_i18n::tr("Enable force-activate shortcut"),
                    Some(lokalbot_i18n::tr(
                        "Trigger a suggestion on demand even while paused on battery or in an app where completions are off by default.",
                    )),
                    settings.cotyping_force_activate_enabled,
                    |s, v| s.cotyping_force_activate_enabled = v,
                    cx,
                ),
            );
        let suggestions = if settings.cotyping_force_activate_enabled {
            suggestions.row(
                "settings.cotypingForceActivateShortcut",
                settings_row::row(
                    "settings.cotypingForceActivateShortcut",
                    lokalbot_i18n::tr("Force-activate shortcut"),
                    None,
                    self.cotyping_force_activate_shortcut.clone(),
                    self.is_focused("settings.cotypingForceActivateShortcut"),
                    cx,
                ),
            )
        } else {
            suggestions
        };
        sections.push(suggestions);

        let inventory = self.context_inventory(cx);
        let visible_state = visible_text_state(&settings, other_apps);
        let window_state = window_text_state(&settings, other_apps, ocr_ready);
        let meeting_state = meeting_memory_state(&settings, &inventory);
        let screen_state = screen_memory_state(&settings, &inventory);
        let context = Section::new(lokalbot_i18n::tr("What it can read"))
            .row(
                "settings.cotypingUseAppContext",
                self.toggle(
                    "settings.cotypingUseAppContext",
                    lokalbot_i18n::tr("App and window name"),
                    None,
                    settings.cotyping_use_app_context,
                    |s, v| s.cotyping_use_app_context = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingUseClipboard",
                self.toggle(
                    "settings.cotypingUseClipboard",
                    lokalbot_i18n::tr("Clipboard"),
                    None,
                    settings.cotyping_use_clipboard,
                    |s, v| s.cotyping_use_clipboard = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingUseVisibleContext",
                self.toggle(
                    "settings.cotypingUseVisibleContext",
                    lokalbot_i18n::tr("Text above where you type"),
                    Some(
                        lokalbot_i18n::tr("Use nearby messages and labels to suggest relevant replies. Processed on this PC, never saved; capture exclusions apply and private browser windows are skipped."),
                    ),
                    settings.cotyping_use_visible_context,
                    |s, v| s.cotyping_use_visible_context = v,
                    cx,
                ),
            );
        let context = with_state(
            context,
            "settings.cotypingUseVisibleContextState",
            &visible_state,
            cx,
        );
        let context = context.row(
            "settings.cotypingUseWindowText",
            self.toggle(
                "settings.cotypingUseWindowText",
                lokalbot_i18n::tr("The whole window"),
                Some(lokalbot_i18n::tr("Read the whole window you are typing in with on-device text recognition, so suggestions follow the full conversation or page. The image and text stay on this computer and are never saved; capture exclusions apply and private browser windows are skipped.")),
                settings.cotyping_use_window_text,
                |s, v| s.cotyping_use_window_text = v,
                cx,
            ),
        );
        let context = if window_state == ContextState::Off {
            context
        } else {
            context.row(
                "settings.cotypingUseWindowTextState",
                self.window_text_row(&window_state, ocr_ready, &downloads, cx),
            )
        };
        let context = context.row(
            "settings.cotypingUseMeetingMemory",
            self.toggle(
                "settings.cotypingUseMeetingMemory",
                lokalbot_i18n::tr("Facts from your meetings"),
                Some(
                    lokalbot_i18n::tr("Use up to two relevant facts from recent meeting notes, decisions, and work memory to help with names and details. Processed on this PC."),
                ),
                settings.cotyping_use_meeting_memory,
                |s, v| s.cotyping_use_meeting_memory = v,
                cx,
            ),
        );
        let context = with_state(
            context,
            "settings.cotypingUseMeetingMemoryState",
            &meeting_state,
            cx,
        );
        let context = context.row(
            "settings.cotypingUseScreenMemory",
            self.toggle(
                "settings.cotypingUseScreenMemory",
                lokalbot_i18n::tr("Facts from your screen history"),
                Some(lokalbot_i18n::tr("Also allow relevant work memory derived from screen activity and daily journals. Reads what is already saved; it does not capture new screens or start an overnight review. Mixed meeting and screen memories require both settings.")),
                settings.cotyping_use_screen_memory,
                |s, v| s.cotyping_use_screen_memory = v,
                cx,
            ),
        );
        let mut context = with_state(
            context,
            "settings.cotypingUseScreenMemoryState",
            &screen_state,
            cx,
        );
        let memory_use_text = if !memory_use.0.is_empty() {
            Some(lokalbot_i18n::format(
                "Last suggestion used: {0}",
                &[("0", memory_use.0.join(", "))],
            ))
        } else if memory_use.1 {
            Some(lokalbot_i18n::tr("Last suggestion: no relevant memory found.").to_string())
        } else {
            None
        };
        if let Some(text) = memory_use_text {
            context = context.row(
                "settings.cotypingMemoryUse",
                settings_row::content_row(
                    "settings.cotypingMemoryUse",
                    settings_row::help(text, cx),
                    false,
                    cx,
                ),
            );
        }
        let footer = match server::configured_host(&settings)
            .filter(|_| server::leaves_this_computer(&settings))
        {
            Some(host) => notice(
                Ico::Network,
                fill(
                    lokalbot_i18n::tr("Context you turn on here is sent to %@ with what you type."),
                    &[&host],
                ),
                lb.attention_text,
                cx,
            ),
            None => settings_row::help(
                lokalbot_i18n::tr(
                    "Read only while you type, on this PC. Nothing it reads is saved.",
                ),
                cx,
            ),
        };
        context = context.row(
            "settings.cotypingContextDestination",
            settings_row::content_row("settings.cotypingContextDestination", footer, false, cx),
        );
        sections.push(context);

        let mut extras = Section::new(lokalbot_i18n::tr("Extras"))
            .row(
                "settings.cotypingAutocorrect",
                self.toggle(
                    "settings.cotypingAutocorrect",
                    lokalbot_i18n::tr("Fix typos in the current word"),
                    Some(if lokalbot_platform::autocomplete::spell::has_dictionaries() {
                        lokalbot_i18n::tr("Offers a one-key correction for the word you are typing.")
                    } else {
                        lokalbot_i18n::tr("Needs a spelling dictionary on this computer, such as a Hunspell dictionary package for your language.")
                    }),
                    settings.cotyping_autocorrect,
                    |s, v| s.cotyping_autocorrect = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingEmoji",
                self.toggle(
                    "settings.cotypingEmoji",
                    lokalbot_i18n::tr("Suggest emoji"),
                    Some(lokalbot_i18n::tr("Complete :shortcode: emoji.")),
                    settings.cotyping_emoji,
                    |s, v| s.cotyping_emoji = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingMacros",
                self.toggle(
                    "settings.cotypingMacros",
                    lokalbot_i18n::tr("Macros"),
                    Some(lokalbot_i18n::tr(
                        "Complete /macros such as math, dates, units, and currency.",
                    )),
                    settings.cotyping_macros,
                    |s, v| s.cotyping_macros = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingSelectionSynonyms",
                self.toggle(
                    "settings.cotypingSelectionSynonyms",
                    lokalbot_i18n::tr("Synonyms for selected words"),
                    Some(lokalbot_i18n::tr(
                        "Select a word or short phrase and hold still to see contextual synonyms right below it. Press 1–5 to replace your selection.",
                    )),
                    settings.cotyping_selection_synonyms,
                    |s, v| s.cotyping_selection_synonyms = v,
                    cx,
                ),
            );
        if settings.cotyping_selection_synonyms {
            extras = extras.row(
                "settings.cotypingSelectionSynonymsDelayMs",
                settings_row::row(
                    "settings.cotypingSelectionSynonymsDelayMs",
                    lokalbot_i18n::tr("Synonyms delay"),
                    Some(
                        lokalbot_i18n::tr("How long a selection stays put before showing synonyms")
                            .into(),
                    ),
                    h_flex()
                        .gap(px(10.))
                        .items_center()
                        .child(
                            div()
                                .w(px(220.))
                                .child(Slider::new(&self.synonyms_delay_slider)),
                        )
                        .child(
                            div()
                                .min_w(px(56.))
                                .text_size(ty::BODY)
                                .text_color(lb.text_secondary)
                                .flex()
                                .justify_end()
                                .child(crate::ui::text::paragraph(lokalbot_i18n::format(
                                    "{0} ms",
                                    &[(
                                        "0",
                                        format!(
                                            "{}",
                                            settings.cotyping_selection_synonyms_delay_ms
                                        ),
                                    )],
                                ))),
                        ),
                    self.is_focused("settings.cotypingSelectionSynonymsDelayMs"),
                    cx,
                ),
            );
        }
        sections.push(
            extras
                .row(
                    "settings.cotypingMatchHostStyle",
                    self.toggle(
                        "settings.cotypingMatchHostStyle",
                        lokalbot_i18n::tr("Match the app’s font and text color"),
                        None,
                        settings.cotyping_match_host_style,
                        |s, v| s.cotyping_match_host_style = v,
                        cx,
                    ),
                )
                .row(
                    "settings.cotypingPauseInLowPowerMode",
                    self.toggle(
                        "settings.cotypingPauseInLowPowerMode",
                        lokalbot_i18n::tr("Pause in Low Power Mode"),
                        Some(lokalbot_i18n::tr(
                            "Pause suggestions while Low Power Mode is on to save battery.",
                        )),
                        settings.cotyping_pause_in_low_power_mode,
                        |s, v| s.cotyping_pause_in_low_power_mode = v,
                        cx,
                    ),
                ),
        );

        let page = cx.entity();
        let open = move |sub: Subpage| {
            let page = page.clone();
            move |_: &mut Window, cx: &mut App| {
                page.update(cx, |page, cx| page.show_subpage(sub, cx))
            }
        };
        let skipped = lokalbot_core::settings::split_list(&settings.cotyping_excluded_apps).len()
            + lokalbot_core::settings::split_list(&settings.cotyping_excluded_domains).len()
            + settings.cotyping_app_overrides.len();
        let model_name = writing_server::model_display_name(&settings);
        let change = self.change_button(super::status::Role::Autocomplete, cx);
        sections.push(
            Section::new(lokalbot_i18n::tr("More"))
                .row(
                    "settings.cotypingModel",
                    settings_row::row(
                        "settings.cotypingModel",
                        lokalbot_i18n::tr("Autocomplete model"),
                        None,
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(
                                div()
                                    .max_w(px(240.))
                                    .truncate()
                                    .text_size(ty::BODY)
                                    .text_color(lb.text_secondary)
                                    .child(model_name),
                            )
                            .child(change),
                        false,
                        cx,
                    ),
                )
                .row(
                    "settings.autocompleteProfile",
                    super::model_overview::drill_row(
                        "settings-autocomplete-profile",
                        lokalbot_i18n::tr("Writing profile"),
                        Some(lokalbot_i18n::tr(
                            "Your name, style and languages. Dictation uses it too.",
                        )),
                        Some(super::dictation::writing_profile_summary(&settings)),
                        open(Subpage::AutocompleteProfile),
                        cx,
                    ),
                )
                .row(
                    "settings.autocompleteExclusions",
                    super::model_overview::drill_row(
                        "settings-autocomplete-exclusions",
                        lokalbot_i18n::tr("App settings and exclusions"),
                        None,
                        Some(if skipped == 0 {
                            lokalbot_i18n::tr("None").to_string()
                        } else {
                            lokalbot_i18n::number(skipped)
                        }),
                        open(Subpage::AutocompleteExclusions),
                        cx,
                    ),
                )
                .row(
                    "settings.autocompleteUsage",
                    super::model_overview::drill_row(
                        "settings-autocomplete-usage",
                        lokalbot_i18n::tr("Usage"),
                        Some(lokalbot_i18n::tr(
                            "Words accepted and time saved, counted on this PC",
                        )),
                        usage_empty.then(|| lokalbot_i18n::tr("None yet").to_string()),
                        open(Subpage::AutocompleteUsage),
                        cx,
                    ),
                ),
        );
        sections
    }

    fn autocomplete_profile_section(&mut self, cx: &mut Context<Self>) -> Section {
        let lb = cx.lb().clone();
        let settings = self.data.read(cx).settings.clone();
        let learning = crate::autocomplete::global(cx)
            .map(|autocomplete| autocomplete.read(cx).learning.clone())
            .unwrap_or_default();
        let learning_message = if learning.forgetting {
            None
        } else {
            match learning.forgotten {
                Some(true) => Some(lokalbot_i18n::tr("Learned text deleted.")),
                Some(false) => Some(lokalbot_i18n::tr(
                    "Could not delete learned text. Please try again.",
                )),
                None => None,
            }
        };
        let examples = settings.cotyping_learning_examples_in_prompt.clamp(1, 5);
        let examples_data = self.data.clone();
        self.writing_profile_fields(Section::new(None), cx)
            .row(
                "settings.cotypingUseLocalLearning",
                self.toggle(
                    "settings.cotypingUseLocalLearning",
                    lokalbot_i18n::tr("Learn locally from accepted completions"),
                    Some(lokalbot_i18n::tr("Kept for 30 days and reused only in the same identified document. Mail, chat, unknown documents, and preview runs are excluded.")),
                    settings.cotyping_use_local_learning,
                    |s, v| s.cotyping_use_local_learning = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingLearningExamplesInPrompt",
                settings_row::row(
                    "settings.cotypingLearningExamplesInPrompt",
                    lokalbot_i18n::tr("Learned examples per suggestion"),
                    None,
                    settings_row::stepper(
                        "settings-cotyping-learned-examples",
                        examples.to_string(),
                        examples > 1,
                        examples < 5,
                        move |step, _, cx| {
                            let next = (examples as i32 + step).clamp(1, 5) as u32;
                            examples_data.update(cx, |data, cx| {
                                data.update_settings(
                                    |s| s.cotyping_learning_examples_in_prompt = next,
                                    cx,
                                )
                            });
                        },
                        cx,
                    ),
                    self.is_focused("settings.cotypingLearningExamplesInPrompt"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingForgetLearned",
                settings_row::content_row(
                    "settings.cotypingForgetLearned",
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .when_some(learning.problem.clone(), |this, problem| {
                            this.child(notice(Ico::TriangleAlert, problem, lb.attention_text, cx))
                        })
                        .child(
                            h_flex().child(
                                Button::new("settings-forget-learned")
                                    .outline()
                                    .control_height()
                                    .label(if learning.forgetting {
                                        lokalbot_i18n::tr("Forgetting…")
                                    } else {
                                        lokalbot_i18n::tr("Forget learned text")
                                    })
                                    .disabled(learning.forgetting)
                                    .on_click(move |_, _, cx| {
                                        crate::bridge::send(
                                            Command::Autocomplete(
                                                AutocompleteCommand::ForgetLearned,
                                            ),
                                            cx,
                                        );
                                    }),
                            ),
                        )
                        .when_some(learning_message, |this, message| {
                            this.child(settings_row::help(message, cx))
                        }),
                    self.is_focused("settings.cotypingForgetLearned"),
                    cx,
                ),
            )
            .row(
                "settings.writingProfileHelp",
                settings_row::content_row(
                    "settings.writingProfileHelp",
                    settings_row::help(
                        lokalbot_i18n::tr("Autocomplete and Compose dictation write as you, in this style. Both are optional and stay on this PC unless your Think model runs on a server."),
                        cx,
                    ),
                    false,
                    cx,
                ),
            )
    }

    pub(super) fn writing_profile_fields(
        &self,
        section: Section,
        cx: &mut Context<Self>,
    ) -> Section {
        section
            .row(
                "settings.cotypingUserName",
                settings_row::row(
                    "settings.cotypingUserName",
                    lokalbot_i18n::tr("Your name"),
                    Some(lokalbot_i18n::tr("Also keeps you out of People.").into()),
                    div()
                        .w(px(280.))
                        .child(Input::new(&self.cotyping_name).small()),
                    self.is_focused("settings.cotypingUserName"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingStyleNote",
                settings_row::row(
                    "settings.cotypingStyleNote",
                    lokalbot_i18n::tr("Writing style"),
                    None,
                    div()
                        .w(px(280.))
                        .child(Input::new(&self.cotyping_style).small()),
                    self.is_focused("settings.cotypingStyleNote"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingLanguages",
                settings_row::row(
                    "settings.cotypingLanguages",
                    lokalbot_i18n::tr("Languages"),
                    None,
                    div()
                        .w(px(280.))
                        .child(Input::new(&self.writing.languages).small()),
                    self.is_focused("settings.cotypingLanguages"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingExtendedContext",
                settings_row::row(
                    "settings.cotypingExtendedContext",
                    lokalbot_i18n::tr("Notes for autocomplete"),
                    None,
                    div()
                        .w(px(280.))
                        .child(Textarea::new(&self.writing.notes).h(px(72.))),
                    self.is_focused("settings.cotypingExtendedContext"),
                    cx,
                ),
            )
    }

    fn autocomplete_exclusions_section(&mut self, cx: &mut Context<Self>) -> Section {
        let settings = self.data.read(cx).settings.clone();
        let lb = cx.lb().clone();
        let add_data = self.data.clone();
        let add_input = self.writing.new_override_app.clone();
        let page_entity = cx.entity();
        let overrides = settings.cotyping_app_overrides.clone();
        let active_id = self
            .writing
            .selected_override_id
            .clone()
            .filter(|id| {
                overrides
                    .iter()
                    .any(|entry| entry.app_identifier.eq_ignore_ascii_case(id))
            })
            .or_else(|| overrides.first().map(|e| e.app_identifier.clone()));

        let mut override_block = v_flex().w_full().gap(px(10.)).child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.writing.new_override_app).small()),
                )
                .child(
                    Button::new("settings-cotyping-add-override")
                        .outline()
                        .control_height()
                        .label(lokalbot_i18n::tr("Add app"))
                        .on_click(move |_, window, cx| {
                            let raw = add_input.read(cx).value().trim().to_string();
                            if raw.is_empty()
                                || lokalbot_platform::privacy::is_password_manager(&raw, &raw)
                            {
                                return;
                            }
                            let selected = raw.clone();
                            add_data.update(cx, |data, cx| {
                                data.update_settings(
                                    |s| {
                                        if !s
                                            .cotyping_app_overrides
                                            .iter()
                                            .any(|e| e.app_identifier.eq_ignore_ascii_case(&raw))
                                        {
                                            s.cotyping_app_overrides.push(CotypingAppOverride {
                                                app_identifier: raw.clone(),
                                                display_name: raw.clone(),
                                                mode: CotypingAppMode::Default,
                                                complete_in_code_editors: false,
                                                complete_in_terminal: false,
                                            });
                                        }
                                    },
                                    cx,
                                );
                            });
                            add_input.update(cx, |input, cx| input.set_value("", window, cx));
                            page_entity.update(cx, |page, cx| {
                                page.writing.selected_override_id = Some(selected);
                                cx.notify();
                            });
                        }),
                ),
        );

        if !overrides.is_empty() {
            let mut list_col = v_flex().w(px(190.)).gap(px(4.));
            for (idx, entry) in overrides.iter().enumerate() {
                let is_selected = active_id
                    .as_deref()
                    .is_some_and(|id| entry.app_identifier.eq_ignore_ascii_case(id));
                let pick_id = entry.app_identifier.clone();
                let pick_page = cx.entity();
                list_col = list_col.child(
                    Button::new(("settings-cotyping-override-item", idx))
                        .ghost()
                        .small()
                        .w_full()
                        .label(format!("{} ({})", entry.display_name, entry.mode.label()))
                        .when(is_selected, |b| b.outline())
                        .on_click(move |_, _, cx| {
                            pick_page.update(cx, |page, cx| {
                                page.writing.selected_override_id = Some(pick_id.clone());
                                cx.notify();
                            });
                        }),
                );
            }
            let mut split = h_flex().w_full().gap(px(14.)).items_start().child(list_col);
            if let Some((idx, entry)) = active_id.as_deref().and_then(|id| {
                overrides
                    .iter()
                    .enumerate()
                    .find(|(_, e)| e.app_identifier.eq_ignore_ascii_case(id))
            }) {
                let remove_id = entry.app_identifier.clone();
                let remove_data = self.data.clone();
                let mode_id = entry.app_identifier.clone();
                let code_id = entry.app_identifier.clone();
                let term_id = entry.app_identifier.clone();
                let code_data = self.data.clone();
                let term_data = self.data.clone();
                let next_code = !entry.complete_in_code_editors;
                let next_term = !entry.complete_in_terminal;
                let mut mode_row = h_flex().gap(px(6.));
                for mode in CotypingAppMode::ALL {
                    let m_data = self.data.clone();
                    let m_id = mode_id.clone();
                    let selected_mode = entry.mode == mode;
                    mode_row = mode_row.child(
                        Button::new(("settings-cotyping-override-mode", idx * 10 + mode as usize))
                            .xsmall()
                            .when(selected_mode, |b| b.primary())
                            .when(!selected_mode, |b| b.outline())
                            .label(mode.label())
                            .on_click(move |_, _, cx| {
                                m_data.update(cx, |data, cx| {
                                    data.update_settings(
                                        |s| {
                                            if let Some(target) =
                                                s.cotyping_app_overrides.iter_mut().find(|e| {
                                                    e.app_identifier.eq_ignore_ascii_case(&m_id)
                                                })
                                            {
                                                target.mode = mode;
                                            }
                                        },
                                        cx,
                                    );
                                });
                            }),
                    );
                }
                let detail = v_flex()
                    .flex_1()
                    .gap(px(8.))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(entry.display_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(ty::SECONDARY)
                                            .text_color(lb.text_secondary)
                                            .child(entry.app_identifier.clone()),
                                    ),
                            )
                            .child(
                                Button::new("settings-cotyping-remove-override")
                                    .ghost()
                                    .xsmall()
                                    .label(lokalbot_i18n::tr("Remove"))
                                    .on_click(move |_, _, cx| {
                                        remove_data.update(cx, |data, cx| {
                                            data.update_settings(
                                                |s| {
                                                    s.cotyping_app_overrides.retain(|e| {
                                                        !e.app_identifier
                                                            .eq_ignore_ascii_case(&remove_id)
                                                    });
                                                },
                                                cx,
                                            );
                                        });
                                    }),
                            ),
                    )
                    .child(mode_row)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                Button::new("settings-cotyping-override-code")
                                    .xsmall()
                                    .when(entry.complete_in_code_editors, |b| b.primary())
                                    .when(!entry.complete_in_code_editors, |b| b.outline())
                                    .label(lokalbot_i18n::tr("Complete in code editors"))
                                    .on_click(move |_, _, cx| {
                                        code_data.update(cx, |data, cx| {
                                            data.update_settings(
                                                |s| {
                                                    if let Some(target) = s
                                                        .cotyping_app_overrides
                                                        .iter_mut()
                                                        .find(|e| {
                                                            e.app_identifier
                                                                .eq_ignore_ascii_case(&code_id)
                                                        })
                                                    {
                                                        target.complete_in_code_editors = next_code;
                                                    }
                                                },
                                                cx,
                                            );
                                        });
                                    }),
                            )
                            .child(
                                Button::new("settings-cotyping-override-terminal")
                                    .xsmall()
                                    .when(entry.complete_in_terminal, |b| b.primary())
                                    .when(!entry.complete_in_terminal, |b| b.outline())
                                    .label(lokalbot_i18n::tr("Complete in terminals"))
                                    .on_click(move |_, _, cx| {
                                        term_data.update(cx, |data, cx| {
                                            data.update_settings(
                                                |s| {
                                                    if let Some(target) = s
                                                        .cotyping_app_overrides
                                                        .iter_mut()
                                                        .find(|e| {
                                                            e.app_identifier
                                                                .eq_ignore_ascii_case(&term_id)
                                                        })
                                                    {
                                                        target.complete_in_terminal = next_term;
                                                    }
                                                },
                                                cx,
                                            );
                                        });
                                    }),
                            ),
                    );
                split = split.child(detail);
            }
            override_block = override_block.child(split);
        }

        Section::new(None)
            .row(
                "settings.cotypingAppOverrides",
                settings_row::content_row(
                    "settings.cotypingAppOverrides",
                    override_block,
                    self.is_focused("settings.cotypingAppOverrides"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingExcludedApps",
                settings_row::content_row(
                    "settings.cotypingExcludedApps",
                    self.cotyping_excluded_apps.clone(),
                    self.is_focused("settings.cotypingExcludedApps"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingExcludedDomains",
                settings_row::content_row(
                    "settings.cotypingExcludedDomains",
                    self.cotyping_excluded_sites.clone(),
                    self.is_focused("settings.cotypingExcludedDomains"),
                    cx,
                ),
            )
            .row(
                "settings.cotypingSuggestInIntegratedTerminals",
                self.toggle(
                    "settings.cotypingSuggestInIntegratedTerminals",
                    lokalbot_i18n::tr("Suggest in integrated terminals"),
                    None,
                    settings.cotyping_suggest_in_integrated_terminals,
                    |s, v| s.cotyping_suggest_in_integrated_terminals = v,
                    cx,
                ),
            )
            .row(
                "settings.cotypingExclusionsHelp",
                settings_row::content_row(
                    "settings.cotypingExclusionsHelp",
                    settings_row::help(
                        lokalbot_i18n::tr("Password managers and password fields are always skipped. Terminals and code buffers stay off by default unless enabled in per-app settings."),
                        cx,
                    ),
                    false,
                    cx,
                ),
            )
    }

    fn autocomplete_usage_sections(&mut self, cx: &mut Context<Self>) -> Vec<Section> {
        let statistics = self.statistics_section(cx).unwrap_or_else(|| {
            let id = "settings.autocompleteStatistics";
            Section::new(lokalbot_i18n::tr("Statistics")).row(
                id,
                settings_row::content_row(
                    id,
                    settings_row::help(
                        lokalbot_i18n::tr(
                            "Statistics appear here once you use autocomplete in other apps.",
                        ),
                        cx,
                    ),
                    self.is_focused(id),
                    cx,
                ),
            )
        });
        let timing = self.usage_timing(cx);
        vec![
            statistics,
            Section::new(lokalbot_i18n::tr("How quickly suggestions arrive")).row(
                "settings.autocompleteUsage",
                settings_row::content_row("settings.autocompleteUsage", timing, false, cx),
            ),
        ]
    }

    pub(super) fn autocomplete_try(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (settings, model_ready, downloads, installed) = {
            let data = self.data.read(cx);
            (
                data.settings.clone(),
                data.models.autocomplete_ready,
                data.downloads.clone(),
                data.models.installed.clone(),
            )
        };
        let (support, ghost, server_problem, rehearsal) = match crate::autocomplete::global(cx) {
            Some(autocomplete) => {
                let autocomplete = autocomplete.read(cx);
                (
                    autocomplete.support().clone(),
                    autocomplete.practice.ghost(&settings),
                    autocomplete.server_problem.clone(),
                    autocomplete.rehearsal.clone(),
                )
            }
            None => (Support::Available, None, None, None),
        };
        let lb = cx.lb().clone();
        let route = server::route(&settings, None);
        let uses_server = settings.cotyping_backend != CotypingBackend::OnDevice;
        let problem = match &route {
            Route::Unavailable(problem) if uses_server => {
                Some(writing_server::problem_text(problem))
            }
            Route::Server(endpoint) => server_problem
                .as_ref()
                .filter(|problem| problem.identity == endpoint.identity())
                .map(writing_server::failure_text),
            _ => None,
        };
        let other_apps = support == Support::Available;
        let mut body = v_flex().w_full().gap(px(12.));
        if let Some(problem) = problem {
            body = body.child(notice(Ico::TriangleAlert, problem, lb.attention_text, cx));
        } else if !model_ready && !uses_server {
            let missing: Vec<String> = models::autocomplete_needs(&settings)
                .into_iter()
                .filter(|id| !installed.contains(id))
                .collect();
            let progress = missing
                .iter()
                .find_map(|id| downloads.get(id).filter(|d| d.error.is_none()))
                .map(|d| d.fraction());
            let size = models::size_label(
                missing
                    .iter()
                    .map(|id| models::model_bytes(id, &settings))
                    .sum(),
            );
            let data = self.data.clone();
            body = body.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(status_pill(lokalbot_i18n::tr("Model needed"), false, cx))
                    .when(!missing.is_empty(), |this| {
                        this.child(
                            Button::new("settings-cotyping-download")
                                .outline()
                                .control_height()
                                .icon(Icon::new(Ico::CircleArrowDown))
                                .label(match progress {
                                    Some(fraction) => lokalbot_i18n::format(
                                        "Downloading · {0}%",
                                        &[("0", format!("{}", (fraction * 100.).round()))],
                                    ),
                                    None => lokalbot_i18n::format(
                                        "Download · {size}",
                                        &[("size", size.to_string())],
                                    ),
                                })
                                .disabled(progress.is_some())
                                .on_click(move |_, _, cx| {
                                    data.update(cx, |data, cx| {
                                        for id in &missing {
                                            data.request(AppEvent::DownloadModel(id.clone()), cx);
                                        }
                                    })
                                }),
                        )
                    }),
            );
        }
        let inventory = self.context_inventory(cx);
        let rehearsal_sources = writing_rehearsal::statuses(
            &visible_text_state(&settings, other_apps),
            &meeting_memory_state(&settings, &inventory),
            &screen_memory_state(&settings, &inventory),
            rehearsal.as_ref(),
        );
        let empty_answer = rehearsal
            .as_ref()
            .and_then(|rehearsal| rehearsal.suppression)
            .filter(|_| ghost.is_none());
        let conversation =
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(lb.text_secondary)
                        .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                            "Sample conversation",
                        ))),
                )
                .children(crate::autocomplete::PRACTICE_CONVERSATION.iter().map(
                    |(sender, text)| {
                        h_flex()
                            .gap(px(6.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(lb.text.opacity(0.05))
                            .text_size(ty::SECONDARY)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(lb.text)
                                    .child(*sender),
                            )
                            .child(div().text_color(lb.text).child(*text))
                    },
                ));
        let hint = accept_hint(&settings);
        let editor = div()
            .relative()
            .w_full()
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                let taken = this.practice_key(InterceptedKey::Tab, window, cx);
                log::debug!("autocomplete: practice Tab, accepted: {taken}");
                if !taken {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|_, _: &OutdentInline, window, cx| {
                window.focus_prev(cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| {
                if this.practice_key(InterceptedKey::RightArrow, window, cx) {
                    cx.stop_propagation();
                } else if let Some(autocomplete) = crate::autocomplete::global(cx) {
                    autocomplete.update(cx, |autocomplete, cx| autocomplete.practice_drop(cx));
                }
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if event.keystroke.key == "`"
                    && !modifiers.control
                    && !modifiers.alt
                    && !modifiers.platform
                    && !modifiers.shift
                    && this.practice_key(InterceptedKey::Backtick, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &InputEscape, _, cx| {
                let taken = this.practice_dismiss(cx);
                log::debug!("autocomplete: practice Esc, dismissed: {taken}");
                if taken {
                    cx.stop_propagation();
                }
            }))
            .child(Textarea::new(&self.practice).h(px(96.)).text_size(ty::BODY))
            .child({
                let origin = self.practice_origin.clone();
                canvas(
                    move |bounds, _, _| origin.set(Some(bounds.origin)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            })
            .when_some(self.practice_ghost(ghost.clone(), cx), |this, ghost| {
                this.child(ghost)
            });
        let has_ghost = ghost.is_some();
        body.child(conversation)
            .child(editor)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(hint),
                    )
                    .child(
                        Button::new("settings-insert-suggestion")
                            .primary()
                            .control_height()
                            .label(lokalbot_i18n::tr("Insert suggestion"))
                            .disabled(!has_ghost)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.practice_accept(true, window, cx);
                            })),
                    ),
            )
            .child(settings_row::help(
                if !settings.cotyping_enabled {
                    lokalbot_i18n::tr("Turn on autocomplete to see suggestions while you type.")
                } else if !model_ready && uses_server {
                    lokalbot_i18n::tr("Suggestions appear here as grey text once the server setup is finished.")
                } else if !model_ready {
                    lokalbot_i18n::tr("Suggestions appear here as grey text once the Autocomplete model is downloaded.")
                } else if uses_server {
                    lokalbot_i18n::tr("Type in the reply, or put the cursor at the end of the text. Suggestions come from the server you chose.")
                } else {
                    lokalbot_i18n::tr("Type in the reply, or put the cursor at the end of the text. Suggestions come from the Autocomplete model on this PC.")
                },
                cx,
            ))
            .when_some(empty_answer, |this, reason| {
                this.child(writing_rehearsal::explanation_line(reason, cx))
            })
            .child(writing_rehearsal::render(&rehearsal_sources, cx))
            .into_any_element()
    }

    pub(super) fn autocomplete_try_explanation(&self, cx: &App) -> String {
        let settings = &self.data.read(cx).settings;
        match server::configured_host(settings).filter(|_| server::leaves_this_computer(settings)) {
            Some(host) => fill(
                lokalbot_i18n::tr(
                    "Type in the box. What you type here is sent to %@, as it is in other apps. Nothing is saved.",
                ),
                &[&host],
            ),
            None => lokalbot_i18n::tr("Type in the box. Nothing here leaves this PC or is saved.")
                .to_string(),
        }
    }

    fn context_inventory(&mut self, cx: &mut Context<Self>) -> Inventory {
        if let Some((at, inventory)) = self.writing.inventory
            && at.elapsed() < INVENTORY_LIFETIME
        {
            return inventory;
        }
        let data = self.data.read(cx);
        let now = chrono::Utc::now();
        let max_age = memory::max_age();
        let mut inventory = Inventory {
            recent_meetings: data
                .meetings
                .iter()
                .filter(|m| {
                    m.is_own_work() && m.ended_at.is_some() && now - m.started_at <= max_age
                })
                .count(),
            ..Inventory::default()
        };
        let items = lokalbot_core::evidence::read_work_memory(data.library.paths().root())
            .map(|bytes| memory::work_memory_items(&bytes))
            .unwrap_or_default();
        for item in items {
            let age = now - item.updated_at;
            if age < chrono::Duration::seconds(-60) || age > max_age {
                continue;
            }
            match (item.requires_meetings, item.requires_screen_memory) {
                (true, true) => inventory.mixed_facts += 1,
                (true, false) => inventory.meeting_facts += 1,
                (false, true) => inventory.screen_facts += 1,
                (false, false) => {}
            }
        }
        self.writing.inventory = Some((std::time::Instant::now(), inventory));
        inventory
    }

    fn window_text_row(
        &self,
        state: &ContextState,
        ocr_ready: bool,
        downloads: &std::collections::HashMap<String, crate::state::DownloadProgress>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = "settings.cotypingUseWindowTextState";
        let download = self.data.read(cx).models.screen_text.download;
        let offer = download.filter(|_| {
            matches!(state, ContextState::Unavailable(_))
                && !ocr_ready
                && self.data.read(cx).settings.cotyping_enabled
        });
        let row = h_flex().w_full().gap(px(10.)).items_center().child(
            div()
                .flex_1()
                .min_w_0()
                .child(context_state_line(state, cx)),
        );
        let row = if let Some(download) = offer {
            let data = self.data.clone();
            let progress = downloads.get(download.id).map(|d| d.fraction());
            row.child(
                Button::new("settings-cotyping-window-download")
                    .outline()
                    .control_height()
                    .icon(Icon::new(Ico::CircleArrowDown))
                    .label(match progress {
                        Some(fraction) => lokalbot_i18n::format(
                            "Downloading · {0}%",
                            &[("0", format!("{}", (fraction * 100.).round()))],
                        ),
                        None => lokalbot_i18n::format(
                            "Download · {size}",
                            &[("size", models::size_label(download.bytes).to_string())],
                        ),
                    })
                    .disabled(progress.is_some())
                    .on_click(move |_, _, cx| {
                        data.update(cx, |data, cx| {
                            data.request(AppEvent::DownloadModel(download.id.to_string()), cx)
                        })
                    }),
            )
        } else {
            row
        };
        settings_row::content_row(id, row, false, cx).into_any_element()
    }

    fn practice_ghost(&self, ghost: Option<(String, usize)>, cx: &App) -> Option<AnyElement> {
        let (text, emphasis) = ghost?;
        let (caret, line_height) = self.practice.read(cx).cursor_layout()?;
        let origin = self.practice_origin.get()?;
        let (x, y) = (caret.origin.x - origin.x, caret.origin.y - origin.y);
        let lb = cx.lb();
        let display =
            lokalbot_platform::autocomplete::geometry::display_text(&text).replace('\n', " ");
        let split = display
            .char_indices()
            .nth(emphasis)
            .map_or(display.len(), |(index, _)| index);
        let (strong, rest) = display.split_at(split);
        let visible = |text: &str| SharedString::from(text.replace(' ', "\u{a0}"));
        let at_line_end = self.practice_text.1.is_empty() || self.practice_text.1.starts_with('\n');
        let spans = h_flex()
            .h(line_height)
            .items_center()
            .whitespace_nowrap()
            .ui_font()
            .text_size(ty::BODY)
            .child(div().text_color(lb.text_secondary).child(visible(strong)))
            .child(div().text_color(lb.text_tertiary).child(visible(rest)));
        let ghost = if at_line_end {
            div()
                .absolute()
                .left(x + caret.size.width)
                .top(y)
                .child(spans)
        } else {
            div()
                .absolute()
                .left(x)
                .top(y + caret.size.height + px(2.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(7.))
                .bg(lb.elevated)
                .border_1()
                .border_color(lb.separator)
                .shadow_sm()
                .child(spans)
        };
        Some(ghost.into_any_element())
    }
}

fn with_state(section: Section, id: &'static str, state: &ContextState, cx: &mut App) -> Section {
    if *state == ContextState::Off {
        return section;
    }
    let line = context_state_line(state, cx);
    section.row(id, settings_row::content_row(id, line, false, cx))
}

fn context_state_line(state: &ContextState, cx: &App) -> gpui_kit::Div {
    let lb = cx.lb();
    match state {
        ContextState::Off => div(),
        ContextState::Available(message) => {
            notice(Ico::Check, message.clone(), lb.text_secondary, cx)
        }
        ContextState::NothingSaved(message) => {
            notice(Ico::Info, message.clone(), lb.text_secondary, cx)
        }
        ContextState::Unavailable(message) => {
            notice(Ico::TriangleAlert, message.clone(), lb.attention_text, cx)
        }
    }
}

fn notice(
    icon: Ico,
    text: impl Into<SharedString>,
    color: gpui_kit::Hsla,
    _cx: &App,
) -> gpui_kit::Div {
    h_flex()
        .w_full()
        .gap(px(8.))
        .items_start()
        .child(div().pt(px(1.)).child(ui::icon(icon, px(14.), color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(ty::SECONDARY)
                .text_color(color)
                .child(text.into()),
        )
}

pub fn status_pill(label: &'static str, good: bool, cx: &App) -> gpui_kit::Div {
    status_pill_text(label, good, cx)
}

fn status_pill_text(label: impl Into<SharedString>, good: bool, cx: &App) -> gpui_kit::Div {
    let lb = cx.lb();
    let tint = if good {
        lb.success_text
    } else {
        lb.attention_text
    };
    h_flex()
        .gap(px(5.))
        .items_center()
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(tint.opacity(0.10))
        .text_size(ty::CAPTION)
        .font_weight(FontWeight::MEDIUM)
        .text_color(tint)
        .child(ui::status_dot(tint, px(6.)))
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_follows_the_keys() {
        let mut settings = Settings::default();
        assert_eq!(
            accept_hint(&settings),
            "Tab accepts the next word · Double-tap Tab accepts the rest · Esc dismisses"
        );
        settings.cotyping_full_accept_key = CotypingFullAcceptKey::Backtick;
        assert_eq!(
            accept_hint(&settings),
            "Tab accepts the next word · ` accepts the rest · Esc dismisses"
        );
        settings.cotyping_accept_granularity = AcceptGranularity::Phrase;
        settings.cotyping_full_accept_key = CotypingFullAcceptKey::Off;
        assert_eq!(
            accept_hint(&settings),
            "Tab accepts the next phrase · Esc dismisses"
        );
        settings.cotyping_accept_key = CotypingAcceptKey::RightArrow;
        settings.cotyping_full_accept_key = CotypingFullAcceptKey::RightArrow;
        assert_eq!(
            accept_hint(&settings),
            "Right Arrow accepts the next phrase · Esc dismisses"
        );
        settings.cotyping_accept_key = CotypingAcceptKey::Tab;
        settings.cotyping_full_accept_key = CotypingFullAcceptKey::DoubleTap;
        assert_eq!(
            accept_hint(&settings),
            "Tab accepts the next phrase · Double-tap Tab accepts the rest · Esc dismisses"
        );
    }

    #[test]
    fn context_states_say_why_a_grant_cannot_work() {
        let mut settings = Settings {
            cotyping_enabled: true,
            ..Settings::default()
        };
        assert!(matches!(
            window_text_state(&settings, true, true),
            ContextState::Available(_)
        ));
        assert!(matches!(
            window_text_state(&settings, true, false),
            ContextState::Unavailable(_)
        ));
        settings.cotyping_use_window_text = false;
        assert_eq!(window_text_state(&settings, true, true), ContextState::Off);

        settings.cotyping_use_screen_memory = true;
        let mixed = Inventory {
            mixed_facts: 2,
            ..Inventory::default()
        };
        assert!(matches!(
            screen_memory_state(&settings, &mixed),
            ContextState::Unavailable(_)
        ));
        settings.cotyping_use_meeting_memory = true;
        assert!(matches!(
            screen_memory_state(&settings, &mixed),
            ContextState::Available(_)
        ));
        assert!(matches!(
            meeting_memory_state(&settings, &Inventory::default()),
            ContextState::NothingSaved(_)
        ));
    }
}
