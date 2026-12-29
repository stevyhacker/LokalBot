mod due;
mod list;
mod thread;

pub(crate) use due::{DueLabel, DueTone, due_text, is_explicit_date, weekday_date};
pub(crate) use list::{ListRowStyle, OnRowAction, OnRowClick, OnStatus, hand_off_items, list_row};

pub(crate) use thread::{
    ThreadRowOptions, open_in_label, open_meeting, suggests_completion, thread_row,
};

use crate::i18n::h_flex;
use crate::ui::Pressable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, white,
};
use lokalbot_core::ActionStatus;

use super::{Ico, icon};
use crate::theme::{LbThemeExt as _, metric, ty};

pub fn status_toggle(
    id: impl Into<ElementId>,
    status: ActionStatus,
    mixed: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let lb = cx.lb();
    let size = metric::ACTION_TOGGLE;
    let done = status == ActionStatus::Done && !mixed;
    let tooltip: SharedString = if done {
        lokalbot_i18n::tr("Reopen action").into()
    } else {
        lokalbot_i18n::tr("Mark action done").into()
    };
    let hover_ring = lb.accent_text;
    div()
        .id(id)
        .flex_none()
        .size(size)
        .mt(px(1.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .pressable()
        .when(done, |this| {
            this.bg(lb.accent_fill)
                .child(icon(Ico::Check, px(12.), white()))
        })
        .when(!done, |this| {
            this.border_color(lb.text_secondary)
                .border(px(1.5))
                .hover(move |s| s.border_color(hover_ring))
                .when(mixed, |this| {
                    this.child(
                        div()
                            .w(px(8.))
                            .h(px(1.5))
                            .rounded_full()
                            .bg(lb.text_secondary),
                    )
                })
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub fn short_stamp(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total % 3600) / 60,
            total % 60
        )
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    Opens,
    Plays,
}

pub fn evidence_time(
    id: impl Into<ElementId>,
    seconds: f64,
    excerpt: Option<SharedString>,
    evidence: Evidence,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let lb = cx.lb();
    let hover = lb.accent_wash;
    let stamp = short_stamp(seconds);
    let (glyph, size, fallback) = match evidence {
        Evidence::Plays => (
            Ico::Play,
            px(10.),
            lokalbot_i18n::mac("Play from %@", &[&stamp]),
        ),
        Evidence::Opens => (
            Ico::MessageSquareQuote,
            px(13.),
            lokalbot_i18n::format("Jump to evidence at {stamp}", &[("stamp", stamp.clone())]),
        ),
    };
    let tooltip: SharedString = excerpt
        .filter(|e| !e.trim().is_empty())
        .map(|e| SharedString::from(format!("“{}”", e.trim())))
        .unwrap_or_else(|| fallback.into());
    h_flex()
        .id(id)
        .flex_none()
        .h(px(20.))
        .gap(px(4.))
        .items_center()
        .px(px(4.))
        .rounded(px(5.))
        .pressable()
        .hover(move |style| style.bg(hover))
        .text_size(ty::SECONDARY)
        .text_color(lb.accent_text)
        .child(icon(glyph, size, lb.accent_text))
        .child(stamp)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub fn meta_text(text: impl Into<SharedString>, color: gpui_kit::Hsla) -> Div {
    div()
        .flex_none()
        .text_size(ty::SECONDARY)
        .text_color(color)
        .child(text.into())
}

pub fn meta_link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    leading: Option<Ico>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let color = cx.lb().supporting;
    let hover = cx.lb().accent_text;
    h_flex()
        .id(id)
        .min_w_0()
        .gap(px(4.))
        .items_center()
        .text_size(ty::SECONDARY)
        .text_color(color)
        .pressable()
        .hover(move |style| style.underline().text_color(hover))
        .when_some(leading, |this, name| this.child(icon(name, px(13.), color)))
        .child(div().min_w_0().truncate().child(text.into()))
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub fn options_menu(
    id: impl Into<ElementId>,
    build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    Button::new(id)
        .ghost()
        .small()
        .icon(Ico::Ellipsis)
        .tooltip(lokalbot_i18n::tr("Options"))
        .dropdown_menu(build)
}

pub fn action_row(
    toggle: impl IntoElement,
    text: impl Into<SharedString>,
    done: bool,
    meta: Vec<AnyElement>,
    evidence: Option<AnyElement>,
    menu: impl IntoElement,
    cx: &App,
) -> Div {
    action_row_with(
        toggle,
        div().child(text.into()).into_any_element(),
        done,
        meta,
        evidence,
        menu,
        cx,
    )
}

pub fn action_row_with(
    toggle: impl IntoElement,
    text: AnyElement,
    done: bool,
    meta: Vec<AnyElement>,
    evidence: Option<AnyElement>,
    menu: impl IntoElement,
    cx: &App,
) -> Div {
    let lb = cx.lb();
    h_flex()
        .w_full()
        .items_start()
        .gap(px(10.))
        .py(metric::ROW_VERTICAL_PADDING)
        .child(toggle)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(ty::BODY)
                        .line_height(px(20.))
                        .text_color(if done { lb.text_secondary } else { lb.text })
                        .when(done, |this| this.line_through())
                        .child(text),
                )
                .when(!meta.is_empty(), |this| {
                    this.child(
                        h_flex()
                            .flex_wrap()
                            .gap_x(px(8.))
                            .gap_y(px(2.))
                            .items_center()
                            .children(meta),
                    )
                }),
        )
        .children(evidence)
        .child(div().flex_none().mt(px(-2.)).child(menu))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{reference, thread};
    use chrono::NaiveDate;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, d).unwrap()
    }

    #[test]
    fn due_dates_read_red_when_passed_and_amber_within_the_week() {
        let today = day(20);
        assert_eq!(DueTone::of(Some(day(19)), true, today), DueTone::Overdue);
        assert_eq!(DueTone::of(Some(day(20)), true, today), DueTone::Soon);
        assert_eq!(DueTone::of(Some(day(27)), true, today), DueTone::Soon);
        assert_eq!(DueTone::of(Some(day(28)), true, today), DueTone::Calm);
        assert_eq!(DueTone::of(None, true, today), DueTone::Calm);
        assert_eq!(DueTone::of(Some(day(1)), false, today), DueTone::Calm);
    }

    #[test]
    fn a_thread_is_late_while_any_meeting_still_has_it_open() {
        let tone = |thread| DueLabel::of_thread(thread, day(20)).map(|label| label.tone);
        let open = thread(vec![
            reference("a", ActionStatus::Done, true, Some(day(10)), 12),
            reference("a", ActionStatus::Open, true, Some(day(10)), 11),
        ]);
        assert_eq!(tone(&open), Some(DueTone::Overdue));
        let deferred = thread(vec![reference(
            "b",
            ActionStatus::Deferred,
            true,
            Some(day(10)),
            11,
        )]);
        assert_eq!(tone(&deferred), Some(DueTone::Calm));
    }

    #[test]
    fn play_times_drop_the_hour_until_there_is_one() {
        assert_eq!(short_stamp(24.9), "0:24");
        assert_eq!(short_stamp(605.0), "10:05");
        assert_eq!(short_stamp(3903.0), "1:05:03");
        assert_eq!(short_stamp(-3.0), "0:00");
        assert_eq!(short_stamp(f64::NAN), "0:00");
    }
}
