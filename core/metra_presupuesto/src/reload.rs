//! Reading the budget back after a change, only as far as the change reaches. Each change says
//! which rows it may alter (`Reach`); those rows are read in the same request as the change and
//! patched onto the budget the caller already holds, and the costs are computed again in Rust
//! over the whole budget, so a price still moves every partida. A price change reads the
//! project's inputs (a few hundred rows) instead of every partida and ACU row.
//!
//! The full read and the partial ones share their field lists, so a patched budget is the same
//! as a freshly loaded one (`incremental_reads_match_a_full_load` checks it change by change).

use std::{cell::OnceCell, sync::LazyLock};

use metra_comun::RecordId;
use rustc_hash::{FxHashMap, FxHashSet as HashSet};
use surrealdb::IndexedResults;

use crate::{AcuRow, BudgetChange, BudgetItem, BudgetSnapshot, ItemKind, Paste, Pending, ProjectInput, Sheet, SubRow, costs};
use metra_comun::DbError;

// Numbers travel as stored (int, float or decimal): Rust reads any of them, and converting
// every field and measurement in the query made the read four times slower. Costs are not
// stored: budget/costs.rs fills them once everything is read.
const ITEMS: &str = r#"SELECT id, item, code ?? "" AS code, kind, parent,
  unit ?? "" AS unit, specs ?? "" AS specs, productivity, hours_per_day ?? 8 AS hours_per_day,
  total_quantity, 0f AS unit_cost, 0f AS total_cost, quantities, steel"#;
const INPUTS: &str = "SELECT id, input, input.name AS name, input.unit.name AS unit_name,
  input.input_type AS type_id, input.input_type.name AS type_name, price, input.iu AS index";
const ACUS: &str = "SELECT id, in AS item_id, out AS input_id, quantity, crew_size,
  waste ?? 0 AS waste, 0f AS labor_base, 0f AS applied_price, 0f AS partial_cost";
const SUBS: &str = "SELECT id, in AS item_id, out AS sub_id, quantity, waste ?? 0 AS waste,
  0f AS applied_price, 0f AS partial_cost";
// By idx_project_overhead: "fixed" sorts before "variable", as the sheet shows them.
const OVERHEADS: &str = r#"SELECT id, section, position, kind, name, unit ?? "" AS unit, quantity, months, share, price
  FROM project_overhead WHERE project = $project ORDER BY section, position;"#;
const TERM: &str = "RETURN $project.term_days;";
const FOOTER: &str = r#"SELECT id, position, alias, name, method, value, formula, highlight, iu AS index
  FROM project_footer WHERE project = $project ORDER BY position;"#;
// A handful of rows; their lines stay in the database until one is applied.
const TEMPLATES: &str = "SELECT id, name, array::len(lines) AS lines, lines.alias AS aliases FROM footer_template ORDER BY name;";
const OVERHEAD_TEMPLATES: &str = "SELECT id, name, array::len(rows) AS lines FROM overhead_template ORDER BY name;";
// A dozen rows, the same for every project.
const BARS: &str = "SELECT id, name, diameter, weight, hook, splice FROM steel_bar ORDER BY diameter, name;";

/// The whole budget of `$project`.
pub(super) static LOAD: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"IF !record::exists($project) {{ THROW "rule:gone:project"; }};
LET $items = {ITEMS} FROM project_item WHERE project = $project ORDER BY code;
RETURN $items;
-- Only this project's inputs: nothing from other projects is listed or suggested.
{INPUTS} FROM project_input WHERE project = $project ORDER BY name;
SELECT id, name FROM input_type ORDER BY position;
-- The ACU rows of this project's partidas and subpartidas, through the graph: each partida
-- lists its own (0.35 s for 29 400 rows, 2 s by `in IN $ids` over the index).
LET $ids = $items.filter(|$row| $row.kind != "title").map(|$row| $row.id);
{ACUS} FROM $ids->project_acu;
-- Subpartida rows, by idx_project_sub_project: one empty range in most budgets.
{SUBS} FROM project_sub WHERE project = $project;
{OVERHEADS}
{TERM}
{FOOTER}
{TEMPLATES}
{OVERHEAD_TEMPLATES}
{BARS}"#
    )
});
/// Statements in `LOAD`, and where each answer sits among them.
pub(super) const LOAD_STATEMENTS: usize = 14;
pub(super) const LOAD_ITEMS: usize = 2;
pub(super) const LOAD_INPUTS: usize = 3;
pub(super) const LOAD_TYPES: usize = 4;
pub(super) const LOAD_ACUS: usize = 6;
pub(super) const LOAD_SUBS: usize = 7;
pub(super) const LOAD_OVERHEADS: usize = 8;
pub(super) const LOAD_TERM: usize = 9;
pub(super) const LOAD_FOOTER: usize = 10;
pub(super) const LOAD_TEMPLATES: usize = 11;
pub(super) const LOAD_OVERHEAD_TEMPLATES: usize = 12;
pub(super) const LOAD_BARS: usize = 13;

