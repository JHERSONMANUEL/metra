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
mod reportes;
pub(crate) use reportes::import_guide::open_index_guide;
mod footer;
mod formula;
mod inputs;
mod overheads;
mod subitems;

use detalle::Tab;
use std::{rc::Rc, sync::Arc};

use bix_core::comun::RecordId;
use bix_core::presupuesto::{BudgetRepository, BudgetSnapshot, Catalog, CatalogKind, FooterMethod, IndexedSnapshot, ItemKind, OverheadKind, OverheadSection};
use gpui_kit::{component::input::InputState, *};

use bix_core::conexion::Credentials;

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
    /// `code` the place it takes (the rows from there on move one down). BIX numbers the rows;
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
        let fold = |item: &bix_core::presupuesto::BudgetItem| bix_core::presupuesto::search::fold(&item.item);
        Self { items: snapshot.items.iter().map(fold).collect(), subitems: snapshot.subitems.iter().map(fold).collect(), found: Default::default() }
    }

    /// The best `SUGGESTIONS + 1` subpartidas and partidas (never titles) for `typed`, as
    /// positions (`key`): one more, so a list may leave out the partida on screen. Ranked once
    /// per text and snapshot: a frame that redraws the same text ranks nothing.
    fn suggest(&self, snapshot: &IndexedSnapshot, typed: &str) -> Rc<[u32]> {
        if let Some((_, found)) = self.found.borrow().as_ref().filter(|(text, _)| text == typed) {
            return found.clone();
        }
        let found: Rc<[u32]> = match bix_core::presupuesto::search::Query::new(typed) {
            Some(query) => {
                let subs = self.subitems.len();
                let subitems = self.subitems.iter().enumerate().map(|(at, key)| (key.as_str(), at as u32));
                let items = self.items.iter().enumerate().filter(|(at, _)| !snapshot.items[*at].is_title()).map(|(at, key)| (key.as_str(), (subs + at) as u32));
                bix_core::presupuesto::search::top(subitems.chain(items), &query, widgets::SUGGESTIONS + 1).into()
            }
            None => Rc::from([]),
        };
        *self.found.borrow_mut() = Some((typed.to_owned(), found.clone()));
        found
    }
}

/// Events the budget emits to `Home` (forwarded from its cronograma).
#[derive(Clone, Debug)]
pub enum BudgetEvent {
    /// The project's dates or plazo changed (`start_date`, `end_date`, `term_days`).
    ProjectDatesChanged { start: Option<bix_core::cronograma::Date>, end: Option<bix_core::cronograma::Date>, term: Option<u32> },
    /// The user asked to open the project's full data form.
    EditProject,
}

impl EventEmitter<BudgetEvent> for Budget {}

/// The shell (session, snapshot, page, status) plus one state per page, each owned and
/// documented by its page's file.
pub struct Budget {
    /// Shared by every call, so they all use one session: signing it in again renews them all.
    repository: Arc<BudgetRepository>,
    /// Signs that session in again when the server ends it (none for a local space).
    credentials: Option<Credentials>,
    runtime: Arc<tokio::runtime::Runtime>,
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
    /// The cronograma, made the first time its page opens; it gets every snapshot loaded after.
    schedule: Option<Entity<crate::cronograma::Schedule>>,
    schedule_sub: Option<Subscription>,
    /// AI proposals for the part being worked on.
    assistant: ia::Assistant,
    /// The sheet's names folded for searching, built the first time a search needs them and
    /// dropped with the snapshot they came from (`set_snapshot`).
    names: std::cell::RefCell<Option<Rc<FoldedNames>>>,
    busy: bool,
    stale: bool,
    /// A reload asked while saving (the catalogs changed): it runs once the save ends.
    reload_after: bool,
    /// Changes made while saving: they are saved, in order, once the save ends well.
    queued: Vec<bix_core::presupuesto::BudgetChange>,
    /// What the next save says when it ends well, instead of «Guardado» (an import's counts).
    saved_message: Option<SharedString>,
    message: SharedString,
    error: bool,
}

impl Budget {
    pub fn new(repository: BudgetRepository, credentials: Option<Credentials>, snapshot: BudgetSnapshot, runtime: Arc<tokio::runtime::Runtime>, name: String, cx: &mut Context<Self>) -> Self {
        Self {
            repository: Arc::new(repository),
            credentials,
            runtime,
            snapshot: Arc::new(IndexedSnapshot::new(snapshot)),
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
            schedule: None,
            schedule_sub: None,
            assistant: ia::Assistant::new(),
            names: Default::default(),
            busy: false,
            stale: false,
            reload_after: false,
            queued: Vec::new(),
            saved_message: None,
            message: "".into(),
            error: false,
        }
    }

    fn set_snapshot(&mut self, snapshot: IndexedSnapshot, cx: &mut Context<Self>) {
        self.snapshot = Arc::new(snapshot);
        if let Some(schedule) = &self.schedule {
            let snapshot = self.snapshot.clone();
            schedule.update(cx, |schedule, cx| schedule.set_snapshot(snapshot, cx));
        }
        *self.names.get_mut() = None;
        self.inputs_page.forget_rows();
        // What the sheet's search shows follows the rows.
        self.filter_sheet();
    }

    /// The names of the snapshot's partidas and subpartidas folded as the searches compare
    /// them: once per snapshot, never per keystroke or frame.
    fn folded_names(&self) -> Rc<FoldedNames> {
        self.names.borrow_mut().get_or_insert_with(|| Rc::new(FoldedNames::of(&self.snapshot))).clone()
    }

    /// This project's subpartidas and partidas (never titles) that best match `typed`,
    /// subpartidas first on a tie, `SUGGESTIONS + 1` at most (see `FoldedNames::suggest`).
    fn suggest_items(&self, typed: &str) -> Vec<&bix_core::presupuesto::BudgetItem> {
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
        self.repository.is_read_only()
    }

    /// No change may start now: one is being saved, the view is stale, or the user only reads.
    fn locked(&self) -> bool {
        self.busy || self.stale || self.read_only()
    }

    /// The partida or title selected in the sheet.
    fn current_item(&self) -> Option<&bix_core::presupuesto::BudgetItem> {
        self.sheet.selected.as_ref().and_then(|id| self.snapshot.item(id))
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn project_name(&self) -> &str {
        &self.project_name
    }

    /// Reads the budget again: the project's own data (its term) changed elsewhere.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        // The cronograma reads the project's start and calendar on its own.
        self.reload_schedule(cx);
        self.reload_budget_only(cx);
    }

    /// Reads only the cronograma again (e.g. when only `start_date` or `end_date` changed).
    pub fn reload_schedule(&mut self, cx: &mut Context<Self>) {
        if let Some(schedule) = &self.schedule {
            schedule.update(cx, |schedule, cx| schedule.load(cx));
        }
    }

    /// Reads only the budget snapshot again (when the cronograma already has the latest data).
    pub(super) fn reload_budget_only(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.reload_after = true;
            return;
        }
        self.run(None, cx);
    }
}
