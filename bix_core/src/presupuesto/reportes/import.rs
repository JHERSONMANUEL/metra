//! Importing a sheet (CSV or Excel): planned in Rust against the rows already in the project and
//! the catalog entries of their names, read together in one request, so the database gets one
//! transaction of bulk inserts (new units, new catalog names, new rows) and point updates for
//! the rows that changed. The catalog is joined here, not in SurrealQL: a lookup in a large object
//! inside `.map`/`.filter` cost ~0.75 ms per row (14 s of a 9 910-row import).

use crate::comun::rule::{Level, Rule};

use crate::comun::RecordId;
use rustc_hash::FxHashMap;
use surrealdb::types::{SurrealValue, Uuid};

use crate::comun::{DbError, error::checked};
use crate::presupuesto::Amount;
use crate::presupuesto::{BudgetItem, BudgetRepository, BudgetSnapshot, ImportMode, ItemKind, Measurement, Pending, reload::ALL_ITEMS, reportes::sheet};

/// A row of an imported sheet that is new to the project; its id is chosen here so the rows
/// inside it can point to it in the same bulk insert.
#[derive(SurrealValue)]
struct ImportCreate {
    id: RecordId,
    project: RecordId,
    parent: Option<RecordId>,
    kind: String,
    code: String,
    item: String,
    unit: Option<String>,
    productivity: f64,
    total_quantity: f64,
    quantities: Vec<Measurement>,
    /// The catalog partida of its name and unit (items only).
    catalog: Option<RecordId>,
}

/// A row of an imported sheet the project already has: name, unit and, when the sheet
/// brings one, its quantity.
#[derive(SurrealValue)]
struct ImportUpdate {
    id: RecordId,
    item: String,
    unit: Option<String>,
    quantities: Option<Vec<Measurement>>,
    total: Option<f64>,
    /// A partida with another name or unit: it points to `catalog` from now on.
    relink: bool,
    catalog: Option<RecordId>,
}

/// A catalog unit or partida created by this import, with the id chosen here.
#[derive(SurrealValue)]
struct NewUnit {
    id: RecordId,
    name: String,
}

#[derive(SurrealValue)]
struct NewItem {
    id: RecordId,
    name: String,
    unit: Option<RecordId>,
}

#[derive(SurrealValue)]
struct KnownUnit {
    id: RecordId,
    name: String,
}

#[derive(SurrealValue)]
struct KnownItem {
    id: RecordId,
    key: String,
    unit: Option<RecordId>,
}

/// The catalog as the import needs it: the entries its names already have, and those it adds.
#[derive(Default)]
struct CatalogPlan {
    units: FxHashMap<String, RecordId>,
    items: FxHashMap<(String, Option<RecordId>), RecordId>,
    new_units: Vec<NewUnit>,
    new_items: Vec<NewItem>,
    /// Entries read before the transaction: it stops if another session released one meanwhile.
    known: Vec<RecordId>,
}

impl CatalogPlan {
    fn new(units: Vec<KnownUnit>, items: Vec<KnownItem>) -> Self {
        let known = units.iter().map(|unit| unit.id.clone()).chain(items.iter().map(|item| item.id.clone())).collect();
        Self { units: units.into_iter().map(|unit| (unit.name, unit.id)).collect(), items: items.into_iter().map(|item| ((item.key, item.unit), item.id)).collect(), known, ..Self::default() }
    }

    /// The catalog partida of `name` with `unit`, as `fn::catalog_item` finds or creates it:
    /// by trimmed lower-case name and the unit of that trimmed name (none when blank).
    fn item(&mut self, name: &str, unit: Option<&str>) -> RecordId {
        let unit = unit.map(unit_name).filter(|unit| !unit.is_empty()).map(|unit| match self.units.get(&unit) {
            Some(id) => id.clone(),
            None => {
                let id = RecordId::new("unit", Uuid::new_v4().to_string());
                self.units.insert(unit.clone(), id.clone());
                self.new_units.push(NewUnit { id: id.clone(), name: unit });
                id
            }
        });
        let key = (catalog_key(name), unit.clone());
        if let Some(id) = self.items.get(&key) {
            return id.clone();
        }
        let id = RecordId::new("item", Uuid::new_v4().to_string());
        self.new_items.push(NewItem { id: id.clone(), name: name.trim().to_owned(), unit });
        self.items.insert(key, id.clone());
        id
    }
}