pub(super) static ALL_ITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM project_item WHERE project = $project ORDER BY code;"));
static SOME_ITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM $reload_items;"));
static ALL_INPUTS: LazyLock<String> = LazyLock::new(|| format!("{INPUTS} FROM project_input WHERE project = $project ORDER BY name;"));
// Through the graph, like LOAD.
static SOME_ACUS: LazyLock<String> = LazyLock::new(|| format!("{ACUS} FROM $reload_acus->project_acu;"));
// Subpartidas have no code: one range of idx_project_item_code, `code = NONE`.
static SUBITEMS: LazyLock<String> = LazyLock::new(|| format!(r#"{ITEMS} FROM project_item WHERE project = $project AND code = NONE AND kind = "subitem";"#));
// Every subpartida's ACU rows: a copy creates subpartidas whose ids the caller does not know.
static SUBITEM_ACUS: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"LET $reload_subitems = SELECT VALUE id FROM project_item WHERE project = $project AND code = NONE AND kind = "subitem";
{ACUS} FROM $reload_subitems->project_acu;"#
    )
});
static ALL_SUBS: LazyLock<String> = LazyLock::new(|| format!("{SUBS} FROM project_sub WHERE project = $project;"));

/// The partidas and titles whose code is in `[from, to)`: one range of `idx_project_item_code`.
fn codes_query(at: usize) -> String {
    format!("{ITEMS} FROM project_item WHERE project = $project AND code >= $reload_from_{at} AND code < $reload_to_{at} ORDER BY code;")
}

/// Codes from `code` to the end of everything inside it: "01.02" up to "01.02/" ("/" sorts
/// right after ".").
fn subtree(code: &str) -> (String, String) {
    (code.to_owned(), format!("{code}/"))
}

/// Codes from `code` to the end of the title that holds it: the rows an insert or a delete at
/// `code` shifts ("01.04" up to "01/"; at the first level, "a" closes every code).
fn rest_of_level(code: &str) -> (String, String) {
    let to = match code.rsplit_once('.') {
        Some((parent, _)) => format!("{parent}/"),
        None => "a".to_owned(),
    };
    (code.to_owned(), to)
}

/// The rows a change may alter.
#[derive(Default)]
pub(super) struct Reach {
    /// Everything: the budget is read whole (import, joining inputs).
    full: bool,
    /// Every partida and title (several code moves together, rows without a code).
    all_items: bool,
    /// The rows in these code ranges, as `[from, to)`: an insert shifts the rest of its level,
    /// a move or a swap renames subtrees, a delete empties one.
    codes: Vec<(String, String)>,
    /// These partidas (name, yield, measurements, specs, a copied ACU's yield).
    items: Vec<RecordId>,
    /// The project's inputs: prices and names, or a new one.
    inputs: bool,
    /// The ACU rows of these partidas.
    acus_of: Vec<RecordId>,
    /// The subpartidas (created, deleted), their ACU rows (a copy brings new ones), and the
    /// project's subpartida rows.
    subitems: bool,
    subitem_acus: bool,
    subs: bool,
    /// The gastos generales and the term: they touch nothing else, and nothing else them.
    overhead: bool,
    /// The pie de presupuesto's lines (their amounts are computed, never read).
    footer: bool,
    /// The database's pie templates.
    templates: bool,
    /// The database's gastos generales templates.
    overhead_templates: bool,
    /// The database's steel bars.
    bars: bool,
}

