//! Editing the ACU of the row on screen: the add row (inputs, catalog names, subpartidas),
//! copying an analysis, opening a subpartida and the yield.

use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{AcuRow, BudgetChange, CatalogInput, InputType, ItemKind, ProjectInput, is_percent_of_labor, review::has_labor};
use rust_i18n::t;

use crate::{
    Budget, Edit,
    acus::{AcuForm, Replacing, YieldForm},
    editor::{is_type, number, value},
    pick_items::Pick,
    widgets::type_order,
};
use metra_presupuesto::Amount;

impl Budget {
    pub(crate) fn set_acu_type(&mut self, id: RecordId, cx: &mut Context<Self>) {
        // A linked input keeps its own type.
        if self.acu.form.as_ref().is_some_and(|form| form.input.is_some()) {
            return;
        }
        self.acu.input_type = Some(id);
        if let Some(form) = &mut self.acu.form {
            form.sub = None;
        }
        cx.notify();
    }

    /// The add row is set to subpartidas: it searches partidas instead of inputs.
    pub(crate) fn adding_sub(&self) -> bool {
        self.acu.input_type.as_ref().is_some_and(|id| is_type(id, "subitem"))
    }

    /// A partida or subpartida picked for the row: its name and unit fill in, its unit cost is
    /// the price.
    pub(crate) fn pick_sub(&mut self, id: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.snapshot.item(&id).cloned() else {
            return;
        };
        let Some(form) = &mut self.acu.form else {
            return;
        };
        form.name.update(cx, |state, cx| state.set_value(item.item.clone(), window, cx));
        form.unit.update(cx, |state, cx| state.set_value(item.unit.clone(), window, cx));
        let price = format!("{:.2}", item.unit_cost.get());
        form.price.update(cx, |state, cx| state.set_value(price, window, cx));
        form.quantity.update(cx, |state, cx| state.focus(window, cx));
        form.sub = Some(id);
        cx.notify();
    }

    /// Copies the analysis of `source` (any project) into the partida on screen.
    pub(crate) fn copy_acu(&mut self, source: RecordId, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        let change = BudgetChange::CopyAcu { item: item.id.clone(), source };
        self.run(Some(change), cx);
    }

    /// The name and unit of a subpartida, edited in its heading (it has no row in the sheet).
    pub(crate) fn edit_subitem(&mut self, id: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.subitem(&id).is_none() {
            return;
        }
        self.edit(Edit::Item { id: Some(id), kind: ItemKind::Subitem, parent: None, code: None, recode: false }, window, cx);
    }

    /// Shows the ACU of a partida or subpartida used in the one on screen: a subpartida on its
    /// own page (the list at the left, its ACU at the right), a partida on the sheet.
    pub(crate) fn open_sub(&mut self, id: RecordId, cx: &mut Context<Self>) {
        // Nothing changes while saving, nor when what is typed in a row cannot be kept.
        if self.status.busy || !self.keep_typed(cx) || self.status.busy {
            return;
        }
        self.close_acu_add(cx);
        let module = match self.snapshot.subitem(&id) {
            Some(_) => crate::Module::Subitems,
            None => crate::Module::Items,
        };
        if self.module != module {
            self.open_module(module, cx);
        }
        self.detail.tab = crate::Tab::Acu;
        self.select(id, cx);
    }

    /// Links an input of this project: unit, price and type come from it and lock.
    /// Picking from the list also writes its name; typing it exactly leaves the text as typed.
    pub(crate) fn link_input(&mut self, id: RecordId, write_name: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.snapshot.input(&id).cloned() else {
            return;
        };
        let crew_type = InputType::priced_by_crew(&input.type_id, &input.unit_name);
        let Some(form) = &mut self.acu.form else {
            return;
        };
        // set_value does not emit Change, so the link survives.
        if write_name {
            form.name.update(cx, |state, cx| state.set_value(input.name.clone(), window, cx));
        }
        form.unit.update(cx, |state, cx| state.set_value(input.unit_name.clone(), window, cx));
        let price = format!("{:.2}", input.price.get());
        form.price.update(cx, |state, cx| state.set_value(price, window, cx));
        form.input = Some(id);
        let next = if crew_type { &form.crew } else { &form.quantity };
        if write_name {
            next.update(cx, |state, cx| state.focus(window, cx));
        }
        self.acu.input_type = Some(input.type_id);
        cx.notify();
    }

