//! Reading the budget back after a change, only as far as the change reaches. Each change says
//! which rows it may alter (`Reach`); those rows are read under the same connection lock as the
//! change and patched onto the budget the caller already holds, and the costs are computed again
//! in Rust over the whole budget, so a price still moves every partida. A price change reads the
//! project's inputs (a few hundred rows) instead of every partida and ACU row.
//!
//! The full read and the partial ones share their field lists (`metra_datos::load`), so a patched
//! budget is the same as a freshly loaded one.

use std::{cell::OnceCell, sync::LazyLock};

use metra_comun::{DbError, RecordId, db::Conn};
use metra_datos::load::{ACUS, BARS, FOOTER, INPUTS, ITEMS, OVERHEAD_TEMPLATES, OVERHEADS, SUBS, TEMPLATES, TERM};
use rustc_hash::{FxHashMap, FxHashSet as HashSet};

use crate::{
    AcuRow, BudgetChange, BudgetItem, BudgetSnapshot, FooterRow, FooterTemplate, ItemKind, OverheadRow, OverheadTemplate, Paste, ProjectInput, Sheet, SteelBar, SubRow, costs,
};

pub(super) static ALL_ITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM project_item WHERE project = :project ORDER BY code"));
static SOME_ITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM project_item WHERE id IN (SELECT value FROM json_each(:ids))"));
static RANGE_ITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM project_item WHERE project = :project AND code >= :from AND code < :to ORDER BY code"));
static ALL_INPUTS: LazyLock<String> = LazyLock::new(|| format!("{INPUTS} WHERE pi.project = :project ORDER BY i.name"));
static SOME_ACUS: LazyLock<String> = LazyLock::new(|| format!("{ACUS} FROM project_acu a WHERE a.src IN (SELECT value FROM json_each(:ids))"));
// Subpartidas have no code: one range of idx_project_item_code, `code IS NULL`.
static SUBITEMS: LazyLock<String> = LazyLock::new(|| format!("{ITEMS} FROM project_item WHERE project = :project AND code IS NULL AND kind = 'subitem'"));
// Every subpartida's ACU rows: a copy creates subpartidas whose ids the caller does not know.
static SUBITEM_ACUS: LazyLock<String> = LazyLock::new(|| {
    format!("{ACUS} FROM project_acu a JOIN project_item it ON it.id = a.src WHERE it.project = :project AND it.code IS NULL AND it.kind = 'subitem'")
});
static ALL_SUBS: LazyLock<String> = LazyLock::new(|| format!("{SUBS} FROM project_sub s WHERE s.project = :project"));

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

/// The rows read from the database for a partial reload, before patching onto `base` and costing.
pub(super) struct PartialRead {
    all_items: Option<Vec<BudgetItem>>,
    ranged_items: Vec<BudgetItem>,
    named_items: Option<Vec<BudgetItem>>,
    subitems: Option<Vec<BudgetItem>>,
    inputs: Option<Vec<ProjectInput>>,
    acus: Option<Vec<AcuRow>>,
    subitem_acus: Option<Vec<AcuRow>>,
    subs: Option<Vec<SubRow>>,
    overhead: Option<(Vec<OverheadRow>, Option<i64>)>,
    footer: Option<Vec<FooterRow>>,
    footer_templates: Option<Vec<FooterTemplate>>,
    overhead_templates: Option<Vec<OverheadTemplate>>,
    steel_bars: Option<Vec<SteelBar>>,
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
    /// True when at least one change can alter derived costs/quantities (false only for `SaveSpecs`).
    affects_costs: bool,
}

