mod detail;
pub(crate) mod dialogs;
pub(crate) mod follow_up;
pub(crate) mod list;
mod live;
pub mod model;
mod naming;
mod page_search;
mod playback;
mod presentation;
pub(crate) mod recap;
mod share;
mod speaker_identity;
mod speaker_suggestions;
mod spoken;
mod transcript;

use crate::windows::screen_image::ScreenImage;
use gpui_kit::actions;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::i18n::h_flex;
use gpui_kit::component::Icon;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle,
    Focusable as _, IntoElement, KeyBinding, ListAlignment, ListOffset, ListState,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Task, Window,
    anchored, canvas, deferred, div, point, px,
};
use lokalbot_core::{ActionStatus, Meeting};
use lokalbot_sync::share::{ShareFormat, render_meeting_share};
use uuid::Uuid;

use self::model::MeetingDoc;
use crate::pages::Page;
use crate::state::{AppData, AppEvent, AskRequest, MeetingTab, RecordingState};
use crate::theme::metric;
use crate::ui::{self, Ico, segmented_tabs};

const TABS: [&str; 3] = ["Summary", "Transcript", "Notes"];

fn tab_index(tab: MeetingTab) -> usize {
    match tab {
        MeetingTab::Summary => 0,
        MeetingTab::Transcript => 1,
        MeetingTab::Notes => 2,
    }
}

fn tab_at(index: usize) -> MeetingTab {
    match index {
        1 => MeetingTab::Transcript,
        2 => MeetingTab::Notes,
        _ => MeetingTab::Summary,
    }
}

#[derive(Clone)]
pub(crate) enum Entry {
    Header(SharedString),
    Meeting { meeting: Box<Meeting>, live: bool },
}

#[derive(Clone, PartialEq)]
pub(crate) enum NotesStatus {
    Saved,
    Saving,
    Failed(SharedString),
}

pub(crate) struct NotesEditor {
    pub input: Entity<TextareaState>,
    pub meeting: Option<Uuid>,
    pub target: Option<Meeting>,
    pub saved: String,
    pub status: NotesStatus,
    pub save_task: Option<Task<()>>,
    pub loading: bool,
}

pub(crate) struct FindBar {
    pub scroll: gpui_kit::ScrollHandle,
    pub reveal: std::rc::Rc<std::cell::Cell<bool>>,
    pub input: Entity<InputState>,
    pub open: bool,
    pub query: String,
    pub matches: Vec<page_search::PageMatch>,
    pub current: usize,
}

pub struct MeetingsPage {
    data: Entity<AppData>,
    list_focus: FocusHandle,
    search: Entity<InputState>,
    query: String,
    entries: Vec<Entry>,
    entries_key: Option<(u64, String, Option<Uuid>, bool, usize, u64)>,
    content_matches: std::collections::HashSet<Uuid>,
    content_generation: u64,
    content_task: Option<Task<()>>,
    copy_task: Option<Task<()>>,
    list_state: ListState,
    selected: Option<Uuid>,
    selection: Vec<Uuid>,
    selection_anchor: Option<Uuid>,
    doc: Option<Rc<MeetingDoc>>,
    doc_loading: bool,
    load_generation: u64,
    loaded_revision: u64,
    tab: MeetingTab,
    focus_at: Option<f64>,
    focused_row: Option<usize>,
    pending_reveal: bool,
    recap_expanded: bool,
    full_notes_expanded: bool,
    transcript_state: ListState,
    find: FindBar,
    notes: NotesEditor,
    live_notes: NotesEditor,
    notes_write_lock: std::sync::Arc<parking_lot::Mutex<()>>,
    notes_write_seq: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<Uuid, u64>>>,
    live_scroll: gpui_kit::ScrollHandle,
    live_follow: bool,
    live_seen_lines: usize,
    hover: Option<f32>,
    playhead: f32,
    speed: f32,
    player: Option<std::sync::Arc<lokalbot_audio::Player>>,
    player_loading: bool,
    playing: bool,
    poll: Option<Task<()>>,
    page_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    back_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    tick: Option<Task<()>>,
    playback_memory: std::collections::HashMap<Uuid, (f64, f32)>,
    exporting_audio: bool,
    include_recap_attribution: bool,
    unmatched_expanded: bool,
    screen_thumbnails: Rc<std::cell::RefCell<std::collections::HashMap<i64, Option<ScreenImage>>>>,
    screen_thumbnails_for: Option<Uuid>,
    released_thumbnails: Vec<std::sync::Arc<gpui_kit::RenderImage>>,
    _subscriptions: Vec<Subscription>,
}

actions!(meetings, [FindOnMeetingPage]);

struct MeetingsKeysBound;

impl gpui_kit::Global for MeetingsKeysBound {}

fn bind_find(cx: &mut App) {
    if cx.try_global::<MeetingsKeysBound>().is_some() {
        return;
    }
    cx.set_global(MeetingsKeysBound);
    fn request(cx: &mut App) {
        let main = crate::desktop::desktop(cx).and_then(|d| *d.main_window.lock());
        if let (Some(main), Some(active)) = (main, cx.active_window())
            && main != active
        {
            return;
        }
        AppData::global(cx).update(cx, |data, cx| {
            if data.section == crate::state::Section::Meetings {
                data.meeting_find_requested = true;
                cx.notify();
            }
        });
    }
    cx.bind_keys([KeyBinding::new("ctrl-f", FindOnMeetingPage, None)]);
    cx.on_action(|_: &FindOnMeetingPage, cx: &mut App| request(cx));
    cx.on_action(|_: &gpui_kit::component::input::Search, cx: &mut App| request(cx));
}