/// Each id once, in order: several changes may name the same partida, and a list that repeats
/// one reads its rows again (`FROM $ids->project_acu`), so the view would show them twice.
fn once(ids: &[RecordId]) -> Vec<RecordId> {
    let mut seen = HashSet::default();
    ids.iter().filter(|id| seen.insert(*id)).cloned().collect()
}

/// From how many changes in one request `Base` finds rows through a map instead of walking
/// the lists: building one costs about as much as a few walks.
const MANY_CHANGES: usize = 4;

/// The budget as the caller holds it, with what `Reach::of` looks up in it. A few changes walk
/// the lists; more (an assistant's proposal, `pick_items`) build each map once, on first use,
/// so the reach of N changes stays O(changes + rows), not O(changes × rows).
pub(super) struct Base<'a> {
    snapshot: &'a BudgetSnapshot,
    many: bool,
    items: OnceCell<FxHashMap<&'a RecordId, &'a BudgetItem>>,
    acus: OnceCell<FxHashMap<&'a RecordId, &'a AcuRow>>,
}

impl<'a> Base<'a> {
    pub(super) fn new(snapshot: &'a BudgetSnapshot, changes: usize) -> Self {
        Self { snapshot, many: changes >= MANY_CHANGES, items: OnceCell::new(), acus: OnceCell::new() }
    }

    /// A row of the sheet (not a subpartida).
    fn item(&self, id: &RecordId) -> Option<&'a BudgetItem> {
        let snapshot: &'a BudgetSnapshot = self.snapshot;
        let items = &snapshot.items;
        match self.many {
            true => self.items.get_or_init(|| items.iter().map(|item| (&item.id, item)).collect()).get(id).copied(),
            false => items.iter().find(|item| item.id == *id),
        }
    }

    fn acu(&self, id: &RecordId) -> Option<&'a AcuRow> {
        let snapshot: &'a BudgetSnapshot = self.snapshot;
        let acus = &snapshot.acus;
        match self.many {
            true => self.acus.get_or_init(|| acus.iter().map(|row| (&row.id, row)).collect()).get(id).copied(),
            false => acus.iter().find(|row| row.id == *id),
        }
    }
}

impl Reach {
    pub(super) fn everything() -> Self {
        Self { full: true, ..Self::default() }
    }

