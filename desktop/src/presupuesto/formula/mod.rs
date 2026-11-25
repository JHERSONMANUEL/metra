//! Fórmula polinómica submodule. Nothing of it is read or computed with the budget: opening
//! this page reads the formula's data (`BudgetRepository::formula`: area, base month, grouping,
//! the database's unified indices and their base values), and the formula is computed from the
//! budget on screen only while the page is open, once per change (`Polynomial::of`). Leaving the
//! page drops all of it. The user picks the area and base month, moves indices between
//! monomials, renames them, and imports the INEI indices from a file.
//!
//! This file holds the page's state and what it reads and writes; `view` draws it.

mod view;

use crate::comun::errores::rule_in_words;
use std::sync::Arc;

use crate::comun::estilo::{menu::opens, toolbar::tool};
use bix_core::comun::DbError;
use bix_core::comun::RecordId;
use bix_core::presupuesto::formula::indices::{IndexFile, IndexImport};
use bix_core::presupuesto::formula::{AREAS, FormulaData, IndexValue, MonomialRow, Polynomial, Warning, search_indices};
use bix_core::presupuesto::{BudgetRepository, IndexedSnapshot};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::presupuesto::{
    Budget, Edit, Module,
    widgets::{SUGGESTIONS, cell, colors, grid_row, header_cell, header_row, money, number_cell, pane, record_id, scroll_body, suggestion, suggestion_list, text},
};
use crate::{
    comun::on_tokio,
    comun::errores::explain,
    conexion::server::renewing,
};

const SYMBOL: f32 = 76.;
const COEFFICIENT: f32 = 84.;
const CODE: f32 = 52.;
const WEIGHT: f32 = 72.;
const AMOUNT: f32 = 120.;
const BASE: f32 = 88.;
const ACTIONS: f32 = 120.;

/// A field on the page and its Enter.
pub(in crate::presupuesto) type Field = (Entity<InputState>, Subscription);

/// What the page holds while it is open.
#[derive(Default)]
pub(in crate::presupuesto) struct FormulaView {
    /// The formula's data; `None` while it is read.
    pub(in crate::presupuesto) data: Option<Arc<FormulaData>>,
    /// The formula of the budget and data it was computed from.
    pub(in crate::presupuesto) computed: Option<(Arc<IndexedSnapshot>, Arc<FormulaData>, Arc<Polynomial>)>,
    /// The budget and data being computed off the window's thread; the last one wins.
    computing: Option<(Arc<IndexedSnapshot>, Arc<FormulaData>)>,
    /// The month K is computed for, and that month's values once read.
    pub(in crate::presupuesto) check: Option<(String, Option<Vec<IndexValue>>)>,
    /// The monomial being renamed, with its field.
    pub(in crate::presupuesto) renaming: Option<(usize, Entity<InputState>, Subscription)>,
    /// A file read without months, waiting for the month of its values; its field is built on
    /// render, where a window is at hand.
    pub(in crate::presupuesto) pending: Option<(IndexFile, Option<Field>)>,
    /// What the last import left out, until closed or the page is left.
    pub(in crate::presupuesto) notice: Option<String>,
    /// The read failed: it is not tried again on every frame, only when the page is opened again.
    failed: bool,
}

/// What the fórmula polinómica keeps: the page while it is open (any other page drops it) and
/// the database's indices, which IU fields of other pages suggest from too.
#[derive(Default)]
pub(in crate::presupuesto) struct FormulaState {
    pub(in crate::presupuesto) page: Option<FormulaView>,
    /// The page's data is on the way; outlives the page, so reopening it does not read twice.
    pub(in crate::presupuesto) reading: bool,
    /// The database's indices (code and name), read when an IU field first opens; an import
    /// drops them.
    pub(in crate::presupuesto) indices: Option<Arc<Vec<bix_core::presupuesto::formula::UnifiedIndex>>>,
    pub(in crate::presupuesto) indices_reading: bool,
    /// A file of indices that waits for the row being saved; it is imported when the save ends.
    pub(in crate::presupuesto) queued: Option<IndexFile>,
}

/// A write to the formula's data, sent again as it is if the session had to sign in again.
#[derive(Clone)]
enum FormulaWrite {
    Grouping(Vec<MonomialRow>),
    Settings(Option<i64>, Option<String>),
    Import(IndexImport),
}

/// What an import says when done.
fn imported(import: &IndexImport) -> String {
    t!("formula.imported", names = import.names.len(), values = import.values.len()).to_string()
}