    pub(crate) fn pick_input(&mut self, id: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.link_input(id, true, window, cx);
    }

    /// The input is already in this partida's ACU: its row opens instead of a second one.
    pub(crate) fn edit_acu_row(&mut self, row: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_acu_add(cx);
        self.edit(Edit::Acu(row), window, cx);
    }

    /// A name from another project: its unit and type come along, the price is this
    /// project's own, so it is left empty to be typed.
    pub(crate) fn pick_catalog_input(&mut self, known: &CatalogInput, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.acu.form else {
            return;
        };
        form.input = None;
        form.name.update(cx, |state, cx| state.set_value(known.name.clone(), window, cx));
        form.unit.update(cx, |state, cx| state.set_value(known.unit.clone(), window, cx));
        form.price.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.acu.input_type = Some(known.type_id.clone());
        cx.notify();
    }

    /// Whether the ACU row asks for a crew (labor, equipment) instead of a quantity.
    pub(crate) fn acu_row_uses_crew(&self, cx: &App) -> bool {
        let percent = self.acu.form.as_ref().is_some_and(|form| is_percent_of_labor(&value(&form.unit, cx)));
        self.acu.input_type.as_ref().is_some_and(InputType::uses_crew) && !percent && !self.adding_sub()
    }

    pub(crate) fn add_acu_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let (Some(form), Some(item)) = (&self.acu.form, self.current_item()) else {
            return;
        };
        if self.adding_sub() {
            let change = (|| -> Result<BudgetChange, String> {
                // Picked from this project's list: new ones are made on the subpartidas page.
                let sub = form.sub.clone().ok_or_else(|| t!("budget.sub_pick").to_string())?;
                if self.snapshot.sub_rows(&item.id).any(|row| row.sub_id == sub) {
                    return Err(t!("sheet.sub_already").to_string());
                }
                let quantity = number(&value(&form.quantity, cx), false)?.unwrap_or(0.);
                if quantity == 0. {
                    return Err(t!("sheet.quantity_needed").to_string());
                }
                Ok(BudgetChange::AddSub {
                    item: item.id.clone(),
                    sub: Some(sub),
                    source: None,
                    name: value(&form.name, cx),
                    unit: value(&form.unit, cx),
                    quantity,
                    waste: number(&value(&form.waste, cx), true)?.unwrap_or(0.),
                })
            })();
            self.submit(change, cx);
            return;
        }
        let crew_row = self.acu_row_uses_crew(cx);
        let material = self.acu.input_type.as_ref().is_some_and(|id| is_type(id, "material"));
        let change = (|| -> Result<BudgetChange, String> {
            // An input appears once per partida (the database enforces it too).
            if form.input.as_ref().is_some_and(|input| self.snapshot.acu_row_of(&item.id, input).is_some()) {
                return Err(rust_i18n::t!("budget.already_in_acu").to_string());
            }
            let kind = self.acu.input_type.clone().ok_or_else(|| t!("sheet.pick_input_type").to_string())?;
            // Hand tools are a percentage of the labor: without labor they would cost nothing.
            if is_percent_of_labor(&value(&form.unit, cx)) && !has_labor(&self.snapshot, &item.id) {
                return Err(t!("review.tools_need_labor").to_string());
            }
            let crew = if crew_row { number(&value(&form.crew, cx), false)?.unwrap_or(0.) } else { 0. };
            let quantity = if crew_row { 0. } else { number(&value(&form.quantity, cx), false)?.unwrap_or(0.) };
            if crew_row && crew == 0. {
                return Err(t!("sheet.crew_needed").to_string());
            }
            if !crew_row && quantity == 0. {
                return Err(t!("sheet.quantity_needed").to_string());
            }
            Ok(BudgetChange::AddAcu {
                item: item.id.clone(),
                input: form.input.clone(),
                kind,
                name: value(&form.name, cx),
                unit: value(&form.unit, cx),
                price: number(&value(&form.price, cx), false)?.unwrap_or(0.),
                quantity,
                crew,
                waste: if material { number(&value(&form.waste, cx), true)?.unwrap_or(0.) } else { 0. },
                index: None,
            })
        })();
        // Replacing a row's input: the new row goes in, then the old one leaves; in several
        // partidas, the dialog asks which ones first.
        match (change, self.acu.replacing.clone()) {
            (Ok(with), Some(Replacing { row, several: true })) => {
                let here = item.id.clone();
                self.close_acu_add(cx);
                self.open_pick(Pick::Swap { row, with: Box::new(with) }, Some(here), window, cx)
            }
            (Ok(change), Some(Replacing { row, .. })) => {
                self.acu.replacing = None;
                self.run_all(vec![change, BudgetChange::DeleteAcu(row)], cx)
            }
            (change, _) => self.submit(change, cx),
        }
    }

    /// The input for the whole project: its row opens on the inputs page, where name, unit,
    /// type and price are the project's, so every ACU using it follows.
    pub(crate) fn edit_input_everywhere(&mut self, input: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_acu_add(cx);
        self.module = crate::Module::Inputs;
        self.edit(Edit::Input(input), window, cx);
    }

    /// Another input in the row's place: the add row opens with the row's amounts, and the
    /// input typed in it takes the row's place here or, with `several`, in the partidas picked
    /// next. The rest of the project keeps its own.
    pub(crate) fn replace_acu_input(&mut self, row: RecordId, several: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(acu) = self.snapshot.acu(&row).cloned() else {
            return;
        };
        let Some(input) = self.snapshot.input(&acu.input_id).cloned() else {
            return;
        };
        self.open_acu_add(Some(input.type_id.clone()), window, cx);
        let Some(form) = &self.acu.form else {
            return;
        };
        // set_value does not emit Change: the name stays unlinked until it is typed.
        let fill = |field: &Entity<InputState>, text: String, window: &mut Window, cx: &mut Context<Self>| {
            field.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        let amount = |value: Amount| if value.get() > 0. { value.get().to_string() } else { String::new() };
        fill(&form.name, input.name.clone(), window, cx);
        fill(&form.unit, input.unit_name.clone(), window, cx);
        fill(&form.price, format!("{:.2}", input.price.get()), window, cx);
        fill(&form.crew, amount(acu.crew_size), window, cx);
        fill(&form.quantity, amount(acu.quantity), window, cx);
        fill(&form.waste, amount(acu.waste), window, cx);
        self.acu.replacing = Some(Replacing { row, several });
        self.status.error = false;
        let hint = if several { "budget.replace_several_hint" } else { "budget.replace_hint" };
        self.status.message = t!(hint, input = input.name).into();
        cx.notify();
    }

    pub(crate) fn save_yield(&mut self, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(form) = &self.acu.yield_form else {
            return;
        };
        let Some(item) = self.snapshot.item(&form.item) else {
            return;
        };
        let change = (|| -> Result<Option<BudgetChange>, String> {
            let productivity = number(&value(&form.productivity, cx), false)?.unwrap_or(0.);
            let hours = number(&value(&form.hours, cx), false)?.unwrap_or(0.);
            // Leaving the field without changing it saves nothing.
            let same = |stored: Amount, typed: f64| (stored.get() - typed).abs() < 1e-9;
            if same(item.productivity, productivity) && same(item.hours_per_day, hours) {
                return Ok(None);
            }
            Ok(Some(BudgetChange::SaveYield { item: form.item.clone(), productivity, hours }))
        })();
        match change {
            Ok(None) => {}
            Ok(Some(change)) => self.run(Some(change), cx),
            Err(error) => self.submit(Err(error), cx),
        }
    }

    /// Opens the add row; `kind` presets the type (the "add subitem" button uses subitems).
    pub(crate) fn open_acu_add(&mut self, kind: Option<RecordId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        self.acu.adding = true;
        self.acu.replacing = None;
        self.editor = None;
        self.acu.form = None;
        if let Some(kind) = kind {
            self.acu.input_type = Some(kind);
        }
        self.ensure_acu_forms(window, cx);
        if let Some(form) = &self.acu.form {
            form.name.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    pub(crate) fn close_acu_add(&mut self, cx: &mut Context<Self>) {
        self.acu.adding = false;
        self.acu.replacing = None;
        self.acu.form = None;
        cx.notify();
    }
}

/// The ACU tab's forms, built when a window is at hand: the yield and the add row.
impl Budget {
    pub(crate) fn ensure_acu_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail.tab != crate::Tab::Acu || !matches!(self.module, crate::Module::Items | crate::Module::Subitems) {
            self.acu.yield_form = None;
            return;
        }
        let Some((id, saved)) = self.current_item().filter(|item| !item.is_title()).map(|item| (item.id.clone(), (item.productivity.get(), item.hours_per_day.get()))) else {
            self.acu.yield_form = None;
            return;
        };
        match &mut self.acu.yield_form {
            Some(form) if form.item == id => {
                if form.saved != saved {
                    let focused = form.productivity.read(cx).focus_handle(cx).is_focused(window) || form.hours.read(cx).focus_handle(cx).is_focused(window);
                    form.saved = saved;
                    if !focused {
                        form.productivity.update(cx, |s, cx| s.set_value(saved.0.to_string(), window, cx));
                        form.hours.update(cx, |s, cx| s.set_value(saved.1.to_string(), window, cx));
                    }
                }
            }
            _ => {
                let productivity = saved.0.to_string();
                let hours = saved.1.to_string();
                let productivity = cx.new(|cx| InputState::new(window, cx).default_value(productivity));
                let hours = cx.new(|cx| InputState::new(window, cx).default_value(hours));
                // Enter or leaving the field saves, as in a spreadsheet.
                let save = |this: &mut Self, _, event: &InputEvent, cx: &mut Context<Self>| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.save_yield(cx);
                    }
                };
                let changes = vec![cx.subscribe(&productivity, save), cx.subscribe(&hours, save)];
                self.acu.yield_form = Some(YieldForm { item: id, productivity, hours, saved, _changes: changes });
            }
        }
        if self.acu.input_type.is_none() {
            self.acu.input_type = self.snapshot.input_types.first().map(|t| t.id.clone());
        }
        if self.acu.adding && self.acu.form.is_none() {
            let field = |placeholder: std::borrow::Cow<'static, str>, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let name = field(t!("sheet.input_placeholder"), window, cx);
            let unit = field(t!("sheet.unit_short"), window, cx);
            let crew = field(t!("sheet.crew"), window, cx);
            let quantity = field(t!("sheet.quantity"), window, cx);
            let waste = field(t!("sheet.waste_short"), window, cx);
            let price = field(t!("sheet.price"), window, cx);
            let mut changes = vec![
                // Typing an exact name of this project links it; anything else is a new input.
                cx.subscribe_in(&name, window, |this, state, event: &InputEvent, window, cx| {
                    match event {
                        // A subpartida is linked only by picking it from the list.
                        InputEvent::Change if this.adding_sub() => {
                            if let Some(form) = &mut this.acu.form {
                                form.sub = None;
                            }
                            cx.notify();
                        }
                        InputEvent::Change => {
                            let found = this.snapshot.input_named(&state.read(cx).value()).map(|input| input.id.clone());
                            match found {
                                Some(id) => this.link_input(id, false, window, cx),
                                None => {
                                    if let Some(form) = &mut this.acu.form {
                                        form.input = None;
                                    }
                                }
                            }
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.add_acu_row(window, cx),
                        _ => {}
                    }
                }),
                cx.subscribe(&unit, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
            ];
            for input in [&crew, &quantity, &waste, &price] {
                changes.push(cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.add_acu_row(window, cx);
                    }
                }));
            }
            self.acu.form = Some(AcuForm { input: None, sub: None, name, unit, crew, quantity, waste, price, _changes: changes });
        }
    }
}

