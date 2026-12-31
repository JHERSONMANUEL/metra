use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, scroll::ScrollbarMode};
use gpui_kit::{App, px, rgb};
use std::sync::atomic::{AtomicU8, Ordering};

use super::medidas::{BASE_TEXT, TEXT_SIZES};

/// The text size chosen in Settings, in pixels; 0 while none is (Metra's own, `BASE_TEXT`). Read
/// from `config.json` once at start, with the rest of it: nothing is read again to draw.
static TEXT_SIZE: AtomicU8 = AtomicU8::new(0);

/// The text size in use, in pixels: 1 rem, which every size in rem follows.
pub fn text_size() -> f32 {
    match TEXT_SIZE.load(Ordering::Relaxed) {
        0 => BASE_TEXT,
        size => f32::from(size),
    }
}

/// Takes the size saved (at start, before the first window): out of range, Metra's own.
pub fn remember_text_size(size: Option<u8>) {
    TEXT_SIZE.store(size.filter(|size| TEXT_SIZES.contains(size)).unwrap_or(0), Ordering::Relaxed);
}

/// Changes the text size of every window at once (none: Metra's own). Saving it is the caller's.
pub fn set_text_size(size: Option<u8>, cx: &mut App) {
    remember_text_size(size);
    Theme::update(cx, |theme| theme.font_size = px(text_size()));
    cx.refresh_windows();
}

/// The theme not in use, with its icon: what a switch offers (its name is the app's words).
pub fn other(cx: &App) -> (ThemeMode, IconName) {
    if cx.theme().mode == ThemeMode::Dark { (ThemeMode::Light, IconName::Sun) } else { (ThemeMode::Dark, IconName::Moon) }
}

/// The outline of a container (a pane, a card): stronger than inner gridlines, yet clean and modern.
pub fn edge(cx: &App) -> gpui_kit::Hsla {
    if cx.theme().mode == ThemeMode::Dark { rgb(0x2f3340).into() } else { rgb(0xd4d4d8).into() }
}

/// Subtle elevated surface for table headers, toolbars, and summary bands: stays lighter than the
/// canvas in dark mode and softly tinted in light mode.
pub fn surface_subtle(cx: &App) -> gpui_kit::Hsla {
    if cx.theme().mode == ThemeMode::Dark { rgb(0x181a20).into() } else { rgb(0xf8fafc).into() }
}

/// The band behind a notice or a warning over a table or a form: the theme's warning, faint.
pub fn notice(cx: &App) -> gpui_kit::Hsla {
    cx.theme().warning.opacity(0.12)
}

pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        // The text size chosen (`text_size`). Scrollbars stay in sight where a list is longer
        // than its space (the kit draws none when everything fits).
        theme.font_size = px(text_size());
        theme.scrollbar_mode = ScrollbarMode::Always;
        theme.radius = px(8.);
        theme.radius_lg = px(12.);
        let tok = |c: u32| gpui_kit::Hsla::from(rgb(c)).into();
        if mode == ThemeMode::Light {
            theme.colors.background = rgb(0xffffff).into();
            theme.colors.foreground = rgb(0x18181b).into();
            theme.colors.muted = rgb(0xf4f5f7).into();
            theme.colors.muted_foreground = rgb(0x64748b).into();
            theme.colors.border = rgb(0xe4e4e7).into();
            theme.colors.title_bar = rgb(0xffffff).into();
            theme.colors.title_bar_border = rgb(0xe4e4e7).into();
            theme.colors.tab_bar = rgb(0xf4f5f7).into();
            theme.colors.secondary = rgb(0xf4f4f5).into();
            theme.colors.secondary_hover = rgb(0xe4e4e7).into();
            theme.colors.secondary_active = rgb(0xd4d4d8).into();
            theme.colors.popover = rgb(0xffffff).into();
            theme.colors.popover_foreground = rgb(0x18181b).into();
            theme.colors.primary = rgb(0x2563eb).into();
            theme.colors.primary_hover = rgb(0x1d4ed8).into();
            theme.colors.primary_active = rgb(0x1e40af).into();
            theme.colors.primary_foreground = rgb(0xffffff).into();
            theme.colors.ring = rgb(0x2563eb).into();
            theme.colors.success = rgb(0x16a34a).into();
            theme.colors.warning = rgb(0xd97706).into();
            theme.colors.danger = rgb(0xdc2626).into();
            theme.colors.accent = rgb(0xeff6ff).into();
            theme.colors.accent_foreground = rgb(0x1d4ed8).into();
            theme.colors.list_hover = rgb(0xf8fafc).into();
            // Sleek, distinct sidebar surface (Linear / Raycast style).
            theme.tokens.sidebar = tok(0xfafafb);
            theme.tokens.sidebar_foreground = tok(0x18181b);
            theme.tokens.sidebar_border = tok(0xe4e4e7);
            theme.tokens.sidebar_accent = tok(0xeff6ff);
            theme.tokens.sidebar_accent_foreground = tok(0x1d4ed8);
            theme.tokens.sidebar_primary = tok(0x2563eb);
            theme.tokens.sidebar_primary_foreground = tok(0xffffff);
            // What a tool shows under the pointer: clear enough to see which one it is.
            theme.tokens.button_secondary_hover = tok(0xe4e4e7);
        } else {
            // Modern neutral graphite/obsidian dark palette (Linear / Zed / VS Code style):
            // crisp contrast, zero muddy blue cast, gentle on the eyes for long sessions.
            theme.colors.background = rgb(0x111216).into();
            theme.colors.foreground = rgb(0xf4f4f5).into();
            theme.colors.muted = rgb(0x09090b).into();
            theme.colors.muted_foreground = rgb(0xa1a1aa).into();
            theme.colors.border = rgb(0x232630).into();
            theme.colors.title_bar = rgb(0x0c0d10).into();
            theme.colors.title_bar_border = rgb(0x232630).into();
            theme.colors.tab_bar = rgb(0x0c0d10).into();
            theme.colors.secondary = rgb(0x1c1e26).into();
            theme.colors.secondary_hover = rgb(0x262934).into();
            theme.colors.secondary_active = rgb(0x303442).into();
            theme.colors.popover = rgb(0x181a20).into();
            theme.colors.popover_foreground = rgb(0xf4f4f5).into();
            theme.colors.primary = rgb(0x3b82f6).into();
            theme.colors.primary_hover = rgb(0x60a5fa).into();
            theme.colors.primary_active = rgb(0x2563eb).into();
            theme.colors.primary_foreground = rgb(0xffffff).into();
            theme.colors.ring = rgb(0x60a5fa).into();
            theme.colors.success = rgb(0x22c55e).into();
            theme.colors.warning = rgb(0xf59e0b).into();
            theme.colors.danger = rgb(0xef4444).into();
            theme.colors.accent = rgb(0x172554).into();
            theme.colors.accent_foreground = rgb(0x93c5fd).into();
            theme.colors.list_hover = rgb(0x171920).into();
            // Distinct obsidian sidebar surface for crisp dark-mode separation.
            theme.tokens.sidebar = tok(0x0d0e12);
            theme.tokens.sidebar_foreground = tok(0xf4f4f5);
            theme.tokens.sidebar_border = tok(0x232630);
            theme.tokens.sidebar_accent = tok(0x172554);
            theme.tokens.sidebar_accent_foreground = tok(0x93c5fd);
            theme.tokens.sidebar_primary = tok(0x3b82f6);
            theme.tokens.sidebar_primary_foreground = tok(0xffffff);
            // What a tool shows under the pointer: clear enough to see which one it is.
            theme.tokens.button_secondary_hover = tok(0x262934);
        }
        theme.colors.button_primary = theme.colors.primary;
        theme.colors.button_primary_hover = theme.colors.primary_hover;
        theme.colors.button_primary_active = theme.colors.primary_active;
        theme.colors.button_primary_foreground = theme.colors.primary_foreground;
    });
}
