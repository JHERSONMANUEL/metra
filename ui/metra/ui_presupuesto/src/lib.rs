//! Budget of the open project, a module at the level of Home. One entity (`Budget`) whose
//! behavior is split by component, each file one `impl Budget` block. Every row is edited in
//! place, like a spreadsheet.
//!
//! Shell and shared parts, at this level:
//! - `layout`: module navigation, top bar, `Render`; `widgets`: grid cells, tags, suggestions.
//! - `editor`: any row turned into cells and back into a `BudgetChange`.
//! - `pick_items`: one thing done to several partidas picked from a searched list.
//! - `run`: saving changes and patching the budget on screen; `lookups`: on-demand reads.
//!
//! Modules, one folder (or file) each:
//! - `hoja`: the sheet of partidas, what it does with its rows and its keyboard.
//! - The detail of the selected partida (`detalle`): `acus` (analysis, yield and forms),
//!   `metrados` (rows, and `steel`: the metrado de acero and the bars catalog) and
//!   `especificaciones`.
//! - Pages besides the sheet, one file each, read and computed only while open: `inputs`
//!   (the project's inputs and prices), `subitems` (subpartidas), `overheads` (gastos generales), `footer` (pie de
//!   presupuesto) and `formula` (fórmula polinómica). A new page is a file here, its state in
//!   `Budget` and an entry in `layout::MODULES`.
//! - `reportes`: import, export, the reports and the print dialog.
//! - `ia`: the AI assistant of each page.
//! - `review`: checks over the budget before it is delivered.

#[macro_use]
extern crate rust_i18n;

i18n!("../../comun/locales", fallback = "es");

mod db_items;
mod detalle;
mod editor;
mod layout;
mod lookups;
mod pick_items;
mod review;
mod run;
#[cfg(test)]
mod tests;
mod widgets;

mod acus;
mod especificaciones;
mod hoja;
mod ia;
mod metrados;
pub use hoja::clipboard::BudgetClipboard;
mod reportes;
pub use reportes::import_guide::open_index_guide;
mod footer;
mod formula;
mod inputs;
mod overheads;
mod subitems;

use detalle::Tab;
use metra_ui::status::Status;
use std::{rc::Rc, sync::Arc};

use gpui_kit::{component::input::InputState, *};
use metra_comun::RecordId;
use metra_presupuesto::{BudgetRepository, BudgetSnapshot, Catalog, CatalogKind, FooterMethod, IndexedSnapshot, ItemKind, OverheadKind, OverheadSection};

use metra_conexion::conexion::Credentials;

use metra_app::proyecto::ProjectContext;

/// Pages inside the budget module, shown as its own navigation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Module {
    Items,
    Subitems,
    Inputs,
    Overheads,
    Formula,
}

/// The row being edited in place.
enum Edit {
    /// `id` is `None` when creating; `parent` is the title that will contain the new row and
    /// `code` the place it takes (the rows from there on move one down). Metra numbers the rows;
    /// `recode` (only «Editar ítem» of the row's menu) lets the code be typed too.
    Item {
        id: Option<RecordId>,
        kind: ItemKind,
        parent: Option<RecordId>,
        code: Option<String>,
        recode: bool,
    },
    Measurement(Option<usize>),
    /// A row of the metrado de acero; the bar picked and its checks are `Editor::steel`.
    Steel(Option<usize>),
    /// A bar of the database's catalog: `None` when adding one.
    Bar(Option<RecordId>),
    /// Quantity, crew and waste of an existing ACU row.
    Acu(RecordId),
    /// Quantity and waste of a subpartida row.
    Sub(RecordId),
    /// Name, unit and price of a project input.
    Input(RecordId),
    /// New input of this project; its type is `Editor::input_type`.
    NewInput,
    /// A line of the gastos generales: `id` when editing one, else a new `kind` at `at` of
    /// `section` (`None`: last).
    Overhead {
        id: Option<RecordId>,
        section: OverheadSection,
        at: Option<i64>,
        kind: OverheadKind,
    },
    /// A line of the pie de presupuesto: `id` when editing one, else a new one at `at`
    /// (`None`: last). Its method is `Editor::footer_method`.
    Footer {
        id: Option<RecordId>,
        at: Option<i64>,
    },
}

