mod approval;
mod composer;
mod conversation;
mod dialogs;
pub mod model;
mod results;
mod setup;
mod sidebar;
mod words;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::i18n::h_flex;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{Disableable as _, Icon, Selectable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, ScrollHandle, SharedString, Styled as _,
    Subscription, Window, actions, div, px,
};
use uuid::Uuid;

use lokalbot_agent::presentation::{self, ChangedFile, TaskStatus, Tone};
use lokalbot_agent::tasks::ResultPreview;
use lokalbot_agent::{InstallPhase, SessionState, Tab};

use self::model::AgentModel;
use crate::pages::Page;
use crate::state::{AppData, Section};
use crate::theme::LbThemeExt as _;
use crate::ui::{Ico, controls};

actions!(
    agent,
    [
        NewTask,
        SearchTasks,
        FindInTask,
        PreviousTask,
        NextTask,
        ToggleResults,
        FocusComposer,
        IncreaseTextSize,
        DecreaseTextSize,
        ResetTextSize
    ]
);

const KEY_CONTEXT: &str = "Agent";
const DEFAULT_TEXT_SIZE: f32 = 15.;

struct AgentKeysBound;

impl gpui_kit::Global for AgentKeysBound {}

fn bind_keys(cx: &mut App) {
    if cx.try_global::<AgentKeysBound>().is_some() {
        return;
    }
    cx.set_global(AgentKeysBound);
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewTask, context),
        KeyBinding::new("ctrl-shift-f", SearchTasks, context),
        KeyBinding::new("ctrl-f", FindInTask, context),
        KeyBinding::new("ctrl-alt-left", PreviousTask, context),
        KeyBinding::new("ctrl-alt-right", NextTask, context),
        KeyBinding::new("ctrl-alt-b", ToggleResults, context),
        KeyBinding::new("ctrl-l", FocusComposer, context),
        KeyBinding::new("ctrl-=", IncreaseTextSize, context),
        KeyBinding::new("ctrl-+", IncreaseTextSize, context),
        KeyBinding::new("ctrl--", DecreaseTextSize, context),
        KeyBinding::new("ctrl-0", ResetTextSize, context),
    ]);
}

fn context_trigger(draft: &str) -> Option<&str> {
    if draft == "@" || draft.ends_with(" @") || draft.ends_with("\n@") {
        draft.strip_suffix('@')
    } else {
        None
    }
}

pub struct AgentPage {
    reasoning_asked: Option<String>,
    data: Entity<AppData>,
    model: Option<Entity<AgentModel>>,
    composer: Entity<TextareaState>,
    composer_task: Option<Uuid>,
    synced_draft: String,
    composer_placeholder: &'static str,
    task_search: Entity<InputState>,
    task_query: String,
    find_input: Entity<InputState>,
    find_query: String,
    find_visible: bool,
    match_index: usize,
    show_archived: bool,
    results_visible: bool,
    preview: Option<ResultPreview>,
    preview_error: Option<String>,
    transcript_scroll: ScrollHandle,
    follow_output: bool,
    last_item_count: usize,
    expanded_steps: HashSet<String>,
    approval_previews: HashSet<String>,
    text_size: f32,
    copied: Option<String>,
    answers: HashMap<String, (u64, Rc<crate::ui::answer_text::Answer>)>,
    last_section: Section,
    _subscriptions: Vec<Subscription>,
}

