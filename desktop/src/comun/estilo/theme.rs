use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, scroll::ScrollbarMode};
use gpui_kit::{App, px, rgb};
use std::sync::atomic::{AtomicU8, Ordering};

use super::medidas::{BASE_TEXT, TEXT_SIZES};

/// The text size chosen in Settings, in pixels; 0 while none is (BIX's own, `BASE_TEXT`). Read
/// from `config.json` once at start, with the rest of it: nothing is read again to draw.
static TEXT_SIZE: AtomicU8 = AtomicU8::new(0);

/// The text size in use, in pixels: 1 rem, which every size in rem follows.
pub fn text_size() -> f32 {
    match TEXT_SIZE.load(Ordering::Relaxed) {
        0 => BASE_TEXT,
        size => f32::from(size),
    }
}

/// Takes the size saved (at start, before the first window): out of range, BIX's own.
pub fn remember_text_size(size: Option<u8>) {
    TEXT_SIZE.store(size.filter(|size| TEXT_SIZES.contains(size)).unwrap_or(0), Ordering::Relaxed);
}

/// Changes the text size of every window at once (none: BIX's own). Saving it is the caller's.
pub fn set_text_size(size: Option<u8>, cx: &mut App) {
    remember_text_size(size);
    Theme::update(cx, |theme| theme.font_size = px(text_size()));
    cx.refresh_windows();
}

/// The theme not in use, with its icon and its name: what a switch offers.
pub fn other(cx: &App) -> (ThemeMode, IconName, String) {
    if cx.theme().mode == ThemeMode::Dark {
        (ThemeMode::Light, IconName::Sun, rust_i18n::t!("palette.light").to_string())
    } else {
        (ThemeMode::Dark, IconName::Moon, rust_i18n::t!("palette.dark").to_string())
    }
}

/// The outline of a container (a pane, a card): stronger than the lines inside it, so each
/// part of a screen reads as its own.
pub fn edge(cx: &App) -> gpui_kit::Hsla {
    if cx.theme().mode == ThemeMode::Dark { rgb(0x40537a).into() } else { rgb(0xc3cde0).into() }
}

/// The band behind a notice or a warning over a table or a form: the theme's warning, faint.
pub fn notice(cx: &App) -> gpui_kit::Hsla {
    cx.theme().warning.opacity(0.15)
}

pub fn apply(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        // The text size chosen (`text_size`). Scrollbars stay in sight where a list is longer
        // than its space (the kit draws none when everything fits).
        theme.font_size = px(text_size());
        theme.scrollbar_mode = ScrollbarMode::Always;
        if mode == ThemeMode::Light {
            theme.colors.background = rgb(0xffffff).into();
            theme.colors.foreground = rgb(0x1c2d49).into();
            theme.colors.muted = rgb(0xf3f5fa).into();
            theme.colors.muted_foreground = rgb(0x6b7890).into();
            theme.colors.border = rgb(0xe5eaf3).into();
            theme.colors.primary = rgb(0x4764d5).into();
            theme.colors.primary_hover = rgb(0x3853bc).into();
            theme.colors.primary_active = rgb(0x2f469f).into();
            theme.colors.primary_foreground = rgb(0xffffff).into();
            theme.colors.success = rgb(0x27816a).into();
            theme.colors.accent = rgb(0xeef2ff).into();
            theme.colors.accent_foreground = rgb(0x3f57ad).into();
            theme.colors.list_hover = rgb(0xf7f9fe).into();
            // What a tool shows under the pointer: clear enough to see which one it is.
            theme.tokens.button_secondary_hover = gpui_kit::Hsla::from(rgb(0xdde5fb)).into();
        } else {
            theme.colors.background = rgb(0x19243a).into();
            theme.colors.foreground = rgb(0xe8edf7).into();
            theme.colors.muted = rgb(0x111a2b).into();
            theme.colors.muted_foreground = rgb(0xa0aec7).into();
            theme.colors.border = rgb(0x2a3852).into();
            theme.colors.primary = rgb(0x99adff).into();
            theme.colors.primary_hover = rgb(0xb0bfff).into();
            theme.colors.primary_active = rgb(0x8197f3).into();
            theme.colors.primary_foreground = rgb(0x142348).into();
            theme.colors.success = rgb(0x62c3a0).into();
            theme.colors.accent = rgb(0x26375b).into();
            theme.colors.accent_foreground = rgb(0xb5c5ff).into();
            theme.colors.list_hover = rgb(0x1e2d47).into();
            // What a tool shows under the pointer: clear enough to see which one it is.
            theme.tokens.button_secondary_hover = gpui_kit::Hsla::from(rgb(0x2f4470)).into();
        }
        theme.colors.button_primary = theme.colors.primary;
        theme.colors.button_primary_hover = theme.colors.primary_hover;
        theme.colors.button_primary_active = theme.colors.primary_active;
        theme.colors.button_primary_foreground = theme.colors.primary_foreground;
    });
}
