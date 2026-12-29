mod detail;
mod list;
pub(crate) mod model;
mod sheets;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Render, ScrollHandle, SharedString, Styled as _, Subscription, Task, Window, canvas,
    div, px,
};
use lokalbot_core::action_completion::CompletionHint;
use lokalbot_core::people::upcoming::{self as upcoming, PersonUpcomingMeeting};
use lokalbot_core::{HiddenPerson, Meeting, PeopleCuration, PersonMerge, PersonProfile};
use lokalbot_engine::CalendarStatus;
use uuid::Uuid;

use self::model::ListContent;
use crate::i18n::h_flex;
use crate::pages::Page;
use crate::pages::library_profiles::{LibraryProfiles, Snapshot};
use crate::state::{AppData, AskRequest, MeetingTab, Section};
use crate::theme::{LbThemeExt as _, metric};
use crate::ui::{self, Ico};

const PROVENANCE: &str = "Built on this PC from calendar attendees, names you gave speakers, action owners, and meeting notes. Email addresses are used only to tell people apart and are never shown or shared.";

const UPCOMING_REFRESH: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq)]
struct ListKey {
    generation: u64,
    query: String,
    day: NaiveDate,
    language: &'static str,
}

#[derive(Clone, PartialEq)]
struct UpcomingKey {
    people: u64,
    enabled: bool,
    ready: bool,
    refreshed_at: Option<DateTime<Utc>>,
    events: usize,
    recordings: usize,
    recording_event: Option<String>,
    minute: i64,
}

