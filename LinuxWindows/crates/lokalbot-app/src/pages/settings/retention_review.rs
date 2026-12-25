use chrono::{Local, Utc};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use lokalbot_core::retention::{RetentionReport, RetentionReview, RetentionReviewError};

use super::models::size_label;
use super::{SettingsPage, sync_slider};
use crate::i18n::h_flex;
use crate::theme::{LbThemeExt as _, ty};
use crate::ui::controls;

pub fn needs_review(current_days: u32, current_forever: bool, days: u32, forever: bool) -> bool {
    days < current_days || (current_forever && !forever)
}

fn local_date_time(at: chrono::DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format_localized(
            lokalbot_i18n::date_pattern("%b %-d, %Y, %-I:%M %p"),
            lokalbot_i18n::date_locale(),
        )
        .to_string()
}

fn outcome_text(
    nothing_expired: bool,
    report: &RetentionReport,
) -> (Option<String>, Option<String>) {
    if report.failures.is_empty() {
        let message = if nothing_expired {
            lokalbot_i18n::tr("Nothing needed to be deleted.")
        } else {
            lokalbot_i18n::tr("Retention updated. Reviewed cleanup completed.")
        };
        (Some(message.to_string()), None)
    } else {
        (
            None,
            Some(format!(
                "{}\n{}",
                lokalbot_i18n::format(
                    "Retention updated; {0} moments could not be fully cleaned up.",
                    &[("0", format!("{}", report.failures.len()))],
                ),
                report.failures.join("\n")
            )),
        )
    }
}

impl SettingsPage {
    pub(super) fn propose_retention(
        &mut self,
        days: u32,
        forever: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.data.read(cx).settings.clone();
        if needs_review(
            settings.retention_days,
            settings.keep_ocr_text_forever,
            days,
            forever,
        ) {
            self.load_retention_review(days, forever, None, window, cx);
        } else {
            self.retention_draft = None;
            self.update_settings(
                move |s| {
                    s.retention_days = days;
                    s.keep_ocr_text_forever = forever;
                },
                cx,
            );
        }
    }