/// The ACU's rows in the editor (`editor.rs`).
impl Budget {
    /// An input's row: its crew or its quantity, and its waste when it is a material.
    pub(crate) fn acu_fields(&self, id: &RecordId) -> Option<crate::editor::Start> {
        let row = self.snapshot.acu(id)?;
        let input = self.snapshot.input(&row.input_id)?;
        let mut fields = Vec::new();
        if InputType::priced_by_crew(&input.type_id, &input.unit_name) {
            fields.push(("budget.crew", row.crew_size.get().to_string()));
        } else {
            fields.push(("budget.quantity", row.quantity.get().to_string()));
        }
        if is_type(&input.type_id, "material") {
            fields.push(("budget.waste", row.waste.get().to_string()));
        }
        Some(crate::editor::Start::of(fields))
    }

    /// What the row has no cell for stays as it is.
    pub(crate) fn acu_change(&self, typed: &crate::editor::Typed, id: &RecordId) -> Result<BudgetChange, String> {
        let row = self.snapshot.acu(id).ok_or_else(|| t!("sheet.refresh_acu").to_string())?;
        let number_or = |label: &str, current: Amount| match typed.cell(label) {
            Some(text) => number(&text, false).map(|number| number.unwrap_or(0.)),
            None => Ok(current.get()),
        };
        Ok(BudgetChange::SaveAcu {
            id: Some(id.clone()),
            item: row.item_id.clone(),
            input: row.input_id.clone(),
            quantity: number_or("budget.quantity", row.quantity)?,
            crew: number_or("budget.crew", row.crew_size)?,
            waste: number_or("budget.waste", row.waste)?,
        })
    }

