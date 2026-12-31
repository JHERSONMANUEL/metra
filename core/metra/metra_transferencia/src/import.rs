//! Import: a `ProjectFile` written as a new project, all or nothing.

use metra_comun::{
    DbError, RecordId, Uuid,
    db::{Conn, Json},
    rule::Rule,
    texto,
};
use metra_conexion::proyecto::{Project, create_project, delete_project};
use metra_cronograma::{Calendar, Date, Limits, Link, LinkKind, ScheduleStore, TaskSettings};
use metra_presupuesto::{Amount, BudgetChange, BudgetRepository, BudgetStore, FooterMethod, ImportMode, Measurement, SteelRow, kilos, reportes::sheet::SheetRow, rows_total};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use serde::Deserialize;

use metra_backup::metra_files::{InputInfo, MeasureInfo, ProjectFile, ProjectInfo, ScheduleInfo, SteelInfo, SubitemInfo};

/// A file read from its bytes, refused as the `Rule` the user is shown.
pub fn decode(bytes: &[u8]) -> Result<ProjectFile, DbError> {
    ProjectFile::decode(bytes).map_err(super::said)
}

/// Writes `file` as a new project of `db`, under its name or the first free one after it, and
/// returns that name. A failure removes the project again.
pub async fn import_project(db: &Conn, file: ProjectFile) -> Result<String, DbError> {
    let name = free_name(db, &file.project.name).await?;
    let project = project_of(&file.project, &name)?;
    create_project(db, project).await?;
    let written = async {
        let repository = BudgetRepository::open(db.clone(), &name).await?;
        write(&repository, file).await
    }
    .await;
    match written {
        Ok(()) => Ok(name),
        Err(error) => {
            // The project came from this call, so removing it touches nothing else.
            let _ = delete_project(db, &name).await;
            Err(error)
        }
    }
}

async fn free_name(db: &Conn, base: &str) -> Result<String, DbError> {
    let base = base.trim();
    let upper = format!("{base}\u{10FFFF}");
    let existing: Vec<String> = db
        .sql("SELECT reference_name FROM projects WHERE reference_name >= :base AND reference_name < :upper")
        .bind("base", base)
        .bind("upper", upper)
        .all()
        .await?;
    let taken: HashSet<&str> = existing.iter().map(String::as_str).collect();
    if !taken.contains(base) {
        return Ok(base.to_owned());
    }
    let mut number = 2usize;
    loop {
        let candidate = format!("{base} ({number})");
        if !taken.contains(candidate.as_str()) {
            return Ok(candidate);
        }
        number += 1;
    }
}

fn project_of(info: &ProjectInfo, name: &str) -> Result<Project, DbError> {
    let mut project = Project::new(name)?;
    project.project_name = info.project_name.clone();
    project.client = info.client.clone();
    project.district = info.district.clone();
    project.province = info.province.clone();
    project.department = info.department.clone();
    project.address = info.address.clone();
    project.elaboration_date = info.elaboration_date.clone();
    project.start_date = info.start_date.clone();
    project.end_date = info.end_date.clone();
    project.status = info.status.clone();
    project.term_days = info.term_days;
    project.validate()?;
    Ok(project)
}

#[derive(Deserialize)]
struct KnownUnit {
    id: RecordId,
    name: String,
}

#[derive(Deserialize)]
struct KnownCatalogInput {
    id: RecordId,
    key: String,
    unit: RecordId,
    input_type: RecordId,
}

#[derive(Deserialize)]
struct KnownCatalogItem {
    id: RecordId,
    key: String,
    unit: Option<RecordId>,
}

struct NewUnit {
    id: RecordId,
    name: String,
}

struct NewCatalogInput {
    id: RecordId,
    name: String,
    unit: RecordId,
    input_type: RecordId,
    key: String,
    folded: String,
    iu: Option<String>,
}

struct UpdateCatalogIu {
    id: RecordId,
    iu: String,
}

struct NewProjectInput {
    id: RecordId,
    project: RecordId,
    input: RecordId,
    price: f64,
}

struct NewCatalogItem {
    id: RecordId,
    name: String,
    unit: Option<RecordId>,
    key: String,
    folded: String,
}