/// `unit.name` as the database keeps it: trimmed and lower case (`schema/tables.surql`), so
/// "HM" finds the "hm" there is.
fn unit_name(unit: &str) -> String {
    unit.trim().to_lowercase()
}

/// `item.key`: `string::lowercase(string::trim(name))`, which are Rust's own `trim` and
/// `to_lowercase`.
fn catalog_key(name: &str) -> String {
    name.trim().to_lowercase()
}

impl BudgetRepository {
    /// The project's rows (none when they are being replaced) and the catalog entries of the
    /// sheet's names and units, by index, in one request.
    async fn import_sources(&self, rows: &[sheet::SheetRow], mode: ImportMode) -> Result<(Vec<BudgetItem>, CatalogPlan), DbError> {
        let mut keys: Vec<String> = rows.iter().filter(|row| !row.title).map(|row| catalog_key(&row.name)).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut units: Vec<String> = rows.iter().map(|row| unit_name(&row.unit)).filter(|unit| !unit.is_empty()).collect();
        units.sort_unstable();
        units.dedup();
        let replace = mode == ImportMode::Replace;
        let mut query = self
            .connection
            .query("SELECT id, name FROM unit WHERE name IN $units;")
            .query("SELECT id, key, unit FROM item WHERE key IN $keys;")
            .bind(("units", units))
            .bind(("keys", keys))
            .bind(("project", self.project.clone()));
        if !replace {
            query = query.query(ALL_ITEMS.as_str());
        }
        let mut response = checked(query.await?)?;
        let plan = CatalogPlan::new(response.take(0)?, response.take(1)?);
        // Replacing plans against an empty budget: the old rows go in the same transaction.
        let current = match replace {
            true => Vec::new(),
            false => BudgetSnapshot::split_items(response.take(2)?).0,
        };
        Ok((current, plan))
    }