impl AgentPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_keys(cx);
        let data = AppData::global(cx);
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder(crate::i18n::placeholder("Ask the agent…", window, cx))
        });
        let task_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Search tasks",
                window,
                cx,
            ))
        });
        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                "Find in this task",
                window,
                cx,
            ))
        });
        let subscriptions = vec![
            cx.observe_in(&data, window, |this, data, window, cx| {
                let section = data.read(cx).section;
                if section == Section::Agent {
                    this.ensure_model(window, cx);
                    this.take_request(window, cx);
                    if this.last_section != Section::Agent {
                        this.focus_composer(window, cx);
                    }
                }
                this.last_section = section;
            }),
            cx.subscribe_in(
                &composer,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let value = input.read(cx).value().to_string();
                        if let Some(kept) = context_trigger(&value) {
                            let kept = kept.to_string();
                            input.update(cx, |input, cx| input.set_value(kept, window, cx));
                            this.open_context_picker(window, cx);
                            return;
                        }
                        if value != this.synced_draft {
                            this.synced_draft = value.clone();
                            this.with_session(cx, |session| session.draft = value);
                        }
                    }
                    InputEvent::PressEnter { secondary, shift } if !shift => {
                        this.submit(*secondary, window, cx)
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &task_search,
                window,
                |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.task_query = input.read(cx).value().to_string();
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &find_input,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        this.find_query = input.read(cx).value().to_string();
                        this.match_index = 0;
                        this.follow_output = false;
                        this.scroll_to_match(cx);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.next_match(1, cx),
                    _ => {}
                },
            ),
        ];
        let last_section = data.read(cx).section;
        let mut page = Self {
            reasoning_asked: None,
            data,
            model: None,
            composer,
            composer_task: None,
            synced_draft: String::new(),
            composer_placeholder: lokalbot_i18n::tr("Ask the agent…"),
            task_search,
            task_query: String::new(),
            find_input,
            find_query: String::new(),
            find_visible: false,
            match_index: 0,
            show_archived: false,
            results_visible: false,
            preview: None,
            preview_error: None,
            transcript_scroll: ScrollHandle::new(),
            follow_output: true,
            last_item_count: 0,
            expanded_steps: HashSet::new(),
            approval_previews: HashSet::new(),
            text_size: DEFAULT_TEXT_SIZE,
            copied: None,
            answers: HashMap::new(),
            last_section,
            _subscriptions: subscriptions,
        };
        if last_section == Section::Agent {
            page.ensure_model(window, cx);
            page.take_request(window, cx);
            page.focus_composer(window, cx);
        }
        page
    }

    fn ensure_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.is_some() {
            return;
        }
        let model = model::ensure_global(&self.data, cx);
        let subscription = cx.observe_in(&model, window, |this, _, window, cx| {
            this.take_request(window, cx);
            this.sync_composer(window, cx);
            this.follow_transcript(cx);
            this.show_task_error(cx);
            cx.notify();
        });
        self._subscriptions.push(subscription);
        self.model = Some(model);
        self.sync_composer(window, cx);
        self.follow_transcript(cx);
        self.show_task_error(cx);
    }

    fn take_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting_for_setup = self.selected_id(cx).is_none();
        let Some(request) = self.data.update(cx, |data, _| match data.agent_request {
            Some(crate::state::AgentRequest::Prompt(_)) if waiting_for_setup => None,
            _ => data.agent_request.take(),
        }) else {
            return;
        };
        match request {
            crate::state::AgentRequest::Prompt(prompt) => {
                self.with_session(cx, |session| session.draft = prompt);
                self.sync_composer(window, cx);
                self.focus_composer(window, cx);
            }
            crate::state::AgentRequest::NewTask => self.new_task(window, cx),
            crate::state::AgentRequest::SearchTasks => {
                self.task_search
                    .update(cx, |state, cx| state.focus(window, cx));
            }
            crate::state::AgentRequest::FindInTask => self.open_find(window, cx),
            crate::state::AgentRequest::ToggleResults => {
                self.results_visible = !self.results_visible;
                cx.notify();
            }
            crate::state::AgentRequest::SelectTask(id) => self.select_task(id, window, cx),
        }
    }

    fn model<'a>(&self, cx: &'a App) -> Option<&'a AgentModel> {
        self.model.as_ref().map(|m| m.read(cx))
    }

    fn selected_id(&self, cx: &App) -> Option<Uuid> {
        self.model(cx)?.tasks.as_ref().map(|t| t.selected_id)
    }

    fn with_session(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut lokalbot_agent::AgentSession),
    ) {
        self.with_tasks(cx, |tasks| {
            let id = tasks.selected_id;
            if let Some(session) = tasks.session_mut(id) {
                change(session);
            }
        });
    }

    fn with_tasks(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut lokalbot_agent::TaskList),
    ) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                model.update_tasks(cx, change);
            });
        }
    }

    fn sync_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, draft)) = self.model(cx).and_then(|m| {
            let tab = m.tasks.as_ref()?.selected()?;
            Some((tab.id, tab.session.draft.clone()))
        }) else {
            return;
        };
        if self.composer_task != Some(id) || draft != self.synced_draft {
            self.composer_task = Some(id);
            self.synced_draft = draft.clone();
            self.composer
                .update(cx, |state, cx| state.set_value(draft, window, cx));
        }
    }

    fn follow_transcript(&mut self, cx: &mut Context<Self>) {
        let count = self
            .model(cx)
            .and_then(|m| {
                m.tasks
                    .as_ref()?
                    .selected()
                    .map(|t| t.session.items().len())
            })
            .unwrap_or(0);
        if self.follow_output && !self.find_visible && count != self.last_item_count {
            self.transcript_scroll.scroll_to_bottom();
        }
        self.last_item_count = count;
    }

    fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |state, cx| state.focus(window, cx));
    }

    fn submit(&mut self, steer: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.follow_output = true;
        self.with_tasks(cx, |tasks| {
            let id = tasks.selected_id;
            let running = tasks
                .tab(id)
                .is_some_and(|t| t.session.state == lokalbot_agent::SessionState::Running);
            tasks.submit(id, steer && running);
        });
        self.transcript_scroll.scroll_to_bottom();
    }

    fn select_task(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.preview_error = None;
        self.find_query.clear();
        self.find_visible = false;
        self.expanded_steps.clear();
        self.follow_output = true;
        self.with_tasks(cx, |tasks| tasks.select(id));
        self.sync_composer(window, cx);
        self.transcript_scroll.scroll_to_bottom();
        self.focus_composer(window, cx);
    }

    fn new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created = None;
        self.with_tasks(cx, |tasks| created = Some(tasks.add_session()));
        if let Some(id) = created {
            self.select_task(id, window, cx);
        }
    }

    fn show_preview(&mut self, preview: ResultPreview, cx: &mut Context<Self>) {
        self.preview = Some(preview);
        self.preview_error = None;
        self.results_visible = true;
        cx.notify();
    }

    fn copy(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = Some(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied.as_deref() == Some(key.as_str()) {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_text_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.text_size = size.clamp(12., 24.);
        cx.notify();
    }
}

impl Page for AgentPage {
    fn title(&self, _cx: &App) -> SharedString {
        lokalbot_i18n::tr("Agent").into()
    }

    fn title_control(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let model = self.model(cx)?;
        if model.phase != InstallPhase::Installed {
            return None;
        }
        let tab = model.tasks.as_ref()?.selected()?;
        let title = task_title(tab);
        let status = task_status(tab);
        let lb = cx.lb().clone();
        let word = (status != TaskStatus::NotStarted)
            .then(|| words::status_title(status))
            .flatten();
        Some(
            h_flex()
                .h_full()
                .max_w(px(460.))
                .gap(px(10.))
                .items_center()
                .pl(px(4.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::theme::ty::COLUMN_TITLE)
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(lb.text)
                        .child(title),
                )
                .when_some(word, |this, word| this.child(status_pill(status, word, cx)))
                .into_any_element(),
        )
    }

    fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.model(cx)?;
        if model.phase != InstallPhase::Installed {
            return None;
        }
        let has_items = model
            .tasks
            .as_ref()
            .and_then(|t| t.selected())
            .is_some_and(|t| !t.session.items().is_empty());
        Some(
            h_flex()
                .gap_1()
                .child(
                    controls::toolbar_icon(
                        "agent-find",
                        Ico::Search,
                        lokalbot_i18n::tr("Find in task (Ctrl+F)"),
                    )
                    .disabled(!has_items)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_find(window, cx);
                    })),
                )
                .child(
                    controls::toolbar_icon(
                        "agent-results",
                        Ico::PanelRight,
                        lokalbot_i18n::tr("Results and sources (Ctrl+Alt+B)"),
                    )
                    .when(self.results_visible, |this| this.selected(true))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.results_visible = !this.results_visible;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }
}

