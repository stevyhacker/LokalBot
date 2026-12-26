mod detail;
mod list;
mod model;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, WindowExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Render, ScrollHandle, SharedString, Styled as _, Subscription, Task, Window, canvas,
    div, px,
};
use lokalbot_core::action_completion::CompletionHint;
use lokalbot_core::{Library, ProjectCuration, ProjectProfile, TrackedProject, clean_other_names};
use uuid::Uuid;

use self::model::{ListContent, selection_id};
use crate::i18n::h_flex;
use crate::pages::Page;
use crate::pages::library_profiles::{LibraryProfiles, Snapshot};
use crate::state::{AppData, AskRequest, MeetingTab, Section};
use crate::theme::{LbThemeExt as _, metric, ty};
use crate::ui::{self, Ico};
use lokalbot_i18n::fill;

pub struct ProjectsPage {
    data: Entity<AppData>,
    profiles: Entity<LibraryProfiles>,
    snapshot: Arc<Snapshot>,
    curation: ProjectCuration,
    details: Option<Task<()>>,
    details_revision: Option<u64>,
    selected: Option<String>,
    newly_tracked: Option<(Uuid, String)>,
    reveal: Option<String>,
    search: Entity<InputState>,
    query: String,
    name_input: Entity<InputState>,
    other_names_input: Entity<InputState>,
    hints: HashMap<String, CompletionHint>,
    note_considered: Option<(String, u64)>,
    shows_all_others: bool,
    shows_all_meetings: bool,
    shows_all_recent_work: bool,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    page_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    detail_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn still_tracked(changed: bool) -> anyhow::Result<()> {
    anyhow::ensure!(changed, "the project is no longer tracked");
    Ok(())
}

fn remove_note(library: &Library, id: Uuid) {
    if let Err(err) = library.remove_project_summary(&selection_id(id)) {
        log::warn!("project note not removed: {err:#}");
    }
}

impl ProjectsPage {
    pub fn new(
        profiles: Entity<LibraryProfiles>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data = AppData::global(cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Search projects",
                window,
                cx,
            ))
        });
        let name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder("Name", window, cx))
        });
        let other_names_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Codenames or clients, separated by commas",
                window,
                cx,
            ))
        });
        let subscriptions = vec![
            cx.observe(&data, |this, data, cx| {
                this.sync(cx);
                if data.read(cx).project_focus.is_some() {
                    this.take_focus(cx);
                }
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
        Self {
            data,
            profiles,
            snapshot: Arc::default(),
            curation: ProjectCuration::default(),
            details: None,
            details_revision: None,
            selected: None,
            newly_tracked: None,
            reveal: None,
            search,
            query: String::new(),
            name_input,
            other_names_input,
            hints: HashMap::new(),
            note_considered: None,
            shows_all_others: false,
            shows_all_meetings: false,
            shows_all_recent_work: false,
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            page_bounds: Rc::new(Cell::new(None)),
            detail_bounds: Rc::new(Cell::new(None)),
            _subscriptions: subscriptions,
        }
    }

    fn is_showing(&self, cx: &App) -> bool {
        self.data.read(cx).section == Section::Projects
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.profiles.read(cx).snapshot().clone();
        if !Arc::ptr_eq(&snapshot, &self.snapshot) {
            self.snapshot = snapshot;
            if self.profiles.read(cx).is_loaded() {
                self.curation = self.snapshot.project_curation.clone();
            } else {
                self.details = None;
                self.details_revision = None;
                self.hints.clear();
            }
            cx.notify();
        }
        self.select_saved_project(cx);
        self.reveal_project(cx);
        if self.profiles.read(cx).is_loaded()
            && self.is_showing(cx)
            && self.details_revision != Some(self.snapshot.revision)
        {
            self.load_details(cx);
        }
    }

    fn select_saved_project(&mut self, cx: &App) {
        if self.profiles.read(cx).is_refreshing()
            || self.snapshot.revision != self.data.read(cx).revision
        {
            return;
        }
        let Some((id, name)) = self.newly_tracked.take() else {
            return;
        };
        let saved = &self.snapshot.project_curation;
        if self.selected == Some(selection_id(id)) && saved.tracked_by_id(id).is_none() {
            let existing = saved.tracked_named(&name).map(|p| selection_id(p.id));
            self.select(existing);
        }
    }

    fn load_details(&mut self, cx: &mut Context<Self>) {
        self.details_revision = Some(self.snapshot.revision);
        let data = self.data.read(cx);
        if !crate::ui::action_row::suggests_completion(&data.settings) {
            self.details = None;
            self.hints = HashMap::new();
            return;
        }
        let library = data.library.clone();
        let snapshot = self.snapshot.clone();
        self.details = Some(cx.spawn(async move |this, cx| {
            let hints = cx
                .background_spawn(async move { hints_for(&library, &snapshot.projects) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.hints = hints;
                cx.notify();
            });
        }));
    }

    fn refresh_curation(&mut self, cx: &App) {
        if !self.profiles.read(cx).is_saving() {
            match self.data.read(cx).library.project_curation() {
                Ok(curation) => self.curation = curation,
                Err(err) => log::warn!("reading projects choices: {err:#}"),
            }
        }
    }

    fn edit_curation(
        &mut self,
        change: impl Fn(&mut ProjectCuration) -> bool + Send + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_curation_then(change, |_, _| Ok(()), cx)
    }

    fn edit_curation_then(
        &mut self,
        change: impl Fn(&mut ProjectCuration) -> bool + Send + 'static,
        after: impl FnOnce(&Library, bool) -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        self.refresh_curation(cx);
        if !change(&mut self.curation) {
            return false;
        }
        self.profiles.update(cx, |profiles, cx| {
            profiles.save(
                move |library| {
                    let changed = library.update_project_curation(change)?;
                    after(library, changed)?;
                    Ok(changed)
                },
                |err| {
                    lokalbot_i18n::format("Could not save project changes: {err}", &[("err", err)])
                },
                cx,
            )
        });
        cx.notify();
        true
    }

    fn track(&mut self, name: &str, other_names: Vec<String>, cx: &mut Context<Self>) {
        let cleaned = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            return;
        }
        self.refresh_curation(cx);
        if let Some(existing) = self.curation.tracked_named(&cleaned) {
            self.select(Some(selection_id(existing.id)));
            cx.notify();
            return;
        }
        let key = lokalbot_core::people::normalized(&cleaned);
        let id = Uuid::new_v4();
        self.newly_tracked = Some((id, cleaned.clone()));
        let project = TrackedProject {
            id,
            other_names: clean_other_names(&other_names, &cleaned),
            name: cleaned,
            created_at: lokalbot_core::time::now_seconds(),
        };
        self.edit_curation(
            move |curation| {
                if curation.tracked_named(&project.name).is_some() {
                    return false;
                }
                curation.tracked.push(project.clone());
                curation.hidden_names.retain(|n| n != &key);
                true
            },
            cx,
        );
        self.select(Some(selection_id(id)));
    }

    fn rename(&mut self, id: Uuid, name: &str, other_names: Vec<String>, cx: &mut Context<Self>) {
        let cleaned = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            return;
        }
        let other_names = clean_other_names(&other_names, &cleaned);
        self.edit_curation_then(
            move |curation| {
                let Some(project) = curation.tracked.iter_mut().find(|p| p.id == id) else {
                    return false;
                };
                project.other_names = other_names.clone();
                project.name = cleaned.clone();
                true
            },
            |_, changed| still_tracked(changed),
            cx,
        );
    }

    fn stop_tracking(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.edit_curation_then(
            move |curation| curation.stop_tracking(id),
            move |library, changed| {
                if changed {
                    remove_note(library, id);
                }
                Ok(())
            },
            cx,
        );
        self.select(None);
        cx.notify();
    }

    fn remove_rule(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.edit_curation(move |curation| curation.remove_rule(id), cx);
    }

    fn merge(&mut self, source: Uuid, target: Uuid, cx: &mut Context<Self>) {
        if self.edit_curation_then(
            move |curation| curation.merge(source, target),
            move |library, changed| {
                still_tracked(changed)?;
                remove_note(library, source);
                Ok(())
            },
            cx,
        ) {
            self.select(Some(selection_id(target)));
        }
    }

    fn add_name(&mut self, name: &str, target: Uuid, cx: &mut Context<Self>) {
        let name = name.to_string();
        if self.edit_curation_then(
            move |curation| curation.add_name(&name, target),
            |_, changed| still_tracked(changed),
            cx,
        ) {
            self.select(Some(selection_id(target)));
        }
    }

    fn hide_suggestion(&mut self, project: &ProjectProfile, cx: &mut Context<Self>) {
        let key = lokalbot_core::people::normalized(&project.name);
        if key.is_empty() || self.curation.hidden_names.contains(&key) {
            return;
        }
        let shown = self.selected_project().map(|(p, _)| p.id);
        if shown.as_deref() == Some(project.id.as_str()) {
            let next = self
                .list_content(None)
                .selection_after_removing(&project.id);
            self.select(next);
        }
        self.edit_curation(
            move |curation| {
                let is_new = !curation.hidden_names.contains(&key);
                if is_new {
                    curation.hidden_names.push(key.clone());
                }
                is_new
            },
            cx,
        );
    }

    fn restore_hidden(&mut self, cx: &mut Context<Self>) {
        if self.curation.hidden_names.is_empty() {
            return;
        }
        self.edit_curation(
            |curation| {
                curation.hidden_names.clear();
                true
            },
            cx,
        );
    }

    fn select(&mut self, id: Option<String>) {
        if self.selected != id {
            self.shows_all_others = false;
            self.shows_all_meetings = false;
            self.shows_all_recent_work = false;
            self.detail_scroll
                .set_offset(gpui_kit::point(px(0.), px(0.)));
        }
        self.selected = id;
        self.reveal = None;
    }

    fn take_focus(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.data.update(cx, |data, _| data.project_focus.take()) {
            self.select(Some(id.clone()));
            self.reveal = Some(id);
            self.reveal_project(cx);
            cx.notify();
        }
    }

    fn reveal_project(&mut self, cx: &App) {
        let Some(id) = &self.reveal else {
            return;
        };
        let index = self.list_content(None).child_index(id);
        if let Some(index) = index {
            self.list_scroll.scroll_to_item(index);
        }
        if index.is_some() || !self.profiles.read(cx).is_refreshing() {
            self.reveal = None;
        }
    }

    fn settling(&self) -> Option<ProjectProfile> {
        model::settling_profile(
            self.selected.as_deref(),
            &self.curation,
            &self.snapshot.projects,
        )
    }

    fn list_content(&self, settling: Option<&ProjectProfile>) -> ListContent {
        let shown = model::list_projects(&self.snapshot.projects, settling);
        ListContent::build(&shown, &self.curation.hidden_names, &self.query, Utc::now())
    }

    fn selected_project(&self) -> Option<(ProjectProfile, bool)> {
        match &self.selected {
            Some(id) => {
                if let Some(settling) = self.settling().filter(|s| &s.id == id) {
                    return Some((settling, true));
                }
                self.snapshot
                    .projects
                    .iter()
                    .find(|p| &p.id == id)
                    .map(|p| (p.clone(), false))
            }
            None => {
                let content = self.list_content(None);
                let first = content.project_ids().next()?;
                self.snapshot
                    .projects
                    .iter()
                    .find(|p| p.id == first)
                    .map(|p| (p.clone(), false))
            }
        }
    }

    fn consider_note(&mut self, cx: &App) {
        let Some(id) = self
            .selected_project()
            .filter(|(project, settling)| project.is_tracked() && !settling)
            .map(|(project, _)| project.id)
        else {
            return;
        };
        let current = (id.clone(), self.snapshot.revision);
        if self.note_considered.as_ref() != Some(&current) {
            self.note_considered = Some(current);
            crate::bridge::send(lokalbot_engine::Command::ProjectOpened(id), cx);
        }
    }

    fn awaits_project(&self, cx: &App) -> bool {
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

    fn open_timeline_day(&self, day: chrono::NaiveDate, cx: &mut App) {
        self.data
            .update(cx, |data, cx| data.open_timeline(day, None, cx));
    }

    fn compact_toolbar(&self) -> bool {
        self.page_bounds
            .get()
            .is_some_and(|b| b.size.width < px(model::COMPACT_TOOLBAR_WIDTH))
    }

    fn open_name_sheet(
        &mut self,
        editing: Option<(Uuid, String, Vec<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, others) = editing
            .as_ref()
            .map(|(_, n, o)| (n.clone(), o.join(", ")))
            .unwrap_or_default();
        self.name_input
            .update(cx, |input, cx| input.set_value(name.clone(), window, cx));
        self.other_names_input
            .update(cx, |input, cx| input.set_value(others, window, cx));
        let page = cx.entity();
        let (name_input, others_input) = (self.name_input.clone(), self.other_names_input.clone());
        let (title, action): (SharedString, SharedString) = match &editing {
            Some(_) => (
                fill(lokalbot_i18n::tr("Names for %@"), &[&name]).into(),
                lokalbot_i18n::tr("Save").into(),
            ),
            None => (
                lokalbot_i18n::tr("Track a project").into(),
                lokalbot_i18n::tr("Track").into(),
            ),
        };
        let focus = if editing.is_some() {
            others_input.clone()
        } else {
            name_input.clone()
        };
        let target = editing.map(|(id, _, _)| id);
        window.open_dialog(cx, move |dialog, _, cx| {
            let lb = cx.lb().clone();
            let page = page.clone();
            let (name_input, others_input) = (name_input.clone(), others_input.clone());
            let field = |label: &'static str, input: &Entity<InputState>| {
                v_flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text)
                            .child(label),
                    )
                    .child(Input::new(input))
            };
            let empty = name_input.read(cx).value().trim().is_empty();
            let (save_name, save_others) = (name_input.clone(), others_input.clone());
            dialog.title(title.clone()).w(px(440.)).child(
                v_flex()
                    .gap(px(12.))
                    .child(field(lokalbot_i18n::tr("Name"), &name_input))
                    .child(field(lokalbot_i18n::tr("Other names"), &others_input))
                    .child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(ui::text::paragraph(lokalbot_i18n::tr(
                                "Meetings, actions, and window titles that use any of these names are linked to the project.",
                            ))),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(div().flex_1().min_w_0())
                            .child(
                                Button::new("project-sheet-cancel")
                                    .outline()
                                    .label(lokalbot_i18n::tr("Cancel"))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("project-sheet-save")
                                    .primary()
                                    .label(action.clone())
                                    .disabled(empty)
                                    .on_click(move |_, window, cx| {
                                        let name = save_name.read(cx).value().to_string();
                                        if name.trim().is_empty() {
                                            return;
                                        }
                                        let others: Vec<String> = save_others
                                            .read(cx)
                                            .value()
                                            .split(',')
                                            .map(|s| s.trim().to_string())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        page.update(cx, |page, cx| match target {
                                            Some(id) => page.rename(id, &name, others, cx),
                                            None => page.track(&name, others, cx),
                                        });
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
        });
        focus.update(cx, |input, cx| input.focus(window, cx));
    }

    fn edit_names(
        &mut self,
        project: &ProjectProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = project.tracked_id() {
            let editing = Some((id, project.name.clone(), project.other_names.clone()));
            self.open_name_sheet(editing, window, cx);
        }
    }

    fn render_toolbar(&self, project: &ProjectProfile, cx: &mut Context<Self>) -> AnyElement {
        let mut items = h_flex().gap(px(4.)).items_center();
        if !model::is_empty(project) {
            let label: SharedString =
                fill(lokalbot_i18n::tr("Ask about %@"), &[&project.name]).into();
            let ask_data = self.data.clone();
            let question = lokalbot_i18n::format(
                "What is the latest on {0}?",
                &[("0", project.name.to_string())],
            );
            let meeting_ids: Vec<Uuid> = if project.has_timeline_work() {
                Vec::new()
            } else {
                project.meetings.iter().map(|m| m.id).collect()
            };
            let ask = Button::new("project-ask")
                .icon(Icon::new(Ico::Search))
                .tooltip(label.clone())
                .on_click(move |_, _, cx| {
                    let request = AskRequest {
                        question: question.clone(),
                        meeting_ids: meeting_ids.clone(),
                        submit: false,
                        day: None,
                    };
                    ask_data.update(cx, |data, cx| data.ask(request, cx));
                });
            items = items.child(if self.compact_toolbar() {
                ask.ghost()
            } else {
                ask.secondary().label(label)
            });
        }
        if project.is_tracked() {
            let page = cx.entity();
            let menu_project = project.clone();
            let tracked = self.curation.tracked.clone();
            items = items.child(
                Button::new("project-more")
                    .ghost()
                    .icon(Icon::new(Ico::Ellipsis))
                    .tooltip(lokalbot_i18n::tr("More"))
                    .dropdown_menu(move |menu, window, cx| {
                        project_menu(menu, &page, &menu_project, &tracked, window, cx)
                    }),
            );
        }
        items.into_any_element()
    }
}

fn hints_for(
    library: &lokalbot_core::Library,
    projects: &[ProjectProfile],
) -> HashMap<String, CompletionHint> {
    let mut threads: Vec<lokalbot_core::ActionThread> = Vec::new();
    for thread in projects.iter().flat_map(|p| p.my_actions.iter()) {
        if thread.status() == lokalbot_core::ActionStatus::Open
            && !threads.iter().any(|t| t.id == thread.id)
        {
            threads.push(thread.clone());
        }
    }
    library.action_completion_hints(&threads, Utc::now())
}

fn add_name_items(
    menu: PopupMenu,
    page: &Entity<ProjectsPage>,
    name: &str,
    tracked: &[TrackedProject],
) -> PopupMenu {
    let mut menu = menu;
    for target in tracked {
        let page = page.clone();
        let name = name.to_string();
        let id = target.id;
        menu = menu.item(
            PopupMenuItem::new(target.name.clone())
                .on_click(move |_, _, cx| page.update(cx, |page, cx| page.add_name(&name, id, cx))),
        );
    }
    menu
}

fn project_menu(
    menu: PopupMenu,
    page: &Entity<ProjectsPage>,
    project: &ProjectProfile,
    tracked: &[TrackedProject],
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let page = page.clone();
    if let Some(id) = project.tracked_id() {
        let names_page = page.clone();
        let stop_page = page.clone();
        let names_project = project.clone();
        let others_tracked: Vec<TrackedProject> =
            tracked.iter().filter(|t| t.id != id).cloned().collect();
        let mut menu = menu.item(
            PopupMenuItem::new(lokalbot_i18n::tr("Edit names…")).on_click(move |_, window, cx| {
                let project = names_project.clone();
                names_page.update(cx, |page, cx| page.edit_names(&project, window, cx))
            }),
        );
        if !others_tracked.is_empty() {
            let merge_page = page.clone();
            menu = menu.submenu(
                lokalbot_i18n::tr("Merge into"),
                window,
                cx,
                move |submenu, _, _| {
                    let mut submenu = submenu;
                    for target in &others_tracked {
                        let page = merge_page.clone();
                        let target_id = target.id;
                        submenu = submenu.item(PopupMenuItem::new(target.name.clone()).on_click(
                            move |_, _, cx| {
                                page.update(cx, |page, cx| page.merge(id, target_id, cx))
                            },
                        ));
                    }
                    submenu
                },
            );
        }
        menu.separator().item(
            PopupMenuItem::new(lokalbot_i18n::tr("Stop tracking")).on_click(move |_, _, cx| {
                stop_page.update(cx, |page, cx| page.stop_tracking(id, cx))
            }),
        )
    } else {
        let track_page = page.clone();
        let hide_page = page.clone();
        let track_name = project.name.clone();
        let hide_project = project.clone();
        let mut menu = menu.item(PopupMenuItem::new(lokalbot_i18n::tr("Track")).on_click(
            move |_, _, cx| {
                let name = track_name.clone();
                track_page.update(cx, |page, cx| page.track(&name, Vec::new(), cx))
            },
        ));
        if !tracked.is_empty() {
            let add_page = page.clone();
            let add_name = project.name.clone();
            let tracked: Vec<TrackedProject> = tracked.to_vec();
            menu = menu.submenu(
                lokalbot_i18n::tr("Add to a project"),
                window,
                cx,
                move |submenu, _, _| add_name_items(submenu, &add_page, &add_name, &tracked),
            );
        }
        menu.separator().item(
            PopupMenuItem::new(lokalbot_i18n::tr("Not a project")).on_click(move |_, _, cx| {
                let project = hide_project.clone();
                hide_page.update(cx, |page, cx| page.hide_suggestion(&project, cx))
            }),
        )
    }
}

impl Page for ProjectsPage {
    fn title(&self, _cx: &App) -> SharedString {
        match self.selected_project() {
            Some((project, _)) => project.name.into(),
            None => lokalbot_i18n::tr("Projects").into(),
        }
    }

    fn subtitle(&self, _cx: &App) -> Option<SharedString> {
        let (project, _) = self.selected_project()?;
        let tracked_since = project
            .tracked_id()
            .and_then(|id| self.curation.tracked.iter().find(|t| t.id == id))
            .map(|t| t.created_at);
        Some(model::subtitle(&project, tracked_since, Utc::now()).into())
    }

    fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (project, _) = self.selected_project()?;
        Some(self.render_toolbar(&project, cx))
    }
}

