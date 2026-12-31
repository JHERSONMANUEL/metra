//! Importing a sheet (CSV or Excel): planned in Rust against the rows already in the project and
//! the catalog entries of their names, executed in one transaction of inserts (new units, new
//! catalog names, new rows) and point updates for the rows that changed.

use metra_comun::{
    DbError, RecordId, Uuid,
    db::{Conn, Json},
    rule::{Level, Rule},
    texto,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

use crate::{Amount, BudgetItem, BudgetSnapshot, ImportMode, ItemKind, Measurement, reportes::sheet};

/// A row of an imported sheet that is new to the project; its id is chosen here so the rows
/// inside it can point to it in the same transaction.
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
struct NewUnit {
    id: RecordId,
    name: String,
}

struct NewItem {
    id: RecordId,
    name: String,
    unit: Option<RecordId>,
    key: String,
    folded: String,
}

#[derive(Deserialize)]
struct KnownUnit {
    id: RecordId,
    name: String,
}

#[derive(Deserialize)]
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
}

impl CatalogPlan {
    fn new(units: Vec<KnownUnit>, items: Vec<KnownItem>) -> Self {
        Self {
            units: units.into_iter().map(|unit| (unit.name, unit.id)).collect(),
            items: items.into_iter().map(|item| ((item.key, item.unit), item.id)).collect(),
            ..Self::default()
        }
    }

    /// The catalog partida of `name` with `unit`: by trimmed lower-case name and the unit of that
    /// trimmed name (none when blank).
    fn item(&mut self, name: &str, unit: Option<&str>) -> RecordId {
        let unit = unit.map(texto::key).filter(|unit| !unit.is_empty()).map(|unit| match self.units.get(&unit) {
            Some(id) => id.clone(),
            None => {
                let id = RecordId::new("unit", Uuid::new_v4().to_string());
                self.units.insert(unit.clone(), id.clone());
                self.new_units.push(NewUnit { id: id.clone(), name: unit });
                id
            }
        });
        let item_key = texto::key(name);
        let key = (item_key.clone(), unit.clone());
        if let Some(id) = self.items.get(&key) {
            return id.clone();
        }
        let id = RecordId::new("item", Uuid::new_v4().to_string());
        let trimmed = name.trim().to_owned();
        let folded = texto::fold(&trimmed);
        self.new_items.push(NewItem { id: id.clone(), name: trimmed, unit, key: item_key, folded });
        self.items.insert(key, id.clone());
        id
    }
}

