//! How a row of any list looks, one colour per idea and from the theme, on every screen: under
//! the pointer, selected or edited, the band of a title, the heading of a group and the totals.

use gpui_kit::{App, Hsla, InteractiveElement, Styled, base::StyledExt, component::ActiveTheme};

/// The highlight of a row under the pointer, the same in every list. A selected or edited row
/// uses a soft accent wash and left indicator without adding a 1px box that shifts layout.
pub fn hoverable<E: InteractiveElement + Styled>(row: E, highlighted: bool, cx: &App) -> E {
    if highlighted {
        return row.bg(cx.theme().accent.opacity(0.65)).border_l_2().border_color(cx.theme().primary);
    }
    let color = cx.theme().list_hover;
    row.hover(move |row| row.bg(color))
}

/// The band behind a title of the budget's tree (in the sheet, the schedule, valorizado…) and a
/// highlighted line: lighter than a group's heading, so the levels read apart.
pub fn title_band(cx: &App) -> Hsla {
    super::theme::surface_subtle(cx).opacity(0.85)
}

/// The heading of a group of rows and the totals under a table: the header's band, in bold.
pub fn summary<E: Styled>(row: E, cx: &App) -> E {
    row.bg(super::theme::surface_subtle(cx)).font_semibold()
}
