//! Inputs submodule: this project's inputs by type, edited in place (name, unit, price, index
//! and type: every ACU row that uses the input follows). One name, one price: two inputs that are
//! the same can be joined here. An input lives while an ACU uses it: the ones made here and
//! never used are taken out with one button. A right click puts an input into other partidas.

use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::ContextMenuExt,
    },
    *,
};
use metra_app::estilo::toolbar::{bar, tool};
use metra_core::comun::RecordId;
use metra_core::presupuesto::{BudgetChange, InputMerge, InputType, ProjectInput, search::fold};
use rust_i18n::t;

use crate::{
    Budget, Edit,
    ia::Scope,
    widgets::money,
    widgets::{ListActions, cell, entry, grid_row, header_cell, header_row, input_cell, keyed, keyed_delete_button, number_cell, pane, record_id, text},
};
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::marks::{Marks, markable};

/// What the inputs page keeps: its search and the inputs picked.
#[derive(Default)]
pub(crate) struct InputsState {
    /// The inputs picked (`marks`): deleting one of several deletes them all.
    pub(crate) marks: Marks,
    /// The search field, built when the page is first shown (it needs a window).
    search: Option<(Entity<InputState>, Subscription)>,
    /// What is typed in it, folded; empty lists every input.
    query: String,
    /// The list's scroll, which its scrollbar follows.
    scroll: UniformListScrollHandle,
    /// The rows as drawn, worked out again only when the snapshot or the search change (not on
    /// every frame, click or hover).
    rows: std::cell::RefCell<Option<std::rc::Rc<[InputRow]>>>,
    /// Cached formatted duplicate-inputs notice (recomputed only when snapshot changes).
    duplicates_notice: std::cell::RefCell<Option<Option<SharedString>>>,
}

impl InputsState {
    /// The snapshot changed: the rows are worked out again when next drawn.
    pub(crate) fn forget_rows(&mut self) {
        *self.rows.get_mut() = None;
        *self.duplicates_notice.get_mut() = None;
    }
}

/// A row of the virtual inputs list: a type heading, or an input by its position in the snapshot.
enum InputRow {
    Group(SharedString),
    Input(usize),
}

const UNIT: f32 = 72.;
const PRICE: f32 = 96.;
/// The unified index (fórmula polinómica): its two-digit code.
const INDEX: f32 = 52.;
const ACTIONS: f32 = 128.;

