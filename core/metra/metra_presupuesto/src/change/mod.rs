//! What a budget can change (`BudgetChange`) and how each change is validated and applied
//! inside a database transaction (`apply_change`).
//!
//! Components: this file holds the change types (`BudgetChange`, `Paste`, `Parts`); `prepare`
//! validates and applies each change; `helpers` holds catalog, hierarchy and ACU copy logic;
//! `validate` has the field checks the catalogs share.

use metra_comun::{RecordId, Uuid};

use crate::{
    FooterMethod, ImportMode, InputMerge, InputType, ItemKind, Measurement, OverheadKind, OverheadPlace, OverheadSection, SteelRow, check_formula, formula::InputIndex,
    model::nonnegative, normalize_alias, reportes::sheet, valid_code,
};

mod helpers;
mod prepare;
pub use prepare::{apply_change, save_bar};
mod validate;
pub use validate::*;

/// What of a partida a paste carries: its analysis (yield, ACU rows and subpartidas), its
/// metrado (rows or bars) and its specifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    pub acu: bool,
    pub takeoff: bool,
    pub specs: bool,
}

impl Parts {
    pub const ALL: Self = Self { acu: true, takeoff: true, specs: true };
}

/// Where a paste goes.
#[derive(Clone)]
pub enum Paste {
    /// Over this partida (the source is one too): each part pasted replaces what it had.
    Over(RecordId),
    /// A new row like the source (a partida, or a title with all it holds) at `code` inside
    /// `parent`, what is there moving one place down. `key` names it, `project_item:<key>`, and
    /// the rows it holds by their code below it (`pasted_id`), so they can be read back.
    New { key: String, parent: Option<RecordId>, code: String, kind: ItemKind, name: String, unit: String },
}

impl Paste {
    /// A new row at `code` inside `parent`, with a fresh key.
    pub fn new_row(parent: Option<RecordId>, code: String, kind: ItemKind, name: String, unit: String) -> Self {
        Self::New { key: Uuid::new_v4().to_string(), parent, code, kind, name, unit }
    }
}

impl BudgetChange {
    /// Builds an `InsertFromDb` change with a fresh unique key.
    pub fn insert_from_db(
        parent: Option<RecordId>,
        code: String,
        name: String,
        unit: String,
        source: Option<RecordId>,
        parts: Parts,
    ) -> Self {
        Self::InsertFromDb { key: Uuid::new_v4().to_string(), parent, code, name, unit, source, parts }
    }
}

/// The id of a pasted row: the new row's `key` and, for a row it holds, that row's code below
/// the source (`.02.01`).
pub fn pasted_id(key: &str, suffix: &str) -> RecordId {
    RecordId::new("project_item", format!("{key}{suffix}"))
}