pub struct PeoplePage {
    data: Entity<AppData>,
    profiles: Entity<LibraryProfiles>,
    snapshot: Arc<Snapshot>,
    curation: PeopleCuration,
    details: Option<Task<()>>,
    details_revision: Option<u64>,
    selected: Option<String>,
    reveal: Option<String>,
    search: Entity<InputState>,
    query: String,
    rename_input: Entity<InputState>,
    hints: HashMap<String, CompletionHint>,
    follow_ups: HashMap<String, Meeting>,
    upcoming: HashMap<String, PersonUpcomingMeeting>,
    upcoming_key: Option<UpcomingKey>,
    people_generation: u64,
    generation: u64,
    list_cache: RefCell<Option<(ListKey, Rc<ListContent>)>>,
    shows_all_decisions: bool,
    shows_all_series: bool,
    expanded_series: HashSet<String>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    page_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    detail_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _refresh: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl PeoplePage {
    pub fn new(
        profiles: Entity<LibraryProfiles>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data = AppData::global(cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Search people",
                window,
                cx,
            ))
        });
        let rename_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder("Name", window, cx))
        });
        let subscriptions = vec![
            cx.observe(&data, |this, data, cx| {
                this.sync(cx);
                if data.read(cx).person_focus.is_some() {
                    this.take_focus(cx);
                }
                this.refresh_upcoming(false, cx);
            }),
            cx.observe(&profiles, |this, _, cx| {
                this.sync(cx);
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().to_string();
                    cx.notify();
                }
            }),
        ];
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(UPCOMING_REFRESH).await;
                if this
                    .update(cx, |this, cx| this.refresh_upcoming(true, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            data,
            profiles,
            snapshot: Arc::default(),
            curation: PeopleCuration::default(),
            details: None,
            details_revision: None,
            selected: None,
            reveal: None,
            search,
            query: String::new(),
            rename_input,
            hints: HashMap::new(),
            follow_ups: HashMap::new(),
            upcoming: HashMap::new(),
            upcoming_key: None,
            people_generation: 0,
            generation: 0,
            list_cache: RefCell::new(None),
            shows_all_decisions: false,
            shows_all_series: false,
            expanded_series: HashSet::new(),
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            page_bounds: Rc::new(Cell::new(None)),
            detail_bounds: Rc::new(Cell::new(None)),
            _refresh: refresh,
            _subscriptions: subscriptions,
        }
    }

    fn is_showing(&self, cx: &App) -> bool {
        self.data.read(cx).section == Section::People
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.profiles.read(cx).snapshot().clone();
        if !Arc::ptr_eq(&snapshot, &self.snapshot) {
            self.snapshot = snapshot;
            if self.profiles.read(cx).is_loaded() {
                self.curation = self.snapshot.people_curation.clone();
            } else {
                self.details = None;
                self.details_revision = None;
                self.hints.clear();
                self.follow_ups.clear();
                self.list_cache.take();
            }
            self.people_generation += 1;
            self.generation += 1;
            self.refresh_upcoming(true, cx);
            cx.notify();
        }
        self.reveal_person(cx);
        if self.profiles.read(cx).is_loaded()
            && self.is_showing(cx)
            && self.details_revision != Some(self.snapshot.revision)
        {
            self.load_details(cx);
        }
    }

    fn load_details(&mut self, cx: &mut Context<Self>) {
        self.details_revision = Some(self.snapshot.revision);
        let data = self.data.read(cx);
        let library = data.library.clone();
        let meetings = data.meetings.clone();
        let suggest_done = crate::ui::action_row::suggests_completion(&data.settings);
        let snapshot = self.snapshot.clone();
        self.details = Some(cx.spawn(async move |this, cx| {
            let (hints, follow_ups) = cx
                .background_spawn(async move {
                    (
                        hints_for(&library, &snapshot.people, suggest_done),
                        follow_up_meetings(&library, &snapshot.people, &meetings),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.hints = hints;
                this.follow_ups = follow_ups;
                cx.notify();
            });
        }));
    }

    fn refresh_upcoming(&mut self, force: bool, cx: &mut Context<Self>) {
        let now = Utc::now();
        let data = self.data.read(cx);
        let key = UpcomingKey {
            people: self.people_generation,
            enabled: data.settings.calendar_detection_enabled,
            ready: data.calendar.status == CalendarStatus::Ready,
            refreshed_at: data.calendar.refreshed_at,
            events: data.calendar.events.len(),
            recordings: data.meetings.len(),
            recording_event: data
                .recording
                .meeting()
                .and_then(|m| m.calendar_event_id.clone()),
            minute: now.timestamp() / 60,
        };
        if !force && self.upcoming_key.as_ref() == Some(&key) {
            return;
        }
        let events = upcoming::readable_events(key.enabled, key.ready, &data.calendar.events);
        let recorded: HashSet<String> = data
            .meetings
            .iter()
            .filter_map(|m| m.calendar_event_id.clone())
            .chain(key.recording_event.clone())
            .collect();
        let matched = upcoming::match_people(
            events.as_deref(),
            &self.snapshot.people,
            &recorded,
            &self.snapshot.self_names,
            now,
        );
        self.upcoming_key = Some(key);
        if matched != self.upcoming {
            self.upcoming = matched;
            self.generation += 1;
            cx.notify();
        }
    }

    fn edit_curation(
        &mut self,
        change: impl Fn(&mut PeopleCuration) -> bool + Send + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.profiles.read(cx).is_saving() {
            match self.data.read(cx).library.people_curation() {
                Ok(curation) => self.curation = curation,
                Err(err) => log::warn!("reading people choices: {err:#}"),
            }
        }
        if !change(&mut self.curation) {
            return false;
        }
        self.generation += 1;
        self.profiles.update(cx, |profiles, cx| {
            profiles.save(
                move |library| library.update_people_curation(change),
                |err| {
                    lokalbot_i18n::format("Could not save People changes: {err}", &[("err", err)])
                },
                cx,
            )
        });
        cx.notify();
        true
    }

    fn rename(
        &mut self,
        person_id: &str,
        member_ids: &[String],
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let cleaned = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let clears = lokalbot_core::people::normalized(&cleaned).is_empty();
        let person_id = person_id.to_string();
        let member_ids = member_ids.to_vec();
        self.edit_curation(
            move |curation| {
                for id in member_ids.iter().chain([&person_id]) {
                    curation.names.remove(id);
                }
                if !clears {
                    curation.names.insert(person_id.clone(), cleaned.clone());
                }
                true
            },
            cx,
        );
    }

    fn chosen_name(&self, person: &PersonProfile) -> Option<&String> {
        std::iter::once(&person.id)
            .chain(person.member_ids.iter())
            .find_map(|id| self.curation.names.get(id))
    }

    fn merge(&mut self, source: &PersonProfile, target: &PersonProfile, cx: &mut Context<Self>) {
        let target_id = target.id.clone();
        let (source, target) = (source.clone(), target.clone());
        if self.edit_curation(move |curation| curation.merge(&source, &target), cx) {
            self.select(Some(target_id));
        }
    }

    fn separate(&mut self, merge: &PersonMerge, cx: &mut Context<Self>) {
        let merge = merge.clone();
        self.edit_curation(
            move |curation| {
                curation.merges.retain(|m| *m != merge);
                true
            },
            cx,
        );
    }

    fn hide(&mut self, person: &PersonProfile, cx: &mut Context<Self>) {
        let hidden = HiddenPerson {
            id: person.id.clone(),
            name: person.name.clone(),
        };
        let hides = self.edit_curation(
            move |curation| {
                let is_new = !curation.hidden.iter().any(|h| h.id == hidden.id);
                if is_new {
                    curation.hidden.push(hidden.clone());
                }
                is_new
            },
            cx,
        );
        if hides && self.selected.as_deref() == Some(person.id.as_str()) {
            self.select(None);
        }
    }

    fn restore_hidden(&mut self, cx: &mut Context<Self>) {
        self.edit_curation(
            |curation| {
                curation.hidden.clear();
                true
            },
            cx,
        );
    }

    fn select(&mut self, id: Option<String>) {
        if self.selected != id {
            self.shows_all_decisions = false;
            self.shows_all_series = false;
            self.expanded_series.clear();
        }
        self.selected = id;
        self.reveal = None;
        self.detail_scroll
            .set_offset(gpui_kit::point(px(0.), px(0.)));
    }

    fn take_focus(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.data.update(cx, |data, _| data.person_focus.take()) {
            self.select(Some(id.clone()));
            self.reveal = Some(id);
            self.reveal_person(cx);
            cx.notify();
        }
    }

    fn reveal_person(&mut self, cx: &App) {
        let Some(id) = &self.reveal else {
            return;
        };
        let index = self
            .snapshot
            .people
            .iter()
            .find(|p| &p.id == id || p.member_ids.contains(id))
            .and_then(|p| self.list_content().child_index(&p.id));
        if let Some(index) = index {
            self.list_scroll.scroll_to_item(index);
        }
        if index.is_some() || !self.profiles.read(cx).is_refreshing() {
            self.reveal = None;
        }
    }

    fn hidden_ids(&self) -> HashSet<String> {
        self.curation.hidden.iter().map(|h| h.id.clone()).collect()
    }

    fn list_content(&self) -> Rc<ListContent> {
        let now = Utc::now();
        let key = ListKey {
            generation: self.generation,
            query: self.query.clone(),
            day: model::local_day(now),
            language: lokalbot_i18n::current().code,
        };
        if let Some((cached_key, content)) = self.list_cache.borrow().as_ref()
            && *cached_key == key
        {
            return content.clone();
        }
        let content = Rc::new(ListContent::build(
            &self.snapshot.people,
            &self.hidden_ids(),
            &self.upcoming,
            &self.query,
            now,
        ));
        *self.list_cache.borrow_mut() = Some((key, content.clone()));
        content
    }

    fn selected_person(&self) -> Option<&PersonProfile> {
        let hidden = self.hidden_ids();
        let visible = |p: &&PersonProfile| !hidden.contains(&p.id);
        match &self.selected {
            Some(id) => self
                .snapshot
                .people
                .iter()
                .filter(visible)
                .find(|p| &p.id == id || p.member_ids.contains(id)),
            None => {
                let content = self.list_content();
                let first = content.person_ids().next()?.to_string();
                self.snapshot.people.iter().find(|p| p.id == first)
            }
        }
    }

    fn awaits_person(&self, cx: &App) -> bool {
        let profiles = self.profiles.read(cx);
        !profiles.is_loaded() || (self.selected.is_some() && profiles.is_refreshing())
    }

    fn open_meeting(&self, id: Uuid, at: Option<f64>, cx: &mut App) {
        let tab = if at.is_some() {
            MeetingTab::Transcript
        } else {
            MeetingTab::Summary
        };
        self.data
            .update(cx, |data, cx| data.open_meeting(id, tab, at, cx));
    }

    fn compact_toolbar(&self) -> bool {
        self.page_bounds
            .get()
            .is_some_and(|b| b.size.width < px(model::COMPACT_TOOLBAR_WIDTH))
    }

    fn person_menu_items(
        page: &Entity<Self>,
        merges: Vec<PersonMerge>,
        person: PersonProfile,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let rename_page = page.clone();
        let merge_page = page.clone();
        let hide_page = page.clone();
        let rename_person = person.clone();
        let merge_person = person.clone();
        let hide_person = person;
        let mut menu = menu
            .item(PopupMenuItem::new(lokalbot_i18n::tr("Rename…")).on_click(
                move |_, window, cx| {
                    let person = rename_person.clone();
                    rename_page.update(cx, |page, cx| page.open_rename(&person, window, cx));
                },
            ))
            .item(
                PopupMenuItem::new(lokalbot_i18n::tr("Merge into…")).on_click(
                    move |_, window, cx| {
                        let person = merge_person.clone();
                        merge_page.update(cx, |page, cx| page.open_merge(&person, window, cx));
                    },
                ),
            );
        if !merges.is_empty() {
            let separate_page = page.clone();
            menu = menu.submenu(
                lokalbot_i18n::tr("Separate"),
                window,
                cx,
                move |submenu, _, _| {
                    let mut submenu = submenu;
                    for merge in merges.clone() {
                        let page = separate_page.clone();
                        let label = merge.source_name.clone();
                        submenu =
                            submenu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                page.update(cx, |page, cx| page.separate(&merge, cx))
                            }));
                    }
                    submenu
                },
            );
        }
        menu.separator().item(
            PopupMenuItem::new(lokalbot_i18n::tr("Not a person")).on_click(move |_, _, cx| {
                let person = hide_person.clone();
                hide_page.update(cx, |page, cx| page.hide(&person, cx));
            }),
        )
    }

    fn render_toolbar(&self, person: &PersonProfile, cx: &mut Context<Self>) -> AnyElement {
        let first = model::first_name(person).to_string();
        let ask_label: SharedString =
            lokalbot_i18n::fill(lokalbot_i18n::tr("Ask about %@"), &[&first]).into();
        let ask_data = self.data.clone();
        let question = lokalbot_i18n::format(
            "What has {0} been working on lately, and what is open between us?",
            &[("0", person.name.to_string())],
        );
        let meeting_ids: Vec<Uuid> = person.meetings.iter().map(|m| m.id).collect();
        let ask = Button::new("person-ask")
            .icon(Icon::new(Ico::Search))
            .tooltip(ask_label.clone())
            .disabled(person.meetings.is_empty())
            .on_click(move |_, _, cx| {
                let request = AskRequest {
                    question: question.clone(),
                    meeting_ids: meeting_ids.clone(),
                    submit: false,
                    day: None,
                };
                ask_data.update(cx, |data, cx| data.ask(request, cx));
            });
        let ask = if self.compact_toolbar() {
            ask.ghost()
        } else {
            ask.secondary().label(ask_label)
        };

        let page = cx.entity();
        let menu_person = person.clone();
        let merges = self.curation.merges_into(person);
        let prepare_data = self.data.clone();
        let prepare_prompt = lokalbot_core::people::preparation_prompt(person);
        let follow_up = self.follow_ups.get(&person.id).cloned();
        let follow_up_data = self.data.clone();
        let more = Button::new("person-more")
            .ghost()
            .icon(Icon::new(Ico::Ellipsis))
            .tooltip(lokalbot_i18n::tr("More"))
            .dropdown_menu(move |menu, window, cx| {
                let prepare_data = prepare_data.clone();
                let prompt = prepare_prompt.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(lokalbot_i18n::tr("Prepare in Agent…")).on_click(
                        move |_, _, cx| {
                            let prompt = prompt.clone();
                            prepare_data.update(cx, |data, cx| data.open_agent(prompt, cx));
                        },
                    ),
                );
                if let Some(meeting) = follow_up.clone() {
                    let data = follow_up_data.clone();
                    let label = lokalbot_i18n::fill(
                        lokalbot_i18n::tr("Draft follow-up for %@…"),
                        &[&meeting.display_title()],
                    );
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        crate::pages::meetings::follow_up::FollowUpSheet::open(
                            data.clone(),
                            meeting.clone(),
                            window,
                            cx,
                        );
                    }));
                }
                Self::person_menu_items(
                    &page,
                    merges.clone(),
                    menu_person.clone(),
                    menu.separator(),
                    window,
                    cx,
                )
            });
        h_flex()
            .gap(px(4.))
            .items_center()
            .child(ask)
            .child(more)
            .into_any_element()
    }
}