/// Each id once, in order.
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
                        // other, pushing those after it down: the rest of both levels.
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
            BudgetChange::ClearParts { items, parts } => {
                reach.items.extend(items.iter().cloned());
                if parts.acu {
                    reach.acus_of.extend(items.iter().cloned());
                    reach.subs = true;
                    reach.inputs = true;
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
            BudgetChange::CreateInput { .. }
            | BudgetChange::SaveInput { .. }
            | BudgetChange::SetInputType { .. }
            | BudgetChange::DeleteUnusedInputs
            | BudgetChange::DeleteInput(_)
            | BudgetChange::DeleteInputs(_)
            | BudgetChange::SetInputIndices(_) => reach.inputs = true,
            BudgetChange::AddAcu { item, .. } => {
                reach.inputs = true;
                reach.acus_of.push(item.clone());
            }
            BudgetChange::SaveAcu { item, .. } => reach.acus_of.push(item.clone()),
            BudgetChange::DeleteAcu(id) => match lookup.acu(id) {
                Some(row) => {
                    reach.acus_of.push(row.item_id.clone());
                    reach.inputs = true;
                }
                None => reach.full = true,
            },
            BudgetChange::CopyAcu { item, .. } => {
                reach.items.push(item.clone());
                reach.inputs = true;
                reach.acus_of.push(item.clone());
                reach.copies();
            }
            BudgetChange::PasteItem { into: Paste::Over(item), parts, .. } => {
                reach.items.push(item.clone());
                if parts.acu {
                    reach.acus_of.push(item.clone());
                    reach.copies();
                }
            }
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
            BudgetChange::InsertFromDb { key, code, parts, .. } => {
                reach.codes.push(rest_of_level(code));
                if parts.acu {
                    reach.inputs = true;
                    reach.acus_of.push(super::change::pasted_id(key, ""));
                    reach.copies();
                }
            }
            BudgetChange::ApplyFromDb { item, parts, .. } => {
                reach.items.push(item.clone());
                if parts.acu {
                    reach.inputs = true;
                    reach.acus_of.push(item.clone());
                    reach.copies();
                }
            }
            BudgetChange::AddSub { sub, source, .. } => {
                reach.subitems |= sub.is_none();
                reach.subs = true;
                if sub.is_none() && source.is_some() {
                    reach.copies();
                }
            }
            BudgetChange::CreateSub { source, .. } => {
                reach.subitems = true;
                if source.is_some() {
                    reach.copies();
                }
            }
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
        reach.affects_costs = !matches!(
            change,
            BudgetChange::SaveSpecs { .. } | BudgetChange::ClearParts { parts: crate::Parts { acu: false, takeoff: false, .. }, .. }
        );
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
        self.affects_costs |= other.affects_costs;
    }

    pub(super) fn is_full(&self) -> bool {
        self.full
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

    /// Reads only the tables/rows affected by this `Reach` inside one atomic `read_tx` snapshot.
    pub(super) async fn read(&self, conn: &Conn, project: &RecordId) -> Result<PartialRead, DbError> {
        conn.read_tx(async |conn| {
            let (all_items, ranged_items, named_items) = if self.all_items {
                let rows = conn.sql(ALL_ITEMS.as_str()).bind("project", project).all().await?;
                (Some(rows), Vec::new(), None)
            } else {
                let mut ranged = Vec::new();
                for (from, to) in &self.codes {
                    let rows: Vec<BudgetItem> = conn
                        .sql(RANGE_ITEMS.as_str())
                        .bind("project", project)
                        .bind("from", from)
                        .bind("to", to)
                        .all()
                        .await?;
                    ranged.extend(rows);
                }
                let named = if self.items.is_empty() {
                    None
                } else {
                    Some(conn.sql(SOME_ITEMS.as_str()).bind_json("ids", &once(&self.items)).all().await?)
                };
                (None, ranged, named)
            };
            let subitems = if self.reads_subitems() {
                Some(conn.sql(SUBITEMS.as_str()).bind("project", project).all().await?)
            } else {
                None
            };
            let inputs = if self.inputs {
                Some(conn.sql(ALL_INPUTS.as_str()).bind("project", project).all().await?)
            } else {
                None
            };
            let acus = if self.acus_of.is_empty() {
                None
            } else {
                Some(conn.sql(SOME_ACUS.as_str()).bind_json("ids", &once(&self.acus_of)).all().await?)
            };
            let subitem_acus = if self.subitem_acus {
                Some(conn.sql(SUBITEM_ACUS.as_str()).bind("project", project).all().await?)
            } else {
                None
            };
            let subs = if self.subs {
                Some(conn.sql(ALL_SUBS.as_str()).bind("project", project).all().await?)
            } else {
                None
            };
            let overhead = if self.overhead {
                let rows = conn.sql(OVERHEADS).bind("project", project).all().await?;
                let term_days = conn.sql(TERM).bind("project", project).one::<Option<i64>>().await?.flatten();
                Some((rows, term_days))
            } else {
                None
            };
            let footer = if self.footer {
                Some(conn.sql(FOOTER).bind("project", project).all().await?)
            } else {
                None
            };
            let footer_templates = if self.templates { Some(conn.sql(TEMPLATES).all().await?) } else { None };
            let overhead_templates = if self.overhead_templates { Some(conn.sql(OVERHEAD_TEMPLATES).all().await?) } else { None };
            let steel_bars = if self.bars { Some(conn.sql(BARS).all().await?) } else { None };

            Ok(PartialRead {
                all_items,
                ranged_items,
                named_items,
                subitems,
                inputs,
                acus,
                subitem_acus,
                subs,
                overhead,
                footer,
                footer_templates,
                overhead_templates,
                steel_bars,
            })
        })
        .await
    }

    /// `base` with the rows read after the change in place of its own, costed again.
    pub(super) fn patch(self, base: &BudgetSnapshot, read: PartialRead, repo: &crate::BudgetRepository) -> Result<BudgetSnapshot, DbError> {
        let overhead = match read.overhead {
            Some((rows, term_days)) => std::sync::Arc::new(crate::Overhead { rows, term_days }),
            None => base.overhead.clone(),
        };
        let footer = match read.footer {
            Some(rows) => std::sync::Arc::new(rows),
            None => base.footer.clone(),
        };
        let footer_templates = match read.footer_templates {
            Some(rows) => std::sync::Arc::new(rows),
            None => base.footer_templates.clone(),
        };
        let overhead_templates = match read.overhead_templates {
            Some(rows) => std::sync::Arc::new(rows),
            None => base.overhead_templates.clone(),
        };
        let steel_bars = match read.steel_bars {
            Some(rows) => std::sync::Arc::new(rows),
            None => base.steel_bars.clone(),
        };
        if self.spares_the_sheet() {
            // The caller's sheet, already costed and indexed: shared, not copied (see `Sheet`).
            return Ok(BudgetSnapshot { project: base.project.clone(), sheet: base.sheet.clone(), overhead, footer, footer_templates, overhead_templates, steel_bars });
        }

        let items_changed = read.all_items.is_some() || !self.codes.is_empty() || read.named_items.is_some() || read.subitems.is_some();
        let mut subitems = match read.subitems {
            Some(mut rows) => {
                crate::model::sort_subitems(&mut rows);
                rows
            }
            None => base.subitems.clone(),
        };
        let mut items = if let Some(all) = read.all_items {
            let (items, all_subitems) = BudgetSnapshot::split_items(all);
            subitems = all_subitems;
            items
        } else {
            let mut items: Vec<BudgetItem> = if self.codes.is_empty() {
                base.items.clone()
            } else {
                let ranged = read.ranged_items;
                let in_ranges = |code: &str| self.codes.iter().any(|(from, to)| code >= from.as_str() && code < to.as_str());
                let fresh: HashSet<&RecordId> = ranged.iter().map(|item| &item.id).collect();
                let mut items: Vec<BudgetItem> = Vec::with_capacity(base.items.len() + ranged.len());
                items.extend(base.items.iter().filter(|item| !in_ranges(&item.code) && !fresh.contains(&item.id)).cloned());
                drop(fresh);
                items.extend(ranged);
                items.sort_by(|a, b| a.code.cmp(&b.code));
                items.dedup_by(|a, b| a.id == b.id);
                items
            };
            if let Some(named) = read.named_items {
                let mut named: FxHashMap<RecordId, BudgetItem> = named.into_iter().map(|row| (row.id.clone(), row)).collect();
                for slot in items.iter_mut() {
                    if named.is_empty() {
                        break;
                    }
                    if let Some(row) = named.remove(&slot.id) {
                        if self.affects_costs {
                            *slot = row;
                        } else {
                            slot.specs = row.specs;
                        }
                    }
                }
                let mut subitems_touched = false;
                for slot in subitems.iter_mut() {
                    if named.is_empty() {
                        break;
                    }
                    if let Some(row) = named.remove(&slot.id) {
                        if self.affects_costs {
                            *slot = row;
                            subitems_touched = true;
                        } else {
                            slot.specs = row.specs;
                        }
                    }
                }
                if subitems_touched {
                    crate::model::sort_subitems(&mut subitems);
                }
            }
            items
        };
        let inputs_changed = read.inputs.is_some();
        let inputs = read.inputs.unwrap_or_else(|| base.inputs.clone());

        let mut reread: HashSet<&RecordId> = self.acus_of.iter().collect();
        if read.subitem_acus.is_some() {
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
        let mut acus_read = read.acus.unwrap_or_default();
        if let Some(rows) = read.subitem_acus {
            let named: HashSet<&RecordId> = acus_read.iter().map(|row| &row.id).collect();
            let new: Vec<AcuRow> = rows.into_iter().filter(|row| !named.contains(&row.id)).collect();
            drop(named);
            acus_read.extend(new);
        }
        acus.extend(acus_read);
        let mut subs = read.subs.unwrap_or_else(|| base.subs.clone());
        let items_may_remove = items_changed && (self.all_items || !self.codes.is_empty() || self.subitems);
        let inputs_may_remove = inputs_changed && (inputs.len() != base.inputs.len() || inputs.iter().zip(&base.inputs).any(|(a, b)| a.id != b.id));
        if items_may_remove || inputs_may_remove {
            let mut partidas: HashSet<&RecordId> = HashSet::with_capacity_and_hasher(items.len() + subitems.len(), Default::default());
            partidas.extend(items.iter().chain(&subitems).filter(|item| !item.is_title()).map(|item| &item.id));
            let mut known: HashSet<&RecordId> = HashSet::with_capacity_and_hasher(inputs.len(), Default::default());
            known.extend(inputs.iter().map(|input| &input.id));
            acus.retain(|row| partidas.contains(&row.item_id) && known.contains(&row.input_id));
            subs.retain(|row| partidas.contains(&row.item_id) && partidas.contains(&row.sub_id));
        }

        if items.capacity() > items.len() + 64 {
            items.shrink_to_fit();
        }
        if acus.capacity() > acus.len() + 64 {
            acus.shrink_to_fit();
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
        if self.affects_costs {
            repo.with_scratch(|bump| costs::calculate_with_scratch(&mut snapshot, bump));
        }
        Ok(snapshot)
    }
}
