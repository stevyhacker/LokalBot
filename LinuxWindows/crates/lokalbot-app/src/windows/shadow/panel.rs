use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Escape, Input as TextInput, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::{Disableable as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, WindowBounds, WindowKind, WindowOptions, div, point, px, size,
};
use lokalbot_engine::shadow::{Display, Input, LiveDisplay, LiveStage, Revision, Source};
use lokalbot_i18n::tr;
use lokalbot_platform::shadow::{Issue, Mode, Outcome};

use crate::i18n::h_flex;
use crate::state::{AppData, MeetingTab};
use crate::theme::{LbThemeExt as _, UiFont as _, ty};

pub(super) fn open(
    generation: u64,
    mode: Mode,
    display: Display,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let live = matches!(display, Display::Live(_));
    let revisable = matches!(
        display,
        Display::Preview {
            source: Some(_),
            ..
        }
    );
    let focused = matches!(display, Display::Prompt { .. } | Display::Preview { .. });
    let (width, height) = match display {
        Display::Live(_) => (540., 274.),
        Display::Prompt { .. } => (570., 220.),
        Display::Preview { .. } => (590., if revisable { 396. } else { 350. }),
        Display::Mark(_) | Display::Finished(Ok(Outcome::Located(..))) => (164., 44.),
        Display::Finished(Err(_)) => (510., 88.),
        _ => (410., 60.),
    };
    let size = size(px(width), px(height));
    let mut bounds = Bounds::centered(None, size, cx);
    if !focused && let Some(screen) = cx.primary_display() {
        let visible = screen.bounds();
        bounds.origin.y = visible.origin.y + visible.size.height - size.height - px(72.);
        if let Display::Mark(rect) | Display::Finished(Ok(Outcome::Located(_, rect))) = &display {
            let frame = lokalbot_platform::autocomplete::Rect {
                x: rect.x as f32,
                y: rect.y as f32,
                width: rect.width as f32,
                height: rect.height as f32,
            };
            let scale = lokalbot_platform::autocomplete::scale_at(&frame).unwrap_or(1.0);
            let x = px((rect.x as f32 + rect.width as f32 * 0.5) / scale);
            let y = px((rect.y as f32 + rect.height as f32) / scale + 6.);
            bounds.origin = point(x - size.width / 2., y);
        }
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: focused,
        show: true,
        kind: if focused && cfg!(target_os = "linux") {
            WindowKind::Normal
        } else {
            WindowKind::PopUp
        },
        is_resizable: false,
        is_minimizable: false,
        app_id: Some(lokalbot_platform::APP_ID.into()),
        #[cfg(target_os = "linux")]
        window_decorations: Some(gpui_kit::WindowDecorations::Server),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title(tr("Local Shadow"));
        cx.new(|cx| Panel::new(generation, mode, display, window, cx))
    })
    .ok()
    .map(|(handle, view)| {
        if live {
            cx.default_global::<super::Controller>().live = Some(view.downgrade());
        }
        if revisable {
            cx.default_global::<super::Controller>().review = Some(view.downgrade());
        }
        handle
    })
}

pub(super) struct Panel {
    generation: u64,
    mode: Mode,
    display: Display,
    text: Option<Entity<TextareaState>>,
    direction: Option<Entity<InputState>>,
    was_active: bool,
    submitted: bool,
    _subscriptions: Vec<Subscription>,
}