    pub(crate) fn sub_fields(&self, id: &RecordId) -> Option<crate::editor::Start> {
        let row = self.snapshot.sub(id)?;
        Some(crate::editor::Start::of(vec![("budget.quantity", row.quantity.get().to_string()), ("budget.waste", row.waste.get().to_string())]))
    }

    pub(crate) fn sub_change(&self, typed: &crate::editor::Typed, id: &RecordId) -> Result<BudgetChange, String> {
        let row = self.snapshot.sub(id).ok_or_else(|| t!("sheet.refresh_acu").to_string())?;
        Ok(BudgetChange::SaveSub { id: id.clone(), item: row.item_id.clone(), quantity: typed.required("budget.quantity")?, waste: typed.required("budget.waste")? })
    }
}

/// The ACU table with the keyboard (`marks::keyed`).
impl Budget {
    /// The partida's ACU rows as the table draws them: by input type, then by name (zero heap
    /// string allocations during render).
    pub(super) fn sorted_acu_rows(&self, item: &RecordId) -> Vec<(&AcuRow, &ProjectInput)> {
        let mut rows: Vec<_> = self.snapshot.acu_rows(item).filter_map(|row| Some((row, self.snapshot.input(&row.input_id)?))).collect();
        rows.sort_by(|(_, a), (_, b)| {
            type_order(&a.type_id)
                .cmp(&type_order(&b.type_id))
                .then_with(|| a.name.chars().flat_map(char::to_lowercase).cmp(b.name.chars().flat_map(char::to_lowercase)))
        });
        rows
    }