impl Budget {
    /// Builds the page's search field the first time the page is on screen.
    pub(crate) fn ensure_inputs_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.module != crate::Module::Inputs || self.inputs_page.search.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("budget.search_inputs")));
        let typed = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.inputs_page.query = fold(state.read(cx).value().trim());
                this.inputs_page.forget_rows();
                // Only what is in sight stays picked.
                this.inputs_page.marks.clear();
                cx.notify();
            }
        });
        self.inputs_page.search = Some((input, typed));
    }

    pub(crate) fn inputs(&self, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        // New first, cleaning last of its group; then what the page is about, the search and the
        // assistant at the end.
        let top = bar(cx)
            .child(
                tool(Button::new("create-input"))
                    .primary()
                    .label(t!("budget.new_input"))
                    .disabled(disabled || self.editor.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.edit(Edit::NewInput, window, cx))),
            )
            .child(
                tool(Button::new("clean-inputs"))
                    .ghost()
                    .label(t!("budget.clean_inputs"))
                    .tooltip(t!("budget.clean_inputs_hint"))
                    .disabled(disabled || self.editor.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.confirm(BudgetChange::DeleteUnusedInputs, "budget.clean_inputs", "budget.clean_inputs_warning", window, cx))),
            )
            .child(div().flex_1().min_w_0().flex().items_center().px_3().child(text(t!("budget.shared_price")).truncate().text_xs().text_color(cx.theme().muted_foreground)))
            .children(self.inputs_page.search.as_ref().map(|(search, _)| div().w_64().flex().items_center().child(Input::new(search).cleanable(true))))
            .child(div().flex().items_center().px_2().child(self.assistant_button(Scope::Inputs, cx)));
        let mut pane = pane(cx).child(top);
        let duplicate_notice = self
            .inputs_page
            .duplicates_notice
            .borrow_mut()
            .get_or_insert_with(|| {
                let duplicates = self.snapshot.duplicate_inputs();
                if duplicates.is_empty() {
                    return None;
                }
                use std::fmt::Write;
                let mut notice = String::with_capacity(duplicates.len() * 32 + 32);
                let _ = write!(notice, "{} ", t!("budget.duplicates"));
                for (at, group) in duplicates.iter().enumerate() {
                    let _ = write!(notice, "{}{} (", if at == 0 { "" } else { ", " }, group[0].name);
                    for (n, input) in group.iter().enumerate() {
                        let _ = write!(notice, "{}{}", if n == 0 { "" } else { " / " }, money(input.price.get(), 2));
                    }
                    notice.push(')');
                }
                Some(SharedString::from(notice))
            })
            .clone();
        if let Some(notice) = duplicate_notice {
            pane = pane.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(metra_app::estilo::theme::notice(cx))
                    .child(text(notice).flex_1())
                    .child(Button::new("merge-inputs").outline().small().label(t!("budget.merge")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.merge_duplicates(cx)))),
            );
        }
        // Only the rows on screen are built (a virtual list), however many inputs there are.
        let rows = self.input_rows();
        let header = header_row(cx)
            .child(gutter(None, rows.len(), cx))
            .child(header_cell(None, t!("budget.resource"), cx))
            .child(header_cell(Some(px(UNIT)), t!("budget.unit"), cx))
            .child(header_cell(Some(px(PRICE)), t!("budget.price"), cx))
            .child(header_cell(Some(px(INDEX)), "IU", cx))
            .child(cell(Some(px(ACTIONS)), cx));
        let mut body = div().flex().flex_none().flex_col();
        // The type of the input being made or edited: changing it moves every ACU row using it.
        if let Some(editor) = self.editor.as_ref().filter(|e| matches!(e.kind, Edit::NewInput | Edit::Input(_))) {
            let adding = matches!(editor.kind, Edit::NewInput);
            let mut types = div().flex().flex_wrap().items_center().gap_1().p_1();
            for input_type in self.snapshot.input_types.iter().filter(|kind| !InputType::is_subitem(&kind.id)) {
                let id = input_type.id.clone();
                types = types.child(
                    Button::new(record_id("new-input-type", &input_type.id)).outline().small().label(input_type.name.clone()).selected(editor.input_type.as_ref() == Some(&input_type.id)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.input_type = Some(id.clone());
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            if !adding {
                types = types.child(text(t!("budget.input_edit_all")).text_xs().text_color(cx.theme().muted_foreground));
            }
            body = body.child(types);
            if adding {
                body = body.child(self.input_editor_row("input:new".into(), cx));
            }
        }
        // The IU field's suggestions: type the name, pick it, its code goes in the field. Above
        // the list, whose rows all keep one height.
        if matches!(self.editor.as_ref().map(|editor| &editor.kind), Some(Edit::Input(_) | Edit::NewInput)) {
            body = body.children(self.index_suggestions(cx));
        }
        if self.snapshot.inputs.is_empty() {
            body = body.child(text(t!("budget.empty_inputs")).p_4());
        }
        let list = uniform_list(
            "input-sheet",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let this: &Budget = this;
                range
                    .map(|index| {
                        let row = match &rows[index] {
                            InputRow::Group(name) => metra_app::estilo::table::group_row(name.clone(), cx).into_any_element(),
                            InputRow::Input(at) => this.input_row(&this.snapshot.inputs[*at], disabled, cx),
                        };
                        numbered(index + 1, rows.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.inputs_page.scroll);
        let list = keyed(
            self,
            list,
            |this| &this.page_focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.inputs_page.marks,
                order: Self::input_order,
                edit: |this, id, window, cx| this.edit(Edit::Input(id.clone()), window, cx),
                delete: |this, id, window, cx| this.delete_inputs(id, window, cx),
                add: |this, window, cx| this.edit(Edit::NewInput, window, cx),
                reveal: Some(Self::reveal_input),
            },
            cx,
        );
        pane.child(header).child(body).child(list)
    }

    /// Each input type with its inputs below it, in the order of the fixed types (a handful:
    /// one pass over the inputs per type, nothing gathered).
    fn input_rows(&self) -> std::rc::Rc<[InputRow]> {
        self.inputs_page.rows.borrow_mut().get_or_insert_with(|| self.gather_input_rows().into()).clone()
    }

    fn gather_input_rows(&self) -> Vec<InputRow> {
        let inputs = &self.snapshot.inputs;
        // The search keeps the inputs whose name has what is typed, under their types.
        // The names come folded from the budget's index: nothing is folded per frame.
        let query = self.inputs_page.query.as_str();
        let hits: Option<Vec<bool>> = (!query.is_empty()).then(|| (0..inputs.len()).map(|at| self.snapshot.input_key(at).contains(query)).collect());
        let found = |at: usize| hits.as_ref().is_none_or(|hits| hits[at]);
        let mut rows = Vec::with_capacity(inputs.len() + self.snapshot.input_types.len());
        for input_type in self.snapshot.input_types.iter() {
            let heading = rows.len();
            rows.extend(inputs.iter().enumerate().filter(|(at, input)| input.type_id == input_type.id && found(*at)).map(|(at, _)| InputRow::Input(at)));
            if rows.len() > heading {
                rows.insert(heading, InputRow::Group(input_type.name.to_uppercase().into()));
            }
        }
        rows
    }

    fn input_row(&self, input: &ProjectInput, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = record_id("input", &input.id);
        if matches!(&self.editor, Some(editor) if matches!(&editor.kind, Edit::Input(edited) if *edited == input.id)) {
            return self.input_editor_row(id, cx);
        }
        let delete = input.id.clone();
        let (menu_id, budget) = (delete.clone(), cx.entity().downgrade());
        let row = markable(
            grid_row(cx).id(id).debug_selector(|| format!("input-{}", input.name)),
            &input.id,
            &self.inputs_page.marks,
            |this| &mut this.inputs_page.marks,
            Self::input_order,
            |this, id, window, cx| this.edit(Edit::Input(id.clone()), window, cx),
            cx,
        )
        .child(cell(None, cx).pl_4().text_sm().child(SharedString::from(&input.name)))
        .child(cell(Some(px(UNIT)), cx).justify_center().text_sm().child(SharedString::from(&input.unit_name)))
        .child(number_cell(px(PRICE), money(input.price.get(), 2), cx))
        .child(cell(Some(px(INDEX)), cx).justify_center().text_sm().child(input.index.clone().unwrap_or_default()))
        .child(cell(Some(px(ACTIONS)), cx).justify_center().child(keyed_delete_button(record_id("remove-input", &delete), disabled).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.delete_inputs(&delete, window, cx)
        }))));
        // The row's menu only offers changes.
        if disabled || self.editor.is_some() {
            return row.into_any_element();
        }
        // Several inputs picked, this one among them: the menu is about all of them.
        let together = self.inputs_page.marks.count_with(&input.id);
        let row = row.context_menu(move |menu, _, _| {
            use crate::pick_items::Pick;
            if together > 1 {
                let id = menu_id.clone();
                return menu.item(entry(t!("budget.delete_inputs", count = together), &budget, move |this, window, cx| this.delete_inputs(&id, window, cx)));
            }
            let (edit, insert, remove) = (menu_id.clone(), menu_id.clone(), menu_id.clone());
            menu.item(entry(t!("budget.edit_input"), &budget, move |this, window, cx| this.edit(Edit::Input(edit.clone()), window, cx)))
                .separator()
                .item(entry(t!("pick.insert_menu"), &budget, move |this, window, cx| this.open_pick(Pick::Insert(insert.clone()), None, window, cx)))
                .item(entry(t!("pick.remove_menu"), &budget, move |this, window, cx| this.open_pick(Pick::Remove(remove.clone()), None, window, cx)))
        });
        // The menu sizes its element to its content: a full-width column stretches it back.
        div().w_full().flex().flex_col().child(row).into_any_element()
    }

    /// A key picked `id`: the list scrolls to its row (the type headings count as rows).
    fn reveal_input(&self, id: &RecordId) {
        let inputs = &self.snapshot.inputs;
        if let Some(at) = self.input_rows().iter().position(|row| matches!(row, InputRow::Input(at) if inputs[*at].id == *id)) {
            self.inputs_page.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    /// The inputs as drawn, for a drag that marks from one to another.
    fn input_order(&self) -> Vec<RecordId> {
        let rows = self.input_rows();
        rows.iter()
            .filter_map(|row| match row {
                InputRow::Input(at) => Some(self.snapshot.inputs[*at].id.clone()),
                InputRow::Group(_) => None,
            })
            .collect()
    }

    /// Deletes the input, refused while an ACU uses it. When it is one of several picked, all of
    /// them leave behind one dialog that counts them and the ACU rows that use them, in one
    /// change: all of it or nothing.
    pub(crate) fn delete_inputs(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.inputs_page.marks.with(id);
        if picked.len() < 2 {
            return self.delete(BudgetChange::DeleteInput(id.clone()), window, cx);
        }
        let inputs: rustc_hash::FxHashSet<&RecordId> = picked.iter().collect();
        let rows = self.snapshot.acus.iter().filter(|row| inputs.contains(&row.input_id)).count();
        let warning = t!("budget.delete_inputs_warning", inputs = picked.len(), rows = rows).to_string();
        self.confirm_all(vec![BudgetChange::DeleteInputs(picked)], "budget.delete_title", warning, |_| {}, window, cx);
    }

    fn input_editor_row(&self, id: ElementId, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let (Some(name), Some(unit), Some(price), Some(index)) = (editor.field("budget.resource"), editor.field("budget.unit"), editor.field("budget.price"), editor.field("formula.index")) else {
            return div().into_any_element();
        };
        // The height of every row: the list is virtual and lays them out by the first one.
        let row = grid_row(cx)
            .id(id)
            .bg(cx.theme().accent)
            .child(input_cell(None, name, self.status.busy, cx))
            .child(input_cell(Some(px(UNIT)), unit, self.status.busy, cx))
            .child(input_cell(Some(px(PRICE)), price, self.status.busy, cx))
            .child(input_cell(Some(px(INDEX)), index, self.status.busy, cx))
            .child(cell(Some(px(ACTIONS)), cx).px_0().justify_center().child(self.save_cancel("input-edit", cx)));
        self.escape_cancels(row, cx).into_any_element()
    }
}

impl Budget {
    pub(crate) fn merge_duplicates(&mut self, cx: &mut Context<Self>) {
        let merges: Vec<InputMerge> = self.snapshot.duplicate_inputs().iter().flat_map(|group| group[1..].iter().map(|drop| InputMerge { keep: group[0].id.clone(), drop: drop.id.clone() })).collect();
        if !merges.is_empty() {
            self.submit(Ok(BudgetChange::MergeInputs(merges)), cx);
        }
    }
}

/// An input's row in the editor (`editor.rs`).
impl Budget {
    pub(crate) fn input_fields(&self, id: &RecordId) -> Option<crate::editor::Start> {
        let row = self.snapshot.input(id)?;
        Some(crate::editor::Start {
            fields: vec![
                ("budget.resource", row.name.clone()),
                ("budget.unit", row.unit_name.clone()),
                ("budget.price", row.price.get().to_string()),
                ("formula.index", row.index.clone().unwrap_or_default()),
            ],
            input_type: Some(row.type_id.clone()),
            ..Default::default()
        })
    }

    /// A new input of the type chosen in the ACU, or the first one.
    pub(crate) fn new_input_fields(&self) -> crate::editor::Start {
        crate::editor::Start {
            fields: vec![("budget.resource", String::new()), ("budget.unit", String::new()), ("budget.price", String::new()), ("formula.index", String::new())],
            input_type: self.acu.input_type.clone().or_else(|| self.snapshot.input_types.first().map(|kind| kind.id.clone())),
            ..Default::default()
        }
    }

    /// What changed, and only that: an input's index is its catalog entry's, so changing only
    /// it leaves the input alone. None when the row is as it was, or gone.
    pub(crate) fn input_changes(&self, typed: &crate::editor::Typed, id: &RecordId) -> Result<Vec<BudgetChange>, String> {
        let Some(row) = self.snapshot.input(id) else {
            return Ok(Vec::new());
        };
        let (name, unit, price) = (typed.text("budget.resource"), typed.text("budget.unit"), typed.required("budget.price")?);
        let index = self.typed_index(typed)?;
        let mut changes = Vec::new();
        if name != row.name || unit != row.unit_name || price != row.price.get() {
            changes.push(BudgetChange::SaveInput { id: id.clone(), name, unit, price });
        }
        if let Some(kind) = typed.editor.input_type.as_ref().filter(|kind| **kind != row.type_id) {
            changes.push(BudgetChange::SetInputType { id: id.clone(), kind: kind.clone() });
        }
        if index != row.index {
            changes.push(BudgetChange::SetInputIndices(vec![metra_core::presupuesto::formula::InputIndex { input: id.clone(), index }]));
        }
        Ok(changes)
    }

    pub(crate) fn new_input_change(&self, typed: &crate::editor::Typed) -> Result<BudgetChange, String> {
        Ok(BudgetChange::CreateInput {
            name: typed.text("budget.resource"),
            unit: typed.text("budget.unit"),
            kind: typed.editor.input_type.clone().ok_or_else(|| t!("sheet.pick_input_type").to_string())?,
            price: typed.required("budget.price")?,
            index: self.typed_index(typed)?,
        })
    }
}
