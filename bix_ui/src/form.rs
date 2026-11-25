//! The pieces of a page's forms, the same on every screen: a card, its heading, a labelled
//! field, the badge and title of a card that leads somewhere, a search box and a state's pill.

use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, Disableable, Icon, Sizable, input::Input},
    *,
};

pub fn card(cx: &App) -> Div {
    div().flex().flex_col().gap_4().p_6().bg(cx.theme().background).border_1().border_color(crate::estilo::theme::edge(cx)).rounded_xl().min_w_0()
}

pub fn heading(title: impl Into<SharedString>, subtitle: impl Into<SharedString>, cx: &App) -> Div {
    let title: SharedString = title.into();
    let subtitle: SharedString = subtitle.into();
    div().flex().flex_col().gap_2().child(div().font_semibold().text_lg().child(title)).child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))
}

pub fn field(label: impl Into<SharedString>, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    div().flex().flex_col().gap_2().flex_1().min_w_0().child(div().text_sm().text_color(cx.theme().muted_foreground).child(label.into())).child(Input::new(input).disabled(disabled))
}

/// An icon on its tinted square, as the cards and tiles that lead somewhere start.
pub fn badge(icon: IconName, cx: &App) -> Div {
    div().size_12().flex_none().rounded_xl().bg(cx.theme().accent).flex().items_center().justify_center().child(Icon::new(icon).size_6().text_color(cx.theme().primary))
}

/// A card's title and the line under it, next to its badge.
pub fn titled(title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .min_w_0()
        .child(div().text_lg().font_semibold().truncate().child(title.into()))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint.into()))
}

/// A search box: the icon, then what is typed (Enter searches: `on_enter`).
pub fn search_box(input: &Entity<gpui_kit::component::input::InputState>, disabled: bool) -> Div {
    div().flex_1().min_w_0().max_w(px(420.)).child(Input::new(input).prefix(Icon::new(IconName::Search).small()).disabled(disabled))
}

/// A short state in a rounded tag («En ejecución»): the same in the list and in the project.
pub fn pill(text: String, cx: &App) -> Div {
    div().flex_none().px_2().py_0p5().rounded_full().bg(cx.theme().accent).text_color(cx.theme().accent_foreground).text_xs().font_medium().child(text)
}
