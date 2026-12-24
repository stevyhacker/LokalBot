pub(crate) mod brief;
pub(crate) mod digest;
mod getting_started;
mod live;
pub(crate) mod model;
mod panels;
pub(crate) mod upcoming;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDate, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Icon, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Styled as _, Subscription, Task, Window, canvas, div, px,
};
use lokalbot_core::calendar::CalendarEvent;
use lokalbot_core::calendar::upcoming as selector;
use lokalbot_core::{ActionThread, DayActivity, DayDigest, Meeting};
use lokalbot_engine::CalendarStatus;
use uuid::Uuid;

use crate::i18n::h_flex;
use crate::pages::Page;
use crate::state::{AppData, AskRequest, SettingsCategory};
use crate::theme::{LbThemeExt as _, metric, ty};
use crate::ui::controls::ControlHeight as _;
use crate::ui::section_panel::{page_surface, panel_column, panel_surface};
use crate::ui::{self, Ico, action_row};
use model::{AttentionSummary, Entry, EntryStatus, PageLayout, columns};

const CARD_TITLE: Pixels = px(21.);
const CARD_TITLE_COMPACT: Pixels = ty::QUESTION;
const PAGE_TOP: Pixels = px(16.);
const PAGE_BOTTOM: Pixels = px(32.);

struct TodayModel {
    day: NaiveDate,
    activity: DayActivity,
    digest: Option<DayDigest>,
    attention: Vec<ActionThread>,
    summary: AttentionSummary,
    hints: HashMap<String, lokalbot_core::action_completion::CompletionHint>,
    brief: brief::BriefModel,
    recaps: HashMap<Uuid, String>,
}

#[derive(Clone)]
struct OpenActions {
    revision: u64,
    day: NaiveDate,
    attention: Vec<ActionThread>,
    summary: AttentionSummary,
}

impl OpenActions {
    fn holds_for(&self, revision: u64, day: NaiveDate) -> bool {
        self.revision == revision && self.day == day
    }

    fn count(library: &lokalbot_core::Library, revision: u64, day: NaiveDate) -> Option<Self> {
        let open = library
            .needs_attention(None, usize::MAX)
            .map_err(|err| log::warn!("needs attention: {err:#}"))
            .ok()?;
        let summary = AttentionSummary::new(&open, model::ATTENTION_LIMIT, day);
        let attention = open.into_iter().take(summary.shown).collect();
        Some(Self {
            revision,
            day,
            attention,
            summary,
        })
    }
}

pub struct TodayPage {
    data: Entity<AppData>,
    model: Option<TodayModel>,
    open_actions: Option<OpenActions>,
    load_generation: u64,
    loaded_revision: Option<u64>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    upcoming: upcoming::UpcomingState,
    seeded_demo_library: bool,
    tick: Option<Task<()>>,
    _refresh: Task<()>,
    _subscriptions: Vec<Subscription>,
}

struct Frame {
    now: DateTime<Utc>,
    live: Option<Meeting>,
    next: Option<CalendarEvent>,
    preparable: Vec<CalendarEvent>,
    entries: Vec<Entry>,
    calendar_off: bool,
}

