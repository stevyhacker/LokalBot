use chrono::{DateTime, NaiveDate, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, FontWeight, HighlightStyle, InteractiveElement as _,
    InteractiveText, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, UnderlineStyle, div, px,
};
use lokalbot_ai::project_status;
use lokalbot_core::{
    ActionThread, ProjectDigestKind, ProjectKind, ProjectProfile, ProjectSummary, ReviewNote,
};
use uuid::Uuid;

use super::model::{self, Home};
use super::{ProjectsPage, add_name_items};
use crate::i18n::h_flex;
use crate::pages::people::model::{hidden_count, initials, meeting_link, short_date, show_more};
use crate::state::AppEvent;
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::action_row::{self, ThreadRowOptions};
use crate::ui::section_panel::SectionPanelLead;
use crate::ui::side_column::{self, decision_row, label_chip, section_heading, side_block};
use crate::ui::{self, Ico, profile};
use lokalbot_i18n::fill;

fn more_link(
    id: impl Into<ElementId>,
    label: String,
    toggle: impl Fn(&mut ProjectsPage) + 'static,
    cx: &mut Context<ProjectsPage>,
) -> AnyElement {
    let page = cx.entity();
    profile::link(
        id,
        label,
        move |_, cx| {
            page.update(cx, |page, cx| {
                toggle(page);
                cx.notify();
            })
        },
        cx,
    )
    .into_any_element()
}

fn sparkle(id: impl Into<ElementId>, cx: &App) -> AnyElement {
    let lb = cx.lb();
    div()
        .id(id)
        .flex_none()
        .child(ui::icon(Ico::Sparkles, px(13.), lb.accent_text))
        .tooltip(|window, cx| {
            Tooltip::new(lokalbot_i18n::tr("Written by a model")).build(window, cx)
        })
        .into_any_element()
}

fn bulleted(content: AnyElement, cx: &App) -> AnyElement {
    let lb = cx.lb();
    h_flex()
        .w_full()
        .gap(px(8.))
        .items_start()
        .child(
            div()
                .flex_none()
                .text_size(ty::BODY)
                .text_color(lb.text_tertiary)
                .child("•"),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(ty::BODY)
                .text_color(lb.text)
                .child(content),
        )
        .into_any_element()
}

impl ProjectsPage {
    pub(super) fn render_detail(
        &self,
        project: &ProjectProfile,
        settling: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if project.is_tracked() && model::is_empty(project) {
            return self.empty_project(project, cx);
        }
        let now = Utc::now();
        let scale = self.data.read(cx).settings.text_size.scale();
        let pane = self
            .detail_bounds
            .get()
            .map_or(1000., |b| f32::from(b.size.width));
        let shows_time = project.week_seconds >= model::MINIMUM_SECONDS;
        let has_side = shows_time || !project.people.is_empty() || project.is_tracked();

        let mut main: Vec<AnyElement> = Vec::new();
        if project.is_tracked() {
            let width = side_column::main_width(pane, scale, has_side);
            main.push(self.where_it_stands(project, settling, width, scale, now, cx));
            if !project.my_actions.is_empty() {
                main.push(self.my_actions(project, cx));
            }
            if let Some(others) = self.others_actions(project, cx) {
                main.push(others);
            }
            if !project.decisions.is_empty() {
                main.push(self.decisions(project, now, cx));
            }
            if let Some(work) = self.recent_work(project, now, cx) {
                main.push(work);
            }
            if let Some(meetings) = self.meetings(project, lokalbot_i18n::tr("Meetings"), now, cx) {
                main.push(meetings);
            }
        } else {
            let shown = model::list_projects(&self.projects, None);
            let home = model::suggestion_home(project, &shown);
            main.push(self.suggestion_card(project, home.as_ref(), now, cx));
            if let Some(work) = self.recent_work(project, now, cx) {
                main.push(work);
            }
            if let Some(meetings) =
                self.meetings(project, lokalbot_i18n::tr("Where it came up"), now, cx)
            {
                main.push(meetings);
            }
        }
        let mut side: Vec<AnyElement> = Vec::new();
        if shows_time {
            side.push(self.time(project, cx));
        }
        if !project.people.is_empty() {
            side.push(self.people(project, cx));
        }
        if project.is_tracked() {
            side.push(self.names(project, settling, cx));
        }
        side_column::page(
            "project-detail",
            main,
            side,
            pane,
            scale,
            &self.detail_scroll,
            cx,
        )
    }

