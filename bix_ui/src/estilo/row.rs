//! How a row of any list looks, one colour per idea and from the theme, on every screen: under
//! the pointer, selected or edited, the band of a title, the heading of a group and the totals.

use gpui_kit::{App, Hsla, InteractiveElement, Styled, base::StyledExt, component::ActiveTheme};

/// The highlight of a row under the pointer, the same in every list. A selected or edited row
/// keeps its own color and is framed by a thin line of the theme's colour, so it stands out
/// without a heavy fill.
pub fn hoverable<E: InteractiveElement + Styled>(row: E, highlighted: bool, cx: &App) -> E {
    if highlighted {
        return row.border_1().border_color(cx.theme().primary.opacity(0.55));
    }
    let color = cx.theme().muted.opacity(0.6);
    row.hover(move |row| row.bg(color))
}

/// The band behind a title of the budget's tree (in the sheet, the schedule, valorizado…) and a
/// highlighted line: lighter than a group's heading, so the levels read apart.
pub fn title_band(cx: &App) -> Hsla {
    cx.theme().muted.opacity(0.5)
}

/// The heading of a group of rows and the totals under a table: the header's band, in bold.
pub fn summary<E: Styled>(row: E, cx: &App) -> E {
    row.bg(cx.theme().muted).font_semibold()
}
