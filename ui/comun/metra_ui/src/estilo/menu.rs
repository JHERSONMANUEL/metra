//! Menus: the side menu of a page with several parts (the catalogs, the settings), one entry
//! per part with its icon and the open one shaded; and popup entries that act on a view.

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
    let theme = cx.theme();
    let hover_bg = theme.list_hover;
    let accent = theme.accent;
    let primary = theme.primary;
    let icon_color = if open { primary } else { theme.muted_foreground };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2p5()
        .px_3()
        .py_1p5()
        .rounded_md()
        .border_l_2()
        .border_color(if open { primary } else { transparent_black() })
        .text_sm()
        .cursor_pointer()
        .when(!open, |row| row.hover(move |row| row.bg(hover_bg)))
        .when(open, |row| row.bg(accent).text_color(primary).font_semibold())
        .child(Icon::new(icon).small().text_color(icon_color))
        .child(label.into())
}

/// A popup menu entry that runs `f` on the view behind `view` (if it still exists).
pub fn entry<V: 'static>(label: impl Into<SharedString>, view: &WeakEntity<V>, f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static) -> gpui_kit::component::menu::PopupMenuItem {
    let view = view.clone();
    gpui_kit::component::menu::PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| f(this, window, cx));
    })
}

/// The same, with its keys at the right, muted: the menu teaches the shortcut while it is used.
pub fn entry_keys<V: 'static>(
    label: impl Into<SharedString>,
    keys: impl Into<SharedString>,
    view: &WeakEntity<V>,
    f: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> gpui_kit::component::menu::PopupMenuItem {
    let (label, keys, view) = (label.into(), keys.into(), view.clone());
    gpui_kit::component::menu::PopupMenuItem::element(move |_, cx| {
        div().flex().w_full().items_center().justify_between().gap_6().child(label.clone()).child(div().text_xs().text_color(cx.theme().muted_foreground).child(keys.clone()))
    })
    .on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| f(this, window, cx));
    })
}