    fn empty_project(&self, project: &ProjectProfile, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        let page = cx.entity();
        let names = project.clone();
        v_flex()
            .id("project-empty")
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .px(px(48.))
            .pb(px(60.))
            .child(
                div()
                    .pb(px(6.))
                    .child(ui::icon(Ico::Folder, px(30.), lb.text_secondary)),
            )
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(ty::QUESTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(lb.text)
                    .child(ui::text::paragraph(fill(
                        lokalbot_i18n::tr("Nothing mentions %@ yet"),
                        &[&project.name],
                    ))),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(390.))
                    .text_center()
                    .text_size(ty::BODY)
                    .text_color(lb.supporting)
                    .child(ui::text::paragraph(fill(
                        lokalbot_i18n::tr(
                            "Meetings, actions, Timeline work, and window titles for “%@” will show up here. You can also assign sessions from Timeline or add other names.",
                        ),
                        &[&project.name],
                    ))),
            )
            .child(
                div().pt(px(8.)).child(
                    Button::new("project-add-other-names")
                        .outline()
                        .label(lokalbot_i18n::tr("Add other names…"))
                        .on_click(move |_, window, cx| {
                            let project = names.clone();
                            page.update(cx, |page, cx| page.edit_names(&project, window, cx))
                        }),
                ),
            )
            .into_any_element()
    }

    fn where_it_stands(
        &self,
        project: &ProjectProfile,
        settling: bool,
        width: f32,
        scale: f32,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lb = cx.lb().clone();
        let evidence = project_status::evidence(project);
        let summary = project.summary.as_ref();
        let writing = self
            .data
            .read(cx)
            .project_notes_running
            .contains(&project.id);
        let can_write = !evidence.is_empty() && !settling;

        let control_label: &str = if writing {
            if summary.is_some() {
                lokalbot_i18n::tr("Updating…")
            } else {
                ""
            }
        } else if can_write {
            if summary.is_none() {
                lokalbot_i18n::tr("Write note")
            } else {
                lokalbot_i18n::tr("Update")
            }
        } else {
            ""
        };
        let control: Option<AnyElement> = if writing {
            Some(
                h_flex()
                    .flex_none()
                    .gap(px(6.))
                    .items_center()
                    .child(Spinner::new().xsmall().color(lb.text_secondary))
                    .when(summary.is_some(), |this| {
                        this.child(
                            div()
                                .text_size(ty::SECONDARY)
                                .text_color(lb.text_secondary)
                                .child(control_label.to_string()),
                        )
                    })
                    .into_any_element(),
            )
        } else if settling {
            Some(
                Spinner::new()
                    .xsmall()
                    .color(lb.text_secondary)
                    .into_any_element(),
            )
        } else if can_write {
            let data = self.data.clone();
            let id = project.id.clone();
            Some(
                Button::new("project-write-note")
                    .outline()
                    .small()
                    .label(control_label.to_string())
                    .on_click(move |_, _, cx| {
                        data.update(cx, |data, cx| {
                            data.request(AppEvent::WriteProjectNote(id.clone()), cx)
                        })
                    })
                    .into_any_element(),
            )
        } else {
            None
        };
        let provenance = summary.map(|summary| model::provenance(summary, now));
        let title_text = lokalbot_i18n::tr("Where it stands");
        let title = h_flex()
            .flex_none()
            .gap(px(7.))
            .items_center()
            .child(sparkle("project-summary-sparkle", cx))
            .child(
                div()
                    .text_size(ty::SECTION)
                    .font_weight(FontWeight::BOLD)
                    .text_color(lb.text)
                    .child(title_text),
            );
        let beside = provenance.as_deref().is_none_or(|line| {
            model::provenance_fits_beside(width, title_text, line, control_label, scale)
        });
        let heading: AnyElement = if beside {
            h_flex()
                .w_full()
                .min_h(px(24.))
                .gap(px(8.))
                .items_center()
                .child(title)
                .child(div().flex_1().min_w(px(12.)))
                .when_some(provenance, |this, line| {
                    this.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(line),
                    )
                })
                .children(control)
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap(px(4.))
                .child(
                    h_flex()
                        .w_full()
                        .min_h(px(24.))
                        .gap(px(8.))
                        .items_center()
                        .child(title)
                        .child(div().flex_1().min_w(px(12.)))
                        .children(control),
                )
                .when_some(provenance, |this, line| {
                    this.child(
                        div()
                            .w_full()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(ui::text::paragraph(line)),
                    )
                })
                .into_any_element()
        };

        let quiet = |text: &str| {
            div()
                .w_full()
                .text_size(ty::BODY)
                .text_color(lb.supporting)
                .child(ui::text::paragraph(text.to_string()))
                .into_any_element()
        };
        let body: AnyElement = match summary {
            Some(summary) => {
                let stale = summary.evidence_fingerprint != project_status::fingerprint(&evidence);
                v_flex()
                    .w_full()
                    .gap(px(10.))
                    .when(stale, |this| {
                        this.child(
                            div()
                                .w_full()
                                .text_size(ty::SECONDARY)
                                .text_color(lb.attention_text)
                                .child(ui::text::paragraph(lokalbot_i18n::tr(
                                    "Newer evidence since this was written.",
                                ))),
                        )
                    })
                    .child(
                        self.note_text(summary, now, cx)
                            .when(writing, |this| this.opacity(0.5)),
                    )
                    .into_any_element()
            }
            None if writing => {
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(Spinner::new().xsmall().color(lb.text_secondary))
                    .child(div().text_size(ty::BODY).text_color(lb.supporting).child(
                        model::writing(
                            evidence.meetings.len(),
                            !evidence.review_notes.is_empty(),
                            evidence.has_timeline_evidence(),
                        ),
                    ))
                    .into_any_element()
            }
            None if !evidence.is_empty() => quiet(lokalbot_i18n::tr("No note yet.")),
            None => quiet(lokalbot_i18n::tr(
                "Nothing names this project yet. A note can be written once meetings, Timeline work, or overnight reviews mention it.",
            )),
        };
        SectionPanelLead::new("project-summary")
            .child(v_flex().w_full().gap(px(10.)).child(heading).child(body))
            .into_any_element()
    }

    fn note_text(
        &self,
        summary: &ProjectSummary,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let lb = cx.lb().clone();
        let mut column = v_flex().w_full().gap(px(7.)).child(
            div()
                .w_full()
                .pb(px(2.))
                .text_size(ty::READING)
                .line_height(px(22.))
                .text_color(lb.text)
                .child(ui::text::paragraph(summary.overview.clone())),
        );
        for (index, point) in summary.points.iter().enumerate() {
            let meeting = point
                .meeting_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
                .zip(point.meeting_title.as_deref());
            let timeline_day = if meeting.is_none() {
                point
                    .day_key
                    .as_deref()
                    .and_then(|key| NaiveDate::parse_from_str(key, "%Y-%m-%d").ok())
            } else {
                None
            };
            let is_link = meeting.is_some() || timeline_day.is_some();
            let citation = match (meeting, timeline_day) {
                (Some((_, title)), _) => {
                    model::point_citation(title, point.meeting_date.as_deref(), now)
                }
                (None, Some(_)) => model::timeline_point_citation(
                    point.resolved_source_kind(),
                    point.day_key.as_deref(),
                    now,
                ),
                (None, None) => lokalbot_i18n::tr("Overnight review").to_string(),
            };
            let text = format!("{}  ", point.text.trim());
            let full = format!("{text}{citation}");
            let range = text.len()..full.len();
            let style = HighlightStyle {
                color: Some(if is_link {
                    lb.accent_text
                } else {
                    lb.text_secondary
                }),
                ..Default::default()
            };
            let link_style = HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(lb.accent_text.opacity(0.4)),
                    wavy: false,
                }),
                ..style
            };
            let styled = StyledText::new(full.clone())
                .with_highlights([(range.clone(), if is_link { link_style } else { style })]);
            let line: AnyElement = match (meeting, timeline_day) {
                (Some((id, _)), _) => {
                    let page = cx.entity();
                    div()
                        .w_full()
                        .text_align(crate::i18n::content_alignment(&full))
                        .child(
                            InteractiveText::new(("project-point", index), styled).on_click(
                                vec![range],
                                move |_, _, cx| {
                                    page.update(cx, |page, cx| page.open_meeting(id, None, cx))
                                },
                            ),
                        )
                        .into_any_element()
                }
                (None, Some(day)) => {
                    let page = cx.entity();
                    div()
                        .w_full()
                        .text_align(crate::i18n::content_alignment(&full))
                        .child(
                            InteractiveText::new(("project-point", index), styled).on_click(
                                vec![range],
                                move |_, _, cx| {
                                    page.update(cx, |page, cx| page.open_timeline_day(day, cx))
                                },
                            ),
                        )
                        .into_any_element()
                }
                (None, None) => div()
                    .w_full()
                    .text_align(crate::i18n::content_alignment(&full))
                    .child(styled)
                    .into_any_element(),
            };
            column = column.child(bulleted(line, cx));
        }
        if !summary.open_questions.is_empty() {
            column = column.child(
                div()
                    .pt(px(4.))
                    .text_size(ty::SECONDARY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(lb.text_secondary)
                    .child(if summary.open_questions.len() == 1 {
                        lokalbot_i18n::tr("Open question")
                    } else {
                        lokalbot_i18n::tr("Open questions")
                    }),
            );
            for question in &summary.open_questions {
                column = column.child(bulleted(ui::text::paragraph(question.clone()), cx));
            }
        }
        column
    }

    fn thread_rows(
        &self,
        threads: &[&ActionThread],
        prefix: &str,
        show_owner: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = threads
            .iter()
            .map(|thread| {
                action_row::thread_row(
                    SharedString::from(format!("{prefix}-{}", thread.id)),
                    thread,
                    ThreadRowOptions {
                        show_owner,
                        hint: self.hints.get(&thread.id),
                        ..Default::default()
                    },
                    &self.data,
                    cx,
                )
            })
            .collect();
        profile::divided(rows, cx).into_any_element()
    }

    fn my_actions(&self, project: &ProjectProfile, cx: &mut Context<Self>) -> AnyElement {
        let threads: Vec<&ActionThread> = project.my_actions.iter().collect();
        v_flex()
            .w_full()
            .child(
                section_heading(
                    lokalbot_i18n::tr("Your actions"),
                    Some(threads.len()),
                    None,
                    cx,
                )
                .pb(px(2.)),
            )
            .child(self.thread_rows(&threads, "project-mine", false, cx))
            .into_any_element()
    }

    fn others_actions(
        &self,
        project: &ProjectProfile,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let threads = model::others_actions(project);
        if threads.is_empty() {
            return None;
        }
        let total = threads.len();
        let hidden = hidden_count(total, model::VISIBLE_OTHERS_ACTIONS);
        let shown: Vec<&ActionThread> = if self.shows_all_others {
            threads
        } else {
            threads
                .into_iter()
                .take(model::VISIBLE_OTHERS_ACTIONS)
                .collect()
        };
        let expanded = self.shows_all_others;
        Some(
            v_flex()
                .w_full()
                .child(
                    section_heading(
                        lokalbot_i18n::tr("Waiting on others"),
                        Some(total),
                        None,
                        cx,
                    )
                    .pb(px(2.)),
                )
                .child(self.thread_rows(&shown, "project-others", true, cx))
                .when(hidden > 0, |this| {
                    this.child(div().pt(px(4.)).child(more_link(
                        "project-others-more",
                        show_more(expanded, hidden),
                        |page| page.shows_all_others = !page.shows_all_others,
                        cx,
                    )))
                })
                .into_any_element(),
        )
    }

    fn decisions(
        &self,
        project: &ProjectProfile,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = project
            .decisions
            .iter()
            .enumerate()
            .map(|(index, (meeting, decision))| {
                let page = cx.entity();
                let id = meeting.id;
                let link = meeting_link(&meeting.title, meeting.started_at, now);
                decision_row(
                    ("project-decision", index),
                    decision.text.clone(),
                    link.clone(),
                    link,
                    true,
                    move |_, cx| page.update(cx, |page, cx| page.open_meeting(id, None, cx)),
                    cx,
                )
            })
            .collect();
        v_flex()
            .w_full()
            .gap(px(2.))
            .child(
                section_heading(
                    lokalbot_i18n::tr("Decisions"),
                    Some(project.decisions.len()),
                    None,
                    cx,
                )
                .pb(px(4.)),
            )
            .children(rows)
            .into_any_element()
    }

    fn recent_work(
        &self,
        project: &ProjectProfile,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut items = recent_work_items(project);
        if items.is_empty() {
            return None;
        }
        items.sort_by_key(|item| std::cmp::Reverse(item.date));
        let lb = cx.lb().clone();
        let total = items.len();
        let hidden = hidden_count(total, model::VISIBLE_TIMELINE_WORK);
        let shown = if self.shows_all_recent_work {
            total
        } else {
            model::VISIBLE_TIMELINE_WORK
        };
        let rows: Vec<AnyElement> = items
            .into_iter()
            .take(shown)
            .enumerate()
            .map(|(index, item)| {
                let page = cx.entity();
                let day = NaiveDate::parse_from_str(&item.day_key, "%Y-%m-%d").ok();
                let group: SharedString = format!("project-work-{index}").into();
                h_flex()
                    .id(("project-work", index))
                    .group(group.clone())
                    .w_full()
                    .gap(px(10.))
                    .items_start()
                    .py(px(7.))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        if let Some(day) = day {
                            page.update(cx, |page, cx| page.open_timeline_day(day, cx));
                        }
                    })
                    .child(div().flex_none().pt(px(2.)).child(ui::icon(
                        item.icon,
                        px(13.),
                        lb.text_secondary,
                    )))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .line_clamp(2)
                                    .text_size(ty::BODY)
                                    .text_color(lb.text)
                                    .group_hover(group, |s| s.underline())
                                    .child(item.title),
                            )
                            .when_some(item.detail.filter(|d| !d.is_empty()), |this, detail| {
                                this.child(
                                    div()
                                        .line_clamp(2)
                                        .text_size(ty::SECONDARY)
                                        .text_color(lb.supporting)
                                        .child(detail),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_none()
                            .items_end()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(ty::SECONDARY)
                                    .text_color(lb.supporting)
                                    .child(short_date(item.date, now)),
                            )
                            .child(
                                div()
                                    .text_size(ty::CAPTION)
                                    .text_color(lb.text_tertiary)
                                    .child(item.source),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        let expanded = self.shows_all_recent_work;
        Some(
            v_flex()
                .w_full()
                .child(
                    section_heading(lokalbot_i18n::tr("Timeline work"), Some(total), None, cx)
                        .pb(px(2.)),
                )
                .child(profile::divided(rows, cx))
                .when(hidden > 0, |this| {
                    this.child(div().pt(px(6.)).child(more_link(
                        "project-work-more",
                        model::show_all(expanded, total),
                        |page| page.shows_all_recent_work = !page.shows_all_recent_work,
                        cx,
                    )))
                })
                .into_any_element(),
        )
    }

    fn meetings(
        &self,
        project: &ProjectProfile,
        title: &str,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if project.meetings.is_empty() {
            return None;
        }
        let lb = cx.lb().clone();
        let total = project.meetings.len();
        let hidden = hidden_count(total, model::VISIBLE_MEETINGS);
        let shown = if self.shows_all_meetings {
            total
        } else {
            model::VISIBLE_MEETINGS
        };
        let rows: Vec<AnyElement> = project
            .meetings
            .iter()
            .take(shown)
            .enumerate()
            .map(|(index, meeting)| {
                let id = meeting.id;
                let mention = project
                    .mentions
                    .iter()
                    .find(|m| m.meeting_id == id)
                    .cloned();
                let seek = mention.as_ref().and_then(|m| m.seek);
                let hover: SharedString = mention
                    .as_ref()
                    .map(|m| m.text.clone())
                    .unwrap_or_else(|| meeting.title.clone())
                    .into();
                let group: SharedString = format!("project-meeting-{index}").into();
                let open_page = cx.entity();
                let play_page = cx.entity();
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .items_start()
                    .py(px(7.))
                    .child(
                        v_flex()
                            .id(("project-meeting", index))
                            .group(group.clone())
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ty::BODY)
                                    .text_color(lb.text)
                                    .group_hover(group, |s| s.underline())
                                    .child(meeting.title.clone()),
                            )
                            .when_some(mention.clone(), |this, mention| {
                                this.child(
                                    div()
                                        .text_size(ty::SECONDARY)
                                        .text_color(lb.supporting)
                                        .line_clamp(2)
                                        .child(mention.text),
                                )
                            })
                            .tooltip(move |window, cx| {
                                Tooltip::new(hover.clone()).build(window, cx)
                            })
                            .on_click(move |_, _, cx| {
                                open_page.update(cx, |page, cx| page.open_meeting(id, seek, cx))
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_none()
                            .items_end()
                            .child(
                                div()
                                    .text_size(ty::SECONDARY)
                                    .text_color(lb.supporting)
                                    .child(short_date(meeting.started_at, now)),
                            )
                            .when_some(mention.zip(seek), |this, (mention, seek)| {
                                this.child(action_row::play_time(
                                    ("project-meeting-play", index),
                                    seek,
                                    Some(mention.text.into()),
                                    move |_, cx| {
                                        play_page.update(cx, |page, cx| {
                                            page.open_meeting(id, Some(seek), cx)
                                        })
                                    },
                                    cx,
                                ))
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        let expanded = self.shows_all_meetings;
        Some(
            v_flex()
                .w_full()
                .child(section_heading(title.to_string(), Some(total), None, cx).pb(px(2.)))
                .child(profile::divided(rows, cx))
                .when(hidden > 0, |this| {
                    this.child(div().pt(px(6.)).child(more_link(
                        "project-meetings-more",
                        model::show_all(expanded, total),
                        |page| page.shows_all_meetings = !page.shows_all_meetings,
                        cx,
                    )))
                })
                .into_any_element(),
        )
    }

    fn suggestion_card(
        &self,
        project: &ProjectProfile,
        home: Option<&Home>,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lb = cx.lb().clone();
        let page = cx.entity();
        let mut answers: Vec<AnyElement> = Vec::new();
        match home {
            Some(home) => {
                let add_page = page.clone();
                let (name, target) = (project.name.clone(), home.tracked_id);
                answers.push(
                    Button::new("project-add-to-home")
                        .primary()
                        .label(fill(lokalbot_i18n::tr("Add to %@"), &[&home.name]))
                        .on_click(move |_, _, cx| {
                            add_page.update(cx, |page, cx| page.add_name(&name, target, cx))
                        })
                        .into_any_element(),
                );
                let track_page = page.clone();
                let name = project.name.clone();
                answers.push(
                    Button::new("project-track")
                        .outline()
                        .label(lokalbot_i18n::tr("Track as its own project"))
                        .on_click(move |_, _, cx| {
                            track_page.update(cx, |page, cx| page.track(&name, Vec::new(), cx))
                        })
                        .into_any_element(),
                );
            }
            None => {
                let track_page = page.clone();
                let name = project.name.clone();
                answers.push(
                    Button::new("project-track")
                        .primary()
                        .label(lokalbot_i18n::tr("Track"))
                        .on_click(move |_, _, cx| {
                            track_page.update(cx, |page, cx| page.track(&name, Vec::new(), cx))
                        })
                        .into_any_element(),
                );
                if !self.curation.tracked.is_empty() {
                    let add_page = page.clone();
                    let name = project.name.clone();
                    let tracked = self.curation.tracked.clone();
                    answers.push(
                        Button::new("project-add-to")
                            .outline()
                            .label(lokalbot_i18n::tr("Add to a project"))
                            .dropdown_caret(true)
                            .dropdown_menu(move |menu, _, _| {
                                add_name_items(menu, &add_page, &name, &tracked)
                            })
                            .into_any_element(),
                    );
                }
            }
        }
        let hide_page = page.clone();
        let hide_project = project.clone();
        answers.push(
            Button::new("project-hide")
                .ghost()
                .label(lokalbot_i18n::tr("Not a project"))
                .on_click(move |_, _, cx| {
                    let project = hide_project.clone();
                    hide_page.update(cx, |page, cx| page.hide_suggestion(&project, cx))
                })
                .into_any_element(),
        );
        let notes: Vec<AnyElement> = if project.kind == ProjectKind::SuggestedReview {
            project
                .review_notes
                .iter()
                .enumerate()
                .map(|(index, note)| review_note(index, note, now, cx))
                .collect()
        } else {
            Vec::new()
        };
        SectionPanelLead::new("project-suggestion")
            .child(
                v_flex()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        div()
                            .w_full()
                            .text_size(ty::PANEL_TITLE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(lb.text)
                            .child(ui::text::paragraph(model::suggestion_title(project, now))),
                    )
                    .children(notes)
                    .child(
                        div()
                            .w_full()
                            .text_size(ty::BODY)
                            .text_color(lb.supporting)
                            .child(ui::text::paragraph(model::suggestion_reason(home))),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(px(8.))
                            .pt(px(4.))
                            .items_center()
                            .children(answers),
                    ),
            )
            .into_any_element()
    }

    fn time(&self, project: &ProjectProfile, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        let today = lokalbot_core::time::local_day(Utc::now());
        let days = model::days(&project.days, today);
        let source: SharedString = model::time_source(project).into();
        let bars = h_flex()
            .w_full()
            .items_end()
            .gap(px(6.))
            .pt(px(4.))
            .children(days.iter().enumerate().map(|(index, day)| {
                let label: SharedString = model::day_time(day).into();
                let height = (46. * model::fraction(day, &days)).max(2.);
                let fill = if day.is_today {
                    lb.accent_fill
                } else {
                    lb.accent_fill.opacity(0.4)
                };
                v_flex()
                    .id(("project-day", index))
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(20.))
                            .h(px(height))
                            .rounded(px(2.))
                            .bg(fill),
                    )
                    .child(
                        div()
                            .text_size(ty::SMALL)
                            .text_color(lb.text_secondary)
                            .child(model::weekday_letter(day.date)),
                    )
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            }));
        let mut windows: Vec<AnyElement> = project
            .windows
            .iter()
            .take(model::VISIBLE_WINDOWS)
            .map(|window| {
                time_row(
                    window.app.clone(),
                    Some(window.title.clone()),
                    model::duration(window.seconds),
                    false,
                    cx,
                )
            })
            .collect();
        if let Some((count, seconds)) = model::rest(project) {
            windows.push(time_row(
                model::more_windows(count),
                None,
                model::duration(seconds),
                true,
                cx,
            ));
        }
        side_block(lokalbot_i18n::tr("Last 7 days"), None, cx)
            .child(
                div()
                    .id("project-time-total")
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(lb.text)
                    .child(model::duration(project.week_seconds))
                    .tooltip(move |window, cx| Tooltip::new(source.clone()).build(window, cx)),
            )
            .child(bars)
            .when(!windows.is_empty(), |this| {
                this.child(div().pt(px(6.)).child(profile::divided(windows, cx)))
            })
            .into_any_element()
    }

    fn people(&self, project: &ProjectProfile, cx: &mut Context<Self>) -> AnyElement {
        let lb = cx.lb().clone();
        side_block(lokalbot_i18n::tr("People"), None, cx)
            .child(
                v_flex()
                    .w_full()
                    .gap(px(2.))
                    .children(project.people.iter().enumerate().map(|(index, name)| {
                        let data = self.data.clone();
                        let target = lokalbot_core::people::person_id_for_name(name);
                        let group: SharedString = format!("project-person-{index}").into();
                        h_flex()
                            .id(("project-person", index))
                            .group(group.clone())
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .py(px(3.))
                            .cursor_pointer()
                            .child(ui::avatar(
                                initials(name),
                                profile::name_tint(name, cx),
                                px(22.),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(ty::BODY)
                                    .text_color(lb.text)
                                    .group_hover(group, |s| s.underline())
                                    .child(name.clone()),
                            )
                            .on_click(move |_, _, cx| {
                                let target = target.clone();
                                data.update(cx, |data, cx| data.open_person(target, cx));
                            })
                    })),
            )
            .into_any_element()
    }

    fn names(
        &self,
        project: &ProjectProfile,
        settling: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lb = cx.lb().clone();
        let chips = std::iter::once(&project.name)
            .chain(&project.other_names)
            .map(|name| label_chip(name.clone(), false, true, cx));
        let edit: AnyElement = if settling {
            div()
                .text_size(ty::SECONDARY)
                .text_color(lb.text_tertiary)
                .child(lokalbot_i18n::tr("Edit names…"))
                .into_any_element()
        } else {
            let page = cx.entity();
            let project = project.clone();
            profile::link(
                "project-edit-names",
                lokalbot_i18n::tr("Edit names…"),
                move |window, cx| {
                    let project = project.clone();
                    page.update(cx, |page, cx| page.edit_names(&project, window, cx))
                },
                cx,
            )
            .into_any_element()
        };
        let rules: Vec<AnyElement> = project
            .rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let page = cx.entity();
                let rule_id = rule.id;
                let text = match rule.app.as_deref() {
                    Some(app) if !app.is_empty() => format!("{app}: {}", rule.value),
                    _ => rule.value.clone(),
                };
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(text),
                    )
                    .child(
                        div()
                            .id(("project-remove-rule", index))
                            .flex_none()
                            .cursor_pointer()
                            .child(ui::icon(Ico::Close, px(11.), lb.text_tertiary))
                            .on_click(move |_, _, cx| {
                                page.update(cx, |page, cx| page.remove_rule(rule_id, cx))
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        side_block(lokalbot_i18n::tr("Names"), None, cx)
            .child(h_flex().w_full().flex_wrap().gap(px(6.)).children(chips))
            .when(!rules.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .gap(px(4.))
                        .pt(px(6.))
                        .child(
                            div()
                                .text_size(ty::CAPTION)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(lb.text_secondary)
                                .child(lokalbot_i18n::tr("Timeline rules")),
                        )
                        .children(rules),
                )
            })
            .child(div().pt(px(2.)).child(edit))
            .into_any_element()
    }
}

struct RecentWorkItem {
    day_key: String,
    date: DateTime<Utc>,
    icon: Ico,
    source: String,
    title: String,
    detail: Option<String>,
}

fn recent_work_items(project: &ProjectProfile) -> Vec<RecentWorkItem> {
    let mut items = Vec::new();
    for work in &project.agent_work {
        let mut details = Vec::new();
        if let Some(branch) = work.branch.as_deref().filter(|b| !b.is_empty()) {
            details.push(branch.to_string());
        }
        if work.commits > 0 {
            details.push(if work.commits == 1 {
                "1 commit".into()
            } else {
                format!("{} commits", work.commits)
            });
        }
        if !work.opened_pull_requests.is_empty() {
            details.push(if work.opened_pull_requests.len() == 1 {
                "1 PR opened".into()
            } else {
                format!("{} PRs opened", work.opened_pull_requests.len())
            });
        }
        if work.merged_pull_requests > 0 {
            details.push(format!("{} merged", work.merged_pull_requests));
        }
        if details.is_empty()
            && let Some(prompt) = work.prompts.first()
        {
            details.push(prompt.clone());
        }
        items.push(RecentWorkItem {
            day_key: work.day_key.clone(),
            date: work.date,
            icon: Ico::Terminal,
            source: work.agent.clone(),
            title: work.title.clone(),
            detail: (!details.is_empty()).then(|| details.join(" · ")),
        });
    }
    for entry in &project.digest_entries {
        let icon = match entry.kind {
            ProjectDigestKind::FocusBlock | ProjectDigestKind::Highlight => Ico::FileText,
            ProjectDigestKind::Decision => Ico::Check,
            ProjectDigestKind::Blocker => Ico::TriangleAlert,
            ProjectDigestKind::FollowUp => Ico::CornerDownRight,
        };
        items.push(RecentWorkItem {
            day_key: entry.day_key.clone(),
            date: entry.date,
            icon,
            source: lokalbot_i18n::tr("Day digest").to_string(),
            title: entry.title.clone().unwrap_or_else(|| entry.text.clone()),
            detail: entry.title.as_ref().map(|_| entry.text.clone()),
        });
    }
    for session in &project.work_sessions {
        let duration = model::duration(session.duration);
        let apps = session.apps.join(", ");
        let detail = if apps.is_empty() {
            duration
        } else {
            format!("{apps} · {duration}")
        };
        items.push(RecentWorkItem {
            day_key: session.day_key.clone(),
            date: session.start,
            icon: Ico::Clock,
            source: lokalbot_i18n::tr(if session.is_assigned {
                "Assigned session"
            } else {
                "Timeline"
            })
            .to_string(),
            title: session.title.clone(),
            detail: Some(detail),
        });
    }
    for moment in &project.screen_moments {
        if !moment.is_saved && moment.excerpt.is_empty() {
            continue;
        }
        items.push(RecentWorkItem {
            day_key: moment.day_key.clone(),
            date: moment.timestamp,
            icon: if moment.is_saved {
                Ico::Bookmark
            } else {
                Ico::Image
            },
            source: lokalbot_i18n::tr(if moment.is_saved {
                "Saved moment"
            } else {
                "Screen context"
            })
            .to_string(),
            title: moment.excerpt.clone(),
            detail: (!moment.app.is_empty()).then(|| moment.app.clone()),
        });
    }
    items
}

fn review_note(index: usize, note: &ReviewNote, now: DateTime<Utc>, cx: &App) -> AnyElement {
    let lb = cx.lb();
    h_flex()
        .w_full()
        .gap(px(8.))
        .items_start()
        .px(px(12.))
        .py(px(9.))
        .rounded(px(8.))
        .bg(lb.group_fill)
        .child(
            div()
                .pt(px(2.))
                .child(sparkle(("project-review-sparkle", index), cx)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .w_full()
                        .text_size(ty::BODY)
                        .text_color(lb.text)
                        .child(ui::text::paragraph(note.status.clone())),
                )
                .child(
                    div()
                        .text_size(ty::SECONDARY)
                        .text_color(lb.text_secondary)
                        .child(model::review_citation(&note.last_active_day, now)),
                ),
        )
        .into_any_element()
}

fn time_row(
    title: String,
    detail: Option<String>,
    time: String,
    quiet: bool,
    cx: &App,
) -> AnyElement {
    let lb = cx.lb();
    h_flex()
        .w_full()
        .gap(px(8.))
        .items_start()
        .py(px(5.))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(if quiet { ty::SECONDARY } else { ty::BODY })
                        .text_color(if quiet { lb.text_secondary } else { lb.text })
                        .child(title),
                )
                .when_some(detail.filter(|d| !d.is_empty()), |this, detail| {
                    this.child(
                        div()
                            .truncate()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(detail),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .text_size(ty::SECONDARY)
                .text_color(lb.text_secondary)
                .child(time),
        )
        .into_any_element()
}
