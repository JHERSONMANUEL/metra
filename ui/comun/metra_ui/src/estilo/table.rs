//! The pieces every table of Metra is drawn with, whatever the screen: the pane that holds it,
//! its heading, its rows and cells, and the theme's colours copied out once per frame.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonRounded, ButtonVariants},
        input::Input,
    },
    *,
};

use super::medidas::{CELL_PADDING, DIGIT, DOT, HEADER, ROW};

/// Which border of a fixed-width column hosts its resize handle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColEdge {
    /// Column sits to the left of the flexible (`flex_1`) column (or all columns are fixed):
    /// dragging the right edge right widens this column (`+dx`).
    Right,
    /// Column sits to the right of the flexible (`flex_1`) column:
    /// dragging the left edge left widens this column (`-dx`), and dragging right gives more room
    /// to the flexible description column.
    Left,
}

#[derive(Clone, Copy)]
struct ActiveDrag {
    col: usize,
    edge: ColEdge,
    start_x: f32,
    start_w: f32,
}

/// Stack-allocated resizable column widths for any table (zero heap allocations, O(1) per frame).
/// Columns stay at their auto-fitted or default width until the user drags a divider; double-clicking
/// any divider restores that column's automatic width.
#[derive(Clone, Copy)]
pub struct ColWidths<const N: usize> {
    widths: [f32; N],
    defaults: [f32; N],
    mins: [f32; N],
    maxs: [f32; N],
    custom: [bool; N],
    drag: Option<ActiveDrag>,
}

impl<const N: usize> ColWidths<N> {
    pub const fn new(defaults: [f32; N], mins: [f32; N], maxs: [f32; N]) -> Self {
        Self { widths: defaults, defaults, mins, maxs, custom: [false; N], drag: None }
    }

    /// Current pixel width of column `col`, using `auto` when the user has not dragged it.
    pub fn width_or(&self, col: usize, auto: f32) -> Pixels {
        if self.custom[col] {
            px(self.widths[col])
        } else {
            px(auto.clamp(self.mins[col], self.maxs[col]).round())
        }
    }

    /// Current pixel width of column `col` (default width until dragged).
    pub fn px(&self, col: usize) -> Pixels {
        self.width_or(col, self.defaults[col])
    }

    /// Starts dragging column `col`, or resets it to auto/default on a double-click.
    /// Returns `true` when the view needs to repaint.
    pub fn press(&mut self, col: usize, edge: ColEdge, current_w: Pixels, event: &MouseDownEvent) -> bool {
        if event.click_count >= 2 {
            self.drag = None;
            if self.custom[col] {
                self.custom[col] = false;
                self.widths[col] = self.defaults[col];
                return true;
            }
            return false;
        }
        self.drag = Some(ActiveDrag {
            col,
            edge,
            start_x: f32::from(event.position.x),
            start_w: f32::from(current_w),
        });
        false
    }

    /// Updates the dragged column width on mouse movement. Returns `true` only when the width
    /// actually changed by at least 0.5 px (zero spurious repaints when idle).
    pub fn move_drag(&mut self, event: &MouseMoveEvent) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return false;
        }
        let x = f32::from(event.position.x);
        let delta = match drag.edge {
            ColEdge::Right => x - drag.start_x,
            ColEdge::Left => drag.start_x - x,
        };
        let next = (drag.start_w + delta).clamp(self.mins[drag.col], self.maxs[drag.col]).round();
        if !self.custom[drag.col] || (next - self.widths[drag.col]).abs() >= 0.5 {
            self.widths[drag.col] = next;
            self.custom[drag.col] = true;
            true
        } else {
            false
        }
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}

