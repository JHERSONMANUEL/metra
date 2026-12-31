//! The window's own title bar, in one place: its height, the size of what goes in it, and the
//! window's buttons (minimize, maximize, close), drawn here larger than the kit's. A screen
//! gives `bar` what it shows; the empty room left over moves the window, as a caption does.
//! What can be clicked inside must `occlude()`: otherwise Windows takes the press as the
//! caption's and the click never arrives.

use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, Icon},
    *,
};

/// The bar's height.
pub const HEIGHT: Pixels = px(40.);
/// The height of the controls in it (steps, search, connection), so they line up.
pub const CONTROL: Pixels = px(32.);
/// The size of the icons in it.
pub const ICON: Pixels = px(18.);
/// The width of the search box.
pub const SEARCH: Pixels = px(220.);
/// The width of each of the window's buttons (Windows' own are 46).
const BUTTON: Pixels = px(46.);

/// An icon of the bar's size.
pub fn icon(name: IconName) -> Icon {
    Icon::new(name).w(ICON).h(ICON).flex_none()
}

/// The bar: what the screen shows at the left, filling it, then the window's buttons.
pub fn bar(content: impl IntoElement, window: &Window, cx: &App) -> Div {
    let theme = cx.theme();
    let maximize = if window.is_maximized() { IconName::WindowRestore } else { IconName::WindowMaximize };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(HEIGHT)
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.title_bar_border)
        .child(div().id("title-bar-room").flex_1().min_w_0().h_full().flex().items_center().pl_2().window_control_area(WindowControlArea::Drag).child(content))
        .child(button("window-minimize", IconName::WindowMinimize, WindowControlArea::Min, false, cx))
        .child(button("window-maximize", maximize, WindowControlArea::Max, false, cx))
        .child(button("window-close", IconName::WindowClose, WindowControlArea::Close, true, cx))
}

/// One of the window's buttons. Windows answers the press itself (the area says which button
/// it is), so it needs no click handler.
fn button(id: &'static str, name: IconName, area: WindowControlArea, close: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, active, over) = if close { (theme.danger, theme.danger_active, theme.danger_foreground) } else { (theme.secondary_hover, theme.secondary_active, theme.secondary_foreground) };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(BUTTON)
        .h_full()
        .text_color(theme.foreground)
        .hover(move |style| style.bg(hover).text_color(over))
        .active(move |style| style.bg(active).text_color(over))
        .window_control_area(area)
        .child(Icon::new(name).w(px(16.)).h(px(16.)))
}
