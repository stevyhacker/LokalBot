pub mod action_row;
pub mod answer_text;
pub mod citations;
pub mod controls;
pub mod home_focus;
pub mod markdown_view;
pub mod profile;
pub mod result_row;
pub mod rule_list;
pub mod screen_thumbnail;
pub mod section_panel;
pub mod segmented_tabs;
pub mod settings_row;
pub mod shortcut_field;
pub mod side_column;
pub mod split;
pub mod text;
pub mod waveform;

use crate::i18n::h_flex;
pub use gpui_kit::assets::IconName as Ico;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, v_flex};
use gpui_kit::{
    App, BoxShadow, Div, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, div, px,
};

use crate::theme::{LbThemeExt as _, focus_ring, metric, ty};

pub trait Pressable: StatefulInteractiveElement + Styled {
    fn pressable(self) -> Self {
        self.role(Role::Button)
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.shadow(focus_shadow()))
            .cursor_pointer()
    }
}

impl<T: StatefulInteractiveElement + Styled> Pressable for T {}

pub fn focus_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(0.), focus_ring())
            .spread_radius(px(2.))
            .inset(),
    ]
}

pub fn icon(name: Ico, size: Pixels, color: Hsla) -> Icon {
    Icon::new(name).size(size).text_color(color)
}

pub fn grouped_surface(cx: &App) -> Div {
    let lb = cx.lb();
    div()
        .rounded(metric::GROUP_RADIUS)
        .bg(lb.group_fill)
        .border_1()
        .border_color(lb.group_stroke)
}

pub fn panel(cx: &App) -> Div {
    grouped_surface(cx).p(metric::PANEL_PADDING)
}

pub fn status_surface(tint: Hsla, cx: &App) -> Div {
    let lb = cx.lb();
    div()
        .rounded(metric::GROUP_RADIUS)
        .bg(lb.status_fill(tint))
        .border_1()
        .border_color(lb.status_stroke(tint))
}

pub fn notice(text: impl Into<SharedString>, cx: &App) -> Div {
    let lb = cx.lb();
    h_flex()
        .w_full()
        .items_start()
        .gap(px(9.))
        .px(px(12.))
        .py(px(9.))
        .rounded(metric::GROUP_RADIUS)
        .bg(lb.status_fill(lb.attention))
        .border_1()
        .border_color(lb.status_stroke(lb.attention))
        .text_size(ty::SECONDARY)
        .line_height(px(18.))
        .child(
            div()
                .h(px(18.))
                .flex_none()
                .flex()
                .items_center()
                .child(icon(Ico::TriangleAlert, px(14.), lb.attention_text)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(lb.text)
                .child(text::paragraph(text)),
        )
}

pub fn stat_chip(
    icon_name: Ico,
    value: impl Into<SharedString>,
    label: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let lb = cx.lb();
    h_flex()
        .gap_1p5()
        .items_center()
        .px(px(10.))
        .py(px(5.))
        .rounded_full()
        .bg(lb.chip_fill)
        .text_size(ty::SECONDARY)
        .child(icon(icon_name, px(13.), lb.text_secondary))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(lb.text)
                .child(value.into()),
        )
        .child(div().text_color(lb.text_secondary).child(label.into()))
}

pub fn status_dot(color: Hsla, size: Pixels) -> Div {
    div().size(size).flex_none().rounded_full().bg(color)
}

pub fn icon_tile(name: Ico, tint: Hsla, size: Pixels) -> Div {
    div()
        .size(size)
        .flex_none()
        .rounded(size * 0.26)
        .bg(tint.opacity(0.12))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, size * 0.5, tint))
}

pub fn empty_state(
    icon_name: Ico,
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let lb = cx.lb();
    v_flex()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .text_center()
        .child(icon(icon_name, px(30.), lb.text_tertiary))
        .child(
            div()
                .text_size(ty::COLUMN_TITLE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(lb.text)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_size(ty::BODY)
                .text_color(lb.text_secondary)
                .child(text::paragraph(message)),
        )
}

pub fn search_field(state: &Entity<InputState>, cx: &App) -> Input {
    Input::new(state)
        .cleanable(true)
        .prefix(icon(Ico::Search, px(14.), cx.lb().text_secondary))
}

pub fn bulleted(content: impl IntoElement, line_height: Pixels, cx: &App) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(9.))
        .child(
            div()
                .h(line_height)
                .flex_none()
                .flex()
                .items_center()
                .child(status_dot(cx.lb().text_secondary, px(4.))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_height(line_height)
                .child(content),
        )
}

pub fn divider(cx: &App) -> Div {
    div().h(px(1.)).w_full().bg(cx.lb().separator)
}

pub fn link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let color = cx.lb().accent_text;
    div()
        .id(id)
        .pressable()
        .text_color(color)
        .hover(|style| style.underline())
        .child(label.into())
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub fn avatar(initials: impl Into<SharedString>, tint: Hsla, size: Pixels) -> Div {
    div()
        .size(size)
        .flex_none()
        .rounded_full()
        .bg(tint.opacity(0.16))
        .border_1()
        .border_color(tint.opacity(0.28))
        .flex()
        .items_center()
        .justify_center()
        .text_size(size * 0.38)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tint)
        .child(initials.into())
}