impl MeetingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_find(cx);
        let data = AppData::global(cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Search meetings",
                window,
                cx,
            ))
        });
        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Find in transcript",
                window,
                cx,
            ))
        });
        let notes_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(18)
                .placeholder(crate::i18n::placeholder(
                    "Add context, reminders, or your own wording. Notes save automatically.",
                    window,
                    cx,
                ))
        });
        let live_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(12)
                .placeholder(crate::i18n::placeholder("Meeting notes", window, cx))
        });

        let (meters, live_preview) = {
            let state = data.read(cx);
            (state.recording_meters.clone(), state.live_preview.clone())
        };
        let mut subscriptions = vec![
            cx.observe_in(&data, window, |this, _, window, cx| {
                this.on_data_changed(window, cx);
                cx.notify();
            }),
            cx.observe(&meters, |this, _, cx| {
                let data = this.data.read(cx);
                if data.recording.is_active() && data.section == crate::state::Section::Meetings {
                    cx.notify();
                }
            }),
            cx.observe(&live_preview, |this, _, cx| {
                if this.data.read(cx).section == crate::state::Section::Meetings {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.query = input.read(cx).value().trim().to_string();
                    this.search_content(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &find_input,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        this.find.query = input.read(cx).value().to_string();
                        this.update_find_matches(true, cx);
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.move_find(if *shift { -1 } else { 1 }, cx)
                    }
                    _ => {}
                },
            ),
        ];
        subscriptions.push(cx.subscribe_in(
            &notes_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.schedule_notes_save(false, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &live_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::Change = event {
                    this.schedule_notes_save(true, cx);
                }
            },
        ));
        subscriptions.push(cx.on_release(|this, cx| {
            this.flush_notes_sync(cx);
        }));
        subscriptions.push(cx.on_app_quit(|this, cx| {
            this.flush_notes_sync(cx);
            async {}
        }));

        let include_recap_attribution =
            recap::load_include_attribution(data.read(cx).library.paths().root());
        let mut this = Self {
            data,
            list_focus: cx.focus_handle().tab_stop(true),
            search,
            query: String::new(),
            entries: Vec::new(),
            entries_key: None,
            content_matches: Default::default(),
            content_generation: 0,
            content_task: None,
            copy_task: None,
            list_state: ListState::new(0, ListAlignment::Top, px(400.)),
            selected: None,
            selection: Vec::new(),
            selection_anchor: None,
            doc: None,
            doc_loading: false,
            load_generation: 0,
            loaded_revision: 0,
            tab: MeetingTab::Summary,
            focus_at: None,
            focused_row: None,
            pending_reveal: false,
            recap_expanded: false,
            full_notes_expanded: false,
            transcript_state: ListState::new(0, ListAlignment::Top, px(600.)),
            find: FindBar {
                scroll: gpui_kit::ScrollHandle::new(),
                reveal: Default::default(),
                input: find_input,
                open: false,
                query: String::new(),
                matches: Vec::new(),
                current: 0,
            },
            notes: NotesEditor {
                input: notes_input,
                meeting: None,
                target: None,
                saved: String::new(),
                status: NotesStatus::Saved,
                save_task: None,
                loading: false,
            },
            live_notes: NotesEditor {
                input: live_input,
                meeting: None,
                target: None,
                saved: String::new(),
                status: NotesStatus::Saved,
                save_task: None,
                loading: false,
            },
            notes_write_lock: std::sync::Arc::new(parking_lot::Mutex::new(())),
            notes_write_seq: std::sync::Arc::new(parking_lot::Mutex::new(
                std::collections::HashMap::new(),
            )),
            live_scroll: gpui_kit::ScrollHandle::new(),
            live_follow: true,
            live_seen_lines: 0,
            hover: None,
            playhead: 0.,
            speed: 1.,
            player: None,
            player_loading: false,
            playing: false,
            poll: None,
            page_bounds: Rc::new(Cell::new(None)),
            back_bounds: Rc::new(Cell::new(None)),
            tick: None,
            playback_memory: Default::default(),
            exporting_audio: false,
            include_recap_attribution,
            unmatched_expanded: false,
            screen_thumbnails: Default::default(),
            screen_thumbnails_for: None,
            released_thumbnails: Vec::new(),
            _subscriptions: subscriptions,
        };
        this.on_data_changed(window, cx);
        this
    }

    fn open_requested_follow_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.data.read(cx).follow_up_request;
        if wanted.is_some() && wanted == self.doc.as_ref().map(|doc| doc.meeting.id) {
            self.data
                .update(cx, |data, _| data.follow_up_request = None);
            self.open_follow_up(window, cx);
        }
    }

    fn on_data_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_requested_follow_up(window, cx);
        let active_live = self.data.read(cx).recording.meeting().map(|m| m.id);
        if self.live_notes.meeting.is_some() && self.live_notes.meeting != active_live {
            self.flush_editor_sync(true, cx);
            self.reset_editor(true, window, cx);
        }
        let focus = self.data.update(cx, |data, _| data.meeting_focus.take());
        if let Some(focus) = focus {
            self.tab = focus.tab;
            self.focus_at = focus.at;
            self.pending_reveal = focus.at.is_some();
            self.selection = vec![focus.meeting_id];
            self.selection_anchor = Some(focus.meeting_id);
            if self.selected != Some(focus.meeting_id) {
                self.flush_notes_sync(cx);
                self.reset_editor(false, window, cx);
                self.reset_editor(true, window, cx);
                self.selected = Some(focus.meeting_id);
                self.doc_loading = true;
                self.load_doc(window, cx);
            } else {
                self.reveal_focus();
            }
            if focus.tab == MeetingTab::Transcript && focus.at.is_some() {
                self.find.open = false;
            }
            cx.notify();
        }
        if self.playing && self.data.read(cx).section != crate::state::Section::Meetings {
            self.pause_playback();
        }
        let revision = self.data.read(cx).revision;
        if revision != self.loaded_revision {
            self.loaded_revision = revision;
            self.include_recap_attribution =
                recap::load_include_attribution(self.data.read(cx).library.paths().root());
            self.ensure_selection(window, cx);
            self.load_doc(window, cx);
        }
    }

    fn ensure_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        if !data.meetings_loaded {
            return;
        }
        let live = data.recording.meeting().map(|m| m.id);
        self.selection
            .retain(|id| data.meeting(*id).is_some() || Some(*id) == live);
        let exists = self
            .selected
            .is_some_and(|id| data.meeting(id).is_some() || Some(id) == live);
        if !exists {
            let next = live.or_else(|| data.meetings.first().map(|m| m.id));
            self.flush_notes_sync(cx);
            self.reset_editor(false, window, cx);
            self.reset_editor(true, window, cx);
            self.selected = next;
            self.selection = self.selected.into_iter().collect();
            self.selection_anchor = self.selected;
            self.doc = None;
            self.doc_loading = self.selected.is_some();
            self.load_doc(window, cx);
        }
    }

    fn selected_meeting(&self, cx: &App) -> Option<Meeting> {
        let id = self.selected?;
        let data = self.data.read(cx);
        data.recording
            .meeting()
            .filter(|m| m.id == id)
            .cloned()
            .or_else(|| data.meeting(id).cloned())
    }

    fn is_live_selected(&self, cx: &App) -> bool {
        let data = self.data.read(cx);
        matches!(&data.recording, RecordingState::Recording { meeting, .. } if Some(meeting.id) == self.selected)
    }

    pub(crate) fn select(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection != [id] {
            self.selection = vec![id];
            cx.notify();
        }
        self.selection_anchor = Some(id);
        self.show(id, window, cx);
    }

    pub(crate) fn click_row(
        &mut self,
        id: Uuid,
        modifiers: gpui_kit::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = self.data.read(cx).recording.meeting().map(|m| m.id);
        if Some(id) == live || !(modifiers.control || modifiers.platform || modifiers.shift) {
            self.select(id, window, cx);
            return;
        }
        if modifiers.shift {
            let ids = self.meeting_ids();
            let anchor = self.selection_anchor.unwrap_or(id);
            let (Some(from), Some(to)) = (
                ids.iter().position(|m| *m == anchor),
                ids.iter().position(|m| *m == id),
            ) else {
                self.select(id, window, cx);
                return;
            };
            let (from, to) = (from.min(to), from.max(to));
            self.selection = ids[from..=to]
                .iter()
                .copied()
                .filter(|m| Some(*m) != live)
                .collect();
        } else if let Some(at) = self.selection.iter().position(|m| *m == id) {
            if self.selection.len() == 1 {
                return;
            }
            self.selection.remove(at);
            if self.selected == Some(id)
                && let Some(last) = self.selection.last().copied()
            {
                self.show(last, window, cx);
            }
            cx.notify();
            return;
        } else {
            self.selection.retain(|m| Some(*m) != live);
            self.selection.push(id);
            self.selection_anchor = Some(id);
        }
        self.show(id, window, cx);
        cx.notify();
    }

    pub(crate) fn selected_meetings(&self, cx: &App) -> Vec<Meeting> {
        let data = self.data.read(cx);
        data.meetings
            .iter()
            .filter(|m| self.selection.contains(&m.id))
            .cloned()
            .collect()
    }

    fn show(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == Some(id) {
            return;
        }
        self.flush_notes_sync(cx);
        self.reset_editor(false, window, cx);
        self.reset_editor(true, window, cx);
        self.remember_playback();
        self.stop_playback();
        self.stop_spoken_summary(cx);
        self.selected = Some(id);
        self.focus_at = None;
        self.recap_expanded = false;
        self.full_notes_expanded = false;
        self.playhead = 0.;
        self.speed = self
            .playback_memory
            .get(&id)
            .map_or(1., |(_, speed)| *speed);
        self.hover = None;
        self.doc_loading = true;
        self.load_doc(window, cx);
        cx.notify();
    }

    fn load_doc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(meeting) = self.selected_meeting(cx) else {
            self.doc = None;
            self.doc_loading = false;
            return;
        };
        let library = self.data.read(cx).library.clone();
        self.load_generation += 1;
        let generation = self.load_generation;
        cx.spawn_in(window, async move |this, cx| {
            let doc = cx
                .background_spawn(async move { model::load(&library, meeting) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.load_generation != generation {
                    return;
                }
                let switched = this.doc.as_ref().map(|d| d.meeting.id) != Some(doc.meeting.id);
                let audio_changed = this.doc.as_ref().is_some_and(|d| {
                    d.meeting.ended_at != doc.meeting.ended_at || d.has_audio != doc.has_audio
                });
                let live = this.is_live_selected(cx);
                let needs_notes = switched || this.notes_editor_needs_load(live, doc.meeting.id);
                let doc = Rc::new(doc);
                if switched || this.transcript_state.item_count() != doc.rows.len() + 1 {
                    this.transcript_state.reset(doc.rows.len() + 1);
                }
                this.doc = Some(doc);
                this.doc_loading = false;
                if needs_notes {
                    this.load_notes_editor(window, cx);
                }
                if switched || audio_changed {
                    this.open_player(cx);
                }
                if switched && doc_has_journal(&this.doc) {
                    this.recover_saved_names(cx);
                }
                this.update_find_matches(false, cx);
                this.reveal_focus();
                cx.notify();
            });
        })
        .detach();
    }

    fn remember_playback(&mut self) {
        if let (Some(id), Some(player)) = (self.selected, self.player.as_ref()) {
            self.playback_memory
                .insert(id, (player.position(), self.speed));
        }
    }

    fn recover_saved_names(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let library = self.data.read(cx).library.clone();
        let meeting = doc.meeting.clone();
        let data = self.data.clone();
        cx.spawn(async move |_, cx| {
            let changed = cx
                .background_spawn(async move {
                    lokalbot_engine::voice::recover_saved_names(&library, &meeting)
                })
                .await;
            match changed {
                Ok(true) => {
                    data.update(cx, |data, cx| data.mark_library_changed(cx));
                }
                Ok(false) => {}
                Err(err) => log::info!("speaker names not recovered: {err:#}"),
            }
        })
        .detach();
    }

    fn reveal_focus(&mut self) {
        if !self.pending_reveal || self.tab != MeetingTab::Transcript {
            return;
        }
        let Some(doc) = self.doc.as_ref() else { return };
        if let Some(row) = self.focus_at.and_then(|at| doc.row_at(at)) {
            if self.transcript_state.bounds_for_item(row + 1).is_some() {
                self.transcript_state.scroll_to_reveal_item(row + 1);
            } else {
                self.transcript_state.scroll_to(ListOffset {
                    item_ix: row,
                    offset_in_item: px(0.),
                });
            }
            self.pending_reveal = false;
        }
    }

    pub(crate) fn set_tab(&mut self, tab: MeetingTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        if self.tab == MeetingTab::Transcript && tab != MeetingTab::Transcript && !self.find.open {
            self.find.matches.clear();
        }
        self.tab = tab;
        self.reveal_focus();
        cx.notify();
    }

    pub(crate) fn show_evidence(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.tab = MeetingTab::Transcript;
        self.focus_at = Some(seconds);
        self.pending_reveal = true;
        if let Some(doc) = self.doc.as_ref() {
            let duration = doc.meeting.duration_seconds();
            if duration > 0. {
                self.playhead = (seconds / duration).clamp(0., 1.) as f32;
            }
        }
        self.reveal_focus();
        cx.notify();
    }

    fn search_content(&mut self, cx: &mut Context<Self>) {
        let query = self.query.clone();
        if query.is_empty() {
            self.content_matches.clear();
            self.content_generation += 1;
            self.content_task = None;
            return;
        }
        let library = self.data.read(cx).library.clone();
        self.content_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            let ids = cx
                .background_spawn(async move {
                    library.matching_meeting_ids(&query).unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.content_matches = ids.into_iter().collect();
                this.content_generation += 1;
                cx.notify();
            });
        }));
    }

    fn notes_editor_needs_load(&self, live: bool, meeting_id: Uuid) -> bool {
        let editor = if live { &self.live_notes } else { &self.notes };
        editor.meeting != Some(meeting_id)
    }

    fn next_notes_seq(&self, meeting_id: Uuid) -> u64 {
        let mut seqs = self.notes_write_seq.lock();
        let entry = seqs.entry(meeting_id).or_insert(0);
        *entry += 1;
        *entry
    }

    fn reset_editor(&mut self, live: bool, window: &mut Window, cx: &mut Context<Self>) {
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        editor.meeting = None;
        editor.target = None;
        editor.saved.clear();
        editor.status = NotesStatus::Saved;
        editor.save_task = None;
        editor.loading = true;
        editor
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        editor.loading = false;
    }

    fn load_notes_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = selected_document(self.doc.as_ref(), self.selected).cloned() else {
            return;
        };
        let live = self.is_live_selected(cx);
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        if editor.meeting == Some(doc.meeting.id) {
            editor.target = Some(doc.meeting.clone());
            return;
        }
        self.flush_editor_sync(live, cx);
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        editor.meeting = Some(doc.meeting.id);
        editor.target = Some(doc.meeting.clone());
        editor.saved = doc.notes.clone();
        editor.status = NotesStatus::Saved;
        editor.save_task = None;
        editor.loading = true;
        let text = doc.notes.clone();
        editor
            .input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        editor.loading = false;
    }

    fn schedule_notes_save(&mut self, live: bool, cx: &mut Context<Self>) {
        let (loading, editor_meeting, saved, text) = {
            let editor = if live { &self.live_notes } else { &self.notes };
            (
                editor.loading,
                editor.meeting,
                editor.saved.clone(),
                editor.input.read(cx).value().to_string(),
            )
        };
        if loading
            || active_notes_target(
                self.selected,
                self.is_live_selected(cx),
                live,
                editor_meeting,
            )
            .is_none()
        {
            return;
        }
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        if text == saved {
            editor.status = NotesStatus::Saved;
            editor.save_task = None;
            cx.notify();
            return;
        }
        editor.status = NotesStatus::Saving;
        let delay = if live { 600 } else { 400 };
        editor.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |this, cx| this.save_notes(live, cx));
        }));
        cx.notify();
    }

    fn save_notes(&mut self, live: bool, cx: &mut Context<Self>) {
        let (editor_meeting, editor_target, text) = {
            let editor = if live {
                &mut self.live_notes
            } else {
                &mut self.notes
            };
            editor.save_task = None;
            (
                editor.meeting,
                editor.target.clone(),
                editor.input.read(cx).value().to_string(),
            )
        };
        let Some(meeting_id) = active_notes_target(
            self.selected,
            self.is_live_selected(cx),
            live,
            editor_meeting,
        ) else {
            return;
        };
        let data = self.data.read(cx);
        let meeting = data
            .recording
            .meeting()
            .filter(|m| m.id == meeting_id)
            .cloned()
            .or_else(|| data.meeting(meeting_id).cloned())
            .or_else(|| editor_target.filter(|m| m.id == meeting_id));
        let Some(meeting) = meeting else { return };
        let library = data.library.clone();
        let seq = self.next_notes_seq(meeting_id);
        let write_lock = self.notes_write_lock.clone();
        let write_seq = self.notes_write_seq.clone();
        cx.spawn(async move |this, cx| {
            let saved_text = text.clone();
            let result = cx
                .background_spawn(async move {
                    let _guard = write_lock.lock();
                    if write_seq.lock().get(&meeting_id).copied() != Some(seq) {
                        return Ok(false);
                    }
                    library.save_notes(&meeting, &text)?;
                    Ok::<bool, anyhow::Error>(true)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let editor = if live {
                    &mut this.live_notes
                } else {
                    &mut this.notes
                };
                if editor.meeting != Some(meeting_id) {
                    return;
                }
                match result {
                    Ok(true) => {
                        editor.saved = saved_text.clone();
                        if editor.input.read(cx).value().as_ref() == saved_text.as_str() {
                            editor.status = NotesStatus::Saved;
                        }
                    }
                    Ok(false) => {}
                    Err(err) => editor.status = NotesStatus::Failed(format!("{err:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn flush_editor_sync(&mut self, live: bool, cx: &App) {
        let (meeting_id, editor_target, text, dirty) = {
            let editor = if live {
                &mut self.live_notes
            } else {
                &mut self.notes
            };
            editor.save_task = None;
            let Some(meeting_id) = editor.meeting else {
                return;
            };
            let text = editor.input.read(cx).value().to_string();
            let dirty = editor.status == NotesStatus::Saving || text != editor.saved;
            (meeting_id, editor.target.clone(), text, dirty)
        };
        if !dirty {
            return;
        }
        let data = self.data.read(cx);
        let meeting = data
            .recording
            .meeting()
            .filter(|m| m.id == meeting_id)
            .cloned()
            .or_else(|| data.meeting(meeting_id).cloned())
            .or_else(|| editor_target.filter(|m| m.id == meeting_id))
            .or_else(|| {
                self.doc
                    .as_ref()
                    .filter(|doc| doc.meeting.id == meeting_id)
                    .map(|doc| doc.meeting.clone())
            });
        let Some(meeting) = meeting else { return };
        let library = data.library.clone();
        let seq = self.next_notes_seq(meeting_id);
        let result = {
            let _guard = self.notes_write_lock.lock();
            if self.notes_write_seq.lock().get(&meeting_id).copied() == Some(seq) {
                library.save_notes(&meeting, &text)
            } else {
                Ok(())
            }
        };
        let editor = if live {
            &mut self.live_notes
        } else {
            &mut self.notes
        };
        match result {
            Ok(()) => {
                editor.saved = text;
                editor.status = NotesStatus::Saved;
            }
            Err(err) => editor.status = NotesStatus::Failed(format!("{err:#}").into()),
        }
    }

    fn flush_notes_sync(&mut self, cx: &App) {
        self.flush_editor_sync(false, cx);
        self.flush_editor_sync(true, cx);
    }

    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find.input.update(cx, |input, cx| {
            input.set_placeholder(lokalbot_i18n::tr("Search this meeting"), window, cx);
            input.focus(window, cx);
        });
        self.update_find_matches(false, cx);
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.query.clear();
        self.find.matches.clear();
        self.notes
            .input
            .update(cx, |input, cx| input.set_selection_focus(None, cx));
        self.find.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(lokalbot_i18n::tr("Find in transcript"), window, cx);
        });
        cx.notify();
    }

    fn update_find_matches(&mut self, reveal: bool, cx: &mut Context<Self>) {
        self.find.matches.clear();
        self.find.current = 0;
        if let Some(doc) = self.doc.clone()
            && !self.find.query.trim().is_empty()
        {
            let stage = self
                .data
                .read(cx)
                .processing
                .get(&doc.meeting.id)
                .map(detail::stage_label);
            let notes = self.share_notes(&doc, cx);
            let processing = self.data.read(cx).is_processing(doc.meeting.id);
            let sources = page_search::sources(&doc, stage, processing, &notes, self.find.open);
            self.find.matches = page_search::matches(&self.find.query, &sources);
        }
        if reveal {
            self.reveal_find_match(cx);
        }
        cx.notify();
    }

    fn reveal_find_match(&mut self, cx: &mut Context<Self>) {
        use page_search::Location;
        let Some(found) = self.find.matches.get(self.find.current).cloned() else {
            return;
        };
        let location = &found.location;
        self.tab = location.tab();
        if location.needs_full_notes() {
            self.full_notes_expanded = true;
        }
        self.find.reveal.set(location.scrolls_overview());
        if let Some(row) = location.transcript_row() {
            self.transcript_state.scroll_to_reveal_item(row + 1);
        } else if self.tab == MeetingTab::Transcript {
            self.transcript_state.scroll_to_reveal_item(0);
        } else if *location == Location::Notes {
            let find_field = self.find.input.read(cx).focus_handle(cx);
            self.notes.input.update(cx, |input, cx| {
                input.set_selection_focus(Some(find_field), cx);
                input.set_selected_range(found.range.clone(), cx);
            });
        }
    }

    pub(crate) fn move_find(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.find.matches.len();
        if count == 0 {
            return;
        }
        self.find.current = (self.find.current as isize + by).rem_euclid(count as isize) as usize;
        self.reveal_find_match(cx);
        cx.notify();
    }

    fn export_audio(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = selected_document(self.doc.as_ref(), self.selected) else {
            return;
        };
        if self.exporting_audio || !doc.has_audio {
            return;
        }
        let name = format!(
            "{}-audio.wav",
            lokalbot_core::ids::slugify(&doc.meeting.display_title())
        );
        let receiver = cx.prompt_for_new_path(&directories_home(), Some(&name));
        let data = self.data.clone();
        let (mic, system) = (doc.mic.clone(), doc.system.clone());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting_audio = true;
                cx.notify();
            });
            let result = cx
                .background_spawn(async move {
                    lokalbot_audio::export_mixed(mic.as_deref(), system.as_deref(), &path)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.exporting_audio = false;
                cx.notify();
            });
            data.update(cx, |data, cx| match result {
                Ok(_) => data.show_message(lokalbot_i18n::tr("Audio exported."), cx),
                Err(err) => data.show_error(
                    lokalbot_i18n::format(
                        "Audio export failed: {err}",
                        &[("err", err.to_string())],
                    ),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(crate) fn set_action_status(
        &mut self,
        action_id: String,
        status: ActionStatus,
        cx: &mut Context<Self>,
    ) {
        let Some(meeting_id) = self.doc.as_ref().map(|d| d.meeting.id) else {
            return;
        };
        self.data.update(cx, |data, cx| {
            data.set_action_status(meeting_id, action_id, status, cx)
        });
    }

    pub(crate) fn process(&mut self, transcribe: bool, summarize: bool, cx: &mut Context<Self>) {
        let Some(meeting_id) = self.selected else {
            return;
        };
        self.data.update(cx, |data, cx| {
            data.request(
                AppEvent::ProcessMeeting {
                    meeting_id,
                    transcribe,
                    summarize,
                },
                cx,
            )
        });
    }

    fn open_follow_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        follow_up::FollowUpSheet::open(self.data.clone(), doc.meeting.clone(), window, cx);
    }

    fn ask_meeting(&mut self, cx: &mut Context<Self>) {
        let Some(meeting_id) = self.selected else {
            return;
        };
        self.data.update(cx, |data, cx| {
            data.ask(
                AskRequest {
                    question: lokalbot_i18n::tr("Help me understand this meeting").into(),
                    meeting_ids: vec![meeting_id],
                    submit: false,
                    day: None,
                },
                cx,
            )
        });
    }

    fn copy_text(&self, text: String, message: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let message = message.to_string();
        self.data
            .update(cx, |data, cx| data.show_message(message, cx));
    }

    fn copy_share(&mut self, format: ShareFormat, message: &'static str, cx: &mut Context<Self>) {
        let Some(doc) = selected_document(self.doc.as_ref(), self.selected) else {
            return;
        };
        let id = doc.meeting.id;
        let input = recap::input(doc, None, format == ShareFormat::Transcript);
        let attribution = self.include_recap_attribution;
        self.copy_task = Some(cx.spawn(async move |this, cx| {
            let output = cx
                .background_spawn(async move { render_meeting_share(input, format, attribution) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected != Some(id) {
                    return;
                }
                if output.text.is_empty() {
                    this.data.update(cx, |data, cx| {
                        data.show_message(lokalbot_i18n::tr("No summary yet."), cx)
                    });
                } else {
                    this.copy_text(output.text, message, cx);
                }
            });
        }));
    }

    fn share_notes(&self, doc: &MeetingDoc, cx: &App) -> String {
        if self.notes.meeting == Some(doc.meeting.id) {
            self.notes.input.read(cx).value().to_string()
        } else {
            doc.notes.clone()
        }
    }

    fn review_share(&mut self, format: ShareFormat, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_task = None;
        let Some(doc) = selected_document(self.doc.as_ref(), self.selected) else {
            return;
        };
        let notes = self.share_notes(doc, cx);
        share::ShareSheet::open(self.data.clone(), doc.clone(), notes, format, window, cx);
    }

    fn toggle_recap_attribution(&mut self, cx: &mut Context<Self>) {
        self.include_recap_attribution = !self.include_recap_attribution;
        let root = self.data.read(cx).library.paths().root().to_path_buf();
        recap::save_include_attribution(&root, self.include_recap_attribution);
        cx.notify();
    }

    fn sync_tick(&mut self, live_visible: bool, cx: &mut Context<Self>) {
        if live_visible && self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        } else if !live_visible {
            self.tick = None;
        }
    }

    fn tabs_geometry(&self) -> Option<(Pixels, Pixels)> {
        Some(tabs_geometry(
            self.page_bounds.get()?,
            self.back_bounds.get(),
        ))
    }

    fn toolbar_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = self.page_bounds.get()?;
        let (x, segment) = self.tabs_geometry()?;
        let y = page.origin.y - metric::TOOLBAR_HEIGHT
            + (metric::TOOLBAR_HEIGHT - segmented_tabs::HEIGHT) / 2.;
        let on_select = cx.listener(|this, ix: &usize, _, cx| this.set_tab(tab_at(*ix), cx));
        let tabs = segmented_tabs::segmented_tabs(
            "meeting-tabs",
            &TABS,
            tab_index(self.tab),
            segment,
            move |ix, window, cx| on_select(&ix, window, cx),
            cx,
        );
        Some(deferred(anchored().position(point(x, y)).child(tabs)).into_any_element())
    }
}

fn tabs_geometry(page: Bounds<Pixels>, back: Option<Bounds<Pixels>>) -> (Pixels, Pixels) {
    let width = page.size.width;
    let segment = if width < px(760.) {
        px(70.)
    } else if width < px(900.) {
        px(74.)
    } else {
        px(86.)
    };
    let tabs = segmented_tabs::width(TABS.len(), segment);
    let reserved = if width < px(900.) { px(270.) } else { px(390.) };
    let centered = page.origin.x + width / 2. - tabs / 2.;
    let x = centered
        .min(page.origin.x + width - reserved - tabs)
        .max(page.origin.x + px(120.));
    let x = match back {
        Some(back) if back.center().x < page.center().x => x.max(back.right() + px(12.)),
        Some(back) => x.min(back.left() - px(12.) - tabs),
        None => x,
    };
    (x, segment)
}

fn selected_document(
    doc: Option<&Rc<MeetingDoc>>,
    selected: Option<Uuid>,
) -> Option<&Rc<MeetingDoc>> {
    doc.filter(|doc| Some(doc.meeting.id) == selected)
}

fn active_notes_target(
    selected: Option<Uuid>,
    is_live_selected: bool,
    editor_live: bool,
    editor_meeting: Option<Uuid>,
) -> Option<Uuid> {
    (editor_live == is_live_selected && editor_meeting == selected).then_some(selected?)
}

fn doc_has_journal(doc: &Option<Rc<MeetingDoc>>) -> bool {
    doc.as_ref().is_some_and(|doc| doc.identity.is_some())
}

fn directories_home() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

impl Page for MeetingsPage {
    fn title(&self, cx: &App) -> SharedString {
        if self.is_live_selected(cx)
            && let Some(meeting) = self.selected_meeting(cx)
        {
            return meeting.display_title().into();
        }
        lokalbot_i18n::tr("Meetings").into()
    }

    fn subtitle(&self, cx: &App) -> Option<SharedString> {
        let count = self.data.read(cx).meetings.len();
        (count > 0 && !self.is_live_selected(cx))
            .then(|| lokalbot_i18n::count(count, "meeting").into())
    }

    fn title_control(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let back = self
            .data
            .read(cx)
            .evidence_return
            .filter(|_| self.selected.is_some() && !self.is_live_selected(cx));
        let Some(back) = back else {
            self.back_bounds.set(None);
            return None;
        };
        let data = self.data.clone();
        let cell = self.back_bounds.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if cell.get() != Some(bounds) {
                    cell.set(Some(bounds));
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        Some(
            div()
                .relative()
                .child(measure)
                .child(
                    Button::new("meeting-evidence-back")
                        .ghost()
                        .icon(Icon::new(Ico::ChevronLeft))
                        .label(if back.section == crate::state::Section::Actions {
                            lokalbot_i18n::tr("Back to Actions")
                        } else {
                            lokalbot_i18n::tr("Back")
                        })
                        .on_click(move |_, _, cx| {
                            data.update(cx, |data, cx| data.return_from_evidence(cx));
                        }),
                )
                .into_any_element(),
        )
    }

    fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.selected?;
        if self.is_live_selected(cx) {
            let data = self.data.clone();
            let red = crate::theme::LbThemeExt::lb(&**cx).recording_text;
            return Some(
                ui::controls::bordered_icon(
                    "live-stop",
                    Ico::CircleStop,
                    lokalbot_i18n::tr("Stop recording"),
                )
                .text_color(red)
                .on_click(move |_, _, cx| data.update(cx, |data, cx| data.stop_recording(cx)))
                .into_any_element(),
            );
        }
        if self.selection.len() > 1 {
            return None;
        }
        let compact = self
            .page_bounds
            .get()
            .is_some_and(|b| b.size.width < px(900.));
        let document = selected_document(self.doc.as_ref(), self.selected);
        let has_summary = document.is_some_and(|d| d.has_summary());
        let can_follow_up = document.is_some_and(|d| {
            use crate::state::ProcessingStage as Stage;
            d.outcomes.as_ref().is_some_and(|o| !o.is_empty())
                && d.partial_progress.is_none()
                && !matches!(
                    self.data.read(cx).processing.get(&d.meeting.id),
                    Some(
                        Stage::PreparingModel(_)
                            | Stage::Transcribing
                            | Stage::IdentifyingSpeakers
                            | Stage::Summarizing
                    )
                )
        });
        let has_transcript = document.is_some_and(|d| d.has_transcript());
        let has_notes = has_summary || has_transcript;
        let has_recap_content = document.is_some_and(|d| recap::has_recap(d));
        let has_default_document =
            has_recap_content || document.is_some_and(|d| !d.shown_actions().is_empty());
        let has_document = has_default_document
            || has_transcript
            || document.is_some_and(|d| !self.share_notes(d, cx).trim().is_empty());
        let include_attribution = self.include_recap_attribution;
        let handoff_data = self.data.clone();
        let handoff_meeting = self.doc.as_ref().map(|d| d.meeting.clone());
        let busy = self
            .doc
            .as_ref()
            .is_some_and(|d| self.data.read(cx).is_processing(d.meeting.id));
        let is_merged = self
            .doc
            .as_ref()
            .is_some_and(|d| d.meeting.is_merged_meeting());
        let has_audio = document.is_some_and(|d| d.has_audio);
        let has_path = document.is_some();
        let exporting_audio = self.exporting_audio;
        let spoken = self.spoken_menu_items(cx);
        let page = cx.entity().downgrade();
        let share_page = page.clone();
        let more_page = page;
        let toolbar = h_flex()
            .gap_1()
            .items_center()
            .children(self.toolbar_tabs(cx))
            .child(if compact {
                Button::new("meeting-ask")
                    .ghost()
                    .icon(Icon::new(Ico::Search))
                    .tooltip(lokalbot_i18n::tr("Ask about this meeting"))
                    .on_click(cx.listener(|this, _, _, cx| this.ask_meeting(cx)))
            } else {
                ui::controls::bordered_icon(
                    "meeting-ask",
                    Ico::Search,
                    lokalbot_i18n::tr("Ask about this meeting"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.ask_meeting(cx)))
            })
            .child(
                Button::new("meeting-share")
                    .ghost()
                    .icon(Icon::new(Ico::Share))
                    .tooltip(lokalbot_i18n::tr("Share"))
                    .dropdown_menu(move |menu, _, _| {
                        let p = share_page.clone();
                        let item = |label: &'static str,
                                    f: fn(&mut MeetingsPage, &mut Context<MeetingsPage>)| {
                            let p = p.clone();
                            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                let _ = p.update(cx, f);
                            })
                        };
                        let review = |title: &'static str, format| {
                            let p = p.clone();
                            PopupMenuItem::new(title).disabled(!has_document).on_click(
                                move |_, window, cx| {
                                    let _ = p.update(cx, |page, cx| {
                                        page.review_share(format, window, cx)
                                    });
                                },
                            )
                        };
                        let menu = menu
                            .item(review(lokalbot_i18n::tr("Review…"), ShareFormat::Recap))
                            .item(
                                item(
                                    lokalbot_i18n::tr("Copy recap for Slack / Email"),
                                    |this, cx| {
                                        this.copy_share(
                                            ShareFormat::Recap,
                                            lokalbot_i18n::tr("Recap copied for Slack / Email."),
                                            cx,
                                        )
                                    },
                                )
                                .disabled(!has_recap_content),
                            )
                            .item(
                                item(lokalbot_i18n::tr("Copy summary"), |this, cx| {
                                    this.copy_share(
                                        ShareFormat::Summary,
                                        lokalbot_i18n::tr("Summary copied."),
                                        cx,
                                    )
                                })
                                .disabled(!has_summary),
                            )
                            .item(
                                item(lokalbot_i18n::tr("Copy transcript"), |this, cx| {
                                    this.copy_share(
                                        ShareFormat::Transcript,
                                        lokalbot_i18n::tr("Transcript copied."),
                                        cx,
                                    )
                                })
                                .disabled(!has_transcript),
                            )
                            .separator()
                            .item(
                                item(lokalbot_i18n::tr("Copy as Markdown"), |this, cx| {
                                    this.copy_share(
                                        ShareFormat::Markdown,
                                        lokalbot_i18n::tr("Meeting copied as Markdown."),
                                        cx,
                                    )
                                })
                                .disabled(!has_default_document),
                            )
                            .item(review(
                                lokalbot_i18n::tr("Export as Markdown…"),
                                ShareFormat::Markdown,
                            ))
                            .item(review(
                                lokalbot_i18n::tr("Export as HTML…"),
                                ShareFormat::Html,
                            ))
                            .item(
                                PopupMenuItem::new(lokalbot_i18n::tr(
                                    recap::ATTRIBUTION_TOGGLE_LABEL,
                                ))
                                .checked(include_attribution)
                                .on_click({
                                    let p = p.clone();
                                    move |_, _, cx| {
                                        let _ = p.update(cx, |this, cx| {
                                            this.toggle_recap_attribution(cx)
                                        });
                                    }
                                }),
                            )
                            .separator()
                            .item(
                                item(
                                    if exporting_audio {
                                        lokalbot_i18n::tr("Exporting audio…")
                                    } else {
                                        lokalbot_i18n::tr("Export audio…")
                                    },
                                    |this, cx| this.export_audio(cx),
                                )
                                .disabled(exporting_audio || !has_audio),
                            );
                        spoken.add_export(menu, p.clone()).separator().item(
                            item(lokalbot_i18n::tr("Copy meeting path"), |this, cx| {
                                if let Some(path) =
                                    selected_document(this.doc.as_ref(), this.selected)
                                        .map(|d| d.folder.display().to_string())
                                {
                                    this.copy_task = None;
                                    this.copy_text(
                                        path,
                                        lokalbot_i18n::tr("Meeting path copied."),
                                        cx,
                                    );
                                }
                            })
                            .disabled(!has_path),
                        )
                    }),
            )
            .child(
                Button::new("meeting-more")
                    .ghost()
                    .icon(Icon::new(Ico::Ellipsis))
                    .tooltip(lokalbot_i18n::tr("More meeting actions"))
                    .dropdown_menu(move |menu, window, cx| {
                        let p = more_page.clone();
                        let item = |label: &'static str,
                                    f: fn(
                            &mut MeetingsPage,
                            &mut Window,
                            &mut Context<MeetingsPage>,
                        )| {
                            let p = p.clone();
                            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                let _ = p.update(cx, |this, cx| f(this, window, cx));
                            })
                        };
                        let mut menu = menu
                            .item(item(lokalbot_i18n::tr("Rename…"), |this, window, cx| {
                                if let Some(id) = this.selected {
                                    dialogs::RenameSheet::open(this.data.clone(), id, window, cx);
                                }
                            }))
                            .item(
                                item(
                                    lokalbot_i18n::tr("Draft follow-up…"),
                                    |this, window, cx| this.open_follow_up(window, cx),
                                )
                                .disabled(!can_follow_up),
                            );
                        let targets = crate::agent_handoff::for_meetings();
                        if !targets.is_empty() {
                            let data = handoff_data.clone();
                            let meeting = handoff_meeting.clone();
                            menu = menu.submenu(
                                lokalbot_i18n::tr("Open in"),
                                window,
                                cx,
                                move |sub, _, _| {
                                    let mut sub = sub;
                                    for target in &targets {
                                        let target = *target;
                                        let data = data.clone();
                                        let meeting = meeting.clone();
                                        sub = sub.item(
                                            PopupMenuItem::new(target.name())
                                                .disabled(!has_notes)
                                                .on_click(move |_, _, cx| {
                                                    if let Some(meeting) = meeting.as_ref() {
                                                        crate::agent_handoff::hand_off_meeting(
                                                            &data, meeting, target, cx,
                                                        );
                                                    }
                                                }),
                                        );
                                    }
                                    sub
                                },
                            );
                        }
                        let menu = spoken.add_read(menu.separator(), p.clone()).separator();
                        let menu = menu
                            .item(
                                item(
                                    lokalbot_i18n::tr("Edit start and end…"),
                                    |this, window, cx| {
                                        if let Some(doc) = this.doc.clone() {
                                            dialogs::BoundarySheet::open(
                                                this.data.clone(),
                                                doc.meeting.clone(),
                                                window,
                                                cx,
                                            );
                                        }
                                    },
                                )
                                .disabled(!has_transcript || busy),
                            )
                            .submenu(lokalbot_i18n::tr("Reprocess"), window, cx, {
                                let p = p.clone();
                                move |sub, _, _| {
                                    let run =
                                        |label: &'static str, transcribe: bool, summarize: bool| {
                                            let p = p.clone();
                                            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                                let _ = p.update(cx, |this, cx| {
                                                    this.process(transcribe, summarize, cx)
                                                });
                                            })
                                        };
                                    sub.item(run(
                                        lokalbot_i18n::tr("Transcribe & summarize"),
                                        true,
                                        true,
                                    ))
                                    .item(run(lokalbot_i18n::tr("Transcribe only"), true, false))
                                    .item(run(
                                        lokalbot_i18n::tr("Summarize again"),
                                        false,
                                        true,
                                    ))
                                }
                            })
                            .separator()
                            .item(item(lokalbot_i18n::tr("Show in folder"), |this, _, cx| {
                                if let Some(doc) = this.doc.as_ref() {
                                    cx.reveal_path(&doc.folder);
                                }
                            }))
                            .item(item(
                                lokalbot_i18n::tr("Find on this meeting page (Ctrl+F)"),
                                |this, window, cx| this.open_find(window, cx),
                            ));
                        menu.when(is_merged, |menu| {
                            menu.separator().item(
                                item(lokalbot_i18n::tr("Undo merge…"), |this, window, cx| {
                                    if let Some(doc) = this.doc.clone() {
                                        dialogs::confirm_undo_merge(
                                            this.data.clone(),
                                            &doc.meeting,
                                            window,
                                            cx,
                                        );
                                    }
                                })
                                .disabled(busy),
                            )
                        })
                    }),
            );
        Some(toolbar.into_any_element())
    }
}

