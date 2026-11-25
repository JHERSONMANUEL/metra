//! The building blocks of the budget's pages that are its own: column widths, input type tags, suggestion lists, menu entries and the
//! save/cancel pair of a row being edited. A page composes these; none of them knows a page.

use std::rc::Rc;

use crate::comun::marks::KeyedOwner;
pub(super) use crate::comun::marks::{ListActions, keyed};
use bix_core::comun::{RecordId, RecordIdKey};
use bix_core::presupuesto::BudgetItem;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonRounded, ButtonVariants},
        menu::PopupMenuItem,
    },
    *,
};
use rust_i18n::t;

pub(super) use bix_core::presupuesto::format::{display_code, money};

use super::Budget;

/// Column widths of the sheets, shared so the same column lines up on every page.
pub(super) const UNIT: f32 = 56.;
pub(super) const AMOUNT: f32 = 84.;
pub(super) const TOTAL: f32 = 104.;
pub(super) const MARK: f32 = 18.;
pub(super) const CREW: f32 = 72.;
pub(super) const WASTE: f32 = 60.;
pub(super) const PRICE: f32 = 76.;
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

pub(super) fn type_key(id: &RecordId) -> Option<&str> {
    match &id.key {
        RecordIdKey::String(key) => Some(key.as_str()),
        _ => None,
    }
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

/// A menu entry that runs `f` on the budget.
pub(super) fn entry(label: impl Into<SharedString>, budget: &WeakEntity<Budget>, f: impl Fn(&mut Budget, &mut Window, &mut Context<Budget>) + 'static) -> PopupMenuItem {
    let budget = budget.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = budget.update(cx, |this, cx| f(this, window, cx));
    })
}

/// A menu entry with its keys at the right, muted, as the sheet's keyboard takes them
/// (`hoja/keys.rs`): the menu teaches the shortcut while it is used.
pub(super) fn entry_keys(
    label: impl Into<SharedString>,
    keys: impl Into<SharedString>,
    budget: &WeakEntity<Budget>,
    f: impl Fn(&mut Budget, &mut Window, &mut Context<Budget>) + 'static,
) -> PopupMenuItem {
    let (label, keys, budget) = (label.into(), keys.into(), budget.clone());
    PopupMenuItem::element(move |_, cx| {
        div().flex().w_full().items_center().justify_between().gap_6().child(label.clone()).child(div().text_xs().text_color(cx.theme().muted_foreground).child(keys.clone()))
    })
    .on_click(move |_, window, cx| {
        let _ = budget.update(cx, |this, cx| f(this, window, cx));
    })
}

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

pub(super) use crate::comun::estilo::{
    row::hoverable,
    table::{cell, colors, grid_row, header_cell, header_row, input_cell, number_cell, pane, record_id, scroll_body, text},
};

/// The delete button of a row in a list (every list takes the keys, `marks::keyed`): the same
/// icon on every page, and its tooltip says Supr does the same.
pub(super) fn keyed_delete_button(id: impl Into<ElementId>, disabled: bool) -> Button {
    Button::new(id).ghost().xsmall().icon(IconName::Delete).tooltip(tip_keys("budget.delete", "keys.delete")).disabled(disabled)
}

/// What a segment or a toolbar action does when pressed.
pub(super) type Handler = Rc<dyn Fn(&mut Budget, &mut Window, &mut Context<Budget>)>;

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
                Button::new(SharedString::from(format!("{id}-save")))
                    .primary()
                    .xsmall()
                    .rounded(ButtonRounded::None)
                    .h_full()
                    .w(px(SAVE_CANCEL))
                    .icon(IconName::Check)
                    .tooltip(t!("budget.save"))
                    .disabled(self.busy || self.stale)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
            .child(
                Button::new(SharedString::from(format!("{id}-cancel")))
                    .ghost()
                    .xsmall()
                    .rounded(ButtonRounded::None)
                    .h_full()
                    .w(px(SAVE_CANCEL))
                    .icon(IconName::Close)
                    .tooltip(t!("budget.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_edit(cx))),
            )
    }
}
