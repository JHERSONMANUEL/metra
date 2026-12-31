//! The look of every toolbar and heading with actions, in one place: the controls take the
//! bar's whole height, side by side with square corners, and a line parts the groups. A screen
//! builds its bar with `bar`, wraps each button in `tool` and parts groups with `rule`.

use gpui_kit::{
    component::{ActiveTheme, button::Button},
    *,
};

/// A bar of tools: one sleek horizontal strip with compact rounded buttons and inset dividers.
pub fn bar(cx: &App) -> Div {
    div().flex().flex_none().items_center().gap_1().h_10().px_2().overflow_hidden().bg(super::theme::surface_subtle(cx)).border_b_1().border_color(cx.theme().border)
}

/// A button of a bar or heading: compact, rounded, and comfortably padded.
pub fn tool(button: Button) -> Button {
    button.h_7().rounded_md().px_2p5()
}

/// A button of a `flow`: matching height and radius for wrapped toolbars.
pub fn flow_tool(button: Button) -> Button {
    tool(button)
}

/// A bar whose tools follow one another and wrap cleanly when narrow.
pub fn flow(cx: &App) -> Div {
    div().flex().flex_none().flex_wrap().items_center().gap_1().px_2().py_1p5().bg(super::theme::surface_subtle(cx)).border_b_1().border_color(cx.theme().border)
}

/// A subtle inset divider between two groups of tools.
pub fn rule(cx: &App) -> Div {
    div().w_px().h_4().mx_1().flex_none().bg(cx.theme().border)
}
