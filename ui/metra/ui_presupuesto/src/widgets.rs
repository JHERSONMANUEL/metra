//! The building blocks of the budget's pages that are its own: column widths, input type tags, suggestion lists, menu entries and the
//! save/cancel pair of a row being edited. A page composes these; none of them knows a page.


use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Icon,
        input::InputState,
    },
    *,
};
use metra_app::marks::KeyedOwner;
pub(super) use metra_app::marks::{ListActions, keyed};
use metra_comun::RecordId;
use metra_presupuesto::BudgetItem;
use rust_i18n::t;

pub(super) use metra_presupuesto::format::{display_code, money};

use super::Budget;

/// Column widths shared across non-resizable helper widgets.
pub(super) const UNIT: f32 = 56.;
pub(super) const MARK: f32 = 18.;
pub(super) const ACTIONS: f32 = 60.;
/// How far each level steps in under its title (the sheet, gastos generales). 0 lines them all up.
pub(super) const INDENT: f32 = 10.;

/// The indent of a row at `depth` (1 is the outermost title, flush left).
pub(super) fn indent(depth: usize) -> Pixels {
    px(depth.saturating_sub(1) as f32 * INDENT)
}
/// Each of the save and cancel buttons: together they fill an `ACTIONS` cell (less its border).
const SAVE_CANCEL: f32 = (ACTIONS - 1.) / 2.;

/// "Título" for the first level, "Subtítulo" below it.
pub(super) fn title_label(item: &BudgetItem) -> String {
    if item.depth() == 1 { t!("budget.title_level").to_string() } else { t!("budget.subtitle_level").to_string() }
}

/// Short label and color of each fixed input type, in sheet order.
pub(super) const TYPE_TAGS: [(&str, &str, u32); 5] =
    [("labor", "MO", 0xf97316), ("material", "MT", 0x2563eb), ("equipment", "EQ", 0x16a34a), ("subcontract", "SC", 0x9333ea), ("subitem", "SP", 0x1e3a8a)];

/// Marker color for subpartidas (avoids allocating a temporary `RecordId` on every render).
pub(super) const SUBITEM_COLOR: u32 = TYPE_TAGS[4].2;

/// Uppercases `text` without allocating when already ASCII uppercase.
pub(super) fn upper(text: &str) -> std::borrow::Cow<'_, str> {
    if text.bytes().all(|b| !b.is_ascii_lowercase() && b < 0x80) {
        std::borrow::Cow::Borrowed(text)
    } else {
        std::borrow::Cow::Owned(text.to_uppercase())
    }
}

pub(super) fn type_key(id: &RecordId) -> Option<&str> {
    Some(id.key_str()).filter(|key| !key.is_empty())
}

pub(super) fn type_color(id: &RecordId) -> u32 {
    TYPE_TAGS.iter().find(|(key, ..)| type_key(id) == Some(*key)).map(|(.., color)| *color).unwrap_or(0x9ca3af)
}

pub(super) fn type_order(id: &RecordId) -> usize {
    TYPE_TAGS.iter().position(|(key, ..)| type_key(id) == Some(*key)).unwrap_or(TYPE_TAGS.len())
}

pub(super) fn marker(color: u32) -> Div {
    div().w_2p5().h_2p5().flex_none().bg(rgb(color))
}

/// Most suggestions shown under a field.
pub(super) const SUGGESTIONS: usize = 6;

/// The box that holds suggestions under a field.
pub(super) fn suggestion_list(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .mx_2()
        .mb_2()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .child(div().px_2().py_1().text_xs().font_semibold().text_color(cx.theme().muted_foreground).child(t!("budget.suggestions")))
}

/// One clickable suggestion.
pub(super) fn suggestion(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let accent = cx.theme().accent;
    div().id(id).flex().items_center().gap_2().px_2().py_1().border_t_1().border_color(cx.theme().border).cursor_pointer().hover(move |row| row.bg(accent))
}

/// Last line of a suggestion list: what is typed and matches no name becomes a new catalog
/// entry, shared by every project, once it is saved.
pub(super) fn new_name_hint(typed: &str, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::Plus).size_3().flex_none())
        .child(div().truncate().child(t!("budget.new_catalog_name", name = typed)))
}

/// Menu entries that act on the budget: `metra_ui`'s, for any view.
pub(super) use metra_app::estilo::menu::{entry, entry_keys};

/// The budget's lists take the keys as the catalogs' do (`marks::keyed`).
impl KeyedOwner for Budget {
    fn editing(&self) -> bool {
        self.editor.is_some()
    }

    fn locked(&self) -> bool {
        Budget::locked(self)
    }

