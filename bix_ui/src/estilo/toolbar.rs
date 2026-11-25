//! The look of every toolbar and heading with actions, in one place: the controls take the
//! bar's whole height, side by side with square corners, and a line parts the groups. A screen
//! builds its bar with `bar`, wraps each button in `tool` and parts groups with `rule`.

use gpui_kit::{
    component::{ActiveTheme, button::Button},
    *,
};

/// A bar of tools: one line, as high as its controls need and no more.
pub fn bar(cx: &App) -> Div {
    div().flex().flex_none().items_stretch().h_9().overflow_hidden().border_b_1().border_color(cx.theme().border)
}

/// A button of a bar or heading: the whole height, no rounding, room at the sides.
pub fn tool(button: Button) -> Button {
    button.h_full().rounded_none().px_3()
}

/// A button of a `flow`: as high as a `bar`, set rather than taken from the bar (a bar that
/// wraps has no height of its own to take, and its second line would be hidden).
pub fn flow_tool(button: Button) -> Button {
    tool(button).h_9()
}

/// A bar whose tools follow one another and go on to the next line when the first is full;
/// each line is as high as its tallest control.
pub fn flow(cx: &App) -> Div {
    div().flex().flex_none().flex_wrap().items_stretch().border_b_1().border_color(cx.theme().border)
}

/// The line between two groups of tools, from top to bottom.
pub fn rule(cx: &App) -> Div {
    div().w_px().flex_none().bg(cx.theme().border)
}