fn task_title(tab: &Tab) -> String {
    tab.record
        .title
        .clone()
        .or_else(|| tab.session.session_title.clone())
        .or_else(|| tab.saved.as_ref().map(|s| s.title.clone()))
        .unwrap_or_else(|| lokalbot_i18n::tr("New task").to_string())
}

fn changed_files(tab: &Tab, steps: &[lokalbot_agent::TranscriptItem]) -> Vec<ChangedFile> {
    let session = &tab.session;
    ChangedFile::list(
        steps,
        &session.workspace,
        &session.workspace_display_name(),
        |id| session.write_target_existed(id),
    )
}

fn task_status(tab: &Tab) -> TaskStatus {
    let session = &tab.session;
    let approvals = session.pending_approvals().len();
    let changed = if session.state == SessionState::Ready && approvals == 0 {
        changed_files(tab, presentation::last_turn(session.items())).len()
    } else {
        0
    };
    TaskStatus::resolve(
        &session.state,
        approvals,
        session.turn_error.is_some(),
        session.was_stopped(),
        session.items(),
        tab.saved.is_some(),
        changed,
    )
}

fn status_pill(status: TaskStatus, word: &'static str, cx: &App) -> impl IntoElement + use<> {
    use gpui_kit::component::Sizable as _;
    let lb = cx.lb();
    let tone = status.tone();
    let (color, fill) = match tone {
        Tone::Attention => (lb.attention_text, Some(lb.attention.opacity(0.16))),
        Tone::Working => (lb.accent_text, None),
        Tone::Done => (lb.accent_text, Some(lb.accent_wash)),
        Tone::Quiet => (lb.text_secondary, None),
    };
    h_flex()
        .flex_none()
        .gap(px(5.))
        .items_center()
        .py(px(3.))
        .rounded_full()
        .when_some(fill, |this, fill| this.px(px(8.)).bg(fill))
        .when(tone == Tone::Working, |this| {
            this.child(
                gpui_kit::component::spinner::Spinner::new()
                    .xsmall()
                    .color(lb.accent_text),
            )
        })
        .when(tone == Tone::Attention, |this| {
            this.child(crate::ui::icon(
                sidebar::status_icon(status),
                px(12.),
                color,
            ))
        })
        .child(
            div()
                .text_size(crate::theme::ty::SECONDARY)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(color)
                .child(word),
        )
}