#[derive(Clone)]
pub enum BudgetChange {
    /// New input of this project. Fails if the project already has one with that name.
    CreateInput {
        name: String,
        unit: String,
        kind: RecordId,
        price: f64,
        /// Its unified index (`21`); none keeps the one the catalog input may already have.
        index: Option<String>,
    },
    /// Unified price index of inputs of this project (`None` takes it away). The index is the
    /// catalog input's: every project using that input shares it.
    SetInputIndices(Vec<InputIndex>),
    /// ACU row for `item`: uses `input` when given, else this project's input with the same
    /// name (whatever its type), else creates one with `unit` and `price`. `index`, when given,
    /// becomes the input's unified index (the catalog input's: every project shares it).
    AddAcu {
        item: RecordId,
        input: Option<RecordId>,
        kind: RecordId,
        name: String,
        unit: String,
        price: f64,
        quantity: f64,
        crew: f64,
        waste: f64,
        index: Option<String>,
    },
    /// Productivity per day and working hours of an item.
    SaveYield {
        item: RecordId,
        productivity: f64,
        hours: f64,
    },
    /// Creates a row, or updates `id`. A `code` also chooses the hierarchy: its prefix names
    /// the title that will contain the row (`02.03.01` goes inside `02.03`). Without one, a new
    /// row goes under `parent` with the next free code. Changing the code of a title moves and
    /// renumbers everything inside it.
    SaveItem {
        id: Option<RecordId>,
        parent: Option<RecordId>,
        kind: ItemKind,
        code: Option<String>,
        name: String,
        unit: String,
        productivity: f64,
    },
    DeleteItem(RecordId),
    /// Clears selected parts (ACU/subpartidas, metrados/acero, specs) of one or more items in a
    /// single transaction while keeping the budget tree intact.
    ClearParts {
        items: Vec<RecordId>,
        parts: Parts,
    },
    /// Swaps the codes of two siblings (and of what they contain), passing through `temp`,
    /// a free code at the same level.
    SwapItems {
        first: RecordId,
        second: RecordId,
        temp: String,
    },
    /// Joins inputs of this project that share a name: the ACU rows of each `drop` move to
    /// its `keep`, so the project keeps a single price.
    MergeInputs(Vec<InputMerge>),
    /// Rows read from a CSV, placed as `mode` says. An item's quantity becomes (or replaces)
    /// the measurement row named after the partida.
    Import {
        rows: Vec<sheet::SheetRow>,
        mode: ImportMode,
    },
    Measurements {
        item: RecordId,
        rows: Vec<Measurement>,
        expected: Vec<Measurement>,
    },
    /// The metrado de acero of a partida: `rows` in place of the ones the view read
    /// (`expected`). A partida is measured one way: this refuses one with measurement rows.
    Steel {
        item: RecordId,
        rows: Vec<SteelRow>,
        expected: Vec<SteelRow>,
    },
    /// A bar of the database's steel catalog: a new one, or `id` with new values. `diameter` in
    /// millimetres, `weight` in kilos per metre, `hook` and `splice` in metres.
    SaveBar {
        id: Option<RecordId>,
        name: String,
        diameter: f64,
        weight: f64,
        hook: f64,
        splice: f64,
    },
    /// Takes a bar out of the catalog; the rows written with it keep their own values.
    DeleteBar(RecordId),
    /// Name, unit and price of a project input; the price is shared by every ACU row using it.
    SaveInput {
        id: RecordId,
        name: String,
        unit: String,
        price: f64,
    },
    /// Technical specifications of a title or item; empty clears them.
    SaveSpecs {
        item: RecordId,
        text: String,
    },
    DeleteInput(RecordId),
    /// Takes these inputs out of the project with every ACU row that uses them, all in one
    /// transaction; `DeleteInput` refuses one in use.
    DeleteInputs(Vec<RecordId>),
    /// The type of a project input (labor, material…); every ACU row using it follows.
    SetInputType {
        id: RecordId,
        kind: RecordId,
    },
    /// Takes out of the project every input no ACU row uses.
    DeleteUnusedInputs,
    SaveAcu {
        id: Option<RecordId>,
        item: RecordId,
        input: RecordId,
        quantity: f64,
        crew: f64,
        waste: f64,
    },
    DeleteAcu(RecordId),
    /// Copies the ACU and yield of source (a partida of any project) into item, with its
    /// subpartidas at any depth: the copy is this project's own and the source stays as it is.
    /// Inputs and subpartidas this project already has keep their price and analysis; new
    /// inputs start from the source's price, new subpartidas from a copy of their ACU.
    CopyAcu {
        item: RecordId,
        source: RecordId,
    },
    /// Pastes `parts` of `source` (a partida of this project) into a partida, or as a new one.
    PasteItem {
        source: RecordId,
        into: Paste,
        parts: Parts,
    },
    /// Inserts a new partida at `code` inside `parent`, optionally copying `parts` (ACU with
    /// subpartidas/missing inputs, takeoff, specs) from `source` (a partida of any project).
    InsertFromDb {
        key: String,
        parent: Option<RecordId>,
        code: String,
        name: String,
        unit: String,
        source: Option<RecordId>,
        parts: Parts,
    },
    /// Replaces `parts` (ACU, takeoff, specs) of `item` (in this project) using `source` from any project.
    ApplyFromDb {
        item: RecordId,
        source: RecordId,
        parts: Parts,
    },
    /// A subpartida row in `item`'s ACU: `sub` (a partida or subpartida of this project), else
    /// this project's subpartida called `name` with `unit`, else a new one, which starts as a
    /// copy of `source` when given: a partida of any project, or a catalog partida (`item`),
    /// whose largest analysis in any project is copied (none: it starts empty). Refused if it would make a cycle
    /// or `item` already uses it.
    AddSub {
        item: RecordId,
        sub: Option<RecordId>,
        source: Option<RecordId>,
        name: String,
        unit: String,
        quantity: f64,
        waste: f64,
    },
    /// A new subpartida of this project called `name` with `unit`: empty, or as a copy of the
    /// analysis of `source` (a partida or subpartida of any project, or a catalog partida `item`:
    /// its largest analysis). Refused when this project has a subpartida with that name and unit.
    CreateSub {
        name: String,
        unit: String,
        source: Option<RecordId>,
    },
    /// Quantity and waste of a subpartida row of `item`.
    SaveSub {
        id: RecordId,
        item: RecordId,
        quantity: f64,
        waste: f64,
    },
    /// Removes a subpartida row; the partida it used stays.
    DeleteSub(RecordId),
    /// A line of the gastos generales: new (`id: None`) at `at` of `section`, the lines from
    /// there on moving one down (`None`: last), or `id` with new values. `months: None` is the
    /// whole term in the variable section and no time factor in the fixed one.
    SaveOverhead {
        id: Option<RecordId>,
        section: OverheadSection,
        at: Option<i64>,
        kind: OverheadKind,
        name: String,
        unit: String,
        quantity: f64,
        months: Option<f64>,
        share: f64,
        price: f64,
    },
    /// Lines of the gastos generales: a heading goes with what it holds (`Overhead::block`).
    DeleteOverheads(Vec<RecordId>),
    /// Lines of one section at new positions: a line (a heading with what it holds) moved past
    /// its neighbour (`OverheadSheet::moved`).
    MoveOverheads(Vec<OverheadPlace>),
    /// A line of the pie de presupuesto: new (`id: None`) at `at`, the lines from there on
    /// moving one down (`None`: last), or `id` with new values. `value` is the amount (manual)
    /// or the percentage (percent); `formula` the percentage's base (empty: CD) or the formula.
    SaveFooter {
        id: Option<RecordId>,
        at: Option<i64>,
        alias: String,
        name: String,
        method: FooterMethod,
        value: f64,
        formula: String,
        /// Shown and printed in bold.
        highlight: bool,
        /// The unified index its amount goes to in the fórmula polinómica; none keeps it out.
        index: Option<String>,
    },
    /// Lines of the pie, all in one transaction.
    DeleteFooters(Vec<RecordId>),
    /// Two lines of the pie trade places.
    SwapFooter {
        first: RecordId,
        second: RecordId,
    },
    /// The project's pie saved as a template of this database: a new one, or the one with
    /// this name replaced.
    SaveFooterTemplate {
        name: String,
    },
    /// A template's lines copied into the project's pie, after its lines or in their place.
    /// The copy is the project's own.
    ApplyFooterTemplate {
        template: RecordId,
        replace: bool,
    },
    DeleteFooterTemplate(RecordId),
    /// A template with a new name (unique in the database).
    RenameFooterTemplate {
        template: RecordId,
        name: String,
    },
    /// The gastos generales of another project copied into this one, after its lines or in
    /// their place (`replace`): any project serves as a template. The copy is this project's.
    CopyOverheads {
        from: RecordId,
        replace: bool,
    },
    /// The project's gastos generales saved as a template of this database: a new one, or the
    /// one with this name replaced.
    SaveOverheadTemplate {
        name: String,
    },
    /// A template's gastos generales copied into this project, after its lines or in their place.
    ApplyOverheadTemplate {
        template: RecordId,
        replace: bool,
    },
    DeleteOverheadTemplate(RecordId),
    /// An overhead template with a new name (unique in the database).
    RenameOverheadTemplate {
        template: RecordId,
        name: String,
    },
}