impl Panel {
    fn new(
        generation: u64,
        mode: Mode,
        display: Display,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        if matches!(display, Display::Live(_)) {
            subscriptions.push(cx.on_release(|this, cx| {
                let state = cx.default_global::<super::Controller>();
                if !this.submitted && state.generation == this.generation && state.turn.is_some() {
                    super::revoke(cx);
                }
            }));
        }
        let text = if matches!(display, Display::Prompt { .. } | Display::Preview { .. }) {
            let review = matches!(display, Display::Preview { .. });
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, if review { 7 } else { 2 })
                    .submit_on_enter(!review)
                    .placeholder(crate::i18n::placeholder("Type a command…", window, cx))
            });
            input.update(cx, |input, cx| {
                if let Display::Preview { text, .. } = &display {
                    input.set_value(text.clone(), window, cx);
                }
                input.focus(window, cx);
            });
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. })
                        && matches!(this.display, Display::Prompt { .. })
                    {
                        this.send(window, cx);
                    }
                },
            ));
            subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active && !this.submitted && !this.review_focused(window) {
                    this.cancel(window, cx);
                }
            }));
            subscriptions.push(cx.on_release(|this, cx| {
                if !this.submitted
                    && cx.default_global::<super::Controller>().generation == this.generation
                {
                    super::revoke(cx);
                }
            }));
            Some(input)
        } else {
            None
        };
        let direction = if matches!(
            display,
            Display::Preview {
                source: Some(_),
                ..
            }
        ) {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(crate::i18n::placeholder(
                    "Describe an edit…",
                    window,
                    cx,
                ))
            });
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.typed_edit(window, cx),
                    _ => {}
                },
            ));
            Some(input)
        } else {
            None
        };
        Self {
            generation,
            mode,
            display,
            text,
            direction,
            was_active: window.is_window_active(),
            submitted: false,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn refresh(&mut self, display: Display, cx: &mut Context<Self>) {
        self.display = display;
        cx.notify();
    }

    fn review_focused(&self, window: &Window) -> bool {
        if window.is_window_active() {
            return true;
        }
        #[cfg(target_os = "linux")]
        if matches!(
            self.display,
            Display::Preview {
                source: Some(_),
                ..
            }
        ) {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return false;
            };
            let xid = match handle.as_raw() {
                RawWindowHandle::Xcb(handle) => u64::from(handle.window.get()),
                RawWindowHandle::Xlib(handle) => handle.window,
                _ => return false,
            };
            return matches!(lokalbot_platform::focus::frontmost(std::time::Duration::from_millis(60)),
                Some(lokalbot_platform::Frontmost::App(app)) if app.pid == Some(std::process::id()) && app.window == Some(xid));
        }
        false
    }

    fn direction(&self, cx: &App) -> String {
        self.direction
            .as_ref()
            .map(|field| field.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    fn typed_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.direction(cx);
        if !text.is_empty() && window.is_window_active() {
            self.edit(Revision::Typed(text), window, cx);
        }
    }

    pub(super) fn revise(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.edit(Revision::Voice(std::time::Instant::now()), window, cx)
    }

    fn edit(&mut self, edit: Revision, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(input) = &self.text else {
            return false;
        };
        if self.submitted
            || !self.review_focused(window)
            || !matches!(
                self.display,
                Display::Preview {
                    source: Some(_),
                    ..
                }
            )
        {
            return false;
        }
        let draft = input.read(cx).value().to_string();
        if !lokalbot_platform::shadow::valid_draft(&draft) {
            return false;
        }
        self.submitted = true;
        super::submit(self.generation, Input::Revise(draft, edit), cx);
        window.remove_window();
        true
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.text else {
            return;
        };
        if self.submitted || !window.is_window_active() || !self.direction(cx).is_empty() {
            return;
        }
        let text = input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let event = if matches!(self.display, Display::Preview { .. }) {
            Input::Approve(text)
        } else {
            Input::Submit(text)
        };
        self.submitted = true;
        super::submit(self.generation, event, cx);
        window.remove_window();
    }

    fn open_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Display::Preview {
            source: Some(source),
            ..
        } = &self.display
        else {
            return;
        };
        let state = cx.global::<super::Controller>();
        if self.submitted
            || !window.is_window_active()
            || state.generation != self.generation
            || state.turn.is_none()
        {
            return;
        }
        let source = source.clone();
        self.cancel(window, cx);
        reveal_source(&source, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submitted = true;
        super::submit(self.generation, Input::Cancel, cx);
        window.remove_window();
    }
}

pub(super) fn reveal_source(source: &Source, cx: &mut App) {
    let id = source.id;
    let data = AppData::global(cx);
    if super::meetings_allowed(data.read(cx))
        && data
            .read(cx)
            .meetings
            .iter()
            .any(|meeting| meeting.id == id)
    {
        data.update(cx, |data, cx| {
            data.open_meeting(id, MeetingTab::Notes, None, cx)
        });
        crate::windows::activate_main(cx);
    }
}