/// Fast, allocation-free estimate of a formatted number's rendered width in pixels (with thousands
/// separators and `decimals` fractional digits). Zero heap allocations.
pub fn fit_money_width(value: f64, decimals: usize, font_size: Pixels, scale: f32) -> f32 {
    let base = f32::from(font_size);
    let neg = value < 0.0;
    let abs = value.abs();
    let int_part = if abs.is_finite() { abs.trunc() as u64 } else { 0 };
    let mut digits = 1_usize;
    let mut n = int_part;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    let commas = (digits.saturating_sub(1)) / 3;
    let total_digits = digits + decimals;
    let dots = commas + usize::from(decimals > 0);
    let ems = total_digits as f32 * DIGIT + dots as f32 * (DOT + 0.06) + if neg { 0.42 } else { 0.0 };
    base * (ems * scale + CELL_PADDING.0 * 2.0) + 6.0
}

/// Fast, allocation-free estimate of a short cell text's rendered width in pixels (Segoe UI metrics),
/// including horizontal cell padding and border. Used to auto-fit compact columns to their content.
pub fn fit_text_width(text: &str, font_size: Pixels, scale: f32) -> f32 {
    let base = f32::from(font_size);
    let mut ems = 0.0_f32;
    for ch in text.chars() {
        ems += match ch {
            '0'..='9' => DIGIT,
            '.' | ',' | ':' | ';' | ' ' | '!' | '|' | 'i' | 'l' | 'I' => DOT + 0.06,
            '(' | ')' | '[' | ']' | '-' | '+' | '/' | '%' => 0.42,
            'm' | 'w' | 'M' | 'W' => 0.78,
            'A'..='Z' | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú' | 'Ñ' => 0.66,
            _ => 0.54,
        };
    }
    base * (ems * scale + CELL_PADDING.0 * 2.0) + 6.0
}

/// A row's element id from what it shows (a record, a project's name), never its place: the
/// row keeps its id when the list is filtered, sorted or loses a row. Hashed, not formatted
/// (rows are built every frame). FxHash, not SipHash: a record's id hashes one pointer.
pub fn record_id(prefix: &'static str, key: &(impl std::hash::Hash + ?Sized)) -> ElementId {
    use std::hash::BuildHasher;
    (prefix, rustc_hash::FxBuildHasher.hash_one(key) as usize).into()
}

/// A pane that fills the height it is given; its body scrolls on its own.
pub fn pane(cx: &App) -> Div {
    div().flex().flex_col().min_w_0().min_h_0().bg(cx.theme().background).border_1().border_color(super::theme::edge(cx)).rounded_lg().shadow_xs().overflow_hidden()
}

/// The scrolling part of a pane.
pub fn scroll_body(id: &'static str) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().flex().flex_col().overflow_y_scroll()
}

pub fn text(value: impl Into<SharedString>) -> Div {
    div().text_sm().child(value.into())
}

/// One cell of a sheet: fixed `width`, or the rest of the row when `None`.
pub fn cell(width: Option<Pixels>, cx: &App) -> Div {
    let cell = div().flex().items_center().h_full().px(CELL_PADDING).min_w_0().overflow_hidden().border_r_1().border_color(cx.theme().border);
    match width {
        Some(width) => cell.w(width).flex_none(),
        None => cell.flex_1(),
    }
}

pub fn number_cell(width: Pixels, value: impl Into<SharedString>, cx: &App) -> Div {
    cell(Some(width), cx).justify_end().text_sm().child(value.into())
}

/// A cell holding an editable field, edited in place like a spreadsheet: the field fills the
/// whole cell, square, with no frame of its own; the focused one shows the theme's ring.
pub fn input_cell(width: Option<Pixels>, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    cell(width, cx).px_0().child(Input::new(input).xsmall().size_full().rounded_none().border_color(transparent_black()).disabled(disabled))
}

pub fn header_row(cx: &App) -> Div {
    div().flex().flex_none().h(HEADER).bg(super::theme::surface_subtle(cx)).text_color(cx.theme().muted_foreground).border_b_1().border_color(cx.theme().border).text_xs().font_semibold()
}

pub fn header_cell(width: Option<Pixels>, label: impl Into<SharedString>, cx: &App) -> Div {
    cell(width, cx).justify_center().child(div().truncate().child(label.into()))
}