impl Edit {
    /// Editing a row that exists: leaving it saves what was typed, as a spreadsheet does. A row
    /// being created is dropped instead (it may be half written).
    fn exists(&self) -> bool {
        match self {
            Edit::Item { id, .. } | Edit::Overhead { id, .. } | Edit::Footer { id, .. } | Edit::Bar(id) => id.is_some(),
            Edit::Measurement(index) | Edit::Steel(index) => index.is_some(),
            Edit::Acu(_) | Edit::Sub(_) | Edit::Input(_) => true,
            Edit::NewInput => false,
        }
    }
}

/// The cells of the row being edited. Enter saves, Escape cancels.
struct Editor {
    kind: Edit,
    fields: Vec<(&'static str, Entity<InputState>)>,
    input_type: Option<RecordId>,
    /// How the pie line being edited is computed, and whether it is shown in bold.
    footer_method: Option<FooterMethod>,
    footer_highlight: bool,
    /// The bar and the checks of the steel row being edited.
    steel: Option<metrados::steel::SteelEdit>,
    _changes: Vec<Subscription>,
}

impl Editor {
    fn field(&self, label: &str) -> Option<&Entity<InputState>> {
        self.fields.iter().find(|(name, _)| *name == label).map(|(_, input)| input)
    }
}

/// The names of a snapshot's partidas and subpartidas without case or accents
/// (`search::fold`): what the sheet's search and the subpartida suggestions compare.
struct FoldedNames {
    /// One per `snapshot.items`, at the same position.
    items: Vec<String>,
    /// One per `snapshot.subitems`, at the same position.
    subitems: Vec<String>,
    /// The last suggestions (`suggest`): the text and the positions found for it.
    found: std::cell::RefCell<Option<(String, Rc<[u32]>)>>,
}

impl FoldedNames {
    fn of(snapshot: &IndexedSnapshot) -> Self {
        let fold = |item: &metra_presupuesto::BudgetItem| metra_presupuesto::search::fold(&item.item);
        Self { items: snapshot.items.iter().map(fold).collect(), subitems: snapshot.subitems.iter().map(fold).collect(), found: Default::default() }
    }