impl Render for ProjectsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        if !self.profiles.read(cx).is_refreshing() {
            self.consider_note(cx);
        }
        let detail = match self.selected_project() {
            Some((project, settling)) => self.render_detail(&project, settling, cx),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(ty::BODY)
                .text_color(lb.text_secondary)
                .child(
                    if self.awaits_project(cx)
                        || self
                            .selected
                            .as_deref()
                            .is_some_and(|id| id.starts_with("tracked:"))
                    {
                        lokalbot_i18n::tr("Loading projects…")
                    } else {
                        lokalbot_i18n::tr("Select a project.")
                    },
                )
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
                "LokalBot.projects",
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
    fn tracking_while_projects_load_keeps_choices_made_elsewhere(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| ProjectsPage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::Projects, cx);
        test.show(Section::Today, cx);
        test.library
            .update_project_curation(|curation| {
                curation.tracked.push(TrackedProject {
                    id: Uuid::from_u128(1),
                    name: "Atlas".into(),
                    other_names: Vec::new(),
                    created_at: lokalbot_core::time::now_seconds(),
                });
                true
            })
            .unwrap();
        test.data
            .update(cx, |data, cx| data.mark_library_changed(cx));
        cx.run_until_parked();

        profiles.update(cx, |profiles, cx| {
            profiles.save(
                |library| {
                    library.update_people_curation(|curation| {
                        curation.names.insert("name:bo".into(), "Bo Chosen".into());
                        true
                    })
                },
                |err| err,
                cx,
            )
        });
        test.data
            .update(cx, |data, cx| data.navigate(Section::Projects, cx));
        page.update(cx, |page, cx| page.track("Borealis", Vec::new(), cx));
        cx.run_until_parked();
        let names: Vec<String> = test
            .library
            .project_curation()
            .unwrap()
            .tracked
            .into_iter()
            .map(|project| project.name)
            .collect();
        assert_eq!(names, ["Atlas", "Borealis"]);
        assert_eq!(test.library.people_curation().unwrap().names.len(), 1);
        page.read_with(cx, |page, _| {
            assert_eq!(page.snapshot.projects.len(), 2);
            assert!(
                page.selected_project()
                    .is_some_and(|(p, _)| p.name == "Borealis")
            );
        });
    }

    #[gpui_kit::test(iterations = 5)]
    fn edits_in_a_row_during_a_load_and_a_deletion_all_last(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let ids: Vec<Uuid> = (1..=4).map(Uuid::from_u128).collect();
        test.library
            .update_project_curation(|curation| {
                for (id, name) in ids.iter().zip(["Atlas", "Borealis", "Cobalt", "Delta"]) {
                    curation.tracked.push(TrackedProject {
                        id: *id,
                        name: name.into(),
                        other_names: Vec::new(),
                        created_at: lokalbot_core::time::now_seconds(),
                    });
                }
                for value in ["one", "two"] {
                    curation.add_rule(
                        lokalbot_core::MatchRuleKind::WindowTitle,
                        value,
                        None,
                        ids[0],
                    );
                }
                true
            })
            .unwrap();
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| ProjectsPage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::Projects, cx);
        let mut suggestion = page.read_with(cx, |page, _| page.snapshot.projects[0].clone());
        suggestion.name = "Echo".into();
        test.data
            .update(cx, |data, cx| data.mark_library_changed(cx));
        profiles.read_with(cx, |profiles, _| assert!(profiles.is_refreshing()));

        page.update(cx, |page, cx| {
            page.rename(ids[0], "Atlas Chosen", Vec::new(), cx)
        });
        lokalbot_core::evidence::record_removal(test.library.paths().root());
        test.data
            .update(cx, |data, cx| data.mark_library_changed(cx));
        page.read_with(cx, |page, _| assert!(page.snapshot.projects.is_empty()));
        page.update(cx, |page, cx| page.merge(ids[1], ids[0], cx));
        page.update(cx, |page, cx| page.stop_tracking(ids[2], cx));
        page.update(cx, |page, cx| page.add_name("Delta Two", ids[3], cx));
        page.update(cx, |page, cx| page.hide_suggestion(&suggestion, cx));
        page.update(cx, |page, cx| {
            let rule = page.curation.rules[0].id;
            page.remove_rule(rule, cx);
        });
        page.update(cx, |page, cx| page.track("Foxglove", Vec::new(), cx));
        cx.run_until_parked();

        let kept = test.library.project_curation().unwrap();
        let names: Vec<&str> = kept.tracked.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Atlas Chosen", "Delta", "Foxglove"]);
        assert!(
            kept.tracked[0]
                .other_names
                .contains(&"Borealis".to_string())
        );
        assert_eq!(kept.tracked[1].other_names, ["Delta Two"]);
        assert!(kept.hidden_names.contains(&"echo".to_string()));
        assert_eq!(kept.rules.len(), 1);
        page.update(cx, |page, cx| {
            assert_eq!(page.curation, kept);
            page.restore_hidden(cx);
        });
        cx.run_until_parked();
        let restored = test.library.project_curation().unwrap();
        assert!(restored.hidden_names.is_empty());
        assert_eq!(restored.tracked, kept.tracked);
        assert_eq!(restored.rules, kept.rules);
    }

    #[gpui_kit::test]
    fn an_edit_after_a_failed_build_keeps_saved_choices(cx: &mut TestAppContext) {
        let test = TestLibrary::with_a_meeting(cx);
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| ProjectsPage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::Projects, cx);
        page.update(cx, |page, cx| page.track("Atlas", Vec::new(), cx));
        cx.run_until_parked();

        profiles.update(cx, |profiles, cx| profiles.fail_after_a_deletion(cx));
        cx.run_until_parked();
        page.read_with(cx, |page, _| assert!(page.snapshot.projects.is_empty()));
        page.update(cx, |page, cx| page.track("Borealis", Vec::new(), cx));
        cx.run_until_parked();
        let kept = test.library.project_curation().unwrap();
        assert_eq!(kept.tracked.len(), 2);
    }

    fn save_note(library: &Library, id: Uuid) {
        let note = serde_json::json!({
            "projectID": selection_id(id),
            "overview": "Generated note",
            "generatedAt": "2026-10-02T09:00:00Z",
        });
        library
            .save_project_summary(serde_json::from_value(note).unwrap())
            .unwrap();
    }

    fn has_note(library: &Library, id: Uuid) -> bool {
        library
            .project_summaries()
            .unwrap()
            .iter()
            .any(|note| note.project_id == selection_id(id))
    }

    fn save_tracked(library: &Library, id: Uuid, name: &str) {
        let project = TrackedProject {
            id,
            name: name.into(),
            other_names: Vec::new(),
            created_at: lokalbot_core::time::now_seconds(),
        };
        library
            .update_project_curation(|curation| {
                curation.tracked.push(project);
                true
            })
            .unwrap();
    }

    fn page_with_noted_projects(
        cx: &mut TestAppContext,
    ) -> (TestLibrary, Entity<LibraryProfiles>, Entity<ProjectsPage>) {
        let test = TestLibrary::with_a_meeting(cx);
        for (id, name) in [(1, "Delta"), (2, "Echo")] {
            save_tracked(&test.library, Uuid::from_u128(id), name);
            save_note(&test.library, Uuid::from_u128(id));
        }
        let profiles = cx.update(|cx| cx.new(LibraryProfiles::new));
        let shown = profiles.clone();
        let page = test.open(cx, |window, cx| ProjectsPage::new(shown, window, cx));
        test.reload(cx);
        test.show(Section::Projects, cx);
        (test, profiles, page)
    }

    #[gpui_kit::test]
    fn a_refused_merge_keeps_the_note_and_says_so(cx: &mut TestAppContext) {
        for saved_before_the_edits in [true, false] {
            let (test, profiles, page) = page_with_noted_projects(cx);
            let source = Uuid::from_u128(1);
            let saved = Uuid::from_u128(3);
            profiles.update(cx, |profiles, cx| {
                profiles.save(|_| Ok(true), |err| err, cx)
            });
            if saved_before_the_edits {
                save_tracked(&test.library, saved, "Atlas");
            }
            page.update(cx, |page, cx| {
                page.track("Atlas", Vec::new(), cx);
                let unsaved = page.curation.tracked_named("Atlas").unwrap().id;
                assert_ne!(unsaved, saved);
                page.merge(source, unsaved, cx);
            });
            if !saved_before_the_edits {
                save_tracked(&test.library, saved, "Atlas");
            }
            cx.run_until_parked();

            let kept = test.library.project_curation().unwrap();
            assert_eq!(kept.tracked.len(), 3);
            assert!(kept.tracked_by_id(source).is_some());
            assert!(has_note(&test.library, source));
            test.data.read_with(cx, |data, _| {
                let message = &data.toast.as_ref().unwrap().message;
                assert!(message.contains("no longer tracked"), "{message}");
            });
            page.read_with(cx, |page, _| {
                assert_eq!(page.selected, Some(selection_id(saved)));
                assert!(page.selected_project().is_some());
            });
        }
    }

    #[gpui_kit::test]
    fn tracking_a_project_saved_meanwhile_selects_that_one(cx: &mut TestAppContext) {
        let (test, profiles, page) = page_with_noted_projects(cx);
        let saved = Uuid::from_u128(3);
        save_tracked(&test.library, saved, "Atlas");
        profiles.update(cx, |profiles, cx| {
            profiles.save(|_| Ok(true), |err| err, cx)
        });
        page.update(cx, |page, cx| page.track("Atlas", Vec::new(), cx));
        cx.run_until_parked();

        assert_eq!(test.library.project_curation().unwrap().tracked.len(), 3);
        page.read_with(cx, |page, _| {
            assert_eq!(page.selected, Some(selection_id(saved)));
            assert!(page.selected_project().is_some());
        });
    }

    #[gpui_kit::test]
    fn a_note_goes_only_once_its_edit_is_saved(cx: &mut TestAppContext) {
        let (test, _, page) = page_with_noted_projects(cx);
        let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let file = test.library.paths().projects_dir().join("tracked.json");
        let readable = std::fs::read(&file).unwrap();
        std::fs::write(&file, "{").unwrap();
        page.update(cx, |page, cx| page.stop_tracking(second, cx));
        cx.run_until_parked();
        assert!(has_note(&test.library, second));
        std::fs::write(&file, &readable).unwrap();
        test.reload(cx);
        std::fs::write(&file, "{").unwrap();
        page.update(cx, |page, cx| page.merge(first, second, cx));
        cx.run_until_parked();
        assert!(has_note(&test.library, first));
        assert!(has_note(&test.library, second));

        std::fs::write(&file, readable).unwrap();
        test.reload(cx);
        page.update(cx, |page, cx| page.merge(first, second, cx));
        cx.run_until_parked();
        assert!(!has_note(&test.library, first));
        assert!(has_note(&test.library, second));
        page.update(cx, |page, cx| page.stop_tracking(second, cx));
        cx.run_until_parked();
        assert!(!has_note(&test.library, second));
    }
}