struct NewSubitem {
    id: RecordId,
    project: RecordId,
    kind: String,
    item: String,
    key: String,
    unit: Option<String>,
    productivity: f64,
    hours_per_day: Option<f64>,
    specs: Option<String>,
    catalog: RecordId,
}

struct BulkDetail {
    id: RecordId,
    productivity: f64,
    hours_per_day: Option<f64>,
    specs: Option<String>,
    quantities: Vec<Measurement>,
    steel: Vec<SteelRow>,
    total_quantity: f64,
}

struct BulkAcu {
    id: RecordId,
    project: RecordId,
    src: RecordId,
    dst: RecordId,
    quantity: f64,
    crew_size: f64,
    waste: Option<f64>,
}

struct BulkSub {
    id: RecordId,
    project: RecordId,
    src: RecordId,
    dst: RecordId,
    quantity: f64,
    waste: Option<f64>,
}

struct BulkOverhead {
    id: RecordId,
    project: RecordId,
    section: String,
    position: i64,
    kind: String,
    name: String,
    unit: Option<String>,
    quantity: f64,
    months: Option<f64>,
    share: f64,
    price: f64,
}

struct BulkFooter {
    id: RecordId,
    project: RecordId,
    position: i64,
    alias: String,
    name: String,
    method: String,
    value: f64,
    formula: String,
    highlight: bool,
    iu: Option<String>,
}

struct BulkCatalogResolved {
    new_units: Vec<NewUnit>,
    new_cat_inputs: Vec<NewCatalogInput>,
    iu_updates: Vec<UpdateCatalogIu>,
    new_proj_inputs: Vec<NewProjectInput>,
    input_ids: HashMap<String, RecordId>,
    new_cat_items: Vec<NewCatalogItem>,
    new_subitems: Vec<NewSubitem>,
    subitem_ids: HashMap<String, RecordId>,
}

