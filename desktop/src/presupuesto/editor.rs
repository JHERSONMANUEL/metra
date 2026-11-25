//! The row editor: any row of any page turns into editable cells (`edit`), and Enter turns
//! those cells into the changes they stand for (`save`). What is here is common to every row:
//! building the cells, reading them (`Typed`) and parsing numbers. Each module says what its
//! rows start with (`*_fields`, a `Start`) and what their cells mean (`*_change`), in its own
//! file: a new kind of row is a variant of `Edit`, those two functions and its two arms here.

use bix_core::comun::{RecordId, RecordIdKey};
use bix_core::presupuesto::{BudgetChange, FooterMethod};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use rust_i18n::t;

use super::{Budget, Edit, Editor, metrados::steel::SteelEdit};

/// Parses a non-negative number written with `.` or `,`; empty is `None` when `optional`.
pub(super) fn number(text: &str, optional: bool) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return if optional { Ok(None) } else { Ok(Some(0.)) };
    }
    let value = text.replace(',', ".").parse::<f64>().map_err(|_| t!("sheet.not_a_number", text = text).to_string())?;
    if !value.is_finite() || value < 0. {
        return Err(t!("sheet.numbers_non_negative").to_string());
    }
    Ok(Some(value))
}

pub(super) fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

pub(super) fn is_type(id: &RecordId, key: &str) -> bool {
    matches!(&id.key, RecordIdKey::String(k) if k == key)
}

/// What a row starts being edited with: its cells (label and text) and what its module keeps
/// beside them.
#[derive(Default)]
pub(super) struct Start {
    pub(super) fields: Vec<(&'static str, String)>,
    /// The cell that takes the focus.
    pub(super) focus: usize,
    pub(super) input_type: Option<RecordId>,
    pub(super) footer_method: Option<FooterMethod>,
    pub(super) footer_highlight: bool,
    pub(super) steel: Option<SteelEdit>,
}

impl Start {
    pub(super) fn of(fields: Vec<(&'static str, String)>) -> Self {
        Self { fields, ..Default::default() }
    }
}

/// The cells as typed, read when the row is saved.
pub(super) struct Typed<'a> {
    pub(super) editor: &'a Editor,
    pub(super) cx: &'a App,
}

impl Typed<'_> {
    /// The text of a cell, or `None` when the row has no such cell.
    pub(super) fn cell(&self, label: &str) -> Option<String> {
        self.editor.field(label).map(|input| value(input, self.cx))
    }

    pub(super) fn text(&self, label: &str) -> String {
        self.cell(label).unwrap_or_default()
    }

    /// A number; empty is 0.
    pub(super) fn required(&self, label: &str) -> Result<f64, String> {
        number(&self.text(label), false).map(|number| number.unwrap_or(0.))
    }

    /// A number, or `None` when the cell is empty.
    pub(super) fn optional(&self, label: &str) -> Result<Option<f64>, String> {
        number(&self.text(label), true)
    }
}

impl Budget {
    /// Turns a row into editable cells, focused on its first one.
    pub(super) fn edit(&mut self, kind: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        // Another row was being edited: it is saved first; this one opens once that is done.
        if self.editor.is_some() && (!self.keep_typed(cx) || self.locked()) {
            return;
        }
        if matches!(&kind, Edit::Measurement(_) | Edit::Steel(_) | Edit::Acu(_) | Edit::Sub(_)) && self.current_item().is_none_or(|item| item.is_title()) {
            return;
        }
        let start = match &kind {
            Edit::Item { id, parent, code, recode, .. } => Some(self.item_fields(id.as_ref(), parent.as_ref(), code.as_ref(), *recode)),
            Edit::Measurement(index) => self.measurement_fields(*index),
            Edit::Steel(index) => self.steel_start(*index),
            Edit::Bar(id) => Some(Start::of(self.bar_fields(id.as_ref()))),
            Edit::Acu(id) => self.acu_fields(id),
            Edit::Sub(id) => self.sub_fields(id),
            Edit::Input(id) => self.input_fields(id),
            Edit::NewInput => Some(self.new_input_fields()),
            Edit::Overhead { id, section, kind, .. } => Some(self.overhead_fields(id.as_ref(), *section, *kind)),
            Edit::Footer { id, .. } => Some(self.footer_fields(id.as_ref())),
        };
        // The row is gone (the budget changed meanwhile): nothing to edit.
        let Some(start) = start else {
            return;
        };
        let fields: Vec<_> = start
            .fields
            .into_iter()
            .map(|(label, value)| {
                let placeholder = rust_i18n::t!(label).to_string();
                (label, cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value)))
            })
            .collect();
        let changes = fields
            .iter()
            .map(|(_, input)| {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(cx),
                    // Suggestions follow what is typed.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                })
            })
            .collect();
        if let Some((_, input)) = fields.get(start.focus).or(fields.first()) {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.editor = Some(Editor { kind, fields, input_type: start.input_type, footer_method: start.footer_method, footer_highlight: start.footer_highlight, steel: start.steel, _changes: changes });
        self.error = false;
        cx.notify();
    }

    /// Before the selection, the tab or the edited row changes: an existing row being edited is
    /// saved. False when what was typed is wrong: the row stays open with its message.
    pub(super) fn keep_typed(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.editor.as_ref().is_some_and(|editor| editor.kind.exists()) {
            return true;
        }
        self.error = false;
        self.save(cx);
        !(self.error && self.editor.is_some())
    }

    pub(super) fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.sheet.refocus |= self.editor.take().is_some();
        cx.notify();
    }

    /// The row's cells become its changes and are saved: none (nothing was changed) closes it.
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(editor) = &self.editor else {
            return;
        };
        let typed = Typed { editor, cx };
        let one = |change: BudgetChange| vec![change];
        let changes = match &editor.kind {
            Edit::Item { id, kind, parent, code, recode } => self.item_change(&typed, id.as_ref(), *kind, parent.as_ref(), code.as_ref(), *recode).map(one),
            Edit::Measurement(index) => self.measurement_change(&typed, *index).map(one),
            Edit::Steel(index) => self.steel_change(editor, *index, cx).map(one),
            Edit::Bar(id) => self.bar_change(editor, id.as_ref(), cx).map(one),
            Edit::Acu(id) => self.acu_change(&typed, id).map(one),
            Edit::Sub(id) => self.sub_change(&typed, id).map(one),
            Edit::Input(id) => self.input_changes(&typed, id),
            Edit::NewInput => self.new_input_change(&typed).map(one),
            Edit::Overhead { id, section, at, kind } => self.overhead_change(&typed, id.as_ref(), *section, *at, *kind).map(one),
            Edit::Footer { id, at } => self.footer_change(&typed, id.as_ref(), *at).map(one),
        };
        match changes {
            Ok(changes) if changes.is_empty() => self.cancel_edit(cx),
            Ok(changes) => self.run_all(changes, cx),
            Err(error) => self.submit(Err(error), cx),
        }
    }

    pub(super) fn submit(&mut self, change: Result<BudgetChange, String>, cx: &mut Context<Self>) {
        match change {
            Ok(change) => self.run(Some(change), cx),
            Err(error) => {
                self.error = true;
                self.message = error.into();
                cx.notify();
            }
        }
    }
}