    /// What `change` may alter in `base`, the budget as the caller holds it.
    pub(super) fn of(change: &BudgetChange, lookup: &Base) -> Self {
        let mut reach = Self::default();
        let base = lookup.snapshot;
        // Codes as the caller holds them; a row without one is found only by a full read.
        let code_of = |id: &RecordId| lookup.item(id).map(|item| item.code.as_str()).filter(|code| !code.is_empty());
        match change {
            BudgetChange::Import { .. } | BudgetChange::MergeInputs(_) => reach.full = true,
            // A new row has no ACU yet; an edited one keeps its kind, so its ACU stays. A
            // deleted subtree's ACU rows leave with it (see `patch`).
            // A new subpartida; an edited one is read by id below.
            BudgetChange::SaveItem { id: None, kind: ItemKind::Subitem, .. } => reach.subitems = true,
            BudgetChange::SaveItem { id, parent, code, .. } => {
                let code = code.as_deref().map(str::trim).filter(|code| !code.is_empty());
                match (id, code) {
                    // Same code: name, unit or yield of that row only.
                    (Some(id), None) => reach.items.push(id.clone()),
                    (Some(id), Some(code)) => match code_of(id) {
                        Some(old) if old == code => reach.items.push(id.clone()),
                        // It leaves its place, which the rows after it close, and lands at the
                        // other, pushing those after it down: the rest of both levels. A title it
                        // lands in that moved up with the gap is inside the first range.
                        Some(old) => {
                            reach.codes.push(rest_of_level(old));
                            reach.codes.push(rest_of_level(code));
                        }
                        None => reach.all_items = true,
                    },
                    // That code and the rows after it, which move one place down.
                    (None, Some(code)) => reach.codes.push(rest_of_level(code)),
                    // The next free code inside the parent.
                    (None, None) => match parent.as_ref().and_then(code_of) {
                        Some(parent) => reach.codes.push((format!("{parent}."), format!("{parent}/"))),
                        None => reach.all_items = true,
                    },
                }
            }
            // Its subpartida rows leave with it (see `patch`); one used elsewhere is refused.
            BudgetChange::DeleteItem(id) if base.subitems.iter().any(|item| item.id == *id) => {
                reach.subitems = true;
                reach.subs = true;
                reach.inputs = true;
            }
            // Its subtree goes and the rows after it in its level move one place up.
            // The inputs only its rows used leave the project with them.
            BudgetChange::DeleteItem(id) => {
                reach.inputs = true;
                match code_of(id) {
                    Some(code) => reach.codes.push(rest_of_level(code)),
                    None => reach.all_items = true,
                }
            }
            BudgetChange::SwapItems { first, second, .. } => match (code_of(first), code_of(second)) {
                (Some(a), Some(b)) => {
                    reach.codes.push(subtree(a));
                    reach.codes.push(subtree(b));
                }
                _ => reach.all_items = true,
            },
            BudgetChange::SaveYield { item, .. } | BudgetChange::Measurements { item, .. } | BudgetChange::Steel { item, .. } | BudgetChange::SaveSpecs { item, .. } => reach.items.push(item.clone()),
            // Deleting one refuses an input still used, so no ACU row goes with it; the rows of
            // several deleted together leave with them (see `patch`), in whatever partida.
            BudgetChange::CreateInput { .. }
            | BudgetChange::SaveInput { .. }
            | BudgetChange::SetInputType { .. }
            | BudgetChange::DeleteUnusedInputs
            | BudgetChange::DeleteInput(_)
            | BudgetChange::DeleteInputs(_)
            | BudgetChange::SetInputIndices(_) => reach.inputs = true,
            // The row may bring a new input of this project.
            BudgetChange::AddAcu { item, .. } => {
                reach.inputs = true;
                reach.acus_of.push(item.clone());
            }
            BudgetChange::SaveAcu { item, .. } => reach.acus_of.push(item.clone()),
            // Its input leaves the project when this was its last row.
            BudgetChange::DeleteAcu(id) => match lookup.acu(id) {
                Some(row) => {
                    reach.acus_of.push(row.item_id.clone());
                    reach.inputs = true;
                }
                None => reach.full = true,
            },
            // The yield, the rows and any input new to this project come along, and the
            // subpartidas the source uses, copied with their analysis.
            BudgetChange::CopyAcu { item, .. } => {
                reach.items.push(item.clone());
                reach.inputs = true;
                reach.acus_of.push(item.clone());
                reach.copies();
            }
            // The row may bring a new subpartida, copied from another partida when it has a source.
            // Over a partida: that row, and its analysis when one comes (a copy, as CopyAcu).
            BudgetChange::PasteItem { into: Paste::Over(item), parts, .. } => {
                reach.items.push(item.clone());
                if parts.acu {
                    reach.acus_of.push(item.clone());
                    reach.copies();
                }
            }
            // A new row: the rest of the level it lands in (with all it holds), and the analyses
            // of its partidas by the ids they were given; their rows use what the source's did.
            BudgetChange::PasteItem { source, into: Paste::New { key, code, .. }, parts } => {
                reach.codes.push(rest_of_level(code));
                if parts.acu {
                    reach.acus_of.push(super::change::pasted_id(key, ""));
                    if let Some(from) = code_of(source) {
                        let inside = format!("{from}.");
                        reach.acus_of.extend(base.items.iter().filter(|item| !item.is_title() && item.code.starts_with(&inside)).map(|item| super::change::pasted_id(key, &item.code[from.len()..])));
                    }
                    reach.subs = true;
                }
            }
            BudgetChange::AddSub { sub, source, .. } => {
                reach.subitems |= sub.is_none();
                reach.subs = true;
                if sub.is_none() && source.is_some() {
                    reach.copies();
                }
            }
            // A new subpartida, and what a copy brings (its rows, inputs and subpartidas).
            BudgetChange::CreateSub { source, .. } => {
                reach.subitems = true;
                if source.is_some() {
                    reach.copies();
                }
            }
            // The last use of a subpartida takes it along, with the inputs only it used. Whether
            // it is the last is known only after the batch (two rows of one may go together), so
            // any row of a subpartida (not of a sheet partida) reads them again.
            BudgetChange::DeleteSub(id) => {
                reach.subs = true;
                let sub = base.subs.iter().find(|row| row.id == *id).map(|row| &row.sub_id);
                if sub.is_none_or(|sub| base.subitems.iter().any(|item| item.id == *sub)) {
                    reach.subitems = true;
                    reach.inputs = true;
                }
            }
            BudgetChange::SaveSub { .. } => reach.subs = true,
            BudgetChange::SaveOverhead { .. } | BudgetChange::DeleteOverheads(_) | BudgetChange::MoveOverheads(_) => reach.overhead = true,
            BudgetChange::SaveFooter { .. } | BudgetChange::DeleteFooters(_) | BudgetChange::SwapFooter { .. } | BudgetChange::ApplyFooterTemplate { .. } => reach.footer = true,
            BudgetChange::CopyOverheads { .. } | BudgetChange::ApplyOverheadTemplate { .. } => reach.overhead = true,
            BudgetChange::SaveFooterTemplate { .. } | BudgetChange::RenameFooterTemplate { .. } | BudgetChange::DeleteFooterTemplate(_) => reach.templates = true,
            BudgetChange::SaveOverheadTemplate { .. } | BudgetChange::RenameOverheadTemplate { .. } | BudgetChange::DeleteOverheadTemplate(_) => reach.overhead_templates = true,
            BudgetChange::SaveBar { .. } | BudgetChange::DeleteBar(_) => reach.bars = true,
        }
        reach
    }