/// Plans and writes a sheet import on `conn` for `project` inside a transaction (or savepoint if
/// already inside one).
pub(crate) async fn apply_import(conn: &Conn, project: &RecordId, rows: Vec<sheet::SheetRow>, mode: ImportMode) -> Result<(), DbError> {
    conn.tx(async |conn| {
        let (current, mut catalog) = import_sources(conn, project, &rows, mode).await?;
        let (creates, updates) = if matches!(mode, ImportMode::Metrado | ImportMode::MetradoAdd) {
            // Only the metrado: the partidas keep their name, unit, ACU, subpartidas and schedule.
            plan_metrado(&rows, &current, &mut catalog, project, mode == ImportMode::MetradoAdd)?
        } else {
            plan_sheet(rows, &current, &mut catalog, project, mode)?
        };

        if mode == ImportMode::Replace {
            conn.sql("DELETE FROM project_acu WHERE project = :project").bind("project", project).run().await?;
            // Subpartidas go too: they only exist to be used inside the partidas that leave.
            conn.sql("DELETE FROM project_sub WHERE project = :project").bind("project", project).run().await?;
            // And the schedule set for them.
            conn.sql("DELETE FROM project_task WHERE project = :project").bind("project", project).run().await?;
            conn.sql("DELETE FROM project_item WHERE project = :project").bind("project", project).run().await?;
        }

        for unit in &catalog.new_units {
            conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)")
                .bind("id", &unit.id)
                .bind("name", &unit.name)
                .run()
                .await?;
        }
        for item in &catalog.new_items {
            conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, :unit, :key, :folded)")
                .bind("id", &item.id)
                .bind("name", &item.name)
                .bind("unit", item.unit.as_ref())
                .bind("key", &item.key)
                .bind("folded", &item.folded)
                .run()
                .await?;
        }
        for row in &creates {
            let key = texto::key(&row.item);
            conn.sql(
                "INSERT INTO project_item(id, project, parent, kind, code, item, key, unit, productivity, total_quantity, quantities, catalog) \
                 VALUES (:id, :project, :parent, :kind, :code, :item, :key, :unit, :productivity, :total_quantity, :quantities, :catalog)",
            )
            .bind("id", &row.id)
            .bind("project", &row.project)
            .bind("parent", row.parent.as_ref())
            .bind("kind", &row.kind)
            .bind("code", &row.code)
            .bind("item", &row.item)
            .bind("key", &key)
            .bind("unit", row.unit.as_deref())
            .bind("productivity", row.productivity)
            .bind("total_quantity", row.total_quantity)
            .bind("quantities", Json(&row.quantities))
            .bind("catalog", row.catalog.as_ref())
            .run()
            .await?;
        }
        for row in &updates {
            let key = texto::key(&row.item);
            match (row.relink, &row.quantities) {
                (true, Some(quantities)) => {
                    conn.sql("UPDATE project_item SET item = :item, key = :key, unit = :unit, catalog = :catalog, quantities = :quantities, total_quantity = :total WHERE id = :id")
                        .bind("item", &row.item)
                        .bind("key", &key)
                        .bind("unit", row.unit.as_deref())
                        .bind("catalog", row.catalog.as_ref())
                        .bind("quantities", Json(quantities))
                        .bind("total", row.total.unwrap_or(0.0))
                        .bind("id", &row.id)
                        .run()
                        .await?;
                }
                (true, None) => {
                    conn.sql("UPDATE project_item SET item = :item, key = :key, unit = :unit, catalog = :catalog WHERE id = :id")
                        .bind("item", &row.item)
                        .bind("key", &key)
                        .bind("unit", row.unit.as_deref())
                        .bind("catalog", row.catalog.as_ref())
                        .bind("id", &row.id)
                        .run()
                        .await?;
                }
                (false, Some(quantities)) => {
                    conn.sql("UPDATE project_item SET item = :item, key = :key, unit = :unit, quantities = :quantities, total_quantity = :total WHERE id = :id")
                        .bind("item", &row.item)
                        .bind("key", &key)
                        .bind("unit", row.unit.as_deref())
                        .bind("quantities", Json(quantities))
                        .bind("total", row.total.unwrap_or(0.0))
                        .bind("id", &row.id)
                        .run()
                        .await?;
                }
                (false, None) => {
                    conn.sql("UPDATE project_item SET item = :item, key = :key, unit = :unit WHERE id = :id")
                        .bind("item", &row.item)
                        .bind("key", &key)
                        .bind("unit", row.unit.as_deref())
                        .bind("id", &row.id)
                        .run()
                        .await?;
                }
            }
        }
        Ok(())
    })
    .await
}

async fn import_sources(conn: &Conn, project: &RecordId, rows: &[sheet::SheetRow], mode: ImportMode) -> Result<(Vec<BudgetItem>, CatalogPlan), DbError> {
    let mut keys: Vec<String> = rows.iter().filter(|row| !row.title).map(|row| texto::key(&row.name)).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut units: Vec<String> = rows.iter().map(|row| texto::key(&row.unit)).filter(|unit| !unit.is_empty()).collect();
    units.sort_unstable();
    units.dedup();

    let known_units: Vec<KnownUnit> = if units.is_empty() {
        Vec::new()
    } else {
        conn.sql("SELECT id, name FROM unit WHERE name IN (SELECT value FROM json_each(:units))")
            .bind_json("units", &units)
            .all()
            .await?
    };
    let known_items: Vec<KnownItem> = if keys.is_empty() {
        Vec::new()
    } else {
        conn.sql("SELECT id, key, unit FROM item WHERE key IN (SELECT value FROM json_each(:keys))")
            .bind_json("keys", &keys)
            .all()
            .await?
    };
    let plan = CatalogPlan::new(known_units, known_items);

    // Replacing plans against an empty budget: the old rows go in the same transaction.
    let current = if mode == ImportMode::Replace {
        Vec::new()
    } else {
        let all: Vec<BudgetItem> = conn
            .sql(format!("{} FROM project_item WHERE project = :project AND kind <> 'subitem' ORDER BY code", metra_datos::load::ITEMS))
            .bind("project", project)
            .all()
            .await?;
        BudgetSnapshot::split_items(all).0
    };
    Ok((current, plan))
}