impl TodayPage {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let data = AppData::global(cx);
        let meters = data.read(cx).recording_meters.clone();
        let subscriptions = vec![
            cx.observe(&data, |this, _, cx| {
                this.on_data_changed(cx);
                cx.notify();
            }),
            cx.observe(&meters, |this, _, cx| {
                let data = this.data.read(cx);
                if data.recording.is_active() && data.section == crate::state::Section::Today {
                    cx.notify();
                }
            }),
        ];
        let seeded_demo_library = lokalbot_core::github_star::is_seeded_demo_library(
            data.read(cx).library.paths().root(),
        );
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            data,
            model: None,
            open_actions: None,
            load_generation: 0,
            loaded_revision: None,
            bounds: Rc::new(Cell::new(None)),
            upcoming: Default::default(),
            seeded_demo_library,
            tick: None,
            _refresh: refresh,
            _subscriptions: subscriptions,
        };
        this.on_data_changed(cx);
        this
    }

    fn on_data_changed(&mut self, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        if !data.meetings_loaded {
            return;
        }
        let revision = data.revision;
        if self.loaded_revision != Some(revision) {
            self.loaded_revision = Some(revision);
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.record_active_day(cx);
        let data = self.data.read(cx);
        let library = data.library.clone();
        let suggest_done = action_row::suggests_completion(&data.settings);
        let day = Local::now().date_naive();
        let revision = data.revision;
        let counted = self
            .open_actions
            .clone()
            .filter(|open| open.holds_for(revision, day));
        let finished: Vec<Meeting> = data
            .meetings
            .iter()
            .filter(|m| {
                m.is_own_work()
                    && m.ended_at.is_some()
                    && lokalbot_core::time::local_day(m.started_at) == day
            })
            .cloned()
            .collect();
        self.load_generation += 1;
        let generation = self.load_generation;
        cx.spawn(async move |this, cx| {
            let (model, open_actions) = cx
                .background_spawn(async move {
                    let activity = library.day_activity(day).unwrap_or_else(|err| {
                        log::warn!("day activity for {day}: {err:#}");
                        DayActivity::default()
                    });
                    let digest = library.day_digest(day).unwrap_or_else(|err| {
                        log::warn!("digest for {day}: {err:#}");
                        None
                    });
                    let open_actions =
                        counted.or_else(|| OpenActions::count(&library, revision, day));
                    let (attention, summary) = open_actions
                        .as_ref()
                        .map(|open| (open.attention.clone(), open.summary))
                        .unwrap_or_default();
                    let hints = if suggest_done {
                        library.action_completion_hints(&attention, Utc::now())
                    } else {
                        Default::default()
                    };
                    let brief = brief::load(&library, day);
                    let recaps = finished
                        .iter()
                        .filter_map(|meeting| {
                            let summary = library.summary(meeting).ok().flatten()?;
                            Some((meeting.id, model::recap_line(&summary)?))
                        })
                        .collect();
                    let model = TodayModel {
                        day,
                        activity,
                        digest,
                        attention,
                        summary,
                        hints,
                        brief,
                        recaps,
                    };
                    (model, open_actions)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.load_generation == generation {
                    this.model = Some(model);
                    this.open_actions = open_actions;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_tick(&mut self, recording: bool, cx: &mut Context<Self>) {
        if recording && self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        } else if !recording {
            self.tick = None;
        }
    }

    fn ask_today(&mut self, cx: &mut Context<Self>) {
        self.data.update(cx, |data, cx| {
            data.ask(
                AskRequest {
                    question: String::new(),
                    meeting_ids: Vec::new(),
                    submit: false,
                    day: Some(Local::now().date_naive()),
                },
                cx,
            )
        });
    }

    fn record_active_day(&mut self, cx: &mut Context<Self>) {
        if self.seeded_demo_library {
            return;
        }
        let key = Local::now().date_naive().format("%Y-%m-%d").to_string();
        let due = lokalbot_core::github_star::should_record_day(
            &key,
            &self.data.read(cx).settings.github_star_active_days,
        );
        if due {
            self.data.update(cx, |data, cx| {
                data.update_settings(|s| s.github_star_active_days.push(key), cx)
            });
        }
    }

    fn frame(&self, cx: &App) -> Frame {
        let now = Utc::now();
        let data = self.data.read(cx);
        let live = data.recording.meeting().cloned();
        let calendar = &data.calendar;
        let enabled = data.settings.calendar_detection_enabled;
        let events = if enabled && calendar.status == CalendarStatus::Ready {
            selector::schedule(&calendar.events, lokalbot_core::time::local_day(now))
        } else {
            Vec::new()
        };
        let recordings: Vec<&Meeting> = live.iter().chain(data.meetings.iter()).collect();
        let recorded = model::recorded_event_ids(&recordings, &events);
        let next = model::next_meeting(&events, now, &recorded).cloned();
        let preparable = model::preparable_events(&events, &recorded, now);
        let entries = model::agenda_entries(&recordings, &events, live.as_ref().map(|m| m.id), now);
        Frame {
            now,
            live,
            next,
            preparable,
            entries,
            calendar_off: !enabled
                || matches!(
                    calendar.status,
                    CalendarStatus::Off | CalendarStatus::NoSources
                ),
        }
    }

    fn content_width(&self, maximum: f32) -> f32 {
        let page = self
            .bounds
            .get()
            .map(|b| f32::from(b.size.width))
            .unwrap_or(1000.);
        page.min(maximum) - f32::from(metric::DETAIL_PADDING) * 2.
    }

    fn render_default_model_upgrade(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use lokalbot_ai::catalog::{DefaultModelUpgradeOffer, DefaultModelUpgradeRole};

        if self.seeded_demo_library {
            return None;
        }
        let (offer, total) = {
            let data = self.data.read(cx);
            let offer = DefaultModelUpgradeOffer::current(&data.settings, &data.models.installed)?;
            let total = crate::pages::settings::models::default_model_upgrade_download_bytes(
                &offer,
                &data.settings,
                &data.models.installed,
            );
            (offer, total)
        };
        let lb = cx.lb().clone();
        let roles = offer
            .items
            .iter()
            .map(|item| match item.role {
                DefaultModelUpgradeRole::Transcribe => lokalbot_i18n::tr("Transcribe"),
                DefaultModelUpgradeRole::Think => lokalbot_i18n::tr("Think"),
                DefaultModelUpgradeRole::Autocomplete => lokalbot_i18n::tr("Autocomplete"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let detail = if total > 0 {
            lokalbot_i18n::fill(
                lokalbot_i18n::tr(
                    "Upgrade %@ to LokalBot's new fine-tuned defaults (%@). Your current models stay active until the download finishes.",
                ),
                &[&roles, &crate::pages::settings::models::size_label(total)],
            )
        } else {
            lokalbot_i18n::fill(
                lokalbot_i18n::tr(
                    "Switch %@ to LokalBot's new fine-tuned defaults. They are already downloaded.",
                ),
                &[&roles],
            )
        };
        let dismiss_data = self.data.clone();
        let open_data = self.data.clone();
        let dismiss_offer = offer;
        Some(
            card_surface(Some(lb.accent_fill), cx)
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(12.))
                        .px(px(16.))
                        .py(px(12.))
                        .items_center()
                        .child(ui::icon_tile(Ico::Package, lb.accent_text, px(32.)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(ty::BODY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(lb.text)
                                        .child(lokalbot_i18n::tr("New default models available")),
                                )
                                .child(
                                    div()
                                        .text_size(ty::SECONDARY)
                                        .text_color(lb.text_secondary)
                                        .child(crate::ui::text::paragraph(detail)),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .gap(px(8.))
                                .items_center()
                                .child(
                                    Button::new("today-default-model-upgrade-dismiss")
                                        .outline()
                                        .control_height()
                                        .label(lokalbot_i18n::tr("Not now"))
                                        .on_click(move |_, _, cx| {
                                            let offer = dismiss_offer.clone();
                                            dismiss_data.update(cx, |data, cx| {
                                                let merged =
                                                    DefaultModelUpgradeOffer::merged_dismissal_key(
                                                        &data
                                                            .settings
                                                            .dismissed_default_model_upgrade_key,
                                                        &offer,
                                                    );
                                                data.update_settings(
                                                    move |s| {
                                                        s.dismissed_default_model_upgrade_key =
                                                            merged
                                                    },
                                                    cx,
                                                );
                                            });
                                        }),
                                )
                                .child(
                                    Button::new("today-default-model-upgrade-open")
                                        .primary()
                                        .control_height()
                                        .label(lokalbot_i18n::tr("Open Models"))
                                        .on_click(move |_, _, cx| {
                                            open_data.update(cx, |data, cx| {
                                                data.open_settings(SettingsCategory::Models, cx);
                                            });
                                        }),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn card_surface(tint: Option<Hsla>, cx: &App) -> Div {
    let lb = cx.lb();
    let surface = panel_surface(cx);
    match tint {
        Some(tint) => surface
            .border_color(lb.status_stroke(tint))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(metric::GROUP_RADIUS)
                    .bg(tint.opacity(0.06)),
            )
            .relative(),
        None => surface,
    }
}

pub(crate) fn status_text(status: EntryStatus) -> String {
    lokalbot_i18n::directional(match status {
        EntryStatus::Recording => lokalbot_i18n::tr("Recording").to_string(),
        EntryStatus::Recorded | EntryStatus::Ended => lokalbot_i18n::tr("Ended").to_string(),
        EntryStatus::InProgress => lokalbot_i18n::tr("In progress").to_string(),
        EntryStatus::StartingNow => lokalbot_i18n::tr("Starting now").to_string(),
        EntryStatus::Upcoming { minutes } if minutes < 60 => lokalbot_i18n::fill(
            lokalbot_i18n::tr("In %lld min"),
            &[&lokalbot_i18n::number(minutes.max(0) as usize)],
        ),
        EntryStatus::Upcoming { minutes } => {
            let hours = lokalbot_i18n::number((minutes / 60) as usize);
            match minutes % 60 {
                0 => lokalbot_i18n::fill(lokalbot_i18n::tr("In %lldh"), &[&hours]),
                rest => lokalbot_i18n::fill(
                    lokalbot_i18n::tr("In %lldh %lldm"),
                    &[&hours, &lokalbot_i18n::number(rest as usize)],
                ),
            }
        }
    })
}

fn record_dot(cx: &App) -> Div {
    div()
        .flex_none()
        .size(px(10.))
        .rounded_full()
        .bg(cx.lb().recording)
}

fn record_button(id: impl Into<gpui_kit::ElementId>, cx: &App) -> Button {
    Button::new(id).secondary().child(
        h_flex()
            .gap(px(6.))
            .items_center()
            .child(record_dot(cx))
            .child(lokalbot_i18n::tr("Record")),
    )
}

impl Page for TodayPage {
    fn title(&self, _cx: &App) -> SharedString {
        lokalbot_i18n::tr("Today").into()
    }

    fn subtitle(&self, _cx: &App) -> Option<SharedString> {
        Some(
            Local::now()
                .format_localized(
                    lokalbot_i18n::date_pattern("%A, %B %-d, %Y"),
                    lokalbot_i18n::date_locale(),
                )
                .to_string()
                .into(),
        )
    }

    fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let data = self.data.clone();
        let recording = self.data.read(cx).recording.is_active();
        Some(
            h_flex()
                .gap_1()
                .child(
                    Button::new("today-ask")
                        .ghost()
                        .icon(Icon::new(Ico::TextSearch))
                        .label(lokalbot_i18n::tr("Ask about today"))
                        .on_click(cx.listener(|this, _, _, cx| this.ask_today(cx))),
                )
                .child(
                    record_button("today-record", cx)
                        .ghost()
                        .tooltip(lokalbot_i18n::tr("Record now"))
                        .disabled(recording)
                        .on_click(move |_, _, cx| {
                            data.update(cx, |data, cx| data.start_recording(cx))
                        }),
                )
                .into_any_element(),
        )
    }
}

impl Render for TodayPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recording = self.data.read(cx).recording.is_active();
        self.sync_tick(recording, cx);
        let lb = cx.lb().clone();
        let bounds = self.bounds.clone();
        let measure = canvas(
            move |b, window, _| {
                if bounds.get().map(|old| old.size) != Some(b.size) {
                    bounds.set(Some(b));
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let frame = self.frame(cx);
        let next = frame.next.clone();
        let revision = self.data.read(cx).revision;
        self.upcoming.sync(
            &frame.preparable,
            next.as_ref(),
            recording,
            revision,
            &self.data,
            cx,
        );

        let mut cards: Vec<AnyElement> = Vec::new();
        if let Some(upgrade) = self.render_default_model_upgrade(cx) {
            cards.push(upgrade);
        }
        cards.extend(self.render_live_card(frame.live.as_ref(), cx));
        if let Some(event) = &next {
            cards.push(self.render_next_meeting(event, frame.now, cx));
        }
        let mut leading: Vec<AnyElement> = Vec::new();
        let mut trailing: Vec<AnyElement> = Vec::new();
        let mut below: Vec<AnyElement> = Vec::new();
        let scale = self.data.read(cx).settings.text_size.scale();
        let (has_leading, has_trailing) = match self.model.take() {
            Some(model) => {
                let writing = self.data.read(cx).digest_running == Some(model.day);
                let has_day = !model.activity.blocks.is_empty()
                    || model.digest.is_some()
                    || writing
                    || frame
                        .entries
                        .iter()
                        .any(|e| e.status == EntryStatus::Recorded);
                let has_content = frame.live.is_some()
                    || next.is_some()
                    || !model.attention.is_empty()
                    || !frame.entries.is_empty()
                    || has_day
                    || model.brief.has_report();
                let dismissed = self.data.read(cx).settings.getting_started_dismissed;
                let layout = PageLayout::new(has_content, dismissed);
                let shows_meetings = !frame.entries.is_empty() || frame.calendar_off;
                if layout.shows_sections() {
                    leading.extend(self.render_attention(&model, cx));
                    if shows_meetings {
                        let count = frame.entries.len();
                        let rows = model::agenda_rows(frame.entries.clone(), frame.now);
                        leading.push(self.render_meetings(
                            rows,
                            count,
                            &model.recaps,
                            frame.calendar_off,
                            cx,
                        ));
                    }
                    if has_day {
                        trailing.push(self.render_so_far(&model, writing, cx));
                    }
                    let maximum =
                        columns::page_maximum_width(!leading.is_empty(), !trailing.is_empty());
                    let panel_inner =
                        self.content_width(maximum) - f32::from(metric::PANEL_INSET) * 2.;
                    let yesterday_two_columns =
                        columns::yesterday_is_two_column(panel_inner, scale);
                    below.extend(self.render_yesterday(
                        &model.brief,
                        model.day,
                        yesterday_two_columns,
                        cx,
                    ));
                }
                match layout {
                    PageLayout::Sections {
                        getting_started_below: true,
                    }
                    | PageLayout::GettingStarted => below.push(self.render_getting_started(cx)),
                    PageLayout::Sections { .. } => {}
                    PageLayout::Placeholder => below.push(
                        div()
                            .w_full()
                            .py(px(120.))
                            .flex()
                            .justify_center()
                            .text_size(ty::BODY)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                "Meetings, actions and your day show up here.",
                            )))
                            .into_any_element(),
                    ),
                }
                self.model = Some(model);
                (!leading.is_empty(), !trailing.is_empty())
            }
            None => {
                below.push(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .text_size(ty::BODY)
                        .text_color(lb.text_secondary)
                        .child(gpui_kit::component::spinner::Spinner::new())
                        .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                            "Loading today…",
                        )))
                        .into_any_element(),
                );
                (false, false)
            }
        };

        let maximum = columns::page_maximum_width(has_leading, has_trailing);
        let two = columns::count(
            self.content_width(maximum),
            scale,
            has_leading,
            has_trailing,
        ) == 2;
        let panels: Option<AnyElement> = (has_leading || has_trailing).then(|| {
            if two {
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(columns::GAP))
                    .child(panel_column().flex_1().min_w_0().children(leading))
                    .child(
                        panel_column()
                            .flex_none()
                            .w(px(columns::trailing_width(scale)))
                            .children(trailing),
                    )
                    .into_any_element()
            } else {
                panel_column()
                    .children(leading)
                    .children(trailing)
                    .into_any_element()
            }
        });
        let cards = (!cards.is_empty()).then(|| {
            v_flex()
                .w_full()
                .gap(px(10.))
                .children(cards)
                .into_any_element()
        });

        page_surface(cx)
            .id("today-scroll")
            .relative()
            .size_full()
            .child(measure)
            .child(
                div()
                    .id("today-content")
                    .size_full()
                    .overflow_y_scrollbar()
                    .child(
                        h_flex().w_full().justify_center().child(
                            v_flex()
                                .w_full()
                                .max_w(px(maximum))
                                .px(metric::DETAIL_PADDING)
                                .pt(PAGE_TOP)
                                .pb(PAGE_BOTTOM)
                                .gap(px(columns::GAP))
                                .children(cards)
                                .children(panels)
                                .children(below),
                        ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_actions_are_counted_again_only_after_a_change_or_midnight() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
        let counted = OpenActions {
            revision: 7,
            day,
            attention: Vec::new(),
            summary: AttentionSummary::default(),
        };
        assert!(counted.holds_for(7, day));
        assert!(!counted.holds_for(8, day));
        assert!(!counted.holds_for(7, day.succ_opt().unwrap()));
    }

    #[test]
    fn status_words_follow_the_mac_wording() {
        assert_eq!(status_text(EntryStatus::Recording), "Recording");
        assert_eq!(status_text(EntryStatus::Recorded), "Ended");
        assert_eq!(status_text(EntryStatus::Ended), "Ended");
        assert_eq!(status_text(EntryStatus::InProgress), "In progress");
        assert_eq!(status_text(EntryStatus::StartingNow), "Starting now");
        assert_eq!(
            status_text(EntryStatus::Upcoming { minutes: 12 }),
            "In 12 min"
        );
        assert_eq!(status_text(EntryStatus::Upcoming { minutes: 120 }), "In 2h");
        assert_eq!(
            status_text(EntryStatus::Upcoming { minutes: 192 }),
            "In 3h 12m"
        );
    }
}