    pub(super) fn load_retention_review(
        &mut self,
        days: u32,
        forever: bool,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let library = self.data.read(cx).library.clone();
        cx.spawn_in(window, async move |this, cx| {
            let review = cx
                .background_spawn(async move {
                    library.retention_review(days, forever, Utc::now(), true)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match review {
                Ok(review) => {
                    this.retention_error = None;
                    this.retention_completion = None;
                    if review.is_empty() {
                        this.apply_retention_review(review, window, cx);
                    } else {
                        open_sheet(cx.entity(), review, error, window, cx);
                    }
                }
                Err(err) => {
                    this.retention_error = Some(format!("{err:#}"));
                    this.reset_retention_draft(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn reset_retention_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.retention_draft = None;
        let days = self.data.read(cx).settings.retention_days;
        sync_slider(&self.retention_slider, days as f32, window, cx);
        cx.notify();
    }

    fn apply_retention_review(
        &mut self,
        review: RetentionReview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let library = self.data.read(cx).library.clone();
        let (days, forever) = (review.days, review.keep_text_forever);
        let nothing_expired = review.is_empty();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { library.apply_retention_review(&review, Utc::now()) },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(report) => {
                    let (completion, error) = outcome_text(nothing_expired, &report);
                    this.retention_completion = completion;
                    this.retention_error = error;
                    this.retention_draft = None;
                    this.update_settings(
                        move |s| {
                            s.retention_days = days;
                            s.keep_ocr_text_forever = forever;
                        },
                        cx,
                    );
                    this.data
                        .update(cx, |data, cx| data.mark_library_changed(cx));
                    cx.notify();
                }
                Err(err) if err.downcast_ref::<RetentionReviewError>().is_some() => {
                    let message = lokalbot_i18n::tr(
                        "The cleanup scope changed. Review the updated counts before applying it.",
                    );
                    this.load_retention_review(
                        days,
                        forever,
                        Some(message.to_string()),
                        window,
                        cx,
                    );
                }
                Err(err) => {
                    this.retention_error = Some(format!("{err:#}"));
                    this.reset_retention_draft(window, cx);
                }
            });
        })
        .detach();
    }
}

fn review_rows(review: &RetentionReview) -> Vec<(&'static str, String)> {
    let mut rows: Vec<(&'static str, String)> = [
        ("Images to remove", review.pixel_count()),
        ("Text records to remove", review.text_count()),
        ("Search vectors to remove", review.vector_count()),
        ("Screen metadata records to clear", review.metadata_count()),
        ("Activity titles to clear", review.activity_titles.len()),
        (
            "Coding agent records to remove",
            review.coding_agent_bursts.len(),
        ),
        ("Saved moments preserved", review.saved_count),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(label, count)| (label, lokalbot_i18n::number(count)))
    .collect();
    if review.bytes > 0 {
        rows.push(("Image space recovered", size_label(review.bytes)));
    }
    rows
}

fn open_sheet(
    page: Entity<SettingsPage>,
    review: RetentionReview,
    error: Option<String>,
    window: &mut Window,
    cx: &mut Context<SettingsPage>,
) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let lb = cx.lb().clone();
        let policy = lokalbot_i18n::format(
            "Keep images and activity titles for {0} days. {1}",
            &[
                ("0", format!("{}", review.days)),
                (
                    "1",
                    if review.keep_text_forever {
                        lokalbot_i18n::tr("Keep unsaved screen text and metadata indefinitely.")
                    } else {
                        lokalbot_i18n::tr(
                            "Delete unsaved screen text, metadata, and search vectors on the same schedule.",
                        )
                    }
                    .to_string(),
                ),
            ],
        );
        let rows = review_rows(&review);
        let range = review.oldest().zip(review.newest()).map(|(first, last)| {
            lokalbot_i18n::format(
                "Affected captures: {0} – {1}",
                &[("0", local_date_time(first)), ("1", local_date_time(last))],
            )
        });
        let apply_page = page.clone();
        let cancel_page = page.clone();
        let approved = review.clone();
        dialog
            .w(px(520.))
            .close_button(false)
            .overlay_closable(false)
            .keyboard(false)
            .title(
                div()
                    .text_size(ty::COLUMN_TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(lokalbot_i18n::tr("Review retention change")),
            )
            .child(
                v_flex()
                    .gap(px(12.))
                    .text_size(ty::BODY)
                    .child(crate::ui::text::paragraph(policy))
                    .child(v_flex().gap(px(6.)).children(rows.into_iter().map(|(label, value)| {
                        h_flex()
                            .gap(px(28.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(lb.text)
                                    .child(lokalbot_i18n::tr(label)),
                            )
                            .child(div().text_color(lb.text_secondary).child(value))
                    })))
                    .children(range.map(|range| {
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(range))
                    }))
                    .child(
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.text_secondary)
                            .child(crate::ui::text::paragraph(lokalbot_i18n::tr(
                                "Cleanup cannot be undone. The policy stays unchanged until you apply this review. Failed deletions remain visible and can be retried.",
                            ))),
                    )
                    .children(error.clone().map(|error| {
                        div()
                            .text_size(ty::SECONDARY)
                            .text_color(lb.attention_text)
                            .child(crate::ui::text::paragraph(SharedString::from(error)))
                    })),
            )
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        controls::bordered("retention-cancel", lokalbot_i18n::tr("Cancel"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                cancel_page.update(cx, |page, cx| {
                                    page.reset_retention_draft(window, cx)
                                });
                            }),
                    )
                    .child(
                        Button::new("retention-apply")
                            .danger()
                            .label(lokalbot_i18n::tr("Apply policy and cleanup"))
                            .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let approved = approved.clone();
                            apply_page.update(cx, |page, cx| {
                                page.apply_retention_review(approved, window, cx)
                            });
                        }),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_that_deletes_needs_a_review() {
        assert!(needs_review(14, false, 7, false));
        assert!(needs_review(14, true, 14, false));
        assert!(!needs_review(14, false, 30, false));
        assert!(!needs_review(14, false, 14, true));
        assert!(!needs_review(14, true, 30, true));
    }

    #[test]
    fn the_review_lists_only_what_it_changes() {
        let mut review = RetentionReview {
            days: 7,
            keep_text_forever: false,
            reviewed_at: Utc::now(),
            candidates: Vec::new(),
            saved_count: 0,
            bytes: 0,
            activity_titles: Vec::new(),
            coding_agent_bursts: vec![("a".into(), Utc::now())],
        };
        assert_eq!(
            review_rows(&review),
            vec![("Coding agent records to remove", "1".to_string())]
        );
        review.saved_count = 2;
        review.bytes = 4096;
        let labels: Vec<&str> = review_rows(&review)
            .iter()
            .map(|(label, _)| *label)
            .collect();
        assert_eq!(
            labels,
            [
                "Coding agent records to remove",
                "Saved moments preserved",
                "Image space recovered"
            ]
        );
    }

    #[test]
    fn failures_keep_the_policy_message_and_list_what_stayed() {
        let (completion, error) = outcome_text(false, &RetentionReport::default());
        assert!(completion.is_some() && error.is_none());
        let (nothing, _) = outcome_text(true, &RetentionReport::default());
        assert_eq!(nothing.as_deref(), Some("Nothing needed to be deleted."));
        let (completion, error) = outcome_text(
            false,
            &RetentionReport {
                failures: vec!["Moment 4: gone".into()],
                ..RetentionReport::default()
            },
        );
        assert!(completion.is_none());
        assert!(error.unwrap().contains("Moment 4: gone"));
    }
}