    /// A copied analysis: new inputs, subpartidas with their ACU rows and subpartida rows.
    fn copies(&mut self) {
        self.inputs = true;
        self.subitems = true;
        self.subitem_acus = true;
        self.subs = true;
    }

    /// What several changes may alter together.
    pub(super) fn join(&mut self, other: Self) {
        self.full |= other.full;
        // Ranges come from the codes before any change: after a first move, a second change's
        // rows may sit elsewhere already.
        self.all_items |= other.all_items || (!self.codes.is_empty() && !other.codes.is_empty());
        self.codes.extend(other.codes);
        self.items.extend(other.items);
        self.inputs |= other.inputs;
        self.acus_of.extend(other.acus_of);
        self.subitems |= other.subitems;
        self.subitem_acus |= other.subitem_acus;
        self.subs |= other.subs;
        self.overhead |= other.overhead;
        self.footer |= other.footer;
        self.templates |= other.templates;
        self.overhead_templates |= other.overhead_templates;
        self.bars |= other.bars;
    }

    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    /// Statements reading partidas: one for all of them, or one per code range plus one for
    /// the rows named by id.
    fn item_statements(&self) -> usize {
        if self.all_items { 1 } else { self.codes.len() + usize::from(!self.items.is_empty()) }
    }

    /// Nothing of the sheet (partidas, inputs, ACUs, subpartidas): only the gastos generales,
    /// the pie or its templates, which no cost depends on.
    fn spares_the_sheet(&self) -> bool {
        !self.full && !self.all_items && self.codes.is_empty() && self.items.is_empty() && !self.inputs && self.acus_of.is_empty() && !self.subitems && !self.subitem_acus && !self.subs
    }

    /// Reading every partida brings the subpartidas too.
    fn reads_subitems(&self) -> bool {
        self.subitems && !self.all_items
    }

    fn statements(&self) -> usize {
        self.item_statements()
            + usize::from(self.reads_subitems())
            + usize::from(self.inputs)
            + usize::from(!self.acus_of.is_empty())
            + 2 * usize::from(self.subitem_acus)
            + usize::from(self.subs)
            + 2 * usize::from(self.overhead)
            + usize::from(self.footer)
            + usize::from(self.templates)
            + usize::from(self.overhead_templates)
            + usize::from(self.bars)
    }

