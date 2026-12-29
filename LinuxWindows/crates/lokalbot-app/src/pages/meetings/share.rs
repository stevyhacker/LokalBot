use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, px,
};
use lokalbot_core::ActionStatus;
use lokalbot_i18n::tr;
use lokalbot_sync::share::{MeetingShareContent, ShareFormat, render_meeting_share};

use super::{directories_home, model::MeetingDoc, recap};
use crate::i18n::h_flex;
use crate::state::AppData;
use crate::theme::{LbThemeExt as _, ty};
use crate::ui;

pub(super) struct ShareSheet {
    data: Entity<AppData>,
    doc: Rc<MeetingDoc>,
    notes: String,
    format: ShareFormat,
    include_notes: bool,
    include_transcript: bool,
    attribution: bool,
    output: Option<MeetingShareContent>,
    preview: SharedString,
    render_task: Option<Task<()>>,
}

impl ShareSheet {
    pub(super) fn open(
        data: Entity<AppData>,
        doc: Rc<MeetingDoc>,
        notes: String,
        format: ShareFormat,
        window: &mut Window,
        cx: &mut App,
    ) {
        let attribution = recap::load_include_attribution(data.read(cx).library.paths().root());
        let sheet = cx.new(|cx| {
            let mut sheet = Self {
                data,
                doc,
                notes,
                format,
                attribution,
                include_notes: false,
                include_transcript: false,
                output: None,
                preview: SharedString::default(),
                render_task: None,
            };
            if format == ShareFormat::Recap && !recap::has_recap(&sheet.doc) {
                sheet.format = ShareFormat::Markdown;
            }
            sheet.refresh(cx);
            sheet
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.w(px(600.)).close_button(false).child(sheet.clone())
        });
    }

    fn formats(&self) -> Vec<ShareFormat> {
        let mut formats = vec![];
        if recap::has_recap(&self.doc) {
            formats.push(ShareFormat::Recap);
        }
        if self
            .doc
            .shown_actions()
            .iter()
            .any(|a| a.status != ActionStatus::Done)
        {
            formats.push(ShareFormat::Actions);
        }
        if self.doc.has_summary() {
            formats.push(ShareFormat::Summary);
        }
        if !self.notes.trim().is_empty() {
            formats.push(ShareFormat::Notes);
        }
        if !self.doc.rows.is_empty() {
            formats.push(ShareFormat::Transcript);
        }
        formats.extend([ShareFormat::Markdown, ShareFormat::Html]);
        formats
    }

