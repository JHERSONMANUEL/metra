//! The budget's data and its pure rules: partidas and titles with their codes, measurements,
//! ACU rows, inputs, the loaded snapshot and the names catalog. Nothing here reads the database.

use crate::{Amount, metrados::measurement::Measurement};
use std::sync::Arc;

// Lookups rebuilt on every change hash local ids, not outside input: no need for SipHash.
use metra_comun::RecordId;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::search;
use metra_comun::{DbError, rule::Rule};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// Groups subtitles and items; carries no ACU or measurements.
    Title,
    Item,
    /// A partida used only inside other partidas' ACU: no code, not in the sheet or its totals.
    Subitem,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Item => "item",
            Self::Subitem => "subitem",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BudgetItem {
    pub id: RecordId,
    pub item: String,
    pub code: String,
    pub kind: String,
    pub parent: Option<RecordId>,
    pub unit: String,
    pub specs: String,
    pub productivity: Amount,
    pub hours_per_day: Amount,
    pub total_quantity: Amount,
    pub unit_cost: Amount,
    pub total_cost: Amount,
    pub quantities: Vec<Measurement>,
    /// Its metrado de acero: with rows here, the partida is measured in kilos and has no
    /// `quantities` (the queries refuse both at once).
    pub steel: Vec<crate::SteelRow>,
}

impl BudgetItem {
    pub fn is_title(&self) -> bool {
        self.kind == ItemKind::Title.as_str()
    }

    pub fn is_subitem(&self) -> bool {
        self.kind == ItemKind::Subitem.as_str()
    }

    /// 1 for `01`, 2 for `01.02`, and so on.
    pub fn depth(&self) -> usize {
        self.code.split('.').count()
    }

    /// True when `other` sits anywhere below this row.
    pub fn contains(&self, other: &BudgetItem) -> bool {
        other.code.strip_prefix(self.code.as_str()).is_some_and(|rest| rest.starts_with('.'))
    }
}