    /// Imported rows, planned here against the rows already in the project so the database gets
    /// bulk inserts for the new rows and point updates for the rest, in one transaction.
    pub(in crate::presupuesto) async fn prepare_import(&self, rows: Vec<sheet::SheetRow>, mode: ImportMode) -> Result<Pending<'_>, DbError> {
        let (current, mut catalog) = self.import_sources(&rows, mode).await?;
        let rows = match mode {
            ImportMode::Append => {
                let last = current.iter().filter_map(|item| item.code.split('.').next()?.parse::<usize>().ok()).max().unwrap_or(0);
                sheet::shift_first_level(rows, last)?
            }
            _ => rows,
        };
        let by_code: FxHashMap<&str, &BudgetItem> = current.iter().map(|item| (item.code.as_str(), item)).collect();
        let mut known: FxHashMap<String, (RecordId, bool)> = current.iter().map(|item| (item.code.clone(), (item.id.clone(), item.is_title()))).collect();
        let mut creates = Vec::new();
        let mut updates = Vec::new();
        // Rows come sorted by code, so a title is known before the rows inside it.
        for row in rows {
            let existing = by_code.get(row.code.as_str()).copied();
            // A partida measured as steel keeps its bars: the sheet's quantity does not replace them.
            let quantity = row.quantity.filter(|_| existing.is_none_or(|item| item.steel.is_empty()));
            let quantities = quantity.map(|quantity| {
                let mut rows = existing.map(|item| item.quantities.clone()).unwrap_or_default();
                let imported =
                    Measurement { description: sheet::IMPORTED_MEASUREMENT.into(), times: Amount::one(), count: Amount::new(quantity), length: None, width: None, height: None, formula: None };
                match rows.iter_mut().find(|r| r.description == sheet::IMPORTED_MEASUREMENT) {
                    Some(stored) => *stored = imported,
                    None => rows.push(imported),
                }
                rows
            });
            let total = quantities.as_deref().map(crate::presupuesto::metrados::measurement::rows_total);
            let unit = (!row.unit.is_empty()).then_some(row.unit);
            if existing.is_some() && mode == ImportMode::Skip {
                continue;
            }
            if let Some(item) = existing {
                if item.is_title() != row.title {
                    let level = |title: bool| if title { Level::Title } else { Level::Item };
                    return Err(Rule::KindChanged { code: sheet::display_code(&row.code), stored: level(item.is_title()), file: level(row.title) }.into());
                }
                // A row that brings nothing new is no write: importing the same sheet again
                // does not pay for every row.
                let renamed = item.item != row.name || item.unit != unit.as_deref().unwrap_or_default();
                if renamed || quantities.as_ref().is_some_and(|rows| *rows != item.quantities) {
                    let relink = renamed && !item.is_title();
                    let catalog = relink.then(|| catalog.item(&row.name, unit.as_deref()));
                    updates.push(ImportUpdate { id: item.id.clone(), item: row.name, unit, quantities, total, relink, catalog });
                }
                continue;
            }
            let parent = match row.code.rsplit_once('.') {
                None => None,
                Some((parent_code, _)) => match known.get(parent_code) {
                    Some((id, true)) => Some(id.clone()),
                    // Its container is a partida kept as it was (or was left out itself):
                    // what hangs from it is left out too.
                    _ if mode == ImportMode::Skip => continue,
                    _ => return Err(Rule::NoContainer { code: sheet::display_code(&row.code), parent: sheet::display_code(parent_code) }.into()),
                },
            };
            let id = RecordId::new("project_item", Uuid::new_v4().to_string());
            known.insert(row.code.clone(), (id.clone(), row.title));
            let catalog = (!row.title).then(|| catalog.item(&row.name, unit.as_deref()));
            creates.push(ImportCreate {
                id,
                project: self.project.clone(),
                parent,
                kind: if row.title { ItemKind::Title } else { ItemKind::Item }.as_str().into(),
                code: row.code,
                item: row.name,
                unit,
                productivity: 1.,
                total_quantity: total.unwrap_or(0.),
                quantities: quantities.unwrap_or_default(),
                catalog,
            });
        }
        place_new_rows(&current, &mut creates)?;
        Ok(self
            .transaction(include_str!("../queries/import.surql"))
            .bind(("replace", mode == ImportMode::Replace))
            .bind(("known", catalog.known))
            .bind(("new_units", catalog.new_units))
            .bind(("new_items", catalog.new_items))
            .bind(("creates", creates))
            .bind(("updates", updates)))
    }
}

/// Codes run 01, 02, … in every level: each new row goes after the last row of its level, in the
/// file's order, so a sheet's holes (or a title past the last one) close and the rows the project
/// keeps stay where they are. `creates` come sorted by code, a title before what it holds.
fn place_new_rows(current: &[BudgetItem], creates: &mut [ImportCreate]) -> Result<(), Rule> {
    /// `01.02.05` → (`01.02`, 5); the top level is "".
    fn split(code: &str) -> (&str, u32) {
        let (parent, number) = code.rsplit_once('.').unwrap_or(("", code));
        (parent, number.parse().unwrap_or(0))
    }
    // The last number taken under each code.
    let mut last: FxHashMap<String, u32> = FxHashMap::default();
    for item in current.iter().filter(|item| !item.code.is_empty()) {
        let (parent, number) = split(&item.code);
        match last.get_mut(parent) {
            Some(taken) => *taken = (*taken).max(number),
            None => {
                last.insert(parent.to_owned(), number);
            }
        }
    }
    // The code each new title took, for the rows inside it.
    let mut moved: FxHashMap<String, String> = FxHashMap::default();
    for row in creates {
        let (parent, _) = split(&row.code);
        let parent = moved.get(parent).map_or(parent, String::as_str);
        let number = match last.get_mut(parent) {
            Some(taken) => {
                *taken += 1;
                *taken
            }
            None => {
                last.insert(parent.to_owned(), 1);
                1
            }
        };
        if number > 99 {
            return Err(Rule::LevelFull);
        }
        let code = if parent.is_empty() { format!("{number:02}") } else { format!("{parent}.{number:02}") };
        if row.kind == ItemKind::Title.as_str() {
            moved.insert(std::mem::replace(&mut row.code, code.clone()), code);
        } else {
            row.code = code;
        }
    }
    Ok(())
}
