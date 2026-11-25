//! The form of a row being made or edited: its fields per list, an input's type, the change it
//! holds and the dialog that says how far a used row's change goes.

use bix_core::comun::RecordId;
use bix_core::menu_proyecto::{CatalogChange, CatalogEntry, CatalogList};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::inicio::Home;

/// The types an input of the catalog may have (subpartidas are partidas, not inputs).
const INPUT_TYPES: [&str; 4] = ["labor", "material", "equipment", "subcontract"];

/// A row being made (`id` none) or edited: its fields in the order `fields` gives them, an
/// input's type, and how much uses it (who the change reaches).
pub(super) struct CatalogForm {
    id: Option<RecordId>,
    pub(super) fields: Vec<Entity<InputState>>,
    kind: RecordId,
    projects: u32,
    uses: u32,
    /// Enter in a field saves.
    _enter: Vec<Subscription>,
}

/// A field of a form: its label and the row's text it starts from.
type FormField = (&'static str, fn(&CatalogEntry) -> &str);

/// What a list's form edits.
fn fields(list: CatalogList) -> &'static [FormField] {
    match list {
        CatalogList::Inputs => &[("catalogs.name", |row| &row.name), ("catalogs.inputs_1", |row| &row.a), ("catalogs.inputs_3", |row| &row.c)],
        CatalogList::Items => &[("catalogs.name", |row| &row.name), ("catalogs.items_1", |row| &row.a)],
        CatalogList::Indices => &[("catalogs.indices_1", |row| &row.a), ("catalogs.name", |row| &row.name)],
        CatalogList::Units => &[("catalogs.name", |row| &row.name)],
        CatalogList::Bars => {
            &[("catalogs.name", |row| &row.name), ("catalogs.bars_1", |row| &row.a), ("catalogs.bars_2", |row| &row.b), ("catalogs.bars_3", |row| &row.c), ("catalogs.bars_4", |row| &row.d)]
        }
    }
}

impl Home {
    /// Opens the form for a new row (`row` none) or for `row`.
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
        let kind = row.filter(|row| !row.kind.is_empty()).map_or("material", |row| row.kind.as_str());
        self.catalogs.replace = None;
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

    /// Edits the row `id` (a double click, the menu or «Editar»).
    pub(super) fn edit_catalog_row(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.catalogs.rows.iter().find(|row| row.id == *id).cloned() {
            self.open_catalog_form(Some(&row), window, cx);
        }
    }

    /// The change the form holds, or what is wrong with a number typed.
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
            CatalogList::Indices => CatalogChange::SaveIndex { id, code: text(0), name: text(1) },
            CatalogList::Units => CatalogChange::SaveUnit { id, name: text(0) },
            CatalogList::Bars => CatalogChange::SaveBar { id, name: text(0), diameter: number(1)?, weight: number(2)?, hook: number(3)?, splice: number(4)? },
        })
    }

    /// Saves the form: at once when nothing uses the row, after a dialog that says how far the
    /// change goes when something does.
    pub(super) fn save_catalog_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let change = match self.catalog_form_change(cx) {
            Ok(change) => change,
            Err(error) => {
                self.error = true;
                self.message = error.into();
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

    /// The row being made or edited: its fields, an input's type, who the change reaches, and
    /// Guardar / Cancelar.
    pub(super) fn catalog_form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let form = self.catalogs.form.as_ref()?;
        let list = self.catalogs.list;
        let (muted, border, accent) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().accent);
        let mut inputs = div().flex().flex_wrap().items_end().gap_3();
        for (at, ((label, _), field)) in fields(list).iter().zip(&form.fields).enumerate() {
            // An index keeps its code: inputs and pie lines name it by that.
            let fixed = list == CatalogList::Indices && at == 0 && form.id.is_some();
            inputs = inputs.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(at == 0 && list != CatalogList::Indices, |field| field.flex_1().min_w(px(240.)))
                    .when(at > 0 || list == CatalogList::Indices, |field| field.w(px(140.)))
                    .child(div().text_xs().text_color(muted).child(t!(*label).to_string()))
                    .child(Input::new(field).small().disabled(self.busy || fixed)),
            );
        }
        let mut body = div().flex().flex_col().gap_2().p_3().rounded_lg().border_1().border_color(border).bg(accent).child(inputs);
        if list == CatalogList::Inputs {
            let mut types = div().flex().flex_wrap().items_center().gap_1();
            for kind in INPUT_TYPES {
                let id = RecordId::new("input_type", kind);
                types = types.child(Button::new(SharedString::from(format!("catalog-type-{kind}"))).outline().xsmall().label(t!(format!("catalogs.type_{kind}"))).selected(form.kind == id).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(form) = &mut this.catalogs.form {
                            form.kind = id.clone();
                        }
                        cx.notify();
                    }),
                ));
            }
            body = body.child(types);
        }
        let note = match (form.id.is_some(), form.uses) {
            (false, _) => t!("catalogs.new_note").to_string(),
            (true, 0) => t!("catalogs.unused_note").to_string(),
            (true, uses) => t!("catalogs.used_note", reach = self.reach(uses, form.projects)).to_string(),
        };
        let buttons = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().text_xs().text_color(muted).child(note))
            .child(Button::new("catalog-cancel").ghost().small().label(t!("catalogs.cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.catalogs.form = None;
                cx.notify();
            })))
            .child(Button::new("catalog-save").primary().small().label(t!("catalogs.save")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.save_catalog_form(window, cx))));
        Some(body.child(buttons))
    }
}