/// `01`, `01.02`, `01.02.03`: two digits per level.
pub fn valid_code(code: &str) -> bool {
    !code.is_empty() && code.split('.').all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Accepts a code as the user writes it (`1.2.3` or `01.02.03`) and returns the stored form.
pub fn normalize_code(text: &str) -> Option<String> {
    let parts = text
        .trim()
        .split('.')
        .map(|part| {
            let number = part.trim().parse::<u8>().ok().filter(|n| (1..=99).contains(n))?;
            part.trim().bytes().all(|b| b.is_ascii_digit()).then(|| format!("{number:02}"))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("."))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputMerge {
    pub keep: RecordId,
    pub drop: RecordId,
}

/// Where imported rows go in a budget that already has rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportMode {
    /// After the last title: the file's 1, 2... become the next free numbers.
    Append,
    /// The budget is emptied first (its ACU rows too); the project's inputs and prices stay.
    Replace,
    /// Each code is created, or renamed in place if the budget already has it.
    Update,
    /// Only codes the budget does not have are added; rows already there stay untouched, and
    /// so do file rows that would hang from one of them that is not a title.
    Skip,
    /// Replaces only the metrado of the partidas the budget already has, matched by code. The
    /// file must bring exactly the budget's partidas (titles do not count); names, units, ACU,
    /// subpartidas and the schedule stay as they are.
    Metrado,
    /// Like `Metrado`, and adds the partidas the budget lacks (with the titles they need).
    MetradoAdd,
}

/// Unit of inputs priced as a percentage of the item's labor subtotal, e.g. tools at 5 %, and
/// how a unit is told to be one (`metra_calc`: the same rule Metra Conversiones uses).
pub use metra_calc::costo::{PERCENT_OF_LABOR, is_percent_of_labor};

/// One of the fixed input types: labor, materials, equipment, subcontracts, subitems.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputType {
    pub id: RecordId,
    pub name: String,
}

impl InputType {
    /// Labor and equipment are measured with a crew and the item's productivity.
    pub fn uses_crew(id: &RecordId) -> bool {
        Self::is_labor(id) || id.is("input_type", "equipment")
    }

    /// A row of this type and unit is priced by its crew and the item's productivity: labor or
    /// equipment that is not a `%mo`.
    pub fn priced_by_crew(id: &RecordId, unit: &str) -> bool {
        Self::uses_crew(id) && !is_percent_of_labor(unit)
    }

    /// Subpartidas: listed with the types (their color, the AI's answers), never an input's type.
    pub fn is_subitem(id: &RecordId) -> bool {
        id.is("input_type", "subitem")
    }

    /// Labor: what a `%mo` row is a percentage of.
    pub fn is_labor(id: &RecordId) -> bool {
        id.is("input_type", "labor")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectInput {
    pub id: RecordId,
    pub input: RecordId,
    pub name: String,
    pub price: Amount,
    pub unit_name: String,
    pub type_id: RecordId,
    pub type_name: String,
    /// Its unified price index (`21`), shared with every project using the input: what the
    /// fórmula polinómica groups it by.
    pub index: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AcuRow {
    pub id: RecordId,
    pub item_id: RecordId,
    pub input_id: RecordId,
    pub quantity: Amount,
    pub crew_size: Amount,
    pub waste: Amount,
    /// Labor subtotal used by `%mo` rows; 0 for the rest.
    pub labor_base: Amount,
    pub applied_price: Amount,
    pub partial_cost: Amount,
}

/// A partida used inside another one's ACU: `quantity` × (1 + `waste` / 100) × the unit cost
/// of `sub_id`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubRow {
    pub id: RecordId,
    pub item_id: RecordId,
    pub sub_id: RecordId,
    pub quantity: Amount,
    pub waste: Amount,
    /// Unit cost of the subpartida.
    pub applied_price: Amount,
    pub partial_cost: Amount,
}

/// What costs depend on: partidas and titles, inputs, ACU rows and subpartidas. A budget holds
/// it in an `Arc`, so a change that cannot alter it (gastos generales, pie, templates) shares it
/// with the budget before: nothing is copied, costed or indexed again.
#[derive(Clone, Default)]
pub struct Sheet {
    /// Titles and partidas in code order.
    pub items: Vec<BudgetItem>,
    /// Partidas used only inside others (`ItemKind::Subitem`), by name. Kept apart so the
    /// sheet, its totals and what is printed or exported never meet them.
    pub subitems: Vec<BudgetItem>,
    /// Inputs of this project only.
    pub inputs: Vec<ProjectInput>,
    pub input_types: Vec<InputType>,
    pub acus: Vec<AcuRow>,
    /// Subpartidas used in ACUs; empty in most budgets.
    pub subs: Vec<SubRow>,
}

/// A project's budget as read: the sheet (shared, see `Sheet`; its fields read through
/// `Deref`) and what sits beside it without changing any cost.
#[derive(Clone)]
pub struct BudgetSnapshot {
    pub project: RecordId,
    pub sheet: Arc<Sheet>,
    /// The term and the gastos generales; shared, like the sheet, by the budgets a change
    /// leaves them as they were.
    pub overhead: Arc<crate::overhead::Overhead>,
    /// The pie de presupuesto's lines, in order (amounts: `footer`); shared the same way.
    pub footer: Arc<Vec<crate::footer::FooterRow>>,
    /// The database's pie templates, by name: what can be applied to this project. Shared:
    /// copying a snapshot (every change) never copies them.
    pub footer_templates: Arc<Vec<crate::footer::FooterTemplate>>,
    /// The database's gastos generales templates, by name: shared across all projects.
    pub overhead_templates: Arc<Vec<crate::overhead::OverheadTemplate>>,
    /// The database's steel bars, thinnest first: what a new steel row starts with; shared.
    pub steel_bars: Arc<Vec<crate::SteelBar>>,
}

impl std::ops::Deref for BudgetSnapshot {
    type Target = Sheet;

    fn deref(&self) -> &Sheet {
        &self.sheet
    }
}

impl BudgetSnapshot {
    /// The sheet to own: taken as it is when no other budget shares it, else copied.
    pub fn into_sheet(self) -> Sheet {
        Arc::unwrap_or_clone(self.sheet)
    }

    /// The pie de presupuesto with its amounts, from the direct cost and the gastos generales.
    pub fn footer(&self) -> crate::footer::Footer {
        crate::footer::footer(&self.footer, self.totals().1, self.overhead.total())
    }
}

/// An input name from the shared catalog: what it is, never what it costs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CatalogInput {
    pub id: RecordId,
    pub name: String,
    pub unit: String,
    pub type_id: RecordId,
    pub type_name: String,
    /// Its unified index, the same for every project.
    pub index: Option<String>,
}

/// A partida of the shared catalog: a name and unit, never an analysis (each project has its
/// own; `BudgetRepository::copy_sources` finds the ones to copy when asked).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CatalogItem {
    pub id: RecordId,
    pub name: String,
    pub unit: String,
}

/// A project whose gastos generales can be copied: what `overhead_sources` returns.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverheadSource {
    pub project: RecordId,
    pub name: String,
    pub lines: i64,
}