impl Render for MeetingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rebuild_entries(cx);
        self.release_screen_thumbnails(window, cx);
        let live = self.is_live_selected(cx);
        if self.data.update(cx, |data, _| {
            std::mem::take(&mut data.meeting_find_requested)
        }) && !live
            && self.doc.is_some()
            && !window.has_active_dialog(cx)
        {
            self.open_find(window, cx);
        }
        let recording = self.data.read(cx).recording.is_active();
        self.sync_tick(recording, cx);
        if let Some(doc) = selected_document(self.doc.as_ref(), self.selected)
            && !self.doc_loading
            && doc.meeting.is_live() == live
        {
            self.load_notes_editor(window, cx);
        }

        let bounds_cell = self.page_bounds.clone();
        let measure = canvas(
            move |bounds, window, _| {
                if bounds_cell.get() != Some(bounds) {
                    bounds_cell.set(Some(bounds));
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        h_flex().size_full().relative().child(measure).child({
            let list = self.render_list_column(window, cx).into_any_element();
            let detail = if live {
                self.render_live(window, cx)
            } else {
                self.render_detail(window, cx)
            };
            ui::split::leading(
                "LokalBot.meetings",
                crate::theme::metric::CONTENT_COLUMN_WIDTH,
                ui::split::LIST_RANGE,
                list,
                div().size_full().child(detail),
                &self.data,
                cx,
            )
        })
    }
}

pub(crate) fn speaker_color(index: usize, cx: &App) -> gpui_kit::Hsla {
    use crate::theme::LbThemeExt as _;
    cx.lb().speaker(index)
}

pub(crate) fn status_text(status: &NotesStatus) -> SharedString {
    match status {
        NotesStatus::Saved => lokalbot_i18n::tr("Saved on this PC").into(),
        NotesStatus::Saving => lokalbot_i18n::tr("Saving…").into(),
        NotesStatus::Failed(_) => lokalbot_i18n::tr("Not saved").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};

    fn page(width: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(225.), px(52.)), size(px(width), px(700.)))
    }

    #[test]
    fn sharing_waits_for_the_selected_meeting_to_load() {
        use lokalbot_core::{Library, LibraryPaths};

        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let meeting = library
            .create_meeting("First", "Zoom", chrono::Utc::now())
            .unwrap();
        let first = Some(meeting.id);
        let second = Some(Uuid::new_v4());
        let doc = Rc::new(model::load(&library, meeting));
        assert!(selected_document(Some(&doc), first).is_some());
        assert!(selected_document(Some(&doc), second).is_none());
        assert!(selected_document(Some(&doc), None).is_none());
        assert!(selected_document(None, second).is_none());
    }

    #[test]
    fn the_tabs_never_cover_back() {
        for width in [600., 735., 900., 1015., 1215.] {
            let left = Bounds::new(point(px(237.), px(10.)), size(px(140.), px(28.)));
            let (x, _) = tabs_geometry(page(width), Some(left));
            assert!(x >= left.right() + px(12.), "width {width}: tabs at {x:?}");
            let right_edge = px(225. + width);
            let right = Bounds::new(
                point(right_edge - px(152.), px(10.)),
                size(px(140.), px(28.)),
            );
            let (x, segment) = tabs_geometry(page(width), Some(right));
            let tabs = segmented_tabs::width(TABS.len(), segment);
            assert!(
                x + tabs <= right.left() - px(12.),
                "width {width}: tabs at {x:?}"
            );
        }
        let (x, segment) = tabs_geometry(page(1215.), None);
        let tabs = segmented_tabs::width(TABS.len(), segment);
        assert_eq!(x, px(225.) + px(1215.) / 2. - tabs / 2.);
    }

    #[test]
    fn notes_target_requires_matching_meeting_and_mode() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        assert_eq!(active_notes_target(Some(a), false, false, Some(a)), Some(a));
        assert_eq!(active_notes_target(Some(b), false, false, Some(a)), None);
        assert_eq!(active_notes_target(Some(b), true, false, Some(b)), None);
        assert_eq!(active_notes_target(Some(b), false, true, Some(b)), None);
        assert_eq!(active_notes_target(Some(b), true, true, Some(b)), Some(b));
        assert_eq!(active_notes_target(None, false, false, Some(a)), None);
    }

    #[gpui_kit::test]
    fn stopping_live_meeting_rebinds_notes_and_never_overwrites_previous_meeting(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        let meeting_a = test.library.meeting(Uuid::from_u128(1)).unwrap().unwrap();
        test.library.save_notes(&meeting_a, "Original A").unwrap();

        let (window, page) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| MeetingsPage::new(window, cx))
            })
            .unwrap()
        });
        test.reload(cx);
        cx.run_until_parked();

        page.read_with(cx, |page, cx| {
            assert_eq!(page.notes.meeting, Some(meeting_a.id));
            assert_eq!(page.notes.input.read(cx).value().as_ref(), "Original A");
        });

        let meeting_b = test
            .library
            .create_meeting("Live standup", "Zoom", chrono::Utc::now())
            .unwrap();
        test.data.update(cx, |data, cx| {
            data.recording = RecordingState::Recording {
                meeting: meeting_b.clone(),
                started: std::time::Instant::now(),
                has_system_audio: false,
            };
            data.mark_library_changed(cx);
        });
        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| page.select(meeting_b.id, window, cx));
                })
                .unwrap();
        });
        cx.run_until_parked();

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        page.live_notes
                            .input
                            .update(cx, |input, cx| input.set_value("Live B note", window, cx));
                    });
                })
                .unwrap();
        });

        let mut finished_b = meeting_b.clone();
        finished_b.ended_at = Some(chrono::Utc::now());
        test.library.save_meeting(&finished_b).unwrap();
        test.data.update(cx, |data, cx| {
            data.recording = RecordingState::Idle;
            data.reload(cx);
        });
        cx.run_until_parked();

        page.read_with(cx, |page, cx| {
            assert_eq!(page.selected, Some(meeting_b.id));
            assert_eq!(page.notes.meeting, Some(meeting_b.id));
            assert_eq!(page.notes.input.read(cx).value().as_ref(), "Live B note");
        });

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        page.notes
                            .input
                            .update(cx, |input, cx| input.set_value("Edited B note", window, cx));
                        page.save_notes(false, cx);
                    });
                })
                .unwrap();
        });
        cx.run_until_parked();

        assert_eq!(test.library.notes(&meeting_a).unwrap(), "Original A");
        assert_eq!(test.library.notes(&finished_b).unwrap(), "Edited B note");
    }

    #[gpui_kit::test]
    fn switching_meetings_and_releasing_window_flush_pending_notes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        let meeting_a = test.library.meeting(Uuid::from_u128(1)).unwrap().unwrap();
        let mut meeting_b = test
            .library
            .create_meeting("Second sync", "Zoom", chrono::Utc::now())
            .unwrap();
        meeting_b.ended_at = Some(chrono::Utc::now());
        test.library.save_meeting(&meeting_b).unwrap();

        let (window, page) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| MeetingsPage::new(window, cx))
            })
            .unwrap()
        });
        test.reload(cx);
        cx.run_until_parked();

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| page.select(meeting_a.id, window, cx));
                })
                .unwrap();
        });
        cx.run_until_parked();

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        page.notes
                            .input
                            .update(cx, |input, cx| input.set_value("Pending A", window, cx));
                        page.select(meeting_b.id, window, cx);
                    });
                })
                .unwrap();
        });
        cx.run_until_parked();
        assert_eq!(test.library.notes(&meeting_a).unwrap(), "Pending A");

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        page.notes.input.update(cx, |input, cx| {
                            input.set_value("Pending B on release", window, cx)
                        });
                    });
                    window.remove_window();
                })
                .unwrap();
        });
        drop(page);
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(
            test.library.notes(&meeting_b).unwrap(),
            "Pending B on release"
        );
    }

    #[gpui_kit::test]
    fn app_quit_flushes_pending_notes_inside_debounce_window(cx: &mut gpui_kit::TestAppContext) {
        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        let meeting_a = test.library.meeting(Uuid::from_u128(1)).unwrap().unwrap();
        let (window, page) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| MeetingsPage::new(window, cx))
            })
            .unwrap()
        });
        test.reload(cx);
        cx.run_until_parked();

        cx.update(|cx| {
            window
                .update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| {
                        page.notes.input.update(cx, |input, cx| {
                            input.set_value("Pending A on app quit", window, cx)
                        });
                    });
                })
                .unwrap();
            cx.shutdown();
        });
        assert_eq!(
            test.library.notes(&meeting_a).unwrap(),
            "Pending A on app quit"
        );
    }
}
