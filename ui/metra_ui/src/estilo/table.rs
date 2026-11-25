//! The pieces every table of Metra is drawn with, whatever the screen: the pane that holds it,
//! its heading, its rows and cells, and the theme's colours copied out once per frame.

use gpui_kit::{
    base::StyledExt,
    component::{ActiveTheme, Sizable, input::Input},
    *,
};

use super::medidas::{CELL_PADDING, HEADER, ROW};

/// A row's element id from what it shows (a record, a project's name), never its place: the
/// row keeps its id when the list is filtered, sorted or loses a row. Hashed, not formatted
/// (rows are built every frame). FxHash, not SipHash: a record's id hashes one pointer.
pub fn record_id(prefix: &'static str, key: &(impl std::hash::Hash + ?Sized)) -> ElementId {
    use std::hash::BuildHasher;
    (prefix, rustc_hash::FxBuildHasher.hash_one(key) as usize).into()
}

/// A pane that fills the height it is given; its body scrolls on its own.
pub fn pane(cx: &App) -> Div {
    div().flex().flex_col().min_w_0().min_h_0().bg(cx.theme().background).border_1().border_color(super::theme::edge(cx)).rounded_lg().shadow_xs().overflow_hidden()
}

/// The scrolling part of a pane.
pub fn scroll_body(id: &'static str) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().flex().flex_col().overflow_y_scroll()
}

pub fn text(value: impl Into<SharedString>) -> Div {
    div().text_sm().child(value.into())
}

/// One cell of a sheet: fixed `width`, or the rest of the row when `None`.
pub fn cell(width: Option<Pixels>, cx: &App) -> Div {
    let cell = div().flex().items_center().h_full().px(CELL_PADDING).min_w_0().overflow_hidden().border_r_1().border_color(cx.theme().border);
    match width {
        Some(width) => cell.w(width).flex_none(),
        None => cell.flex_1(),
    }
}

pub fn number_cell(width: Pixels, value: impl Into<SharedString>, cx: &App) -> Div {
    cell(Some(width), cx).justify_end().text_sm().child(value.into())
}

/// A cell holding an editable field, edited in place like a spreadsheet: the field fills the
/// whole cell, square, with no frame of its own; the focused one shows the theme's ring.
pub fn input_cell(width: Option<Pixels>, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    cell(width, cx).px_0().child(Input::new(input).xsmall().size_full().rounded_none().border_color(transparent_black()).disabled(disabled))
}

pub fn header_row(cx: &App) -> Div {
    div().flex().flex_none().h(HEADER).bg(super::theme::surface_subtle(cx)).text_color(cx.theme().muted_foreground).border_b_1().border_color(cx.theme().border).text_xs().font_semibold()
}

pub fn header_cell(width: Option<Pixels>, label: impl Into<SharedString>, cx: &App) -> Div {
    cell(width, cx).justify_center().child(label.into())
}

/// A sheet row: the full width, so the fixed-width cells line up under the header in every row.
pub fn grid_row(cx: &App) -> Div {
    div().flex().flex_none().w_full().h(ROW).border_b_1().border_color(cx.theme().border)
}

/// The heading of a group of rows (a type of insumo, of recurso), one cell across the table.
pub fn group_row(name: impl Into<SharedString>, cx: &App) -> Div {
    super::row::summary(grid_row(cx), cx).child(cell(None, cx).text_sm().child(name.into()))
}

/// The colors the views draw with, copied out of the theme: a few words, not the whole
/// theme (hundreds of colors and tokens) per row, and `cx` stays free for listeners.
#[derive(Clone, Copy)]
pub struct Colors {
    pub foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub border: Hsla,
    pub primary: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

pub fn colors(cx: &App) -> Colors {
    let theme = cx.theme();
    Colors {
        foreground: theme.foreground,
        muted: theme.muted,
        muted_foreground: theme.muted_foreground,
        accent: theme.accent,
        border: theme.border,
        primary: theme.primary,
        success: theme.success,
        warning: theme.warning,
        danger: theme.danger,
    }
}