/// A partida of some project whose analysis can be copied: what `copy_sources` returns.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CopySource {
    pub source: RecordId,
    /// The project's name.
    pub project: String,
    /// ACU rows plus subpartida rows.
    pub rows: i64,
}

/// Which catalog `BudgetRepository::search_catalog` looks in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogKind {
    Items,
    Inputs,
}

/// The catalog names (of every project) found in the database for what is typed: a few hundred
/// at most, never the whole catalog. Each name is folded once, here, so ranking only compares;
/// the view ranks the last ones found with what is typed now while newer ones are on the way.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    inputs: Vec<CatalogInput>,
    input_keys: Vec<String>,
    items: Vec<CatalogItem>,
    item_keys: Vec<String>,
}

impl Catalog {
    /// Both reads (by beginning and by words) may find the same row: it is kept once.
    pub fn new(inputs: Vec<CatalogInput>, items: Vec<CatalogItem>) -> Self {
        let inputs = unique(inputs, |input| &input.id);
        let items = unique(items, |item| &item.id);
        Self { input_keys: inputs.iter().map(|input| search::fold(&input.name)).collect(), item_keys: items.iter().map(|item| search::fold(&item.name)).collect(), inputs, items }
    }

    pub fn inputs(&self) -> &[CatalogInput] {
        &self.inputs
    }

    pub fn items(&self) -> &[CatalogItem] {
        &self.items
    }

    /// The best partidas for what is typed.
    pub fn search_items(&self, query: &search::Query, limit: usize) -> Vec<&CatalogItem> {
        search::top(self.item_keys.iter().map(String::as_str).zip(&self.items), query, limit)
    }

    /// The best input names for what is typed.
    pub fn search_inputs(&self, query: &search::Query, limit: usize) -> Vec<&CatalogInput> {
        search::top(self.input_keys.iter().map(String::as_str).zip(&self.inputs), query, limit)
    }
}

/// `rows` with each id once, the first kept, in order: no id copied.
/// Hash of a row id for the lookup tables (`unique` here, the indexes in `indexed.rs`).
pub(super) fn id_hash(id: &RecordId) -> u64 {
    use std::hash::BuildHasher;
    rustc_hash::FxBuildHasher.hash_one(id)
}

fn unique<T>(rows: Vec<T>, id: impl Fn(&T) -> &RecordId) -> Vec<T> {
    let mut seen = hashbrown::HashTable::with_capacity(rows.len());
    let mut kept: Vec<T> = Vec::with_capacity(rows.len());
    for row in rows {
        let hash = id_hash(id(&row));
        if seen.find(hash, |&at: &usize| id(&kept[at]) == id(&row)).is_none() {
            seen.insert_unique(hash, kept.len(), |&at| id_hash(id(&kept[at])));
            kept.push(row);
        }
    }
    kept
}

impl BudgetSnapshot {
    /// Splits rows read together (`kind` tells them apart) into the sheet and the subpartidas,
    /// keeping the sheet's code order; subpartidas go by name. The sheet stays where it was read.
    pub fn split_items(mut rows: Vec<BudgetItem>) -> (Vec<BudgetItem>, Vec<BudgetItem>) {
        if !rows.iter().any(BudgetItem::is_subitem) {
            return (rows, Vec::new());
        }
        let mut subitems: Vec<BudgetItem> = rows.extract_if(.., |item| item.is_subitem()).collect();
        sort_subitems(&mut subitems);
        (rows, subitems)
    }
}