    fn took_keys(&mut self, focus: &FocusHandle) {
        self.list_keys = Some(focus.clone());
    }
}

/// A tooltip with the keys that do the same: «Subir · Alt+↑».
pub(super) fn tip_keys(tip: &str, keys: &str) -> String {
    format!("{} · {}", t!(tip), t!(keys))
}

pub(super) use metra_app::estilo::{
    row::hoverable,
    table::{
        ColEdge, ColWidths, cell, colors, fit_money_width, fit_text_width, grid_row, header_cell, header_cell_resizable, header_row, inline_cancel_button, inline_save_button, input_cell,
        number_cell, pane, record_id, resizable_pane, scroll_body, text,
    },
};

/// Lightweight icon action button for virtualized table rows: avoids `Button`'s per-row
/// `use_keyed_state` `Entity<FocusHandle>` + observer churn during scrolling.
pub(super) fn row_icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    tooltip: Option<SharedString>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let theme = colors(cx);
    let hover_bg = cx.theme().secondary_hover;
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded_sm()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            if !disabled {
                on_click(event, window, cx);
            }
        })
        .child(Icon::new(icon).size(px(13.)).text_color(if disabled { theme.muted_foreground } else { theme.foreground }));
    if !disabled {
        el = el.cursor_pointer().hover(move |s| s.bg(hover_bg));
    }
    if let Some(tip) = tooltip {
        el = el.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx));
    }
    el
}

/// The delete button of a row in a list (every list takes the keys, `marks::keyed`): the same
/// icon on every page, and its tooltip says Supr does the same. Zero `Entity<FocusHandle>` per row.
pub(super) fn keyed_delete_button(
    id: impl Into<ElementId>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    keyed_delete_button_with_tip(id, tip_keys("budget.delete", "keys.delete"), disabled, on_click, cx)
}

/// Variant accepting a pre-formatted tooltip `SharedString` so virtualized lists avoid
/// re-formatting `tip_keys` for every visible row on every frame.
pub(super) fn keyed_delete_button_with_tip(
    id: impl Into<ElementId>,
    tooltip: impl Into<SharedString>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    row_icon_button(id, IconName::Delete, Some(tooltip.into()), disabled, on_click, cx)
}

/// Reusable inline template-name prompt shared by Footer and Overheads: holds the `InputState`,
/// Enter subscription, and optional template ID being renamed.
#[derive(Default)]
pub(crate) struct TemplatePrompt {
    pub(crate) input: Option<(Entity<InputState>, Subscription)>,
    pub(crate) renaming: Option<RecordId>,
}

impl TemplatePrompt {
    pub(crate) fn is_open(&self) -> bool {
        self.input.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        self.input = None;
        self.renaming = None;
    }

    pub(crate) fn ask(&mut self, placeholder: impl Into<SharedString>, on_enter: fn(&mut Budget, &mut Context<Budget>), window: &mut Window, cx: &mut Context<Budget>) {
        let placeholder = placeholder.into();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |state, cx| state.focus(window, cx));
        let enter = metra_app::on_enter(&input, cx, on_enter);
        self.input = Some((input, enter));
        self.renaming = None;
    }

    pub(crate) fn ask_rename(
        &mut self,
        template: RecordId,
        current: &str,
        placeholder: impl Into<SharedString>,
        on_enter: fn(&mut Budget, &mut Context<Budget>),
        window: &mut Window,
        cx: &mut Context<Budget>,
    ) {
        self.ask(placeholder, on_enter, window, cx);
        if let Some((input, _)) = &self.input {
            input.update(cx, |state, cx| state.set_value(current.to_owned(), window, cx));
        }
        self.renaming = Some(template);
    }

    pub(crate) fn take(&mut self, cx: &App) -> Option<(String, Option<RecordId>)> {
        let (input, _) = self.input.take()?;
        let name = input.read(cx).value().trim().to_string();
        Some((name, self.renaming.take()))
    }
}

impl Budget {
    /// Escape on a row being edited cancels it.
    pub(super) fn escape_cancels(&self, row: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        row.capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                this.cancel_edit(cx);
                this.close_acu_add(cx);
            }
        }))
    }

    pub(super) fn save_cancel(&self, id: &'static str, cx: &mut Context<Self>) -> Div {
        // Square, the row's full height, flush with the cell: part of the sheet, not a toolbar.
        div()
            .flex()
            .h_full()
            .child(
                inline_save_button(SharedString::from(format!("{id}-save")), px(SAVE_CANCEL), t!("budget.save"), self.status.busy || self.stale)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
            .child(
                inline_cancel_button(SharedString::from(format!("{id}-cancel")), px(SAVE_CANCEL), t!("budget.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_edit(cx))),
            )
    }
}
