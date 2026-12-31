//! The pieces of a page's forms, the same on every screen: a card, its heading, a labelled
//! field, the badge and title of a card that leads somewhere, a search box and a state's pill.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::Button,
        input::{Input, Textarea, TextareaState},
        spinner::Spinner,
    },
    prelude::FluentBuilder,
    *,
};

/// Semantic color tone for pills and banners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Success,
    Warning,
    Danger,
    Muted,
}

pub fn card(cx: &App) -> Div {
    div().flex().flex_col().gap_4().p_6().bg(cx.theme().background).border_1().border_color(crate::estilo::theme::edge(cx)).rounded_xl().shadow_xs().min_w_0()
}

#[inline(always)]
pub fn heading(title: impl Into<SharedString>, subtitle: impl Into<SharedString>, cx: &App) -> Div {
    heading_inner(title.into(), subtitle.into(), cx)
}

fn heading_inner(title: SharedString, subtitle: SharedString, cx: &App) -> Div {
    div().flex().flex_col().gap_1p5().child(div().font_semibold().text_lg().child(title)).child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))
}

#[inline(always)]
pub fn field(label: impl Into<SharedString>, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    field_inner(label.into(), input, disabled, cx)
}

fn field_inner(label: SharedString, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    div().flex().flex_col().gap_1p5().flex_1().min_w_0().child(div().text_xs().font_medium().text_color(cx.theme().muted_foreground).child(label)).child(Input::new(input).disabled(disabled))
}

#[inline(always)]
pub fn textarea_field(label: impl Into<SharedString>, input: &Entity<TextareaState>, disabled: bool, cx: &App) -> Div {
    textarea_field_inner(label.into(), input, disabled, cx)
}

fn textarea_field_inner(label: SharedString, input: &Entity<TextareaState>, disabled: bool, cx: &App) -> Div {
    div().flex().flex_col().gap_1p5().flex_1().min_w_0().child(div().text_xs().font_medium().text_color(cx.theme().muted_foreground).child(label)).child(Textarea::new(input).disabled(disabled))
}

/// An icon on its tinted square, as the cards and tiles that lead somewhere start.
pub fn badge(icon: IconName, cx: &App) -> Div {
    div()
        .size_10()
        .flex_none()
        .rounded_lg()
        .bg(cx.theme().accent)
        .border_1()
        .border_color(cx.theme().primary.opacity(0.16))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size_5().text_color(cx.theme().primary))
}

/// A card's title and the line under it, next to its badge.
#[inline(always)]
pub fn titled(title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    titled_inner(title.into(), hint.into(), cx)
}

fn titled_inner(title: SharedString, hint: SharedString, cx: &App) -> Div {
    div().flex().flex_col().gap_0p5().flex_1().min_w_0().child(div().text_base().font_semibold().truncate().child(title)).child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint))
}

/// A modern search box: prefix search icon, rounded-md corners and cleanable clear button (Enter searches: `on_enter`).
pub fn search_box(input: &Entity<gpui_kit::component::input::InputState>, disabled: bool) -> Div {
    div().flex_1().min_w_0().max_w(px(420.)).child(Input::new(input).rounded_md().cleanable(true).prefix(Icon::new(IconName::Search).small()).disabled(disabled))
}

/// A short state in a rounded tag («En ejecución»): the same in the list and in the project.
pub fn pill(text: String, cx: &App) -> Div {
    pill_toned_inner(text.into(), Tone::Accent, cx)
}

/// A rounded semantic pill (`Accent`, `Success`, `Warning`, `Danger`, `Muted`).
#[inline(always)]
pub fn pill_toned(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    pill_toned_inner(text.into(), tone, cx)
}

fn pill_toned_inner(text: SharedString, tone: Tone, cx: &App) -> Div {
    let theme = cx.theme();
    let (bg, border, fg) = match tone {
        Tone::Accent => (theme.accent, theme.primary.opacity(0.22), theme.accent_foreground),
        Tone::Success => (theme.success.opacity(0.12), theme.success.opacity(0.28), theme.success),
        Tone::Warning => (theme.warning.opacity(0.13), theme.warning.opacity(0.28), theme.warning),
        Tone::Danger => (theme.danger.opacity(0.12), theme.danger.opacity(0.28), theme.danger),
        Tone::Muted => (theme.secondary, theme.border, theme.muted_foreground),
    };
    div()
        .flex_none()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_medium()
        .child(text)
}

/// A compact inline notice or warning banner with a semantic tone.
#[inline(always)]
pub fn notice_banner(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    notice_banner_inner(text.into(), tone, cx)
}

