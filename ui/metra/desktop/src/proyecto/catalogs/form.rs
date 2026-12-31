//! Inline editor for a catalog row being made or edited directly inside the table row: reuses
//! `metra_ui::estilo::table` (`grid_row`, `input_cell`, `cell`) so every input fills its cell
//! square and flush with vertical gridlines, matching the Presupuesto sheet exactly.

use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonRounded, ButtonVariants},
        input::{InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::catalogs::{CatalogChange, CatalogEntry, CatalogList};
use rust_i18n::t;

use crate::comun::estilo::table::{cell, grid_row, inline_cancel_button, inline_save_button, input_cell};
use crate::inicio::Home;

/// Width of each square ✓ / ✕ button in an inline row (matches Presupuesto `SAVE_CANCEL`).
const SAVE_CANCEL: f32 = 28.;
/// Width of fixed middle columns (`Unidad`, `Tipo`, `IU`, `Código`, bar dimensions).
pub(super) const COL_W: f32 = 128.;
/// Width of count columns (`Proyectos`, `Partidas`/`Usos`).
pub(super) const NUM_W: f32 = 80.;

/// The types an input of the catalog may have (subpartidas are partidas, not inputs).
const INPUT_TYPES: [&str; 4] = ["labor", "material", "equipment", "subcontract"];

/// A row being made (`id` none) or edited inline: its fields in the order `fields` gives them,
/// an input's type, and how much uses it (who the change reaches).
pub(super) struct CatalogForm {
    id: Option<RecordId>,
    pub(super) fields: Vec<Entity<InputState>>,
    kind: RecordId,
    projects: u32,
    uses: u32,
    /// Enter in a field saves.
    _enter: Vec<Subscription>,
}

impl CatalogForm {
    pub(super) fn is_new(&self) -> bool {
        self.id.is_none()
    }

    pub(super) fn is_editing(&self, id: &RecordId) -> bool {
        self.id.as_ref() == Some(id)
    }
}

/// A field of the inline editor: its placeholder label and the row's text it starts from.
type FormField = (&'static str, fn(&CatalogEntry) -> &str);

/// What a list's inline editor edits (aligned with the table's column order).
fn fields(list: CatalogList) -> &'static [FormField] {
    match list {
        CatalogList::Inputs => &[("catalogs.name", |row| &row.name), ("catalogs.inputs_1", |row| &row.a), ("catalogs.inputs_3", |row| &row.c)],
        CatalogList::Items => &[("catalogs.name", |row| &row.name), ("catalogs.items_1", |row| &row.a)],
        CatalogList::Indices => &[("catalogs.name", |row| &row.name), ("catalogs.indices_1", |row| &row.a)],
        CatalogList::Units => &[("catalogs.name", |row| &row.name)],
        CatalogList::Bars => {
            &[("catalogs.name", |row| &row.name), ("catalogs.bars_1", |row| &row.a), ("catalogs.bars_2", |row| &row.b), ("catalogs.bars_3", |row| &row.c), ("catalogs.bars_4", |row| &row.d)]
        }
    }
}

impl Home {
    /// Opens the inline editor for a new row (`row` none) or for `row`.
    pub(super) fn open_catalog_form(&mut self, row: Option<&CatalogEntry>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_edit_catalogs() {
            return;
        }
        let list = self.catalogs.list;
        let fields: Vec<Entity<InputState>> = fields(list)
            .iter()
            .map(|(label, value)| {
                let text = row.map(|row| value(row).to_owned()).unwrap_or_default();
                cx.new(|cx| InputState::new(window, cx).default_value(text).placeholder(t!(*label).to_string()))
            })
            .collect();
        let enter = fields
            .iter()
            .map(|field| {
                cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_catalog_form(window, cx);
                    }
                })
            })
            .collect();
        if let Some(first) = fields.first() {
            first.update(cx, |field, cx| field.focus(window, cx));
        }
        if row.is_none() {
            self.catalogs.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        let kind = row.filter(|row| !row.kind.is_empty()).map_or("material", |row| row.kind.as_str());
        self.catalogs.form = Some(CatalogForm {
            id: row.map(|row| row.id.clone()),
            fields,
            kind: RecordId::new("input_type", kind),
            projects: row.map_or(0, |row| row.projects),
            uses: row.map_or(0, |row| row.uses),
            _enter: enter,
        });
        cx.notify();
    }

    /// Edits the row `id` inline (a double click, the menu or «Editar»).
    pub(super) fn edit_catalog_row(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.catalogs.rows.iter().find(|row| row.id == *id).cloned() {
            self.open_catalog_form(Some(&row), window, cx);
        }
    }

    /// The change the inline editor holds, or what is wrong with a number typed.
    fn catalog_form_change(&self, cx: &App) -> Result<CatalogChange, String> {
        let Some(form) = self.catalogs.form.as_ref() else {
            return Err(String::new());
        };
        let text = |at: usize| form.fields.get(at).map(|field| field.read(cx).value().trim().to_owned()).unwrap_or_default();
        let number = |at: usize| {
            let typed = text(at).replace(',', ".");
            if typed.is_empty() {
                return Ok(0.);
            }
            typed.parse::<f64>().map_err(|_| t!("catalogs.bad_number", text = typed).to_string())
        };
        let id = form.id.clone();
        Ok(match self.catalogs.list {
            CatalogList::Inputs => {
                let index = Some(text(2)).filter(|index| !index.is_empty());
                CatalogChange::SaveInput { id, name: text(0), unit: text(1), kind: form.kind.clone(), index }
            }
            CatalogList::Items => CatalogChange::SaveItem { id, name: text(0), unit: text(1) },
            CatalogList::Indices => CatalogChange::SaveIndex { id, code: text(1), name: text(0) },
            CatalogList::Units => CatalogChange::SaveUnit { id, name: text(0) },
            CatalogList::Bars => CatalogChange::SaveBar { id, name: text(0), diameter: number(1)?, weight: number(2)?, hook: number(3)?, splice: number(4)? },
        })
    }

    /// Saves the inline editor: at once when nothing uses the row, after a dialog that says how
    /// far the change goes when something does.
    pub(super) fn save_catalog_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let change = match self.catalog_form_change(cx) {
            Ok(change) => change,
            Err(error) => {
                self.status.say_error(error);
                cx.notify();
                return;
            }
        };
        let saved = |_| t!("catalogs.saved").to_string();
        let Some((projects, uses)) = self.catalogs.form.as_ref().filter(|form| form.uses > 0).map(|form| (form.projects, form.uses)) else {
            return self.change_catalog(change, saved, cx);
        };
        let warning = self.reach(uses, projects);
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (weak, change) = (weak.clone(), change.clone());
            dialog.title(t!("catalogs.save_title")).description(t!("catalogs.save_warning", reach = warning.clone()).to_string()).confirm().ok_text(t!("catalogs.save")).on_ok(move |_, _, cx| {
                let change = change.clone();
                let _ = weak.update(cx, |state, cx| state.change_catalog(change, saved, cx));
                true
            })
        });
    }

    /// Renders the active inline editor aligned directly to the table's spreadsheet cells, with
    /// full-bleed square `input_cell` fields and flush square ✓ / ✕ buttons (identical to Presupuesto).
    pub(super) fn catalog_inline_row(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = self.catalogs.form.as_ref() else {
            return div();
        };
        let list = self.catalogs.list;
        let busy = self.status.busy;
        let mut row = grid_row(cx).bg(cx.theme().accent).capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                this.catalogs.form = None;
                cx.notify();
            }
        }));

        // Column 0: Name (flex_1, full-cell square input).
        row = row.child(input_cell(None, &form.fields[0], busy, cx));

        // Middle columns aligned 1:1 with `catalog_head` / `catalog_line` (`px(COL_W)`).
        match list {
            CatalogList::Inputs => {
                // Unit
                row = row.child(input_cell(Some(px(COL_W)), &form.fields[1], busy, cx));
                // Input type full-cell square dropdown
                let current_key = form.kind.key_str();
                let current_label = t!(format!("catalogs.type_{current_key}")).to_string();
                let home = cx.entity().downgrade();
                row = row.child(
                    cell(Some(px(COL_W)), cx).px_0().child(
                        Button::new("catalog-inline-type")
                            .ghost()
                            .xsmall()
                            .rounded(ButtonRounded::None)
                            .size_full()
                            .justify_between()
                            .px_2()
                            .label(current_label)
                            .dropdown_caret(true)
                            .disabled(busy)
                            .dropdown_menu(move |mut menu, _, _| {
                                for kind in INPUT_TYPES {
                                    let home = home.clone();
                                    let id = RecordId::new("input_type", kind);
                                    menu = menu.item(PopupMenuItem::new(t!(format!("catalogs.type_{kind}"))).on_click(move |_, _, cx| {
                                        let _ = home.update(cx, |this, cx| {
                                            if let Some(form) = &mut this.catalogs.form {
                                                form.kind = id.clone();
                                                cx.notify();
                                            }
                                        });
                                    }));
                                }
                                menu
                            }),
                    ),
                );
                // Unified Index (IU)
                row = row.child(input_cell(Some(px(COL_W)), &form.fields[2], busy, cx));
            }
            CatalogList::Items => {
                row = row.child(input_cell(Some(px(COL_W)), &form.fields[1], busy, cx));
            }
            CatalogList::Indices => {
                // Existing index keeps its code immutable.
                let fixed = form.id.is_some();
                row = row.child(input_cell(Some(px(COL_W)), &form.fields[1], busy || fixed, cx));
            }
            CatalogList::Units => {}
            CatalogList::Bars => {
                for field in &form.fields[1..] {
                    row = row.child(input_cell(Some(px(COL_W)), field, busy, cx));
                }
            }
        }

        // Rightmost action cell(s): flush square ✓ / ✕ buttons occupying the exact count columns width.
        let actions_w = if list.per_project() { px(NUM_W * 2.) } else { px(NUM_W) };
        let actions = div()
            .flex()
            .items_center()
            .justify_end()
            .w(actions_w)
            .h_full()
            .flex_none()
            .child(inline_save_button("catalog-save", px(SAVE_CANCEL), t!("catalogs.save"), busy).on_click(cx.listener(|this, _, window, cx| this.save_catalog_form(window, cx))))
            .child(inline_cancel_button("catalog-cancel", px(SAVE_CANCEL), t!("catalogs.cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.catalogs.form = None;
                cx.notify();
            })));
        row.child(actions)
    }
}