    /// Adds the reads to the change's request, after it: one round trip for both.
    pub(super) fn read<'r>(&self, mut query: Pending<'r>) -> Pending<'r> {
        if self.all_items {
            query = query.query(ALL_ITEMS.as_str());
        } else {
            for (at, (from, to)) in self.codes.iter().enumerate() {
                query = query.query(codes_query(at)).bind((format!("reload_from_{at}"), from.clone())).bind((format!("reload_to_{at}"), to.clone()));
            }
            if !self.items.is_empty() {
                query = query.query(SOME_ITEMS.as_str()).bind(("reload_items", once(&self.items)));
            }
        }
        if self.reads_subitems() {
            query = query.query(SUBITEMS.as_str());
        }
        if self.inputs {
            query = query.query(ALL_INPUTS.as_str());
        }
        if !self.acus_of.is_empty() {
            query = query.query(SOME_ACUS.as_str()).bind(("reload_acus", once(&self.acus_of)));
        }
        if self.subitem_acus {
            query = query.query(SUBITEM_ACUS.as_str());
        }
        if self.subs {
            query = query.query(ALL_SUBS.as_str());
        }
        if self.overhead {
            query = query.query(OVERHEADS).query(TERM);
        }
        if self.footer {
            query = query.query(FOOTER);
        }
        if self.templates {
            query = query.query(TEMPLATES);
        }
        if self.overhead_templates {
            query = query.query(OVERHEAD_TEMPLATES);
        }
        if self.bars {
            query = query.query(BARS);
        }
        query
    }

    /// `base` with the rows read after the change in place of its own, costed again.
    pub(super) fn patch(self, base: &BudgetSnapshot, mut response: IndexedResults) -> Result<BudgetSnapshot, DbError> {
        let mut at = response.num_statements() - self.statements();
        let mut items_read: Vec<Vec<BudgetItem>> = Vec::with_capacity(self.item_statements());
        let mut inputs_read: Option<Vec<ProjectInput>> = None;
        let mut acus_read: Option<Vec<AcuRow>> = None;
        let mut subitems_read: Option<Vec<BudgetItem>> = None;
        let mut subs_read: Option<Vec<SubRow>> = None;
        let mut subitem_acus_read: Option<Vec<AcuRow>> = None;
        for _ in 0..self.item_statements() {
            items_read.push(response.take(at)?);
            at += 1;
        }
        if self.reads_subitems() {
            subitems_read = Some(response.take(at)?);
            at += 1;
        }
        if self.inputs {
            inputs_read = Some(response.take(at)?);
            at += 1;
        }
        if !self.acus_of.is_empty() {
            acus_read = Some(response.take(at)?);
            at += 1;
        }
        if self.subitem_acus {
            // After its LET.
            subitem_acus_read = Some(response.take(at + 1)?);
            at += 2;
        }
        if self.subs {
            subs_read = Some(response.take(at)?);
            at += 1;
        }
        let overhead = match self.overhead {
            true => std::sync::Arc::new(crate::Overhead { rows: response.take(at)?, term_days: response.take(at + 1)? }),
            false => base.overhead.clone(),
        };
        if self.overhead {
            at += 2;
        }
        let footer = match self.footer {
            true => {
                at += 1;
                std::sync::Arc::new(response.take(at - 1)?)
            }
            false => base.footer.clone(),
        };
        let footer_templates = match self.templates {
            true => {
                at += 1;
                std::sync::Arc::new(response.take(at - 1)?)
            }
            false => base.footer_templates.clone(),
        };
        let overhead_templates = match self.overhead_templates {
            true => {
                at += 1;
                std::sync::Arc::new(response.take(at - 1)?)
            }
            false => base.overhead_templates.clone(),
        };
        let steel_bars = match self.bars {
            true => std::sync::Arc::new(response.take(at)?),
            false => base.steel_bars.clone(),
        };
        if self.spares_the_sheet() {
            // The caller's sheet, already costed and indexed: shared, not copied (see `Sheet`).
            return Ok(BudgetSnapshot { project: base.project.clone(), sheet: base.sheet.clone(), overhead, footer, footer_templates, overhead_templates, steel_bars });
        }

        let items_changed = !items_read.is_empty() || subitems_read.is_some();
        let mut read = items_read.into_iter();
        let mut subitems = match subitems_read {
            Some(mut read) => {
                crate::model::sort_subitems(&mut read);
                read
            }
            None => base.subitems.clone(),
        };
        let items = if self.all_items {
            let (items, all_subitems) = BudgetSnapshot::split_items(read.next().unwrap_or_default());
            subitems = all_subitems;
            items
        } else {
            let ranged: Vec<BudgetItem> = read.by_ref().take(self.codes.len()).flatten().collect();
            let mut items: Vec<BudgetItem> = if self.codes.is_empty() {
                base.items.clone()
            } else {
                // What the ranges held before leaves; what they hold now comes in, in code
                // order like the full read (rows without a code stay first).
                let in_ranges = |code: &str| self.codes.iter().any(|(from, to)| code >= from.as_str() && code < to.as_str());
                let fresh: HashSet<&RecordId> = ranged.iter().map(|item| &item.id).collect();
                let mut items: Vec<BudgetItem> = Vec::with_capacity(base.items.len() + ranged.len());
                items.extend(base.items.iter().filter(|item| !in_ranges(&item.code) && !fresh.contains(&item.id)).cloned());
                drop(fresh);
                items.extend(ranged);
                items.sort_by(|a, b| a.code.cmp(&b.code));
                // A row read by two ranges (one code, so next to itself after sorting).
                items.dedup_by(|a, b| a.id == b.id);
                items
            };
            if let Some(named) = read.next() {
                // One pass over the rows, whatever the number read again.
                let mut named: FxHashMap<RecordId, BudgetItem> = named.into_iter().map(|row| (row.id.clone(), row)).collect();
                for slot in items.iter_mut().chain(subitems.iter_mut()) {
                    if named.is_empty() {
                        break;
                    }
                    if let Some(row) = named.remove(&slot.id) {
                        *slot = row;
                    }
                }
                // A renamed subpartida keeps the list in name order.
                crate::model::sort_subitems(&mut subitems);
            }
            items
        };
        let inputs_changed = inputs_read.is_some();
        let inputs = inputs_read.unwrap_or_else(|| base.inputs.clone());

        // The rows of the partidas read again are replaced by what was read.
        let mut reread: HashSet<&RecordId> = self.acus_of.iter().collect();
        if subitem_acus_read.is_some() {
            reread.extend(base.subitems.iter().chain(&subitems).map(|item| &item.id));
        }
        let mut acus: Vec<AcuRow> = if reread.is_empty() {
            base.acus.clone()
        } else {
            let mut kept = Vec::with_capacity(base.acus.len());
            kept.extend(base.acus.iter().filter(|row| !reread.contains(&row.item_id)).cloned());
            kept
        };
        drop(reread);
        let mut acus_read: Vec<AcuRow> = acus_read.into_iter().flatten().collect();
        if let Some(rows) = subitem_acus_read {
            // A partida both named and a subpartida (copying into one) is read twice.
            let named: HashSet<&RecordId> = acus_read.iter().map(|row| &row.id).collect();
            let new: Vec<AcuRow> = rows.into_iter().filter(|row| !named.contains(&row.id)).collect();
            drop(named);
            acus_read.extend(new);
        }
        acus.extend(acus_read);
        let mut subs = subs_read.unwrap_or_else(|| base.subs.clone());
        // Only prune orphaned ACU/subpartida rows when an item or input may actually have been
        // removed. Pure in-place edits (`SaveInput` price change, `SaveYield`, `Measurements`)
        // preserve all ids and skip building two hash sets + scanning 30k+ ACU rows.
        let items_may_remove = items_changed && (self.all_items || !self.codes.is_empty() || self.subitems);
        let inputs_may_remove = inputs_changed && (inputs.len() != base.inputs.len() || inputs.iter().zip(&base.inputs).any(|(a, b)| a.id != b.id));
        if items_may_remove || inputs_may_remove {
            // As the full read: rows of partidas (not titles) that still exist, with an input
            // that still exists.
            let mut partidas: HashSet<&RecordId> = HashSet::with_capacity_and_hasher(items.len() + subitems.len(), Default::default());
            partidas.extend(items.iter().chain(&subitems).filter(|item| !item.is_title()).map(|item| &item.id));
            let mut known: HashSet<&RecordId> = HashSet::with_capacity_and_hasher(inputs.len(), Default::default());
            known.extend(inputs.iter().map(|input| &input.id));
            acus.retain(|row| partidas.contains(&row.item_id) && known.contains(&row.input_id));
            // Deleting a partida takes its subpartida rows with it.
            subs.retain(|row| partidas.contains(&row.item_id) && partidas.contains(&row.sub_id));
        }

        let mut snapshot = BudgetSnapshot {
            project: base.project.clone(),
            sheet: std::sync::Arc::new(Sheet { items, subitems, inputs, input_types: base.input_types.clone(), acus, subs }),
            overhead,
            footer,
            footer_templates,
            overhead_templates,
            steel_bars,
        };
        costs::calculate(&mut snapshot);
        Ok(snapshot)
    }
}
