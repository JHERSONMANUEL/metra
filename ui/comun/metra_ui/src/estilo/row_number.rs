//! The row number at the left of every list and table, quiet and narrow like a spreadsheet's
//! index. A list's rows are numbered by their place on screen (counted from the top); its
//! heading leaves the gutter blank so the columns still line up. The gutter is as wide as the
//! list's last number: two digits for a short list, five for 10 000 rows.

use std::sync::LazyLock;

use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};

use super::medidas::{DIGIT, GUTTER_TEXT};

/// Pre-allocated row numbers `1..=512` so visible table gutters do zero heap allocations per frame.
static ROW_NUMBERS: LazyLock<Box<[SharedString]>> = LazyLock::new(|| {
    (1..=512).map(|n| SharedString::from(n.to_string())).collect::<Vec<_>>().into_boxed_slice()
});

#[inline]
fn row_label(number: usize) -> SharedString {
    if let Some(cached) = number.checked_sub(1).and_then(|i| ROW_NUMBERS.get(i)) {
        cached.clone()
    } else {
        SharedString::from(number.to_string())
    }
}

/// The gutter's width for a list of `rows` rows (two digits at least), with the text size in
/// use: a few multiplications, no text measured.
fn width(rows: usize, cx: &App) -> Pixels {
    let digits = rows.max(99).ilog10() as f32 + 1.;
    // Its text, the padding at each side (0.25 rem) and the border.
    cx.theme().font_size * (GUTTER_TEXT * DIGIT * digits + 0.5) + px(1.)
}

/// The gutter itself: the number (1-based, `None` for a heading) of a list of `rows` rows, in
/// small muted text.
pub fn gutter(number: Option<usize>, rows: usize, cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .w(width(rows, cx))
        .px_1()
        .bg(super::theme::surface_subtle(cx).opacity(0.65))
        .text_size(rems(GUTTER_TEXT))
        .text_color(cx.theme().muted_foreground.opacity(0.75))
        .border_r_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .when_some(number, |gutter, number| gutter.child(row_label(number)))
}

/// Row `number` (1-based) of a list of `rows`: its gutter beside the row, which keeps its full
/// width.
pub fn numbered(number: usize, rows: usize, row: impl IntoElement, cx: &App) -> AnyElement {
    div().flex().flex_none().w_full().child(gutter(Some(number), rows, cx)).child(div().flex_1().min_w_0().child(row)).into_any_element()
}