fn hints_for(
    library: &lokalbot_core::Library,
    people: &[PersonProfile],
    suggest_done: bool,
) -> HashMap<String, CompletionHint> {
    if !suggest_done {
        return HashMap::new();
    }
    let mut threads: Vec<lokalbot_core::ActionThread> = Vec::new();
    for thread in people.iter().flat_map(|p| p.my_actions.iter()) {
        if thread.status() == lokalbot_core::ActionStatus::Open
            && !threads.iter().any(|t| t.id == thread.id)
        {
            threads.push(thread.clone());
        }
    }
    library.action_completion_hints(&threads, Utc::now())
}

fn follow_up_meetings(
    library: &lokalbot_core::Library,
    people: &[PersonProfile],
    meetings: &[Meeting],
) -> HashMap<String, Meeting> {
    let mut has_outcomes: HashMap<Uuid, bool> = HashMap::new();
    let mut result = HashMap::new();
    for person in people {
        for candidate in lokalbot_core::people::follow_up_candidates(person) {
            let Some(meeting) = meetings.iter().find(|m| m.id == candidate.id) else {
                continue;
            };
            let usable = *has_outcomes.entry(candidate.id).or_insert_with(|| {
                library
                    .outcomes(meeting)
                    .is_ok_and(|outcomes| outcomes.is_some_and(|o| !o.is_empty()))
            });
            if usable {
                result.insert(person.id.clone(), meeting.clone());
                break;
            }
        }
    }
    result
}