    /// The best `SUGGESTIONS + 1` subpartidas and partidas (never titles) for `typed`, as
    /// positions (`key`): one more, so a list may leave out the partida on screen. Ranked once
    /// per text and snapshot: a frame that redraws the same text ranks nothing.
    fn suggest(&self, snapshot: &IndexedSnapshot, typed: &str) -> Rc<[u32]> {
        if let Some((_, found)) = self.found.borrow().as_ref().filter(|(text, _)| text == typed) {
            return found.clone();
        }
        let found: Rc<[u32]> = match metra_presupuesto::search::Query::new(typed) {
            Some(query) => {
                let subs = self.subitems.len();
                let subitems = self.subitems.iter().enumerate().map(|(at, key)| (key.as_str(), at as u32));
                let items = self.items.iter().enumerate().filter(|(at, _)| !snapshot.items[*at].is_title()).map(|(at, key)| (key.as_str(), (subs + at) as u32));
                metra_presupuesto::search::top(subitems.chain(items), &query, widgets::SUGGESTIONS + 1).into()
            }
            None => Rc::from([]),
        };
        *self.found.borrow_mut() = Some((typed.to_owned(), found.clone()));
        found
    }
}

/// Events the budget emits to `Home`.
#[derive(Clone)]
pub enum BudgetEvent {
    /// The project's dates or plazo changed (`start_date`, `end_date`, `term_days`).
    ProjectDatesChanged { start: Option<metra_calc::calendario::Date>, end: Option<metra_calc::calendario::Date>, term: Option<u32> },
    /// The user asked to open the project's full data form.
    EditProject,
    /// The budget snapshot was reloaded after a save or refresh (so an open schedule syncs live).
    SnapshotChanged(Arc<IndexedSnapshot>),
    /// The user asked to open the project's cronograma (in the main window tab or a separate window).
    OpenSchedule { separate_window: bool },
}

impl EventEmitter<BudgetEvent> for Budget {}

/// The shell (session, snapshot, page, status) plus one state per page, each owned and
/// documented by its page's file.
pub struct Budget {
    /// The project's repository, credentials and runtime (`conexion::proyecto`).
    ctx: ProjectContext,
    /// The loaded budget with its lookups and title totals, built once per load. Shared, so
    /// background work (AI, printing) takes it without copying.
    snapshot: Arc<IndexedSnapshot>,
    /// Catalog names (every project's) found for what was typed last, searched in the database
    /// (`lookups`); `catalog_asked` is the catalog and text they were asked for.
    catalog: Catalog,
    catalog_asked: Option<(CatalogKind, String)>,
    project_name: SharedString,
    module: Module,
    /// The row edited in place, on any page.
    editor: Option<Editor>,
    /// The sheet takes the keyboard: arrows select, Enter edits, Delete removes.
    focus: FocusHandle,
    /// The same for the other lists (`marks::keyed`), one focus per place on screen:
    /// the partida's detail (ACU, metrado or acero, one at a time), a page (insumos, gastos
    /// generales) and the pie, drawn under the detail.
    detail_focus: FocusHandle,
    page_focus: FocusHandle,
    footer_focus: FocusHandle,
    /// The list that had the keys last, when not the sheet: an edit begun there gives them back.
    list_keys: Option<FocusHandle>,
    sheet: hoja::items::SheetState,
    detail: detalle::DetailState,
    acu: acus::AcuState,
    metrados: metrados::MetradosState,
    specs: especificaciones::SpecsState,
    inputs_page: inputs::InputsState,
    subitems: subitems::SubitemsState,
    overheads: overheads::OverheadsState,
    footer: footer::FooterState,
    formula: formula::FormulaState,
    /// AI proposals for the part being worked on.
    assistant: ia::Assistant,
    /// The sheet's names folded for searching, built the first time a search needs them and
    /// dropped with the snapshot they came from (`set_snapshot`).
    names: std::cell::RefCell<Option<Rc<FoldedNames>>>,
    /// Busy, the last message and whether it is an error (`metra_ui::status`).
    status: Status,
    stale: bool,
    /// A reload asked while saving (the catalogs changed): it runs once the save ends.
    reload_after: bool,
    /// Changes made while saving: they are saved, in order, once the save ends well.
    queued: Vec<metra_presupuesto::BudgetChange>,
    /// Live pixel sizes of the horizontal main split (`Hoja` ↔ `Detalle/Pie`), used so each
    /// pane's toolbar switches to icon-only mode automatically as soon as that pane runs out of
    /// 1-row width (whether from window resize or dragging the divider).
    main_split: Entity<gpui_kit::component::resizable::ResizableState>,
    _split_obs: Subscription,
    /// What the next save says when it ends well, instead of «Guardado» (an import's counts).
    saved_message: Option<SharedString>,
}

impl Budget {
    /// Drops all window-bound `InputState` / `TextareaState` handles and subscriptions before
    /// moving this `Budget` between the main window and a detached `BudgetShell` window.
    pub fn reset_window_inputs(&mut self) {
        self.editor = None;
        self.sheet.search = None;
        self.specs = Default::default();
        self.acu.reset_window_inputs();
        self.inputs_page.reset_window_inputs();
        self.formula.page = None;
        self.overheads.reset_window_inputs();
        self.assistant.reset_window_inputs();
    }

    pub fn new(repository: BudgetRepository, credentials: Option<Credentials>, snapshot: BudgetSnapshot, runtime: Arc<tokio::runtime::Runtime>, name: String, cx: &mut Context<Self>) -> Self {
        Self::new_indexed(repository, credentials, Arc::new(IndexedSnapshot::new(snapshot)), runtime, name, cx)
    }

    /// Like [`Budget::new`], accepting a pre-indexed `Arc<IndexedSnapshot>` built off the UI thread.
    pub fn new_indexed(
        repository: BudgetRepository,
        credentials: Option<Credentials>,
        snapshot: Arc<IndexedSnapshot>,
        runtime: Arc<tokio::runtime::Runtime>,
        name: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let main_split = cx.new(|_| gpui_kit::component::resizable::ResizableState::default());
        let split_obs = cx.observe(&main_split, |_, _, cx| cx.notify());
        Self {
            ctx: ProjectContext::new(Arc::new(repository), credentials, runtime),
            snapshot,
            catalog: Catalog::default(),
            catalog_asked: None,
            project_name: name.into(),
            module: Module::Items,
            editor: None,
            focus: cx.focus_handle(),
            detail_focus: cx.focus_handle(),
            page_focus: cx.focus_handle(),
            footer_focus: cx.focus_handle(),
            list_keys: None,
            sheet: Default::default(),
            detail: Default::default(),
            acu: Default::default(),
            metrados: Default::default(),
            specs: Default::default(),
            inputs_page: Default::default(),
            subitems: Default::default(),
            overheads: Default::default(),
            footer: Default::default(),
            formula: Default::default(),
            assistant: ia::Assistant::new(),
            names: Default::default(),
            status: Status::default(),
            stale: false,
            reload_after: false,
            queued: Vec::new(),
            main_split,
            _split_obs: split_obs,
            saved_message: None,
        }
    }