/// Resolves all project inputs and subpartidas against the shared catalog in a single DB read,
/// preparing bulk inserts instead of N+1 individual `CreateInput` / `SaveItem` transactions.
async fn resolve_inputs_and_subitems(
    repository: &BudgetRepository,
    project_id: &RecordId,
    inputs: Vec<InputInfo>,
    subitems: Vec<SubitemInfo>,
) -> Result<BulkCatalogResolved, DbError> {
    if inputs.is_empty() && subitems.is_empty() {
        return Ok(BulkCatalogResolved {
            new_units: Vec::new(),
            new_cat_inputs: Vec::new(),
            iu_updates: Vec::new(),
            new_proj_inputs: Vec::new(),
            input_ids: HashMap::default(),
            new_cat_items: Vec::new(),
            new_subitems: Vec::new(),
            subitem_ids: HashMap::default(),
        });
    }

    let mut unit_names: Vec<String> = inputs
        .iter()
        .map(|i| {
            let u = texto::key(&i.unit);
            if u.is_empty() { "und".to_owned() } else { u }
        })
        .chain(subitems.iter().map(|s| texto::key(&s.unit)).filter(|u| !u.is_empty()))
        .collect();
    unit_names.sort_unstable();
    unit_names.dedup();

    let mut input_keys: Vec<String> = inputs.iter().map(|i| texto::key(&i.name)).filter(|k| !k.is_empty()).collect();
    input_keys.sort_unstable();
    input_keys.dedup();

    let mut sub_keys: Vec<String> = subitems.iter().map(|s| texto::key(&s.name)).filter(|k| !k.is_empty()).collect();
    sub_keys.sort_unstable();
    sub_keys.dedup();

    let (known_units, known_inputs, known_items) = {
        let conn = repository.scoped().await?;
        let known_units: Vec<KnownUnit> = if unit_names.is_empty() {
            Vec::new()
        } else {
            conn.sql("SELECT id, name FROM unit WHERE name IN (SELECT value FROM json_each(:units))")
                .bind_json("units", &unit_names)
                .all()
                .await?
        };
        let known_inputs: Vec<KnownCatalogInput> = if input_keys.is_empty() {
            Vec::new()
        } else {
            conn.sql("SELECT id, key, unit, input_type FROM input WHERE key IN (SELECT value FROM json_each(:input_keys))")
                .bind_json("input_keys", &input_keys)
                .all()
                .await?
        };
        let known_items: Vec<KnownCatalogItem> = if sub_keys.is_empty() {
            Vec::new()
        } else {
            conn.sql("SELECT id, key, unit FROM item WHERE key IN (SELECT value FROM json_each(:sub_keys))")
                .bind_json("sub_keys", &sub_keys)
                .all()
                .await?
        };
        (known_units, known_inputs, known_items)
    };

    let mut units: HashMap<String, RecordId> = known_units.into_iter().map(|u| (u.name, u.id)).collect();
    let mut cat_inputs: HashMap<(String, RecordId, RecordId), RecordId> =
        known_inputs.into_iter().map(|i| ((i.key, i.unit, i.input_type), i.id)).collect();
    let mut cat_items: HashMap<(String, Option<RecordId>), RecordId> =
        known_items.into_iter().map(|i| ((i.key, i.unit), i.id)).collect();

    let mut new_units = Vec::new();
    let mut ensure_unit = |raw: &str| -> Option<RecordId> {
        let u = texto::key(raw);
        if u.is_empty() {
            return None;
        }
        if let Some(id) = units.get(&u) {
            return Some(id.clone());
        }
        let id = RecordId::new("unit", Uuid::new_v4().to_string());
        units.insert(u.clone(), id.clone());
        new_units.push(NewUnit { id: id.clone(), name: u });
        Some(id)
    };

    let mut new_cat_inputs = Vec::new();
    let mut iu_updates = Vec::new();
    let mut new_proj_inputs = Vec::with_capacity(inputs.len());
    let mut input_ids: HashMap<String, RecordId> = HashMap::with_capacity_and_hasher(inputs.len(), Default::default());

    for inp in inputs {
        let trimmed_name = inp.name.trim();
        let key = texto::key(trimmed_name);
        if key.is_empty() || input_ids.contains_key(&key) {
            continue;
        }
        let unit_str = if inp.unit.trim().is_empty() { "und" } else { inp.unit.trim() };
        let unit_id = ensure_unit(unit_str).expect("non-empty unit");
        let type_id = RecordId::new("input_type", inp.kind.as_str());
        let iu = inp.index.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);

        let triple = (key.clone(), unit_id.clone(), type_id.clone());
        let cat_id = match cat_inputs.get(&triple) {
            Some(existing) => {
                if let Some(code) = iu {
                    iu_updates.push(UpdateCatalogIu { id: existing.clone(), iu: code });
                }
                existing.clone()
            }
            None => {
                let id = RecordId::new("input", Uuid::new_v4().to_string());
                cat_inputs.insert(triple, id.clone());
                new_cat_inputs.push(NewCatalogInput {
                    id: id.clone(),
                    name: trimmed_name.to_owned(),
                    unit: unit_id,
                    input_type: type_id,
                    key: key.clone(),
                    folded: texto::fold(trimmed_name),
                    iu,
                });
                id
            }
        };

        let proj_inp_id = RecordId::new("project_input", Uuid::new_v4().to_string());
        input_ids.insert(key, proj_inp_id.clone());
        new_proj_inputs.push(NewProjectInput {
            id: proj_inp_id,
            project: project_id.clone(),
            input: cat_id,
            price: inp.price.max(0.),
        });
    }

    let mut new_cat_items = Vec::new();
    let mut new_subitems = Vec::with_capacity(subitems.len());
    let mut subitem_ids: HashMap<String, RecordId> = HashMap::with_capacity_and_hasher(subitems.len(), Default::default());
    let mut seen_sub_keys: HashSet<String> = HashSet::with_capacity_and_hasher(subitems.len(), Default::default());

    for sub in subitems {
        let trimmed_name = sub.name.trim();
        let key = texto::key(trimmed_name);
        if key.is_empty() || !seen_sub_keys.insert(key.clone()) {
            continue;
        }
        let unit_opt = (!sub.unit.trim().is_empty()).then(|| sub.unit.trim().to_owned());
        let unit_id = unit_opt.as_deref().and_then(&mut ensure_unit);
        let pair = (key.clone(), unit_id.clone());
        let cat_id = match cat_items.get(&pair) {
            Some(existing) => existing.clone(),
            None => {
                let id = RecordId::new("item", Uuid::new_v4().to_string());
                cat_items.insert(pair, id.clone());
                new_cat_items.push(NewCatalogItem {
                    id: id.clone(),
                    name: trimmed_name.to_owned(),
                    unit: unit_id,
                    key: key.clone(),
                    folded: texto::fold(trimmed_name),
                });
                id
            }
        };
        let sub_id = RecordId::new("project_item", Uuid::new_v4().to_string());
        subitem_ids.insert(key.clone(), sub_id.clone());
        new_subitems.push(NewSubitem {
            id: sub_id,
            project: project_id.clone(),
            kind: "subitem".into(),
            item: trimmed_name.to_owned(),
            key,
            unit: unit_opt,
            productivity: if sub.productivity > 0. { sub.productivity } else { 1. },
            hours_per_day: (sub.hours > 0. && sub.hours != 8.).then_some(sub.hours),
            specs: (!sub.specs.is_empty()).then_some(sub.specs),
            catalog: cat_id,
        });
    }

    Ok(BulkCatalogResolved {
        new_units,
        new_cat_inputs,
        iu_updates,
        new_proj_inputs,
        input_ids,
        new_cat_items,
        new_subitems,
        subitem_ids,
    })
}