/// A fixed-width header cell with a subtle interactive drag handle on its `edge` border.
/// Dragging resizes the column in real time; double-clicking the divider resets it to auto/default.
pub fn header_cell_resizable<V: 'static, const N: usize>(
    id: impl Into<ElementId>,
    width: Pixels,
    label: impl Into<SharedString>,
    col: usize,
    edge: ColEdge,
    cols: fn(&mut V) -> &mut ColWidths<N>,
    cx: &mut Context<V>,
) -> Div {
    let accent = cx.theme().primary.opacity(0.7);
    let handle = div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(6.))
        .cursor_col_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if cols(this).press(col, edge, width, event) {
                    cx.notify();
                }
            }),
        );
    let handle = match edge {
        ColEdge::Right => handle.right_0().hover(move |s| s.border_r_2().border_color(accent)),
        ColEdge::Left => handle.left_0().hover(move |s| s.border_l_2().border_color(accent)),
    };
    cell(Some(width), cx).relative().justify_center().child(div().truncate().child(label.into())).child(handle)
}

/// Wires pointer drag tracking to a table pane so column dividers follow the cursor smoothly
/// across the whole table with zero overhead when idle.
pub fn resizable_pane<V: 'static, const N: usize>(pane: Div, cols: fn(&mut V) -> &mut ColWidths<N>, cx: &mut Context<V>) -> Div {
    pane.on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
        if cols(this).move_drag(event) {
            cx.notify();
        }
    }))
    .on_mouse_up(
        MouseButton::Left,
        cx.listener(move |this, _, _, _| {
            cols(this).end_drag();
        }),
    )
    .on_mouse_up_out(
        MouseButton::Left,
        cx.listener(move |this, _, _, _| {
            cols(this).end_drag();
        }),
    )
}

/// A sheet row: the full width, so the fixed-width cells line up under the header in every row.
pub fn grid_row(cx: &App) -> Div {
    div().flex().flex_none().w_full().h(ROW).border_b_1().border_color(cx.theme().border)
}

/// The heading of a group of rows (a type of insumo, of recurso), one cell across the table.
pub fn group_row(name: impl Into<SharedString>, cx: &App) -> Div {
    super::row::summary(grid_row(cx), cx).child(cell(None, cx).text_sm().child(name.into()))
}

/// A compact 32px bordered row for virtualized picker, search and verification lists.
pub fn compact_row(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    div().id(id).flex().items_center().gap_2().h_8().px_2().border_b_1().border_color(cx.theme().border)
}

/// Flush full-height square confirm (`✓`) button for inline spreadsheet row editing.
pub fn inline_save_button(id: impl Into<ElementId>, width: Pixels, tooltip: impl Into<SharedString>, disabled: bool) -> Button {
    Button::new(id)
        .primary()
        .xsmall()
        .rounded(ButtonRounded::None)
        .h_full()
        .w(width)
        .icon(IconName::Check)
        .tooltip(tooltip)
        .disabled(disabled)
}

/// Flush full-height square cancel (`✕`) button for inline spreadsheet row editing.
pub fn inline_cancel_button(id: impl Into<ElementId>, width: Pixels, tooltip: impl Into<SharedString>) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .rounded(ButtonRounded::None)
        .h_full()
        .w(width)
        .icon(IconName::Close)
        .tooltip(tooltip)
}

/// The colors the views draw with, copied out of the theme: a few words, not the whole
/// theme (hundreds of colors and tokens) per row, and `cx` stays free for listeners.
#[derive(Clone, Copy)]
pub struct Colors {
    pub foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub border: Hsla,
    pub primary: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
}

pub fn colors(cx: &App) -> Colors {
    let theme = cx.theme();
    Colors {
        foreground: theme.foreground,
        muted: theme.muted,
        muted_foreground: theme.muted_foreground,
        accent: theme.accent,
        border: theme.border,
        primary: theme.primary,
        success: theme.success,
        warning: theme.warning,
        danger: theme.danger,
    }
}