fn plan_sheet(
    rows: Vec<sheet::SheetRow>,
    current: &[BudgetItem],
    catalog: &mut CatalogPlan,
    project: &RecordId,
    mode: ImportMode,
) -> Result<(Vec<ImportCreate>, Vec<ImportUpdate>), Rule> {
    let rows = match mode {
        ImportMode::Append => {
            let last = current.iter().filter_map(|item| item.code.split('.').next()?.parse::<usize>().ok()).max().unwrap_or(0);
            sheet::shift_first_level(rows, last)?
        }
        _ => rows,
    };
    let mut by_code: FxHashMap<&str, &BudgetItem> = FxHashMap::with_capacity_and_hasher(current.len(), Default::default());
    let mut known: FxHashMap<String, (RecordId, bool)> = FxHashMap::with_capacity_and_hasher(current.len(), Default::default());
    for item in current {
        by_code.insert(item.code.as_str(), item);
        known.insert(item.code.clone(), (item.id.clone(), item.is_title()));
    }
    let mut creates = Vec::new();
    let mut updates = Vec::new();
    // Rows come sorted by code, so a title is known before the rows inside it.
    for row in rows {
        let existing = by_code.get(row.code.as_str()).copied();
        // A partida measured as steel keeps its bars: the sheet's quantity does not replace them.
        let quantity = row.quantity.filter(|_| existing.is_none_or(|item| item.steel.is_empty()));
        // The imported row is described by the partida's name in lower case, as Delphin writes
        // it. A repeated import finds the row by the name the partida had before (the file may
        // rename it) and replaces it instead of adding a second metrado.
        let previous = existing.map(|item| sheet::imported_measurement(&item.item));
        let imported = sheet::imported_measurement(&row.name);
        let quantities = quantity.map(|quantity| {
            let mut rows = existing.map(|item| item.quantities.clone()).unwrap_or_default();
            let imported = Measurement { description: imported, times: Amount::one(), count: Amount::new(quantity), length: None, width: None, height: None, formula: None };
            match rows.iter_mut().find(|r| previous.as_deref() == Some(r.description.as_str()) || r.description == LEGACY_MEASUREMENT) {
                Some(stored) => *stored = imported,
                None => rows.push(imported),
            }
            rows
        });
        let total = quantities.as_deref().map(crate::metrados::measurement::rows_total);
        let unit = (!row.unit.is_empty()).then_some(row.unit);
        if existing.is_some() && mode == ImportMode::Skip {
            continue;
        }
        if let Some(item) = existing {
            if item.is_title() != row.title {
                let level = |title: bool| if title { Level::Title } else { Level::Item };
                return Err(Rule::KindChanged { code: sheet::display_code(&row.code), stored: level(item.is_title()), file: level(row.title) });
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
                _ => return Err(Rule::NoContainer { code: sheet::display_code(&row.code), parent: sheet::display_code(parent_code) }),
            },
        };
        let id = RecordId::new("project_item", Uuid::new_v4().to_string());
        known.insert(row.code.clone(), (id.clone(), row.title));
        let catalog = (!row.title).then(|| catalog.item(&row.name, unit.as_deref()));
        creates.push(ImportCreate {
            id,
            project: project.clone(),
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
    place_new_rows(current, &mut creates)?;
    Ok((creates, updates))
}

/// How imported rows were described before they took the partida's name: a re-import over a
/// budget imported back then replaces that row instead of adding a second metrado.
const LEGACY_MEASUREMENT: &str = "Metrado";

/// The metrado-only import. `Metrado` replaces the metrado of the partidas both sides have and
/// refuses a file that does not bring exactly the budget's partidas (titles do not count), so a
/// sheet from another budget cannot wipe one here by mistake. `MetradoAdd` does the same and adds
/// the partidas (and the titles they need) the budget lacks; the budget's own rows stay as they
/// are. Either way only `quantities` and `total_quantity` are written: name, unit, ACU,
/// subpartidas and schedule are untouched.
fn plan_metrado(
    rows: &[sheet::SheetRow],
    current: &[BudgetItem],
    catalog: &mut CatalogPlan,
    project: &RecordId,
    add: bool,
) -> Result<(Vec<ImportCreate>, Vec<ImportUpdate>), Rule> {
    let by_code: FxHashMap<&str, &BudgetItem> = current.iter().map(|item| (item.code.as_str(), item)).collect();
    let mut known: FxHashMap<String, (RecordId, bool)> = current.iter().map(|item| (item.code.clone(), (item.id.clone(), item.is_title()))).collect();
    if !add {
        let file: FxHashSet<&str> = rows.iter().filter(|row| !row.title).map(|row| row.code.as_str()).collect();
        let missing: Vec<String> = current
            .iter()
            .filter(|item| !item.is_title() && !item.code.is_empty() && !file.contains(item.code.as_str()))
            .map(|item| sheet::display_code(&item.code))
            .collect();
        let extra: Vec<String> = rows
            .iter()
            .filter(|row| !row.title && !by_code.get(row.code.as_str()).is_some_and(|item| !item.is_title()))
            .map(|row| sheet::display_code(&row.code))
            .collect();
        if !missing.is_empty() || !extra.is_empty() {
            return Err(Rule::ImportCodesMismatch { missing: sheet::some_codes(&missing), extra: sheet::some_codes(&extra) });
        }
    }
    let mut creates = Vec::new();
    let mut updates = Vec::new();
    for row in rows {
        let Some(item) = by_code.get(row.code.as_str()).copied() else {
            // A row the budget does not have: only «and add new» creates it.
            if !add {
                continue;
            }
            let parent = match row.code.rsplit_once('.') {
                None => None,
                Some((parent_code, _)) => match known.get(parent_code) {
                    Some((id, true)) => Some(id.clone()),
                    _ => return Err(Rule::NoContainer { code: sheet::display_code(&row.code), parent: sheet::display_code(parent_code) }),
                },
            };
            let id = RecordId::new("project_item", Uuid::new_v4().to_string());
            known.insert(row.code.clone(), (id.clone(), row.title));
            let unit = (!row.unit.is_empty()).then(|| row.unit.clone());
            let catalog = (!row.title).then(|| catalog.item(&row.name, unit.as_deref()));
            // An empty metrado is a zero: the file says the partida has no quantity.
            let quantity = row.quantity.unwrap_or(0.);
            creates.push(ImportCreate {
                id,
                project: project.clone(),
                parent,
                kind: if row.title { ItemKind::Title } else { ItemKind::Item }.as_str().into(),
                code: row.code.clone(),
                item: row.name.clone(),
                unit,
                productivity: 1.,
                total_quantity: if row.title { 0. } else { quantity },
                quantities: if row.title { Vec::new() } else { vec![metrado_row(&row.name, quantity)] },
                catalog,
            });
            continue;
        };
        if item.is_title() != row.title {
            let level = |title: bool| if title { Level::Title } else { Level::Item };
            return Err(Rule::KindChanged { code: sheet::display_code(&row.code), stored: level(item.is_title()), file: level(row.title) });
        }
        // Titles stay as they are; a partida measured with bars keeps them (the sheet has no bars).
        if item.is_title() || !item.steel.is_empty() {
            continue;
        }
        let quantity = row.quantity.unwrap_or(0.);
        let quantities = vec![metrado_row(&item.item, quantity)];
        if quantities == item.quantities {
            continue;
        }
        updates.push(ImportUpdate {
            id: item.id.clone(),
            item: item.item.clone(),
            unit: (!item.unit.is_empty()).then(|| item.unit.clone()),
            quantities: Some(quantities),
            total: Some(quantity),
            relink: false,
            catalog: None,
        });
    }
    place_new_rows(current, &mut creates)?;
    Ok((creates, updates))
}

/// The single measurement row a metrado import writes for a partida: described by its name in
/// lower case, as Delphin writes it.
fn metrado_row(name: &str, quantity: f64) -> Measurement {
    Measurement {
        description: sheet::imported_measurement(name),
        times: Amount::one(),
        count: Amount::new(quantity),
        length: None,
        width: None,
        height: None,
        formula: None,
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