/// The named rows a file left out for lacking a code (the first five), for the page.
fn skipped_note(skipped: &[(usize, String)]) -> Option<String> {
    if skipped.is_empty() {
        return None;
    }
    let mut rows: Vec<String> = skipped.iter().take(5).map(|(row, name)| t!("formula.skipped_row", row = row, name = name).to_string()).collect();
    if skipped.len() > 5 {
        rows.push(t!("formula.skipped_more", count = skipped.len() - 5).to_string());
    }
    Some(t!("formula.skipped", rows = rows.join(", ")).to_string())
}

impl FormulaWrite {
    async fn send(self, repository: &BudgetRepository) -> Result<FormulaData, DbError> {
        match self {
            Self::Grouping(rows) => repository.save_formula(rows).await,
            Self::Settings(area, month) => repository.save_formula_settings(area, month).await,
            Self::Import(import) => repository.import_indices(import).await,
        }
    }
}

impl Budget {
    /// Called on render: reads the formula's data when the page opens, and computes the formula
    /// again when the budget or that data changed. Any other page does nothing here.
    pub(in crate::presupuesto) fn ensure_formula(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.module != Module::Formula {
            return;
        }
        let asks_month = self.formula.page.as_ref().is_some_and(|view| matches!(view.pending, Some((_, None))));
        if asks_month {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(t!("formula.month_placeholder")));
            input.update(cx, |state, cx| state.focus(window, cx));
            let enter = crate::comun::on_enter(&input, cx, Self::finish_index_import);
            if let Some((_, field)) = self.formula.page.as_mut().and_then(|view| view.pending.as_mut()) {
                *field = Some((input, enter));
            }
        }
        let view = self.formula.page.get_or_insert_with(FormulaView::default);
        let Some(data) = view.data.clone() else {
            if view.computed.is_none() && !view.failed && !self.formula.reading {
                self.read_formula(cx);
            }
            return;
        };
        let current = |pair: Option<(&Arc<IndexedSnapshot>, &Arc<FormulaData>)>| pair.is_some_and(|(snapshot, known)| Arc::ptr_eq(snapshot, &self.snapshot) && Arc::ptr_eq(known, &data));
        if current(view.computed.as_ref().map(|(snapshot, known, _)| (snapshot, known))) || current(view.computing.as_ref().map(|(snapshot, known)| (snapshot, known))) {
            return;
        }
        // Computed off the window's thread: the previous formula stays on screen meanwhile, and
        // an answer for a budget or data already replaced is dropped.
        let snapshot = self.snapshot.clone();
        view.computing = Some((snapshot.clone(), data.clone()));
        cx.spawn(async move |this, cx| {
            let (snapshot, data, formula) = cx
                .background_spawn(async move {
                    let formula = Arc::new(Polynomial::of(&snapshot, &data));
                    (snapshot, data, formula)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                let Some(view) = state.formula.page.as_mut() else { return };
                let asked = view.computing.as_ref().is_some_and(|(asked, known)| Arc::ptr_eq(asked, &snapshot) && Arc::ptr_eq(known, &data));
                if asked {
                    view.computing = None;
                    view.computed = Some((snapshot, data, formula));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads the list of indices once an IU field is open, for its suggestions.
    pub(in crate::presupuesto) fn ensure_indices(&mut self, cx: &mut Context<Self>) {
        let wants = self.editor.as_ref().is_some_and(|editor| editor.field("formula.index").is_some());
        if !wants || self.formula.indices.is_some() || self.formula.indices_reading {
            return;
        }
        self.formula.indices_reading = true;
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { renewing(credentials.as_ref(), repository.connection(), || repository.unified_indices()).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.formula.indices_reading = false;
                match result {
                    Ok(list) => state.formula.indices = Some(Arc::new(list)),
                    // Without the list the field still takes a code.
                    Err(error) => {
                        tracing::warn!("indices not read: {}", explain(&error));
                        state.formula.indices = Some(Arc::new(Vec::new()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Indices whose name or code matches the IU field being typed, until one is picked.
    pub(in crate::presupuesto) fn index_suggestions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let field = self.editor.as_ref()?.field("formula.index")?;
        let typed = field.read(cx).value().trim().to_string();
        let indices = self.formula.indices.as_ref()?;
        if indices.iter().any(|index| index.code == typed) {
            return None;
        }
        let found = search_indices(indices, &typed, SUGGESTIONS);
        if found.is_empty() {
            return None;
        }
        let mut list = suggestion_list(cx);
        for index in found {
            let code = index.code.clone();
            list = list.child(
                suggestion(SharedString::from(format!("index-suggest:{}", index.code)), cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_index(&code, window, cx)))
                    .child(div().w_10().text_sm().font_semibold().child(index.code.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(index.name.clone())),
            );
        }
        Some(list)
    }

    /// The code of the index picked goes in the IU field.
    pub(in crate::presupuesto) fn pick_index(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.editor.as_ref().and_then(|editor| editor.field("formula.index")) {
            field.update(cx, |state, cx| {
                state.set_value(code.to_owned(), window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn read_formula(&mut self, cx: &mut Context<Self>) {
        self.formula.reading = true;
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { renewing(credentials.as_ref(), repository.connection(), || repository.formula()).await.map_err(|e| explain(&e)) }).await;
            let _ = this.update(cx, |state, cx| {
                state.formula.reading = false;
                match result {
                    Ok(data) => {
                        if let Some(view) = state.formula.page.as_mut() {
                            view.data = Some(Arc::new(data));
                        }
                    }
                    Err(error) => {
                        tracing::warn!("formula not read: {error}");
                        if let Some(view) = state.formula.page.as_mut() {
                            view.failed = true;
                        }
                        state.error = true;
                        state.message = error.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves to the formula's data and shows what comes back.
    fn write_formula(&mut self, write: FormulaWrite, done: String, cx: &mut Context<Self>) {
        if self.locked() {
            self.refuse_formula(cx);
            return;
        }
        self.busy = true;
        self.error = false;
        self.message = t!("budget.loading").into();
        cx.notify();
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { renewing(credentials.as_ref(), repository.connection(), || write.clone().send(&repository)).await.map_err(|e| explain(&e)) }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match result {
                    Ok(data) => {
                        let view = state.formula.page.get_or_insert_with(FormulaView::default);
                        view.data = Some(Arc::new(data));
                        view.check = None;
                        // An import may bring new names: the IU fields read the list again.
                        state.formula.indices = None;
                        state.error = false;
                        state.message = done.into();
                    }
                    Err(error) => {
                        tracing::warn!("formula not saved: {error}");
                        state.error = true;
                        state.message = error.into();
                    }
                }
                cx.notify();
                if std::mem::take(&mut state.reload_after) {
                    state.reload(cx);
                }
            });
        })
        .detach();
    }

    /// The formula of the budget and data on screen, once computed: what a change of the
    /// grouping starts from, never one computed from a budget or data already replaced.
    pub(in crate::presupuesto) fn polynomial(&self) -> Option<(&FormulaData, &Polynomial)> {
        let view = self.formula.page.as_ref()?;
        let (snapshot, data, formula) = view.computed.as_ref()?;
        let current = Arc::ptr_eq(snapshot, &self.snapshot) && view.data.as_ref().is_some_and(|known| Arc::ptr_eq(known, data));
        current.then_some((data.as_ref(), formula.as_ref()))
    }

    /// The formula drawn: the last one computed, kept on screen while the next one is computed
    /// off the window's thread (its data and formula always go together).
    pub(in crate::presupuesto) fn shown_polynomial(&self) -> Option<(&FormulaData, &Polynomial)> {
        let (_, data, formula) = self.formula.page.as_ref()?.computed.as_ref()?;
        Some((data, formula))
    }

    /// Imports a file of indices: at once when its values have their months, else after the
    /// month is typed on this page.
    /// The formula page opens with it, saying which named rows were left out.
    pub(in crate::presupuesto) fn import_index_file(&mut self, file: IndexFile, cx: &mut Context<Self>) {
        // A row being typed is saved first; typed wrong, it stays open and the import waits.
        if !self.keep_typed(cx) {
            return;
        }
        // The row's save is still running: the file waits for it (`run_all` imports it after).
        if self.busy {
            self.formula.queued = Some(file);
            return;
        }
        if self.module != Module::Formula {
            self.module = Module::Formula;
            self.formula.page = None;
        }
        let view = self.formula.page.get_or_insert_with(FormulaView::default);
        view.notice = skipped_note(&file.skipped);
        if !file.needs_month {
            let done = imported(&file.import);
            self.write_formula(FormulaWrite::Import(file.import), done, cx);
            return;
        }
        view.pending = Some((file, None));
        cx.notify();
    }

    pub(in crate::presupuesto) fn finish_index_import(&mut self, cx: &mut Context<Self>) {
        // Checked before the file is taken: refused now, it can be finished later.
        if self.locked() {
            self.refuse_formula(cx);
            return;
        }
        let Some(view) = self.formula.page.as_mut() else {
            return;
        };
        let Some((file, Some((input, _)))) = view.pending.as_ref() else {
            return;
        };
        let month = input.read(cx).value().to_string();
        match file.clone().in_month(&month) {
            Ok(import) => {
                view.pending = None;
                let done = imported(&import);
                self.write_formula(FormulaWrite::Import(import), done, cx);
            }
            Err(error) => {
                self.error = true;
                self.message = rule_in_words(&error).into();
                cx.notify();
            }
        }
    }

    pub(in crate::presupuesto) fn move_index(&mut self, code: &str, to: Option<usize>, cx: &mut Context<Self>) {
        let Some((data, formula)) = self.polynomial() else {
            return;
        };
        let symbol = formula.free_symbol(code, data);
        let rows = formula.moved(code, to, &symbol);
        self.write_formula(FormulaWrite::Grouping(rows), t!("formula.saved").to_string(), cx);
    }

    pub(in crate::presupuesto) fn rename_monomial(&mut self, at: usize, current: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current.to_owned()));
        input.update(cx, |state, cx| state.focus(window, cx));
        let enter = crate::comun::on_enter(&input, cx, Self::save_symbol);
        if let Some(view) = self.formula.page.as_mut() {
            view.renaming = Some((at, input, enter));
        }
        cx.notify();
    }

    pub(in crate::presupuesto) fn save_symbol(&mut self, cx: &mut Context<Self>) {
        // Checked before the field is taken: refused now, the symbol typed stays to save later.
        if self.locked() {
            self.refuse_formula(cx);
            return;
        }
        let Some((at, input, _)) = self.formula.page.as_mut().and_then(|view| view.renaming.take()) else {
            return;
        };
        let symbol = input.read(cx).value().trim().to_string();
        let Some((_, formula)) = self.polynomial() else {
            return;
        };
        let rows = formula.renamed(at, &symbol);
        self.write_formula(FormulaWrite::Grouping(rows), t!("formula.saved").to_string(), cx);
    }

    /// Why the formula can't be written now: a save still running or a budget only to read.
    fn refuse_formula(&mut self, cx: &mut Context<Self>) {
        // Stale: the view already says another session changed it and offers to reload.
        if self.busy {
            self.message = t!("budget.still_saving").into();
        } else if self.read_only() {
            self.message = rule_in_words(&bix_core::comun::Rule::ReadOnly).into();
        }
        self.error = true;
        cx.notify();
    }

    pub(in crate::presupuesto) fn save_settings(&mut self, area: Option<i64>, month: Option<String>, cx: &mut Context<Self>) {
        self.write_formula(FormulaWrite::Settings(area, month), t!("formula.saved").to_string(), cx);
    }

    /// Reads the values of `month` in the project's area, for K.
    fn check_month(&mut self, month: String, cx: &mut Context<Self>) {
        let Some(area) = self.polynomial().and_then(|(data, _)| data.settings.area) else {
            return;
        };
        if let Some(view) = self.formula.page.as_mut() {
            view.check = Some((month.clone(), None));
        }
        cx.notify();
        let repository = self.repository.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let asked = month.clone();
            let result = on_tokio(&runtime, async move { repository.index_values(&asked, area).await }).await;
            let _ = this.update(cx, |state, cx| {
                if let Some((known, values)) = state.formula.page.as_mut().and_then(|view| view.check.as_mut())
                    && *known == month
                {
                    // A failed read shows no K; picking the month again asks again.
                    *values = Some(result.unwrap_or_default());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Opens an input of the list on the Insumos page, to give it its index.
    fn edit_input_index(&mut self, input: RecordId, window: &mut Window, cx: &mut Context<Self>) {
        self.module = Module::Inputs;
        self.formula.page = None;
        self.edit(Edit::Input(input), window, cx);
    }
}

impl Budget {
    /// The unified index typed in a row's IU cell: its code (`21`, `7`), or a name only one
    /// index matches. Empty takes it away.
    pub(in crate::presupuesto) fn typed_index(&self, typed: &crate::presupuesto::editor::Typed) -> Result<Option<String>, String> {
        let text = typed.text("formula.index");
        if text.is_empty() {
            return Ok(None);
        }
        if let Some(code) = bix_core::presupuesto::formula::index_code(&text) {
            return Ok(Some(code));
        }
        let found = self.formula.indices.as_deref().map(|indices| search_indices(indices, &text, 2)).unwrap_or_default();
        match found.as_slice() {
            [only] => Ok(Some(only.code.clone())),
            _ => Err(t!("formula.bad_index", typed = text).to_string()),
        }
    }
}