    /// The rows as drawn: the inputs, then the subpartidas.
    pub(super) fn acu_order(&self) -> Vec<RecordId> {
        let Some(item) = self.current_item() else {
            return Vec::new();
        };
        let subs = self.snapshot.sub_rows(&item.id).filter(|row| self.snapshot.item(&row.sub_id).is_some());
        self.sorted_acu_rows(&item.id).into_iter().map(|(row, _)| row.id.clone()).chain(subs.map(|row| row.id.clone())).collect()
    }

    /// Enter: the row's amounts, as its double click (an input's or a subpartida's).
    pub(super) fn edit_acu_key(&mut self, row: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.acu.adding = false;
        let edit = if is_sub(row) { Edit::Sub(row.clone()) } else { Edit::Acu(row.clone()) };
        self.edit(edit, window, cx);
    }

    /// Supr: the row out of this partida's ACU, or every picked row with it, as the menu.
    pub(super) fn delete_acu_rows(&mut self, row: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.acu.marks.with(row);
        if rows.len() > 1 {
            self.acu.marks.clear();
            self.delete_all(rows.into_iter().map(delete_acu_row).collect(), window, cx);
        } else {
            self.delete(delete_acu_row(row.clone()), window, cx);
        }
    }
}

/// A subpartida's row among the ACU's (`project_sub`), not an input's (`project_acu`).
fn is_sub(row: &RecordId) -> bool {
    row.table.as_str() == "project_sub"
}

/// The change that takes `row` out of the ACU, an input's or a subpartida's.
pub(super) fn delete_acu_row(row: RecordId) -> BudgetChange {
    if is_sub(&row) { BudgetChange::DeleteSub(row) } else { BudgetChange::DeleteAcu(row) }
}