impl Page for PeoplePage {
    fn title(&self, _cx: &App) -> SharedString {
        match self.selected_person() {
            Some(person) => person.name.clone().into(),
            None => lokalbot_i18n::tr("People").into(),
        }
    }

    fn subtitle(&self, _cx: &App) -> Option<SharedString> {
        self.selected_person()
            .map(|person| model::subtitle(person, Utc::now()).into())
    }

    fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let person = self.selected_person()?.clone();
        Some(self.render_toolbar(&person, cx))
    }
}

impl Render for PeoplePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let detail = match self.selected_person().cloned() {
            Some(person) => self.render_detail(&person, cx),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(lb.text_secondary)
                .child(if self.awaits_person(cx) {
                    lokalbot_i18n::tr("Loading people…")
                } else {
                    lokalbot_i18n::tr("Select a person.")
                })
                .into_any_element(),
        };
        let list = self.render_list(cx);
        let page_cell = self.page_bounds.clone();
        let measure_page = canvas(
            move |bounds, window, _| {
                if page_cell.get() != Some(bounds) {
                    page_cell.set(Some(bounds));
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let detail_cell = self.detail_bounds.clone();
        let measure_detail = canvas(
            move |bounds, window, _| {
                if detail_cell.get() != Some(bounds) {
                    detail_cell.set(Some(bounds));
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .size_full()
            .relative()
            .bg(lb.window)
            .child(measure_page)
            .child(ui::split::leading(
                "LokalBot.people",
                metric::CONTENT_COLUMN_WIDTH,
                ui::split::LIST_RANGE,
                list,
                div()
                    .size_full()
                    .relative()
                    .bg(lb.page)
                    .child(measure_detail)
                    .child(detail),
                &self.data,
                cx,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestLibrary;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn opening_a_person_before_people_loaded_selects_them_once_loaded(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let id = test.library.people().unwrap()[0].id.clone();
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let page = test.open(cx, |window, cx| PeoplePage::new(profiles, window, cx));
        test.reload(cx);
        page.read_with(cx, |page, _| assert!(page.selected_person().is_none()));

        test.data
            .update(cx, |data, cx| data.open_person(id.clone(), cx));
        page.read_with(cx, |page, cx| {
            assert!(page.awaits_person(cx));
            assert_eq!(page.reveal.as_ref(), Some(&id));
        });
        cx.run_until_parked();
        page.read_with(cx, |page, cx| {
            assert!(!page.awaits_person(cx));
            assert_eq!(page.selected_person().map(|p| &p.id), Some(&id));
            assert_eq!(page.reveal, None);
        });

        test.show(Section::Today, cx);
        test.record_activity("elsewhere", cx);
        page.read_with(cx, |page, _| {
            assert_eq!(page.selected_person().map(|p| &p.id), Some(&id));
        });
    }

    #[gpui_kit::test(iterations = 5)]
    fn edits_in_a_row_during_a_load_and_a_deletion_all_last(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let mut saved = PeopleCuration::default();
        saved.names.insert("name:bo".into(), "Bo Chosen".into());
        test.library.save_people_curation(&saved).unwrap();
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| PeoplePage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::People, cx);
        let ana = page.read_with(cx, |page, _| page.snapshot.people[0].clone());
        let other = |id: &str| PersonProfile {
            id: id.into(),
            name: id.into(),
            member_ids: vec![id.into()],
            ..ana.clone()
        };
        test.data
            .update(cx, |data, cx| data.mark_library_changed(cx));
        profiles.read_with(cx, |profiles, _| assert!(profiles.is_refreshing()));

        page.update(cx, |page, cx| {
            page.rename(&ana.id, &ana.member_ids, "Ana Chosen", cx)
        });
        lokalbot_core::evidence::record_removal(test.library.paths().root());
        test.data
            .update(cx, |data, cx| data.mark_library_changed(cx));
        page.read_with(cx, |page, _| assert!(page.snapshot.people.is_empty()));
        page.update(cx, |page, cx| page.hide(&other("name:cy"), cx));
        page.update(cx, |page, cx| {
            page.merge(&other("name:di"), &other("name:ed"), cx)
        });
        page.update(cx, |page, cx| {
            page.merge(&other("name:fi"), &other("name:gus"), cx)
        });
        page.update(cx, |page, cx| {
            let merge = page.curation.merges[0].clone();
            page.separate(&merge, cx);
        });
        cx.run_until_parked();

        let kept = test.library.people_curation().unwrap();
        assert_eq!(kept.names["name:bo"], "Bo Chosen");
        assert_eq!(kept.names[&ana.id], "Ana Chosen");
        assert_eq!(kept.hidden.len(), 1);
        assert_eq!(kept.merges.len(), 1);
        page.update(cx, |page, cx| {
            assert_eq!(page.curation, kept);
            page.restore_hidden(cx);
        });
        cx.run_until_parked();
        let restored = test.library.people_curation().unwrap();
        assert!(restored.hidden.is_empty());
        assert_eq!(restored.names, kept.names);
        assert_eq!(restored.merges, kept.merges);
    }

    #[gpui_kit::test]
    fn an_edit_during_a_projects_save_keeps_choices_made_elsewhere(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| PeoplePage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::People, cx);
        let ana = page.read_with(cx, |page, _| page.snapshot.people[0].clone());
        test.library
            .update_people_curation(|curation| {
                curation.names.insert("name:bo".into(), "Bo Chosen".into());
                true
            })
            .unwrap();
        profiles.update(cx, |profiles, cx| {
            profiles.save(
                |library| {
                    library.update_project_curation(|curation| {
                        curation.hidden_names.push("echo".into());
                        true
                    })
                },
                |err| err,
                cx,
            )
        });
        page.update(cx, |page, cx| page.hide(&ana, cx));
        cx.run_until_parked();

        let kept = test.library.people_curation().unwrap();
        assert_eq!(kept.names["name:bo"], "Bo Chosen");
        assert_eq!(kept.hidden.len(), 1);
        assert_eq!(
            test.library.project_curation().unwrap().hidden_names,
            ["echo"]
        );
        page.read_with(cx, |page, _| assert_eq!(page.curation, kept));
    }
}
