//! The side menu of a page with several parts (the catalogs, the settings): one entry per
//! part, each with its icon, the open one shaded. The page is drawn beside it.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{ActiveTheme, Icon, Sizable},
    prelude::FluentBuilder,
    *,
};

/// A command that opens a dialog, a preview or a file picker before it acts: its label ends in
/// «…» (the Design Guides), while the same name elsewhere (a title) goes without it.
pub fn opens(label: impl std::fmt::Display) -> String {
    format!("{label}…")
}

/// The column the entries go in.
pub fn side_menu() -> Div {
    div().w(px(200.)).flex_none().flex().flex_col().gap_1()
}

/// An entry of a side menu; `open` is the part on screen. The caller adds its `on_click`.
pub fn side_item(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>, open: bool, cx: &App) -> Stateful<Div> {
    let accent = cx.theme().accent;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .hover(move |row| row.bg(accent))
        .when(open, |row| row.bg(accent).font_semibold())
        .child(Icon::new(icon).small().text_color(cx.theme().muted_foreground))
        .child(label.into())
}