/// The rows of `file`, written in one transaction for all inputs, subpartidas, details, ACUs,
/// overheads and footer instead of N+1 per-row transactions.
async fn write(repository: &BudgetRepository, mut file: ProjectFile) -> Result<(), DbError> {
    let missing = |what: String| DbError::from(Rule::ProjectFileInconsistent(what));
    let project_id = repository.project_id().clone();

    // Partidas and titles: one bulk transaction, codes make the hierarchy.
    file.items.sort_unstable_by(|a, b| a.code.cmp(&b.code));
    let rows = file.items.iter().map(|item| SheetRow { code: item.code.clone(), name: item.name.clone(), unit: item.unit.clone(), quantity: None, title: item.title }).collect();
    let snapshot = repository.apply(BudgetChange::Import { rows, mode: ImportMode::Update }).await?;
    let codes: HashMap<String, RecordId> =
        snapshot.items.iter().filter(|item| !item.code.is_empty()).map(|item| (item.code.clone(), item.id.clone())).collect();

    // Resolve all inputs and subpartidas in one catalog read, without per-row transactions.
    let BulkCatalogResolved {
        new_units,
        new_cat_inputs,
        iu_updates,
        new_proj_inputs,
        input_ids,
        new_cat_items,
        new_subitems,
        subitem_ids,
    } = resolve_inputs_and_subitems(repository, &project_id, std::mem::take(&mut file.inputs), std::mem::take(&mut file.subitems)).await?;

    // Yields, specs and measurements — collected for the single bulk transaction.
    let current_items: HashMap<&RecordId, (f64, f64)> = snapshot.items.iter().map(|item| (&item.id, (item.productivity.get(), item.hours_per_day.get()))).collect();
    let mut details = Vec::new();
    let mut push_detail = |id: &RecordId, item_name: String, is_title: bool, productivity: f64, hours: f64, specs: String, quantity: f64, quantities: Vec<MeasureInfo>, steel: Vec<SteelInfo>, current: (f64, f64)| {
        let hours = if hours > 0. && hours <= 24. { hours } else { 8. };
        let direct_qty = if !is_title && quantity.is_finite() && quantity > 0. { quantity } else { 0. };
        let has_yield = productivity != current.0 || hours != current.1;
        let has_specs = !specs.is_empty();
        let has_q = !quantities.is_empty();
        let has_s = !steel.is_empty();
        let has_direct = direct_qty > 0. && !has_q && !has_s;
        if !has_yield && !has_specs && !has_q && !has_s && !has_direct {
            return;
        }
        let mut q_rows: Vec<Measurement> = quantities
            .into_iter()
            .map(|m| Measurement {
                description: m.description,
                times: Amount::new(m.times),
                count: Amount::new(m.count),
                length: m.length.map(Amount::new),
                width: m.width.map(Amount::new),
                height: m.height.map(Amount::new),
                formula: m.formula,
            })
            .collect();
        let s_rows: Vec<SteelRow> = steel
            .into_iter()
            .map(|row| SteelRow {
                description: row.description,
                similar: Amount::new(row.similar),
                count: Amount::new(row.count),
                bar: row.bar,
                weight: Amount::new(row.weight),
                length: Amount::new(row.length),
                hooks: row.hooks,
                hook_count: Amount::new(row.hook_count),
                hook_length: Amount::new(row.hook_length),
                splices: row.splices,
                splice_count: Amount::new(row.splice_count),
                splice_length: Amount::new(row.splice_length),
            })
            .collect();
        // Every metrado must live in the Metrados (or Acero) sheet: never leave a scalar
        // `total_quantity` with an empty table (e.g. when importing from Delphin or legacy files).
        if q_rows.is_empty() && s_rows.is_empty() && direct_qty > 0. {
            q_rows.push(Measurement {
                description: if item_name.trim().is_empty() { "Metrado".into() } else { item_name },
                times: Amount::new(1.0),
                count: Amount::new(direct_qty),
                length: None,
                width: None,
                height: None,
                formula: None,
            });
        }
        let total_quantity = if !s_rows.is_empty() {
            kilos(&s_rows)
        } else if !q_rows.is_empty() {
            rows_total(&q_rows)
        } else {
            0.0
        };
        details.push(BulkDetail {
            id: id.clone(),
            productivity: if productivity > 0. { productivity } else { 1. },
            hours_per_day: (hours != 8.).then_some(hours),
            specs: (!specs.is_empty()).then_some(specs),
            quantities: q_rows,
            steel: s_rows,
            total_quantity,
        });
    };
    for item in file.items.drain(..) {
        let id = codes.get(item.code.as_str()).ok_or_else(|| missing(format!("partida {}", item.code)))?;
        let current = current_items.get(id).copied().unwrap_or((1., 8.));
        push_detail(id, item.name, item.title, item.productivity, item.hours, item.specs, item.quantity, item.quantities, item.steel, current);
    }
    drop(current_items);
    drop(snapshot);

    // Analyses (project_acu), subpartidas (project_sub), overheads & footer in ONE bulk transaction!
    let owner = |item: &str, subitem: bool| -> Result<RecordId, DbError> {
        if subitem {
            let key = texto::key(item);
            subitem_ids.get(&key).cloned().ok_or_else(|| missing(format!("subpartida {item}")))
        } else {
            codes.get(item).cloned().ok_or_else(|| missing(format!("partida {item}")))
        }
    };
    let mut acus = Vec::with_capacity(file.acus.len());
    let mut seen_acu: HashSet<(RecordId, RecordId)> = HashSet::with_capacity_and_hasher(file.acus.len(), Default::default());
    let mut key_buf = String::with_capacity(64);
    for row in file.acus.drain(..) {
        key_buf.clear();
        key_buf.extend(row.input.trim().chars().flat_map(char::to_lowercase));
        let input = input_ids.get(key_buf.as_str()).cloned().ok_or_else(|| missing(format!("insumo {}", row.input)))?;
        let item = owner(&row.item, row.subitem)?;
        if seen_acu.insert((item.clone(), input.clone())) {
            acus.push(BulkAcu {
                id: RecordId::new("project_acu", Uuid::new_v4().to_string()),
                project: project_id.clone(),
                src: item,
                dst: input,
                quantity: row.quantity.max(0.),
                crew_size: row.crew.max(0.),
                waste: (row.waste > 0.).then_some(row.waste),
            });
        }
    }
    drop(seen_acu);
    drop(input_ids);

    let mut subs = Vec::with_capacity(file.subs.len());
    let mut seen_sub: HashSet<(RecordId, RecordId)> = HashSet::with_capacity_and_hasher(file.subs.len(), Default::default());
    for row in file.subs.drain(..) {
        let sub = owner(&row.sub, row.sub_is_subitem)?;
        let item = owner(&row.item, row.subitem)?;
        if seen_sub.insert((item.clone(), sub.clone())) {
            subs.push(BulkSub {
                id: RecordId::new("project_sub", Uuid::new_v4().to_string()),
                project: project_id.clone(),
                src: item,
                dst: sub,
                quantity: row.quantity.max(0.),
                waste: (row.waste > 0.).then_some(row.waste),
            });
        }
    }
    drop(seen_sub);
    drop(subitem_ids);

    let mut overheads = Vec::with_capacity(file.overheads.len());
    let (mut fixed_pos, mut var_pos) = (0i64, 0i64);
    for line in file.overheads.drain(..) {
        let pos = match line.section.as_str() {
            "fixed" => {
                let p = fixed_pos;
                fixed_pos += 1;
                p
            }
            "variable" => {
                let p = var_pos;
                var_pos += 1;
                p
            }
            other => return Err(missing(format!("sección {other}"))),
        };
        if !matches!(line.kind.as_str(), "title" | "subtitle" | "row") {
            return Err(missing(format!("gasto {}", line.kind)));
        }
        overheads.push(BulkOverhead {
            id: RecordId::new("project_overhead", Uuid::new_v4().to_string()),
            project: project_id.clone(),
            section: line.section,
            position: pos,
            kind: line.kind,
            name: line.name,
            unit: (!line.unit.trim().is_empty()).then_some(line.unit),
            quantity: line.quantity.max(0.),
            months: line.months,
            share: line.share.clamp(0., 100.),
            price: line.price.max(0.),
        });
    }

    let mut footer = Vec::with_capacity(file.footer.len());
    for (pos, line) in file.footer.drain(..).enumerate() {
        footer.push(BulkFooter {
            id: RecordId::new("project_footer", Uuid::new_v4().to_string()),
            project: project_id.clone(),
            position: pos as i64,
            alias: line.alias.trim().to_uppercase(),
            name: line.name,
            method: FooterMethod::of(&line.method).as_str().to_owned(),
            value: line.value,
            formula: line.formula,
            highlight: line.highlight,
            iu: line.index,
        });
    }

    if !new_units.is_empty()
        || !new_cat_inputs.is_empty()
        || !iu_updates.is_empty()
        || !new_proj_inputs.is_empty()
        || !new_cat_items.is_empty()
        || !new_subitems.is_empty()
        || !details.is_empty()
        || !acus.is_empty()
        || !subs.is_empty()
        || !overheads.is_empty()
        || !footer.is_empty()
    {
        repository
            .tx(async |conn| {
                for u in &new_units {
                    conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)")
                        .bind("id", &u.id)
                        .bind("name", &u.name)
                        .run()
                        .await?;
                }
                for inp in &new_cat_inputs {
                    conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded, iu) VALUES (:id, :name, :unit, :input_type, :key, :folded, :iu)")
                        .bind("id", &inp.id)
                        .bind("name", &inp.name)
                        .bind("unit", &inp.unit)
                        .bind("input_type", &inp.input_type)
                        .bind("key", &inp.key)
                        .bind("folded", &inp.folded)
                        .bind("iu", &inp.iu)
                        .run()
                        .await?;
                }
                for u in &iu_updates {
                    conn.sql("UPDATE input SET iu = :iu WHERE id = :id")
                        .bind("id", &u.id)
                        .bind("iu", &u.iu)
                        .run()
                        .await?;
                }
                for pi in &new_proj_inputs {
                    conn.sql("INSERT INTO project_input(id, project, input, price) VALUES (:id, :project, :input, :price)")
                        .bind("id", &pi.id)
                        .bind("project", &pi.project)
                        .bind("input", &pi.input)
                        .bind("price", pi.price)
                        .run()
                        .await?;
                }
                for item in &new_cat_items {
                    conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, :unit, :key, :folded)")
                        .bind("id", &item.id)
                        .bind("name", &item.name)
                        .bind("unit", &item.unit)
                        .bind("key", &item.key)
                        .bind("folded", &item.folded)
                        .run()
                        .await?;
                }
                for sub in &new_subitems {
                    conn.sql(
                        "INSERT INTO project_item(id, project, kind, item, key, unit, productivity, hours_per_day, specs, catalog) \
                         VALUES (:id, :project, :kind, :item, :key, :unit, :productivity, :hours_per_day, :specs, :catalog)",
                    )
                    .bind("id", &sub.id)
                    .bind("project", &sub.project)
                    .bind("kind", &sub.kind)
                    .bind("item", &sub.item)
                    .bind("key", &sub.key)
                    .bind("unit", &sub.unit)
                    .bind("productivity", sub.productivity)
                    .bind("hours_per_day", sub.hours_per_day)
                    .bind("specs", &sub.specs)
                    .bind("catalog", &sub.catalog)
                    .run()
                    .await?;
                }
                for d in &details {
                    conn.sql(
                        "UPDATE project_item SET \
                           productivity = :productivity, \
                           hours_per_day = :hours_per_day, \
                           specs = :specs, \
                           quantities = :quantities, \
                           steel = :steel, \
                           total_quantity = :total_quantity \
                         WHERE id = :id",
                    )
                    .bind("id", &d.id)
                    .bind("productivity", d.productivity)
                    .bind("hours_per_day", d.hours_per_day)
                    .bind("specs", &d.specs)
                    .bind("quantities", Json(&d.quantities))
                    .bind("steel", Json(&d.steel))
                    .bind("total_quantity", d.total_quantity)
                    .run()
                    .await?;
                }
                for a in &acus {
                    conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, :quantity, :crew_size, :waste)")
                        .bind("id", &a.id)
                        .bind("src", &a.src)
                        .bind("dst", &a.dst)
                        .bind("project", &a.project)
                        .bind("quantity", a.quantity)
                        .bind("crew_size", a.crew_size)
                        .bind("waste", a.waste)
                        .run()
                        .await?;
                }
                for s in &subs {
                    conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, :quantity, :waste)")
                        .bind("id", &s.id)
                        .bind("src", &s.src)
                        .bind("dst", &s.dst)
                        .bind("project", &s.project)
                        .bind("quantity", s.quantity)
                        .bind("waste", s.waste)
                        .run()
                        .await?;
                }
                for o in &overheads {
                    conn.sql(
                        "INSERT INTO project_overhead(id, project, section, position, kind, name, unit, quantity, months, share, price) \
                         VALUES (:id, :project, :section, :position, :kind, :name, :unit, :quantity, :months, :share, :price)",
                    )
                    .bind("id", &o.id)
                    .bind("project", &o.project)
                    .bind("section", &o.section)
                    .bind("position", o.position)
                    .bind("kind", &o.kind)
                    .bind("name", &o.name)
                    .bind("unit", &o.unit)
                    .bind("quantity", o.quantity)
                    .bind("months", o.months)
                    .bind("share", o.share)
                    .bind("price", o.price)
                    .run()
                    .await?;
                }
                for f in &footer {
                    conn.sql(
                        "INSERT INTO project_footer(id, project, position, alias, name, method, value, formula, highlight, iu) \
                         VALUES (:id, :project, :position, :alias, :name, :method, :value, :formula, :highlight, :iu)",
                    )
                    .bind("id", &f.id)
                    .bind("project", &f.project)
                    .bind("position", f.position)
                    .bind("alias", &f.alias)
                    .bind("name", &f.name)
                    .bind("method", &f.method)
                    .bind("value", f.value)
                    .bind("formula", &f.formula)
                    .bind("highlight", f.highlight)
                    .bind("iu", &f.iu)
                    .run()
                    .await?;
                }
                Ok(())
            })
            .await?;
    }

    if let Some(formula) = file.formula.take() {
        repository.save_formula_settings(formula.area, formula.month).await?;
    }
    if let Some(schedule) = file.schedule.take() {
        let (calendar, tasks) = schedule_of(&schedule, &codes);
        let limits = Limits { crews: schedule.crews_limit, workers: schedule.workers_limit, machines: schedule.machines_limit, least: schedule.workers_least };
        repository.import_schedule(&calendar, limits, &tasks).await?;
    }
    Ok(())
}

/// The file's cronograma with the new project's ids. What does not read (a wrong date, an
/// unknown kind, a code the file lacks) is left out, as the schedule's own read does.
fn schedule_of(schedule: &ScheduleInfo, codes: &HashMap<String, RecordId>) -> (Calendar, Vec<(RecordId, TaskSettings)>) {
    let holidays = schedule.holidays.iter().filter_map(|text| Date::parse(text)).collect();
    let calendar = Calendar::new(schedule.week, holidays).unwrap_or_default();
    let tasks = schedule
        .tasks
        .iter()
        .filter_map(|task| {
            let links = task
                .links
                .iter()
                .filter_map(|link| Some(Link { from: codes.get(link.from.as_str())?.clone(), kind: LinkKind::from_key(&link.kind)?, lag: link.lag, calendar: link.calendar && link.lag != 0 }))
                .collect();
            let settings = TaskSettings { days: task.days, crews: task.crews, links, start: task.start.as_deref().and_then(Date::parse), progress: task.progress.clamp(0., 100.) };
            Some((codes.get(task.item.as_str())?.clone(), settings))
        })
        .collect();
    (calendar, tasks)
}