fn live_message(frame: &LiveDisplay) -> String {
    match frame.stage {
        LiveStage::Starting => tr("Starting…").into(),
        LiveStage::Listening => tr("Listening…").into(),
        LiveStage::Speaking => tr("Listening to you…").into(),
        LiveStage::Transcribing => message(&Display::Processing),
        LiveStage::Reading => tr("Reading the window…").into(),
        LiveStage::Drafting => tr("Drafting from local notes…").into(),
        LiveStage::Revising => message(&Display::Revising),
        LiveStage::Review => tr("Check the text and destination.").into(),
        LiveStage::ReviewAgain => tr("Still waiting for confirmation.").into(),
        LiveStage::Answer => tr("On screen").into(),
        LiveStage::Point(_) => tr("Found in this window").into(),
        LiveStage::Action(outcome) => message(&Display::Finished(Ok(outcome))),
        LiveStage::Retry(issue) => message(&Display::Finished(Err(issue))),
    }
}

fn message(display: &Display) -> String {
    match display {
        Display::Mark(_) => format!("↑  {}", tr("On screen")),
        Display::Listening => tr("Listening… Release to run").into(),
        Display::Processing => tr("Transcribing…").into(),
        Display::Drafting { .. } => tr("Drafting from local notes…").into(),
        Display::Revising => tr("Revising…").into(),
        Display::Finished(Ok(Outcome::Located(control, _))) => format!("↑  {}", tr(control.name())),
        Display::Finished(Ok(
            Outcome::AlreadySet(control, set) | Outcome::Toggled(control, set),
        )) => format!(
            "{} · {}",
            tr(control.name()),
            tr(if *set { "On" } else { "Off" })
        ),
        Display::Finished(Ok(Outcome::Zoomed(control))) => tr(control.name()).into(),
        Display::Finished(Ok(Outcome::Selected)) => tr("Selection updated").into(),
        Display::Finished(Ok(Outcome::Inserted)) => tr("Text inserted and verified").into(),
        Display::Finished(Err(error)) => tr(match error {
            Issue::Cancelled => "Cancelled",
            Issue::Changed => "The target or input changed. Try again.",
            Issue::Private => "This window or source is private.",
            Issue::Unsupported => "Use a supported document command.",
            Issue::Ambiguous => "More than one match.",
            Issue::ReviewRequired => "Check the text and destination.",
            Issue::Unverified => "Change unconfirmed. Check the document before trying again.",
            Issue::Unavailable => "Check accessibility and installed models.",
        })
        .into(),
        _ => String::new(),
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let mut body = v_flex()
            .size_full()
            .ui_font()
            .bg(lb.elevated)
            .text_color(lb.text)
            .border_1()
            .border_color(lb.separator)
            .rounded_lg()
            .justify_center()
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel(window, cx)));
        if let Display::Live(frame) = &mut self.display {
            if let Some(token) = frame.visible.take() {
                let generation = self.generation;
                window.on_next_frame(move |_, cx| {
                    let controller = cx.global::<super::Controller>();
                    if controller.generation == generation
                        && let Some(turn) = &controller.turn
                    {
                        turn.send(Input::Visible(token));
                    }
                });
                window.request_animation_frame();
            }
            let label = live_message(frame);
            let status = if frame.count > 1 {
                format!("{label}    {} / {}", frame.page, frame.count)
            } else {
                label
            };
            let hint = if frame.page < frame.count {
                "“Next page”"
            } else if matches!(frame.stage, LiveStage::Review | LiveStage::ReviewAgain) {
                "“Insert the draft”    ·    “Cancel draft”"
            } else {
                "“What changed?”    ·    “Stop”"
            };
            let content = if frame.text.is_empty() {
                if matches!(
                    frame.stage,
                    LiveStage::Listening | LiveStage::Action(_) | LiveStage::Retry(_)
                ) {
                    "“What’s on my screen?”    ·    “Show Bold”".to_string()
                } else {
                    String::new()
                }
            } else {
                frame.text.clone()
            };
            let badge = if self.mode == Mode::Guide {
                "Guide"
            } else {
                "Control"
            };
            return body
                .p(px(14.))
                .gap(px(7.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .rounded_md()
                                .bg(lb.chip_fill)
                                .text_color(lb.accent_text)
                                .text_size(ty::CAPTION)
                                .font_weight(FontWeight::SEMIBOLD)
                                .px(px(7.))
                                .py(px(4.))
                                .child(format!("●  {}  ·  {}", tr("Live on device"), tr(badge))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(lb.text_secondary)
                                .text_size(ty::SECONDARY)
                                .child(frame.destination.clone()),
                        )
                        .child(
                            Button::new("shadow-live-stop")
                                .small()
                                .outline()
                                .label(tr("Stop").to_string())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.cancel(window, cx)),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(ty::BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(status),
                )
                .when_some(frame.source.as_ref(), |this, source| {
                    this.child(
                        div()
                            .truncate()
                            .text_color(lb.text_secondary)
                            .text_size(ty::CAPTION)
                            .child(format!("{}    ·    “Open meeting”", source)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .when(!frame.text.is_empty(), |this| {
                            this.rounded_md().bg(lb.chip_fill).px(px(10.)).py(px(6.))
                        })
                        .text_size(px(14.))
                        .line_height(px(18.))
                        .child(content),
                )
                .child(
                    div()
                        .text_color(lb.text_secondary)
                        .text_size(ty::SECONDARY)
                        .child(hint),
                );
        }
        let Some(text) = &self.text else {
            let running = !matches!(self.display, Display::Finished(_) | Display::Mark(_));
            return body.child(
                h_flex()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .px(px(16.))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(ty::SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .child(message(&self.display)),
                    )
                    .when(running, |row| {
                        row.child(
                            Button::new("shadow-stop")
                                .small()
                                .outline()
                                .label(tr("Stop").to_string())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.cancel(window, cx)),
                                ),
                        )
                    }),
            );
        };
        let (destination, detail, label) = match &self.display {
            Display::Prompt {
                destination,
                examples,
                retry,
            } => {
                let help = if examples.is_empty() {
                    tr("No supported controls here.").to_string()
                } else if *retry {
                    format!(
                        "{}  “{}”",
                        tr("Use a supported document command."),
                        examples[0]
                    )
                } else {
                    format!("“{}”", examples.join("”   ·   “"))
                };
                (
                    destination,
                    help,
                    if self.mode == Mode::Guide {
                        "Show"
                    } else {
                        "Run"
                    },
                )
            }
            Display::Preview {
                destination,
                source,
                ..
            } => (
                destination,
                source
                    .as_ref()
                    .map(|source| source.label.clone())
                    .unwrap_or_else(|| tr("Check the text and destination.").into()),
                "Insert",
            ),
            _ => return body,
        };
        let badge = if self.mode == Mode::Guide {
            "Guide"
        } else {
            "Control"
        };
        body = body
            .p(px(18.))
            .gap(px(12.))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(
                        div()
                            .text_size(ty::SECTION)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr("Local Shadow").to_string()),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .bg(lb.chip_fill)
                            .text_color(lb.accent_text)
                            .px(px(8.))
                            .py(px(3.))
                            .text_size(ty::CAPTION)
                            .child(tr(badge).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(destination.clone()),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .truncate()
                            .child(detail),
                    )
                    .when(self.direction.is_some(), |row| {
                        row.child(
                            Button::new("shadow-source")
                                .small()
                                .outline()
                                .label(tr("Open meeting").to_string())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_source(window, cx)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(lb.group_fill)
                    .border_1()
                    .border_color(lb.group_stroke)
                    .rounded_md()
                    .p(px(8.))
                    .child(
                        Textarea::new(text)
                            .appearance(false)
                            .text_size(ty::BODY)
                            .line_height(px(21.)),
                    ),
            )
            .when_some(self.direction.as_ref(), |body, field| {
                body.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(div().min_w_0().flex_1().child(TextInput::new(field)))
                        .child(
                            Button::new("shadow-revise")
                                .small()
                                .outline()
                                .label(tr("Revise").to_string())
                                .disabled(self.direction(cx).is_empty())
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.typed_edit(window, cx)),
                                ),
                        ),
                )
            })
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(ty::CAPTION)
                            .text_color(lb.text_tertiary)
                            .child(
                                if matches!(
                                    &self.display,
                                    Display::Preview {
                                        source: Some(_),
                                        ..
                                    }
                                ) {
                                    format!("{}  Ctrl+Alt+J", tr("Hold to revise"))
                                } else {
                                    tr("On device · Esc to stop").to_string()
                                },
                            ),
                    )
                    .child(
                        Button::new("shadow-dismiss")
                            .small()
                            .ghost()
                            .label(tr("Cancel").to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                    )
                    .child(
                        Button::new("shadow-submit")
                            .disabled(!self.direction(cx).is_empty())
                            .small()
                            .primary()
                            .label(tr(label).to_string())
                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                    ),
            );
        body
    }
}