    pub fn snapshot(&self) -> Arc<IndexedSnapshot> {
        self.snapshot.clone()
    }

    pub fn context(&self) -> ProjectContext {
        self.ctx.clone()
    }

    /// The budget's total: the footer's TOTAL line, what the project list mirrors.
    pub fn total(&self) -> f64 {
        self.snapshot.pie().total()
    }

    /// Writes [`Self::total`] into the project row in the background, for the list to show. It
    /// does not block and asks nothing; only when it differs, and a reader writes nothing. A
    /// failure is logged and the next check (leaving the budget, printing, verifying) retries.
    pub fn store_project_total(&self) {
        self.ctx.runtime.spawn(self.project_total_saver());
    }

    /// The write of [`Self::store_project_total`] as a future, for whoever must await it before
    /// closing the database (leaving the app or the connection while in the budget).
    pub fn project_total_saver(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let repository = self.ctx.repository.clone();
        let total = self.total();
        async move {
            if let Err(error) = repository.save_budget_total(total).await {
                tracing::warn!("project total not saved: {error}");
            }
        }
    }

    fn set_snapshot(&mut self, snapshot: IndexedSnapshot, cx: &mut Context<Self>) {
        self.snapshot = Arc::new(snapshot);
        *self.names.get_mut() = None;
        self.inputs_page.forget_rows();
        // What the sheet's search shows follows the rows.
        self.filter_sheet();
        cx.emit(BudgetEvent::SnapshotChanged(self.snapshot.clone()));
    }

    /// The names of the snapshot's partidas and subpartidas folded as the searches compare
    /// them: once per snapshot, never per keystroke or frame.
    fn folded_names(&self) -> Rc<FoldedNames> {
        self.names.borrow_mut().get_or_insert_with(|| Rc::new(FoldedNames::of(&self.snapshot))).clone()
    }

    /// This project's subpartidas and partidas (never titles) that best match `typed`,
    /// subpartidas first on a tie, `SUGGESTIONS + 1` at most (see `FoldedNames::suggest`).
    fn suggest_items(&self, typed: &str) -> Vec<&metra_presupuesto::BudgetItem> {
        let found = self.folded_names().suggest(&self.snapshot, typed);
        let subs = self.snapshot.subitems.len();
        found
            .iter()
            .filter_map(|&at| {
                let at = at as usize;
                match at.checked_sub(subs) {
                    Some(item) => self.snapshot.items.get(item),
                    None => self.snapshot.subitems.get(at),
                }
            })
            .collect()
    }

    /// A Viewer's budget: shown, never changed. The repository refuses too; the view does not
    /// offer what would be refused.
    fn read_only(&self) -> bool {
        self.ctx.repository.is_read_only()
    }

    /// No change may start now: one is being saved, the view is stale, or the user only reads.
    fn locked(&self) -> bool {
        self.status.busy || self.stale || self.read_only()
    }

    /// The partida or title selected in the sheet.
    fn current_item(&self) -> Option<&metra_presupuesto::BudgetItem> {
        self.sheet.selected.as_ref().and_then(|id| self.snapshot.item(id))
    }

    pub fn is_busy(&self) -> bool {
        self.status.busy
    }

    pub fn project_name(&self) -> &str {
        &self.project_name
    }

    /// Reads the budget again: the project's own data (its term) changed elsewhere.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_budget_only(cx);
    }

    /// Reads only the budget snapshot again.
    pub(crate) fn reload_budget_only(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            self.reload_after = true;
            return;
        }
        self.run(None, cx);
    }
}