impl Sheet {
    /// Cost of every title (by code) and of the whole budget, in one pass: each item adds
    /// its cost to the titles its code passes through (`01.02.03` → `01`, `01.02`).
    /// Uses inline `CompactString` keys (zero heap allocations for budget codes).
    pub fn totals(&self) -> (FxHashMap<compact_str::CompactString, f64>, f64) {
        let mut titles: FxHashMap<compact_str::CompactString, f64> = FxHashMap::default();
        let mut direct = 0.;
        for item in self.items.iter().filter(|item| !item.is_title()) {
            let cost = item.total_cost.get();
            direct += cost;
            for (end, _) in item.code.match_indices('.') {
                let title = &item.code[..end];
                match titles.get_mut(title) {
                    Some(total) => *total += cost,
                    None => {
                        titles.insert(compact_str::CompactString::new(title), cost);
                    }
                }
            }
        }
        // Sums of cents: rounding only drops the float noise (0.1 + 0.2).
        for total in titles.values_mut() {
            *total = crate::format::rounded(*total, crate::format::MONEY);
        }
        (titles, crate::format::rounded(direct, crate::format::MONEY))
    }
}

/// Subpartidas by name (case aside), as the load returns them.
pub fn sort_subitems(subitems: &mut [BudgetItem]) {
    subitems.sort_by_cached_key(|item| item.item.to_lowercase());
}

pub fn nonnegative(value: f64) -> Result<(), DbError> {
    if !value.is_finite() || value < 0. {
        return Err(Rule::Negative.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(code: &str) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", code),
            item: code.into(),
            code: code.into(),
            kind: "item".into(),
            parent: None,
            unit: String::new(),
            specs: String::new(),
            productivity: Amount::new(1.),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(0.),
            unit_cost: Amount::new(0.),
            total_cost: Amount::new(0.),
            quantities: Vec::new(),
            steel: Vec::new(),
        }
    }

    #[test]
    fn codes_use_two_digits_per_level() {
        for code in ["01", "01.02", "99.01.10"] {
            assert!(valid_code(code), "{code}");
        }
        for code in ["", "1", "001", "01.", ".01", "01.2", "0a", "01..02", "01-02"] {
            assert!(!valid_code(code), "{code}");
        }
    }

    #[test]
    fn totals_add_each_item_to_every_title_above_it() {
        let row = |code: &str, kind: ItemKind, cost: f64| BudgetItem {
            id: RecordId::new("project_item", code),
            item: code.into(),
            code: code.into(),
            kind: kind.as_str().into(),
            parent: None,
            unit: String::new(),
            specs: String::new(),
            productivity: Amount::new(1.),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(1.),
            unit_cost: Amount::new(cost),
            total_cost: Amount::new(cost),
            quantities: Vec::new(),
            steel: Vec::new(),
        };
        let snapshot = BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: std::sync::Arc::new(Sheet {
                items: vec![row("01", ItemKind::Title, 0.), row("01.01", ItemKind::Title, 0.), row("01.01.01", ItemKind::Item, 10.), row("01.02", ItemKind::Item, 5.), row("02", ItemKind::Item, 1.)],
                subitems: Vec::new(),
                inputs: Vec::new(),
                input_types: Vec::new(),
                acus: Vec::new(),
                subs: Vec::new(),
            }),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        };
        let (titles, direct) = snapshot.totals();
        assert_eq!(titles.get("01"), Some(&15.));
        assert_eq!(titles.get("01.01"), Some(&10.));
        assert_eq!(titles.get("02"), None);
        assert_eq!(direct, 16.);
    }

    #[test]
    fn codes_are_typed_as_they_are_shown() {
        assert_eq!(normalize_code("1.2.3").as_deref(), Some("01.02.03"));
        assert_eq!(normalize_code(" 01.10 ").as_deref(), Some("01.10"));
        for text in ["", "0", "1.", "1..2", "100", "1.a", "-1", "+1"] {
            assert_eq!(normalize_code(text), None, "{text}");
        }
    }

    #[test]
    fn only_labor_and_equipment_use_crews() {
        assert!(InputType::uses_crew(&RecordId::new("input_type", "labor")));
        assert!(InputType::uses_crew(&RecordId::new("input_type", "equipment")));
        assert!(!InputType::uses_crew(&RecordId::new("input_type", "material")));
        assert!(!InputType::uses_crew(&RecordId::new("unit", "labor")));
    }

    #[test]
    fn hierarchy_follows_code_prefixes() {
        assert_eq!(row("01").depth(), 1);
        assert_eq!(row("01.02.03").depth(), 3);
        assert!(row("01").contains(&row("01.02")));
        assert!(row("01").contains(&row("01.02.03")));
        assert!(!row("01").contains(&row("01")));
        assert!(!row("01").contains(&row("010.01")));
        assert!(!row("01.02").contains(&row("01.03")));
    }
}