pub fn palette_tasks(cx: &App) -> Vec<(Uuid, String, String)> {
    let Some(model) = model::global(cx) else {
        return Vec::new();
    };
    let model = model.read(cx);
    let Some(tasks) = model.tasks.as_ref() else {
        return Vec::new();
    };
    tasks
        .ordered()
        .into_iter()
        .filter(|tab| !tab.record.is_archived)
        .map(|tab| {
            let workspace = tab
                .record
                .workspace
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (tab.id, task_title(tab), workspace)
        })
        .collect()
}

impl AgentPage {
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_visible = true;
        self.find_input
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }
}

impl Render for AgentPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_request(window, cx);
        let lb = cx.lb().clone();
        let installed = self
            .model(cx)
            .is_some_and(|m| m.phase == InstallPhase::Installed && m.tasks.is_some());
        let body = if installed {
            let sidebar = self.render_sidebar(window, cx);
            let conversation = self.render_conversation(window, cx);
            let split = crate::ui::split::leading(
                "LokalBot.agent",
                px(sidebar::SIDEBAR_WIDTH),
                crate::ui::split::LIST_RANGE,
                sidebar,
                div().size_full().child(conversation),
                &self.data,
                cx,
            );
            h_flex()
                .size_full()
                .child(div().flex_1().min_w_0().h_full().child(split))
                .when(self.results_visible, |this| {
                    this.child(self.render_results(window, cx))
                })
                .into_any_element()
        } else {
            self.render_setup(cx).into_any_element()
        };
        div()
            .id("agent-page")
            .size_full()
            .key_context(KEY_CONTEXT)
            .bg(lb.page)
            .on_action(cx.listener(|this, _: &NewTask, window, cx| this.new_task(window, cx)))
            .on_action(cx.listener(|this, _: &SearchTasks, window, cx| {
                this.task_search
                    .update(cx, |state, cx| state.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &FindInTask, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTask, window, cx| {
                this.with_tasks(cx, |tasks| tasks.select_neighbor(-1));
                this.sync_composer(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTask, window, cx| {
                this.with_tasks(cx, |tasks| tasks.select_neighbor(1));
                this.sync_composer(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleResults, _, cx| {
                this.results_visible = !this.results_visible;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &FocusComposer, window, cx| this.focus_composer(window, cx)),
            )
            .on_action(cx.listener(|this, _: &IncreaseTextSize, _, cx| {
                this.set_text_size(this.text_size + 1., cx)
            }))
            .on_action(cx.listener(|this, _: &DecreaseTextSize, _, cx| {
                this.set_text_size(this.text_size - 1., cx)
            }))
            .on_action(cx.listener(|this, _: &ResetTextSize, _, cx| {
                this.set_text_size(DEFAULT_TEXT_SIZE, cx)
            }))
            .on_action(
                cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                    if !this.deny_visible_approval(cx) {
                        cx.propagate();
                    }
                }),
            )
            .child(body)
    }
}

fn key(id: Uuid) -> u64 {
    let (high, low) = id.as_u64_pair();
    high ^ low
}

fn small_icon_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: Ico,
    tooltip: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable as _;
    use gpui_kit::component::button::ButtonVariants as _;
    gpui_kit::component::button::Button::new(id)
        .ghost()
        .xsmall()
        .icon(Icon::new(icon))
        .tooltip(tooltip)
}

#[cfg(test)]
mod context_trigger_tests {
    use super::context_trigger;

    #[test]
    fn an_at_where_a_word_starts_opens_the_picker() {
        assert_eq!(context_trigger("@"), Some(""));
        assert_eq!(context_trigger("look at @"), Some("look at "));
        assert_eq!(context_trigger("first\n@"), Some("first\n"));
        assert_eq!(context_trigger("me@"), None);
        assert_eq!(context_trigger("me@example.com"), None);
        assert_eq!(context_trigger("@name"), None);
        assert_eq!(context_trigger(""), None);
    }

    #[gpui_kit::test]
    fn closing_window_preserves_global_agent_model_and_reattaches_on_reopen(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;

        let test = crate::test_support::TestLibrary::with_a_meeting(cx);
        test.data
            .update(cx, |data, _| data.section = crate::state::Section::Agent);
        cx.update(|cx| super::model::start(&test.data, cx));

        let (window_one, page_one) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| super::AgentPage::new(window, cx))
            })
            .unwrap()
        });
        cx.run_until_parked();

        let model_one_id =
            page_one.read_with(cx, |page, _| page.model.as_ref().unwrap().entity_id());
        let global_id = cx.update(|cx| super::model::global(cx).unwrap().entity_id());
        assert_eq!(model_one_id, global_id);

        let model = cx.update(|cx| super::model::global(cx).unwrap());
        model.update(cx, |model, cx| {
            model.phase = lokalbot_agent::InstallPhase::Installed;
            let paths = test.library.paths().clone();
            let dirs = lokalbot_agent::AgentDirectories::new(&paths);
            let layout = lokalbot_agent::RuntimeLayout::for_library(&paths);
            let launcher = lokalbot_agent::PiLauncher {
                paths,
                dirs: dirs.clone(),
                layout: layout.clone(),
                manifest: lokalbot_agent::RuntimeManifest::current(),
                runtime: None,
                api_key: std::sync::Arc::new(|| None),
                chatgpt_account: lokalbot_ai::plans::chatgpt::shared(),
                helpers_dir: lokalbot_agent::PiLauncher::bundled_helpers_dir(),
                shell: None,
            };
            let env = std::sync::Arc::new(lokalbot_agent::AgentEnvironment {
                library: test.library.clone(),
                dirs,
                layout,
                settings: std::sync::Arc::new(parking_lot::RwLock::new(
                    test.data.read(cx).settings.clone(),
                )),
                launcher: std::sync::Arc::new(launcher),
            });
            let (tx, _rx) = async_channel::bounded(16);
            model.tasks = Some(lokalbot_agent::TaskList::new(env, tx));
            model.update_tasks(cx, |tasks| {
                let id = tasks.selected_id;
                if let Some(session) = tasks.session_mut(id) {
                    session.draft = "Keep running across tray hide".into();
                }
            });
        });

        cx.update(|cx| {
            window_one
                .update(cx, |_, window, _| window.remove_window())
                .unwrap();
        });
        drop(page_one);
        cx.run_until_parked();

        assert_eq!(
            cx.update(|cx| super::model::global(cx).unwrap().entity_id()),
            model_one_id
        );
        assert_eq!(cx.update(|cx| super::palette_tasks(cx).len()), 1);

        let (_window_two, page_two) = cx.update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                crate::theme::apply(true, 1.0, Some(window), cx);
                cx.new(|cx| super::AgentPage::new(window, cx))
            })
            .unwrap()
        });
        cx.run_until_parked();

        page_two.read_with(cx, |page, cx| {
            assert_eq!(page.model.as_ref().unwrap().entity_id(), model_one_id);
            assert_eq!(
                page.composer.read(cx).value().as_ref(),
                "Keep running across tray hide"
            );
        });

        let sessions_dir = model.read_with(cx, |model, _| {
            model
                .tasks
                .as_ref()
                .unwrap()
                .sessions_directory()
                .to_path_buf()
        });
        model.update(cx, |model, _| model.shutdown_for_quit());
        let saved = lokalbot_agent::tasks::TaskStore::new(sessions_dir)
            .load()
            .unwrap();
        assert!(
            saved
                .iter()
                .any(|record| record.draft == "Keep running across tray hide")
        );
    }
}