fn notice_banner_inner(text: SharedString, tone: Tone, cx: &App) -> Div {
    let theme = cx.theme();
    let (bg, border, fg) = match tone {
        Tone::Accent => (theme.accent, theme.primary.opacity(0.25), theme.accent_foreground),
        Tone::Success => (theme.success.opacity(0.10), theme.success.opacity(0.30), theme.success),
        Tone::Warning => (theme.warning.opacity(0.10), theme.warning.opacity(0.30), theme.warning),
        Tone::Danger => (theme.danger.opacity(0.10), theme.danger.opacity(0.30), theme.danger),
        Tone::Muted => (theme.secondary, theme.border, theme.muted_foreground),
    };
    div().flex().items_center().gap_2().px_3().py_2().rounded_lg().bg(bg).border_1().border_color(border).text_sm().text_color(fg).child(text)
}

/// A centered empty-state placeholder with icon badge, title and muted hint.
#[inline(always)]
pub fn empty_state(icon: IconName, title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    empty_state_inner(icon, title.into(), hint.into(), cx)
}

fn empty_state_inner(icon: IconName, title: SharedString, hint: SharedString, cx: &App) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_8()
        .child(badge(icon, cx))
        .child(div().text_base().font_semibold().child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).max_w(px(380.)).text_center().child(hint))
}

/// A centered async loading placeholder with animated spinner and muted label.
#[inline(always)]
pub fn loading_state(label: impl Into<SharedString>, cx: &App) -> Div {
    loading_state_inner(label.into(), cx)
}

fn loading_state_inner(label: SharedString, cx: &App) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2p5()
        .p_8()
        .child(Spinner::new().color(cx.theme().primary))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(label))
}

/// A compact inline spinner + label for footers, toolbars and status bars while async work runs.
#[inline(always)]
pub fn loading_inline(label: impl Into<SharedString>, cx: &App) -> Div {
    loading_inline_inner(label.into(), cx)
}

fn loading_inline_inner(label: SharedString, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().xsmall().color(cx.theme().primary))
        .child(label)
}

/// A centered muted text placeholder for empty tables, split panes and search results.
#[inline(always)]
pub fn empty_pane(text: impl Into<SharedString>, cx: &App) -> Div {
    empty_pane_inner(text.into(), cx)
}

fn empty_pane_inner(text: SharedString, cx: &App) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .px_6()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .text_center()
        .child(text)
}

/// A compact centered empty-state placeholder with a muted icon and hint (no title).
#[inline(always)]
pub fn empty_state_hint(icon: IconName, hint: impl Into<SharedString>, cx: &App) -> Div {
    empty_state_hint_inner(icon, hint.into(), cx)
}

fn empty_state_hint_inner(icon: IconName, hint: SharedString, cx: &App) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_6()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(icon).size_8())
        .child(div().text_sm().text_center().child(hint))
}

/// An outline pagination button (`ChevronLeft` or `ChevronRight`).
pub fn pager_button(id: impl Into<ElementId>, next: bool, disabled: bool) -> Button {
    Button::new(id)
        .outline()
        .xsmall()
        .icon(if next { IconName::ChevronRight } else { IconName::ChevronLeft })
        .disabled(disabled)
}

/// A compact pagination control group: muted page label followed by previous/next buttons.
#[inline(always)]
pub fn pager(label: impl Into<SharedString>, prev: Button, next: Button, cx: &App) -> Div {
    pager_inner(label.into(), prev, next, cx)
}

fn pager_inner(label: SharedString, prev: Button, next: Button, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .child(div().text_xs().text_color(cx.theme().muted_foreground).px_1().child(label))
        .child(prev)
        .child(next)
}

/// A selectable category row with a semantic severity dot (danger/warning), label and count,
/// shared by verification and review dialogs.
#[inline(always)]
pub fn severity_item(id: impl Into<ElementId>, label: impl Into<SharedString>, count: usize, blocks: bool, selected: bool, cx: &App) -> Stateful<Div> {
    severity_item_inner(id.into(), label.into(), count, blocks, selected, cx)
}

fn severity_item_inner(id: ElementId, label: SharedString, count: usize, blocks: bool, selected: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let accent = theme.accent;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .hover(move |row| row.bg(accent))
        .when(selected, |row| row.bg(accent).font_semibold())
        .child(div().flex_none().size_2().rounded_full().bg(if blocks { theme.danger } else { theme.warning }))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(count.to_string()))
}

/// A full-width multi-line warning strip placed above a table or view.
pub fn warning_strip(lines: impl IntoIterator<Item = impl Into<SharedString>>, cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(crate::estilo::theme::notice(cx))
        .text_xs()
        .children(lines.into_iter().map(Into::into))
}