    fn is_document(&self) -> bool {
        matches!(self.format, ShareFormat::Markdown | ShareFormat::Html)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let format = self.format;
        let notes = (format == ShareFormat::Notes || (self.is_document() && self.include_notes))
            .then(|| self.notes.clone());
        let turns =
            format == ShareFormat::Transcript || (self.is_document() && self.include_transcript);
        let input = recap::input(&self.doc, notes, turns);
        let attribution = self.attribution;
        self.output = None;
        self.preview = tr("Loading…").into();
        self.render_task = Some(cx.spawn(async move |this, cx| {
            let mut output = cx
                .background_spawn(async move { render_meeting_share(input, format, attribution) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.preview = if output.text.is_empty() {
                    tr("Choose items…").into()
                } else {
                    output
                        .preview
                        .take()
                        .unwrap_or_else(|| output.text.clone())
                        .into()
                };
                this.output = Some(output);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn copy(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(output) = self.output.as_ref().filter(|o| !o.text.is_empty()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output.text.clone()));
        let message = if self.format == ShareFormat::Markdown {
            tr("Meeting copied as Markdown.")
        } else {
            tr("Copied.")
        };
        window.close_dialog(cx);
        self.data
            .update(cx, |data, cx| data.show_message(message, cx));
    }

    fn export(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(output) = self.output.as_ref() else {
            return;
        };
        let Some(name) = output.filename.as_deref() else {
            return;
        };
        let receiver = cx.prompt_for_new_path(&directories_home(), Some(name));
        let data = self.data.clone();
        let text = output.text.clone();
        let html = self.format == ShareFormat::Html;
        window.close_dialog(cx);
        cx.spawn(async move |_, cx| {
            let Ok(path) = receiver.await else { return };
            let result = match path {
                Ok(None) => return,
                Ok(Some(path)) => cx
                    .background_spawn(async move {
                        lokalbot_core::library::write_atomic(&path, text.as_bytes())
                    })
                    .await
                    .map_err(|e| e.to_string()),
                Err(err) => Err(err.to_string()),
            };
            data.update(cx, |data, cx| match result {
                Ok(()) => data.show_message(
                    if html {
                        tr("Meeting recap exported as HTML.")
                    } else {
                        tr("Meeting exported as Markdown.")
                    },
                    cx,
                ),
                Err(err) => data.show_error(
                    lokalbot_i18n::format("Meeting export failed: {err}", &[("err", err)]),
                    cx,
                ),
            });
        })
        .detach();
    }
}

fn label(format: ShareFormat) -> &'static str {
    match format {
        ShareFormat::Recap => "Recap",
        ShareFormat::Actions => tr("Actions"),
        ShareFormat::Summary => tr("Summary"),
        ShareFormat::Transcript => tr("Transcript"),
        ShareFormat::Notes => tr("Your notes"),
        ShareFormat::Markdown => "Markdown",
        ShareFormat::Html => "HTML",
    }
}

impl Render for ShareSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lb = cx.lb().clone();
        let sheet = cx.entity().downgrade();
        let formats = self.formats();
        let selected = self.format;
        let ready = self.output.as_ref().is_some_and(|o| !o.text.is_empty());
        let filename = self.output.as_ref().and_then(|o| o.filename.clone());
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(ty::COLUMN_TITLE)
                            .child(tr("Share")),
                    )
                    .child(
                        Button::new("share-format")
                            .outline()
                            .label(label(selected))
                            .dropdown_caret(true)
                            .dropdown_menu(move |mut menu, _, _| {
                                for &format in &formats {
                                    let sheet = sheet.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label(format))
                                            .checked(format == selected)
                                            .on_click(move |_, _, cx| {
                                                let _ = sheet.update(cx, |this, cx| {
                                                    this.format = format;
                                                    this.refresh(cx);
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    ),
            )
            .when(
                self.is_document() && (!self.notes.trim().is_empty() || !self.doc.rows.is_empty()),
                |this| {
                    this.child(
                        h_flex()
                            .gap_4()
                            .flex_wrap()
                            .when(!self.notes.trim().is_empty(), |row| {
                                row.child(
                                    Checkbox::new("share-notes")
                                        .label(tr("Your notes"))
                                        .checked(self.include_notes)
                                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                                            this.include_notes = *on;
                                            this.refresh(cx);
                                        })),
                                )
                            })
                            .when(!self.doc.rows.is_empty(), |row| {
                                row.child(
                                    Checkbox::new("share-transcript")
                                        .label(tr("Include the transcript"))
                                        .checked(self.include_transcript)
                                        .on_click(cx.listener(|this, on: &bool, _, cx| {
                                            this.include_transcript = *on;
                                            this.refresh(cx);
                                        })),
                                )
                            }),
                    )
                },
            )
            .child(
                ui::grouped_surface(cx).p_3().child(
                    div()
                        .id("share-preview")
                        .h(px(264.))
                        .overflow_y_scroll()
                        .text_size(ty::BODY)
                        .text_color(lb.text)
                        .child(
                            if selected == ShareFormat::Html
                                && ready
                                && !self.preview.contains("![")
                                && !self.preview.contains('<')
                            {
                                ui::markdown_view::markdown("share-document", self.preview.clone())
                                    .on_link_click(|_, _, _, _| {})
                                    .into_any_element()
                            } else {
                                ui::text::paragraph(self.preview.clone())
                            },
                        ),
                ),
            )
            .when(
                self.is_document() || selected == ShareFormat::Recap,
                |this| {
                    this.child(
                        Checkbox::new("share-credit")
                            .label(tr(recap::ATTRIBUTION_TOGGLE_LABEL))
                            .checked(self.attribution)
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.attribution = *on;
                                this.refresh(cx);
                            })),
                    )
                },
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(filename.unwrap_or_default()),
                    )
                    .child(
                        ui::controls::bordered("share-cancel", tr("Cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .when(selected != ShareFormat::Html, |row| {
                        row.child(
                            Button::new("share-copy")
                                .label(tr("Copy"))
                                .disabled(!ready)
                                .when(self.is_document(), |button| button.outline())
                                .when(!self.is_document(), |button| button.primary())
                                .on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                        )
                    })
                    .when(self.is_document(), |row| {
                        row.child(
                            Button::new("share-export")
                                .primary()
                                .label(tr("Export"))
                                .disabled(!ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.export(window, cx)),
                                ),
                        )
                    }),
            )
    }
}
