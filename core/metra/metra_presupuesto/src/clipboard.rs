//! Cross-project portable clipboard & single-transaction bulk paste with selectable options.
//!
//! Works across the same project, different projects in the same database, or projects in
//! completely different namespaces and databases: copying extracts a self-contained
//! [`ClipboardBundle`] directly from the in-memory [`IndexedSnapshot`] (zero DB round-trips),
//! and pasting resolves/deduplicates catalogs, inputs, and subpartidas in the target database
//! and writes the entire tree in one transaction.

use std::collections::VecDeque;

use metra_comun::{
    DbError, RecordId, Uuid,
    rule::Rule,
    scoped_db::DbScope,
    texto,
};
use metra_datos::{
    BudgetItem, BudgetRepository, BudgetSnapshot, IndexedSnapshot, ItemKind, Measurement, SteelRow,
    kilos,
    load,
    rows_total,
};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use serde::Deserialize;

/// Granular options controlling what gets copied into the target project on paste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteOptions {
    /// When pasting a title, include all descendant subtitles and partidas.
    pub children: bool,
    /// Copy productivity and hours_per_day (when false, defaults to 1.0 / 8h).
    pub yields: bool,
    /// Copy ACU rows and ensure referenced inputs exist in the target project.
    pub acu_inputs: bool,
    /// Copy subpartida links and recursively resolve/create missing subpartidas in target.
    pub subitems: bool,
    /// Copy metrados (`quantities`, `steel`, `total_quantity`).
    pub takeoff: bool,
    /// Copy especificaciones técnicas (`specs`).
    pub specs: bool,
    /// If an input already exists in the target project, overwrite its price with the source price.
    /// Default (`false`): target project keeps its own prices; only newly added inputs use source prices.
    pub overwrite_prices: bool,
}

impl PasteOptions {
    pub const ALL: Self = Self {
        children: true,
        yields: true,
        acu_inputs: true,
        subitems: true,
        takeoff: true,
        specs: true,
        overwrite_prices: false,
    };
}

impl Default for PasteOptions {
    fn default() -> Self {
        Self::ALL
    }
}

/// Compact input snapshot referenced by index from `CopiedAcu`.
#[derive(Clone, Debug)]
pub struct CopiedInput {
    pub name: String,
    pub unit: String,
    pub type_id_key: &'static str,
    pub price: f64,
    pub index: Option<String>,
}

/// Compact ACU line inside a copied node or subpartida.
#[derive(Clone, Debug)]
pub struct CopiedAcu {
    pub input_idx: u32,
    pub quantity: f64,
    pub crew_size: f64,
    pub waste: f64,
}

/// Compact subpartida link inside a copied node or subpartida.
#[derive(Clone, Debug)]
pub struct CopiedSub {
    pub subitem_idx: u32,
    pub quantity: f64,
    pub waste: f64,
}

/// Transitive subpartida definition carried inside the bundle.
#[derive(Clone, Debug)]
pub struct CopiedSubitem {
    pub name: String,
    pub unit: String,
    pub productivity: f64,
    pub hours_per_day: Option<f64>,
    pub specs: String,
    pub acus: Vec<CopiedAcu>,
    pub subs: Vec<CopiedSub>,
}

/// One node in a copied root's subtree (`suffix == ""` for the root itself, `".01"`, `".01.02"` for children).
#[derive(Clone, Debug)]
pub struct CopiedNode {
    pub suffix: String,
    pub kind: ItemKind,
    pub name: String,
    pub unit: String,
    pub productivity: f64,
    pub hours_per_day: Option<f64>,
    pub quantities: Vec<Measurement>,
    pub steel: Vec<SteelRow>,
    pub total_quantity: f64,
    pub specs: String,
    pub acus: Vec<CopiedAcu>,
    pub subs: Vec<CopiedSub>,
}

/// One top-level copied root (title with its children, or standalone partida).
#[derive(Clone, Debug)]
pub struct CopiedRoot {
    pub nodes: Vec<CopiedNode>,
}

/// Self-contained, DB-independent clipboard payload extracted from an [`IndexedSnapshot`].
#[derive(Clone, Debug)]
pub struct ClipboardBundle {
    pub source_project: String,
    pub source_scope: Option<DbScope>,
    pub roots: Vec<CopiedRoot>,
    pub inputs: Vec<CopiedInput>,
    pub subitems: Vec<CopiedSubitem>,
}

impl ClipboardBundle {
    /// Extracts a portable bundle from `snapshot` for `selected_ids` (zero DB queries).
    /// Deduplicates descendants when an ancestor title is also selected, preserving code order.
    pub fn from_snapshot(
        snapshot: &IndexedSnapshot,
        selected_ids: &[RecordId],
        source_project: String,
        source_scope: Option<DbScope>,
    ) -> Option<Self> {
        if selected_ids.is_empty() {
            return None;
        }
        let wanted: HashSet<&RecordId> = selected_ids.iter().collect();
        // Collect selected items in snapshot code order and drop any item whose ancestor title is also selected.
        let mut root_items: Vec<&BudgetItem> = Vec::with_capacity(wanted.len());
        let mut active_prefix: Option<String> = None;
        for item in &snapshot.items {
            if let Some(prefix) = active_prefix.as_deref() {
                if item.code.starts_with(prefix) {
                    continue;
                }
                active_prefix = None;
            }
            if !wanted.contains(&item.id) {
                continue;
            }
            if item.is_title() {
                active_prefix = Some(format!("{}.", item.code));
            }
            root_items.push(item);
        }
        if root_items.is_empty() {
            return None;
        }

        let mut inputs: Vec<CopiedInput> = Vec::new();
        let mut input_map: HashMap<RecordId, u32> = HashMap::default();
        let mut subitems: Vec<CopiedSubitem> = Vec::new();
        let mut subitem_map: HashMap<RecordId, u32> = HashMap::default();
        let mut pending_subs: VecDeque<(RecordId, u32)> = VecDeque::new();

        let intern_input = |input_id: &RecordId, inputs: &mut Vec<CopiedInput>, input_map: &mut HashMap<RecordId, u32>| -> Option<u32> {
            if let Some(&idx) = input_map.get(input_id) {
                return Some(idx);
            }
            let inp = snapshot.input(input_id)?;
            let idx = inputs.len() as u32;
            let type_id_key = metra_comun::intern_str(inp.type_id.key_str());
            inputs.push(CopiedInput {
                name: inp.name.clone(),
                unit: inp.unit_name.clone(),
                type_id_key,
                price: inp.price.get(),
                index: inp.index.clone(),
            });
            input_map.insert(inp.id.clone(), idx);
            Some(idx)
        };

        let find_source_item = |id: &RecordId| -> Option<&BudgetItem> {
            snapshot.item(id).or_else(|| snapshot.subitem(id))
        };

        let queue_sub = |sub_id: &RecordId,
                         subitems: &mut Vec<CopiedSubitem>,
                         subitem_map: &mut HashMap<RecordId, u32>,
                         pending: &mut VecDeque<(RecordId, u32)>|
         -> Option<u32> {
            if let Some(&idx) = subitem_map.get(sub_id) {
                return Some(idx);
            }
            let src = find_source_item(sub_id)?;
            let idx = subitems.len() as u32;
            let hours = (src.hours_per_day.get() != 8.0).then(|| src.hours_per_day.get());
            subitems.push(CopiedSubitem {
                name: src.item.clone(),
                unit: src.unit.clone(),
                productivity: src.productivity.get(),
                hours_per_day: hours,
                specs: src.specs.clone(),
                acus: Vec::new(),
                subs: Vec::new(),
            });
            subitem_map.insert(src.id.clone(), idx);
            pending.push_back((src.id.clone(), idx));
            Some(idx)
        };

        let mut roots: Vec<CopiedRoot> = Vec::with_capacity(root_items.len());
        for root in root_items {
            let prefix = format!("{}.", root.code);
            let mut nodes = Vec::new();
            let push_node = |item: &BudgetItem,
                             suffix: String,
                             nodes: &mut Vec<CopiedNode>,
                             inputs: &mut Vec<CopiedInput>,
                             input_map: &mut HashMap<RecordId, u32>,
                             subitems: &mut Vec<CopiedSubitem>,
                             subitem_map: &mut HashMap<RecordId, u32>,
                             pending: &mut VecDeque<(RecordId, u32)>| {
                let mut acus = Vec::new();
                let mut subs = Vec::new();
                if !item.is_title() {
                    for row in snapshot.acu_rows(&item.id) {
                        if let Some(input_idx) = intern_input(&row.input_id, inputs, input_map) {
                            acus.push(CopiedAcu {
                                input_idx,
                                quantity: row.quantity.get(),
                                crew_size: row.crew_size.get(),
                                waste: row.waste.get(),
                            });
                        }
                    }
                    for row in snapshot.sub_rows(&item.id) {
                        if let Some(subitem_idx) = queue_sub(&row.sub_id, subitems, subitem_map, pending) {
                            subs.push(CopiedSub {
                                subitem_idx,
                                quantity: row.quantity.get(),
                                waste: row.waste.get(),
                            });
                        }
                    }
                }
                let kind = if item.is_title() { ItemKind::Title } else { ItemKind::Item };
                let hours = (item.hours_per_day.get() != 8.0).then(|| item.hours_per_day.get());
                nodes.push(CopiedNode {
                    suffix,
                    kind,
                    name: item.item.clone(),
                    unit: item.unit.clone(),
                    productivity: item.productivity.get(),
                    hours_per_day: hours,
                    quantities: item.quantities.clone(),
                    steel: item.steel.clone(),
                    total_quantity: item.total_quantity.get(),
                    specs: item.specs.clone(),
                    acus,
                    subs,
                });
            };

            push_node(root, String::new(), &mut nodes, &mut inputs, &mut input_map, &mut subitems, &mut subitem_map, &mut pending_subs);
            if root.is_title() {
                // `snapshot.items` is sorted by `code`: binary search jumps directly to children in O(log N).
                let start = snapshot.items.partition_point(|item| item.code <= root.code);
                for item in &snapshot.items[start..] {
                    if !item.code.starts_with(&prefix) {
                        break;
                    }
                    let suffix = item.code[root.code.len()..].to_owned();
                    push_node(item, suffix, &mut nodes, &mut inputs, &mut input_map, &mut subitems, &mut subitem_map, &mut pending_subs);
                }
            }
            roots.push(CopiedRoot { nodes });
        }

        // Resolve transitive closure of subpartidas (BFS).
        while let Some((sub_id, idx)) = pending_subs.pop_front() {
            let mut acus = Vec::new();
            for row in snapshot.acu_rows(&sub_id) {
                if let Some(input_idx) = intern_input(&row.input_id, &mut inputs, &mut input_map) {
                    acus.push(CopiedAcu {
                        input_idx,
                        quantity: row.quantity.get(),
                        crew_size: row.crew_size.get(),
                        waste: row.waste.get(),
                    });
                }
            }
            let mut subs = Vec::new();
            for row in snapshot.sub_rows(&sub_id) {
                if let Some(child_idx) = queue_sub(&row.sub_id, &mut subitems, &mut subitem_map, &mut pending_subs)
                    && child_idx != idx
                {
                    subs.push(CopiedSub {
                        subitem_idx: child_idx,
                        quantity: row.quantity.get(),
                        waste: row.waste.get(),
                    });
                }
            }
            subitems[idx as usize].acus = acus;
            subitems[idx as usize].subs = subs;
        }

        Some(Self { source_project, source_scope, roots, inputs, subitems })
    }

    /// Builds a portable [`ClipboardBundle`] directly from an external read-only Metra `.db`
    /// catalog (`source_repo`) for the selected `(name, unit, optional project_item source)` list.
    /// Copies ACU lines, transitive subpartidas, referenced inputs, and `specs` (no metrados).
    pub async fn from_external_db(
        source_repo: &BudgetRepository,
        entries: &[(String, String, Option<RecordId>)],
        source_label: String,
    ) -> Result<Self, DbError> {
        #[derive(Deserialize)]
        struct SrcHeader {
            productivity: f64,
            hours_per_day: Option<f64>,
            specs: String,
        }
        #[derive(Deserialize)]
        struct SrcAcu {
            input_id: RecordId,
            name: String,
            unit: String,
            type_id: RecordId,
            price: f64,
            iu: Option<String>,
            quantity: f64,
            crew_size: f64,
            waste: f64,
        }
        #[derive(Deserialize)]
        struct SrcSub {
            dst: RecordId,
            name: String,
            unit: String,
            productivity: f64,
            hours_per_day: Option<f64>,
            specs: String,
            quantity: f64,
            waste: f64,
        }

        let conn = source_repo.scoped().await?;
        let mut inputs: Vec<CopiedInput> = Vec::new();
        let mut input_map: HashMap<RecordId, u32> = HashMap::default();
        let mut subitems: Vec<CopiedSubitem> = Vec::new();
        let mut sub_map: HashMap<RecordId, u32> = HashMap::default();
        let mut pending_subs: VecDeque<(RecordId, u32)> = VecDeque::new();
        let mut roots: Vec<CopiedRoot> = Vec::with_capacity(entries.len());

        let fetch_acus = async |src: &RecordId| -> Result<Vec<SrcAcu>, DbError> {
            conn.sql(
                "SELECT pinp.id AS input_id, ifnull(i.name, '') AS name, ifnull(u.name, '') AS unit, \
                        i.input_type AS type_id, ifnull(pinp.price, 0.0) AS price, i.iu AS iu, \
                        a.quantity AS quantity, a.crew_size AS crew_size, ifnull(a.waste, 0.0) AS waste \
                 FROM project_acu a \
                 JOIN project_input pinp ON pinp.id = a.dst \
                 JOIN input i ON i.id = pinp.input \
                 JOIN unit u ON u.id = i.unit \
                 WHERE a.src = :src",
            )
            .bind("src", src)
            .all()
            .await
        };

        let fetch_subs = async |src: &RecordId| -> Result<Vec<SrcSub>, DbError> {
            conn.sql(
                "SELECT s.dst AS dst, sub.item AS name, ifnull(sub.unit, '') AS unit, \
                        sub.productivity AS productivity, sub.hours_per_day AS hours_per_day, \
                        ifnull(sub.specs, '') AS specs, s.quantity AS quantity, ifnull(s.waste, 0.0) AS waste \
                 FROM project_sub s \
                 JOIN project_item sub ON sub.id = s.dst \
                 WHERE s.src = :src",
            )
            .bind("src", src)
            .all()
            .await
        };

        let intern_input = |row: &SrcAcu, inputs: &mut Vec<CopiedInput>, map: &mut HashMap<RecordId, u32>| -> u32 {
            if let Some(&idx) = map.get(&row.input_id) {
                return idx;
            }
            let idx = inputs.len() as u32;
            inputs.push(CopiedInput {
                name: row.name.clone(),
                unit: row.unit.clone(),
                type_id_key: metra_comun::intern_str(row.type_id.key_str()),
                price: row.price,
                index: row.iu.clone(),
            });
            map.insert(row.input_id.clone(), idx);
            idx
        };

        let intern_sub = |row: &SrcSub, subitems: &mut Vec<CopiedSubitem>, map: &mut HashMap<RecordId, u32>, queue: &mut VecDeque<(RecordId, u32)>| -> u32 {
            if let Some(&idx) = map.get(&row.dst) {
                return idx;
            }
            let idx = subitems.len() as u32;
            subitems.push(CopiedSubitem {
                name: row.name.clone(),
                unit: row.unit.clone(),
                productivity: row.productivity,
                hours_per_day: row.hours_per_day,
                specs: row.specs.clone(),
                acus: Vec::new(),
                subs: Vec::new(),
            });
            map.insert(row.dst.clone(), idx);
            queue.push_back((row.dst.clone(), idx));
            idx
        };

        for (name, unit, source) in entries {
            let mut node = CopiedNode {
                suffix: String::new(),
                kind: ItemKind::Item,
                name: name.clone(),
                unit: unit.clone(),
                productivity: 1.0,
                hours_per_day: None,
                quantities: Vec::new(),
                steel: Vec::new(),
                total_quantity: 0.0,
                specs: String::new(),
                acus: Vec::new(),
                subs: Vec::new(),
            };
            if let Some(src_id) = source {
                if let Some(hdr) = conn
                    .sql("SELECT productivity, hours_per_day, ifnull(specs, '') AS specs FROM project_item WHERE id = :id")
                    .bind("id", src_id)
                    .one::<SrcHeader>()
                    .await?
                {
                    node.productivity = hdr.productivity;
                    node.hours_per_day = hdr.hours_per_day;
                    node.specs = hdr.specs;
                }
                for row in fetch_acus(src_id).await? {
                    let input_idx = intern_input(&row, &mut inputs, &mut input_map);
                    node.acus.push(CopiedAcu { input_idx, quantity: row.quantity, crew_size: row.crew_size, waste: row.waste });
                }
                for row in fetch_subs(src_id).await? {
                    let subitem_idx = intern_sub(&row, &mut subitems, &mut sub_map, &mut pending_subs);
                    node.subs.push(CopiedSub { subitem_idx, quantity: row.quantity, waste: row.waste });
                }
            }
            roots.push(CopiedRoot { nodes: vec![node] });
        }

        // Resolve transitive subpartidas (BFS, cycle-safe via `sub_map`).
        while let Some((sub_id, idx)) = pending_subs.pop_front() {
            let mut sub_acus = Vec::new();
            for row in fetch_acus(&sub_id).await? {
                let input_idx = intern_input(&row, &mut inputs, &mut input_map);
                sub_acus.push(CopiedAcu { input_idx, quantity: row.quantity, crew_size: row.crew_size, waste: row.waste });
            }
            let mut sub_links = Vec::new();
            for row in fetch_subs(&sub_id).await? {
                let child_idx = intern_sub(&row, &mut subitems, &mut sub_map, &mut pending_subs);
                sub_links.push(CopiedSub { subitem_idx: child_idx, quantity: row.quantity, waste: row.waste });
            }
            subitems[idx as usize].acus = sub_acus;
            subitems[idx as usize].subs = sub_links;
        }

        Ok(Self { source_project: source_label, source_scope: None, roots, inputs, subitems })
    }

    pub fn root_count(&self) -> usize {
        self.roots.len()
    }

    pub fn total_nodes(&self) -> usize {
        self.roots.iter().map(|r| r.nodes.len()).sum()
    }

    pub fn has_titles_with_children(&self) -> bool {
        self.roots.iter().any(|r| r.nodes.len() > 1)
    }

    pub fn single_title_only(&self) -> bool {
        self.roots.len() == 1 && self.roots[0].nodes.first().is_some_and(|n| n.kind == ItemKind::Title)
    }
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

#[derive(Deserialize)]
struct KnownProjectInput {
    id: RecordId,
    input: RecordId,
    key: String,
}

#[derive(Deserialize)]
struct KnownSubitem {
    id: RecordId,
    key: String,
    unit: String,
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

struct NewProjectInput {
    id: RecordId,
    project: RecordId,
    input: RecordId,
    price: f64,
}

struct PriceUpdate {
    id: RecordId,
    price: f64,
}

struct NewCatalogItem {
    id: RecordId,
    name: String,
    unit: Option<RecordId>,
    key: String,
    folded: String,
}

struct NewProjectItem {
    id: RecordId,
    project: RecordId,
    parent: Option<RecordId>,
    kind: String,
    code: Option<String>,
    item: String,
    key: String,
    unit: Option<String>,
    productivity: f64,
    hours_per_day: Option<f64>,
    quantities: Vec<Measurement>,
    steel: Vec<SteelRow>,
    total_quantity: f64,
    specs: Option<String>,
    catalog: Option<RecordId>,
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

/// Pastes `bundle` into `repo`'s project at `(parent, start_code)` respecting `options`,
/// inside a single transaction, and reloads the snapshot.
pub async fn paste_bundle(
    repo: &BudgetRepository,
    bundle: &ClipboardBundle,
    parent: Option<RecordId>,
    start_code: &str,
    options: PasteOptions,
) -> Result<BudgetSnapshot, DbError> {
    if repo.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    if bundle.roots.is_empty() {
        return repo.load().await;
    }

    let start_code = start_code.trim().to_owned();
    let (prefix, start_num) = parse_code_slot(&start_code)?;
    let delta = bundle.roots.len();
    if start_num == 0 || start_num + delta - 1 > 99 {
        return Err(Rule::LevelFull.into());
    }

    let mut unit_names_set: HashSet<String> = HashSet::default();
    let mut input_keys_set: HashSet<String> = HashSet::default();
    let mut item_keys_set: HashSet<String> = HashSet::default();
    for inp in &bundle.inputs {
        let u = texto::key(&inp.unit);
        unit_names_set.insert(if u.is_empty() { "und".to_owned() } else { u });
        input_keys_set.insert(texto::key(&inp.name));
    }
    for sub in &bundle.subitems {
        let u = texto::key(&sub.unit);
        if !u.is_empty() {
            unit_names_set.insert(u);
        }
        item_keys_set.insert(texto::key(&sub.name));
    }
    for root in &bundle.roots {
        for node in &root.nodes {
            let u = texto::key(&node.unit);
            if !u.is_empty() {
                unit_names_set.insert(u);
            }
            if node.kind != ItemKind::Title {
                item_keys_set.insert(texto::key(&node.name));
            }
        }
    }
    let unit_names: Vec<String> = unit_names_set.into_iter().collect();
    let input_keys: Vec<String> = input_keys_set.into_iter().collect();
    let item_keys: Vec<String> = item_keys_set.into_iter().collect();
    let project_id = repo.project_id().clone();

    let loaded = repo
        .tx(async |conn| {
            let known_units: Vec<KnownUnit> = if unit_names.is_empty() {
                Vec::new()
            } else {
                conn.sql("SELECT id, name FROM unit WHERE name IN (SELECT value FROM json_each(:names))")
                    .bind_json("names", &unit_names)
                    .all()
                    .await?
            };
            let known_cat_inputs: Vec<KnownCatalogInput> = if input_keys.is_empty() {
                Vec::new()
            } else {
                conn.sql("SELECT id, key, unit, input_type FROM input WHERE key IN (SELECT value FROM json_each(:keys))")
                    .bind_json("keys", &input_keys)
                    .all()
                    .await?
            };
            let known_cat_items: Vec<KnownCatalogItem> = if item_keys.is_empty() {
                Vec::new()
            } else {
                conn.sql("SELECT id, key, unit FROM item WHERE key IN (SELECT value FROM json_each(:keys))")
                    .bind_json("keys", &item_keys)
                    .all()
                    .await?
            };
            let known_proj_inputs: Vec<KnownProjectInput> = conn
                .sql(
                    "SELECT pi.id AS id, pi.input AS input, ifnull(i.key, '') AS key
                     FROM project_input pi
                     LEFT JOIN input i ON i.id = pi.input
                     WHERE pi.project = :project",
                )
                .bind("project", &project_id)
                .all()
                .await?;
            let known_subitems: Vec<KnownSubitem> = conn
                .sql("SELECT id, key, ifnull(unit, '') AS unit FROM project_item WHERE project = :project AND code IS NULL AND kind = 'subitem'")
                .bind("project", &project_id)
                .all()
                .await?;
            let level_last: Option<String> = match &parent {
                None => conn
                    .sql("SELECT code FROM project_item WHERE project = :project AND parent IS NULL AND code IS NOT NULL ORDER BY code DESC LIMIT 1")
                    .bind("project", &project_id)
                    .one()
                    .await?,
                Some(p) => conn
                    .sql("SELECT code FROM project_item WHERE parent = :parent AND code IS NOT NULL ORDER BY code DESC LIMIT 1")
                    .bind("parent", p)
                    .one()
                    .await?,
            };

            let last_num: usize = level_last
                .as_deref()
                .and_then(|c| c.rsplit('.').next())
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let do_shift = start_num <= last_num;
            if do_shift && last_num + delta > 99 {
                return Err(Rule::LevelFull.into());
            }
            if start_num > last_num + 1 {
                let next = last_num + 1;
                let expected = format!("{prefix}{next:02}");
                return Err(Rule::CodeGap(expected).into());
            }

            let shift_cut = start_code.len() - 2;
            let shift_end = if shift_cut == 0 { "a".to_owned() } else { format!("{}/", &start_code[..shift_cut - 1]) };

            // Catalog lookup maps.
            let mut unit_ids: HashMap<String, RecordId> = known_units.into_iter().map(|u| (u.name.to_lowercase(), u.id)).collect();
            let mut cat_input_ids: HashMap<(String, RecordId, RecordId), RecordId> =
                known_cat_inputs.into_iter().map(|i| ((i.key, i.unit, i.input_type), i.id)).collect();
            let mut cat_item_ids: HashMap<(String, Option<RecordId>), RecordId> =
                known_cat_items.into_iter().map(|i| ((i.key, i.unit), i.id)).collect();
            let mut proj_input_by_cat: HashMap<RecordId, RecordId> = HashMap::default();
            let mut proj_input_by_key: HashMap<String, RecordId> = HashMap::default();
            for pi in known_proj_inputs {
                proj_input_by_cat.insert(pi.input, pi.id.clone());
                if !pi.key.is_empty() {
                    proj_input_by_key.entry(pi.key).or_insert(pi.id);
                }
            }
            let mut subitem_by_key: HashMap<(String, String), RecordId> =
                known_subitems.into_iter().map(|s| ((s.key, s.unit.to_lowercase()), s.id)).collect();

            let mut new_units: Vec<NewUnit> = Vec::new();
            let mut new_cat_inputs: Vec<NewCatalogInput> = Vec::new();
            let mut new_proj_inputs: Vec<NewProjectInput> = Vec::new();
            let mut price_updates: Vec<PriceUpdate> = Vec::new();
            let mut updated_price_ids: HashSet<RecordId> = HashSet::default();
            let mut new_cat_items: Vec<NewCatalogItem> = Vec::new();
            let mut new_items: Vec<NewProjectItem> = Vec::new();
            let mut acus: Vec<BulkAcu> = Vec::new();
            let mut subs: Vec<BulkSub> = Vec::new();

            let ensure_unit = |raw: &str, unit_ids: &mut HashMap<String, RecordId>, new_units: &mut Vec<NewUnit>| -> Option<RecordId> {
                let lower = texto::key(raw);
                if lower.is_empty() {
                    return None;
                }
                if let Some(id) = unit_ids.get(&lower) {
                    return Some(id.clone());
                }
                let id = RecordId::new("unit", Uuid::new_v4());
                unit_ids.insert(lower.clone(), id.clone());
                new_units.push(NewUnit { id: id.clone(), name: lower });
                Some(id)
            };

            let ensure_cat_item = |name: &str,
                                   unit: &str,
                                   unit_ids: &mut HashMap<String, RecordId>,
                                   new_units: &mut Vec<NewUnit>,
                                   cat_item_ids: &mut HashMap<(String, Option<RecordId>), RecordId>,
                                   new_cat_items: &mut Vec<NewCatalogItem>|
             -> RecordId {
                let clean_name = name.trim();
                let key = texto::key(clean_name);
                let unit_rec = ensure_unit(unit, unit_ids, new_units);
                if let Some(id) = cat_item_ids.get(&(key.clone(), unit_rec.clone())) {
                    return id.clone();
                }
                let id = RecordId::new("item", Uuid::new_v4());
                cat_item_ids.insert((key.clone(), unit_rec.clone()), id.clone());
                new_cat_items.push(NewCatalogItem {
                    id: id.clone(),
                    name: clean_name.to_owned(),
                    unit: unit_rec,
                    key,
                    folded: texto::fold(clean_name),
                });
                id
            };

            // Resolve bundle inputs lazily on demand (only inputs actually referenced by pasted ACUs).
            let mut resolved_bundle_inputs: HashMap<u32, RecordId> = HashMap::default();
            let ensure_bundle_input = |idx: u32,
                                       resolved: &mut HashMap<u32, RecordId>,
                                       unit_ids: &mut HashMap<String, RecordId>,
                                       new_units: &mut Vec<NewUnit>,
                                       cat_input_ids: &mut HashMap<(String, RecordId, RecordId), RecordId>,
                                       new_cat_inputs: &mut Vec<NewCatalogInput>,
                                       proj_input_by_cat: &mut HashMap<RecordId, RecordId>,
                                       proj_input_by_key: &mut HashMap<String, RecordId>,
                                       new_proj_inputs: &mut Vec<NewProjectInput>,
                                       price_updates: &mut Vec<PriceUpdate>,
                                       updated_price_ids: &mut HashSet<RecordId>|
             -> Option<RecordId> {
                if let Some(id) = resolved.get(&idx) {
                    return Some(id.clone());
                }
                let inp = bundle.inputs.get(idx as usize)?;
                let clean_name = inp.name.trim();
                if clean_name.is_empty() {
                    return None;
                }
                let key = texto::key(clean_name);
                let unit_rec = ensure_unit(if inp.unit.trim().is_empty() { "und" } else { &inp.unit }, unit_ids, new_units)?;
                let type_key = if inp.type_id_key.is_empty() { "material" } else { inp.type_id_key };
                let type_rec = RecordId::new("input_type", type_key);
                let cat_id = if let Some(id) = cat_input_ids.get(&(key.clone(), unit_rec.clone(), type_rec.clone())) {
                    id.clone()
                } else {
                    let id = RecordId::new("input", Uuid::new_v4());
                    cat_input_ids.insert((key.clone(), unit_rec.clone(), type_rec.clone()), id.clone());
                    new_cat_inputs.push(NewCatalogInput {
                        id: id.clone(),
                        name: clean_name.to_owned(),
                        unit: unit_rec,
                        input_type: type_rec,
                        key: key.clone(),
                        folded: texto::fold(clean_name),
                        iu: inp.index.clone(),
                    });
                    id
                };
                let proj_inp_id = if let Some(existing) = proj_input_by_cat.get(&cat_id).or_else(|| proj_input_by_key.get(&key)) {
                    let existing = existing.clone();
                    if options.overwrite_prices && updated_price_ids.insert(existing.clone()) {
                        price_updates.push(PriceUpdate { id: existing.clone(), price: inp.price.max(0.0) });
                    }
                    existing
                } else {
                    let id = RecordId::new("project_input", Uuid::new_v4());
                    proj_input_by_cat.insert(cat_id.clone(), id.clone());
                    proj_input_by_key.entry(key).or_insert_with(|| id.clone());
                    new_proj_inputs.push(NewProjectInput {
                        id: id.clone(),
                        project: project_id.clone(),
                        input: cat_id,
                        price: inp.price.max(0.0),
                    });
                    id
                };
                resolved.insert(idx, proj_inp_id.clone());
                Some(proj_inp_id)
            };

            // 1. Resolve subpartidas if requested (create missing ones first so `project_sub` targets exist).
            let mut resolved_subitems: HashMap<u32, RecordId> = HashMap::default();
            let mut newly_created_subitems: Vec<(u32, RecordId)> = Vec::new();
            if options.subitems && !bundle.subitems.is_empty() {
                for (idx, sub) in bundle.subitems.iter().enumerate() {
                    let idx = idx as u32;
                    let key = texto::key(&sub.name);
                    let unit_lower = texto::key(&sub.unit);
                    if let Some(existing) = subitem_by_key.get(&(key.clone(), unit_lower.clone())) {
                        resolved_subitems.insert(idx, existing.clone());
                    } else {
                        let id = RecordId::new("project_item", Uuid::new_v4());
                        let catalog = ensure_cat_item(&sub.name, &sub.unit, &mut unit_ids, &mut new_units, &mut cat_item_ids, &mut new_cat_items);
                        let unit_opt = (!sub.unit.trim().is_empty()).then(|| sub.unit.trim().to_owned());
                        let specs_opt = (options.specs && !sub.specs.trim().is_empty()).then(|| sub.specs.clone());
                        let productivity = if options.yields && sub.productivity > 0.0 { sub.productivity } else { 1.0 };
                        let hours = if options.yields { sub.hours_per_day } else { None };
                        new_items.push(NewProjectItem {
                            id: id.clone(),
                            project: project_id.clone(),
                            parent: None,
                            kind: "subitem".to_owned(),
                            code: None,
                            item: sub.name.trim().to_owned(),
                            key: key.clone(),
                            unit: unit_opt,
                            productivity,
                            hours_per_day: hours,
                            quantities: Vec::new(),
                            steel: Vec::new(),
                            total_quantity: 0.0,
                            specs: specs_opt,
                            catalog: Some(catalog),
                        });
                        subitem_by_key.insert((key, unit_lower), id.clone());
                        resolved_subitems.insert(idx, id.clone());
                        newly_created_subitems.push((idx, id));
                    }
                }
                for (idx, item_id) in newly_created_subitems {
                    let sub = &bundle.subitems[idx as usize];
                    if options.acu_inputs {
                        let mut seen_inputs: HashSet<RecordId> = HashSet::default();
                        for row in &sub.acus {
                            if let Some(dst) = ensure_bundle_input(
                                row.input_idx,
                                &mut resolved_bundle_inputs,
                                &mut unit_ids,
                                &mut new_units,
                                &mut cat_input_ids,
                                &mut new_cat_inputs,
                                &mut proj_input_by_cat,
                                &mut proj_input_by_key,
                                &mut new_proj_inputs,
                                &mut price_updates,
                                &mut updated_price_ids,
                            ) && seen_inputs.insert(dst.clone())
                            {
                                acus.push(BulkAcu {
                                    id: RecordId::new("project_acu", Uuid::new_v4()),
                                    project: project_id.clone(),
                                    src: item_id.clone(),
                                    dst,
                                    quantity: row.quantity.max(0.0),
                                    crew_size: row.crew_size.max(0.0),
                                    waste: (row.waste > 0.0).then_some(row.waste),
                                });
                            }
                        }
                    }
                    let mut seen_subs: HashSet<RecordId> = HashSet::default();
                    for row in &sub.subs {
                        if let Some(dst) = resolved_subitems.get(&row.subitem_idx)
                            && *dst != item_id
                            && seen_subs.insert(dst.clone())
                        {
                            subs.push(BulkSub {
                                id: RecordId::new("project_sub", Uuid::new_v4()),
                                project: project_id.clone(),
                                src: item_id.clone(),
                                dst: dst.clone(),
                                quantity: row.quantity.max(0.0),
                                waste: (row.waste > 0.0).then_some(row.waste),
                            });
                        }
                    }
                }
            }

            // 2. Build pasted root trees (parent-before-child order so `check_item_parent` always passes).
            for (root_offset, root) in bundle.roots.iter().enumerate() {
                let root_num = start_num + root_offset;
                let root_code = format!("{prefix}{root_num:02}");
                let mut code_to_id: HashMap<String, RecordId> = HashMap::default();

                for node in &root.nodes {
                    if !options.children && !node.suffix.is_empty() {
                        continue;
                    }
                    let full_code = format!("{root_code}{}", node.suffix);
                    let node_parent = if node.suffix.is_empty() {
                        parent.clone()
                    } else {
                        let parent_code = full_code.rsplit_once('.').map(|(p, _)| p).unwrap_or(&root_code);
                        code_to_id.get(parent_code).cloned()
                    };
                    let id = RecordId::new("project_item", Uuid::new_v4());
                    code_to_id.insert(full_code.clone(), id.clone());

                    let is_title = node.kind == ItemKind::Title;
                    let catalog = if is_title {
                        None
                    } else {
                        Some(ensure_cat_item(&node.name, &node.unit, &mut unit_ids, &mut new_units, &mut cat_item_ids, &mut new_cat_items))
                    };
                    let unit_opt = (!is_title && !node.unit.trim().is_empty()).then(|| node.unit.trim().to_owned());
                    let productivity = if !is_title && options.yields && node.productivity > 0.0 { node.productivity } else { 1.0 };
                    let hours_per_day = if !is_title && options.yields { node.hours_per_day } else { None };
                    let (quantities, steel, total_quantity) = if !is_title && options.takeoff {
                        let total = if !node.steel.is_empty() {
                            kilos(&node.steel)
                        } else if !node.quantities.is_empty() {
                            rows_total(&node.quantities)
                        } else {
                            node.total_quantity.max(0.0)
                        };
                        (node.quantities.clone(), node.steel.clone(), total)
                    } else {
                        (Vec::new(), Vec::new(), 0.0)
                    };
                    let specs = if !is_title && options.specs && !node.specs.trim().is_empty() {
                        Some(node.specs.clone())
                    } else {
                        None
                    };
                    let clean_name = node.name.trim().to_owned();
                    let key = texto::key(&clean_name);

                    new_items.push(NewProjectItem {
                        id: id.clone(),
                        project: project_id.clone(),
                        parent: node_parent,
                        kind: if is_title { "title".to_owned() } else { "item".to_owned() },
                        code: Some(full_code),
                        item: clean_name,
                        key,
                        unit: unit_opt,
                        productivity,
                        hours_per_day,
                        quantities,
                        steel,
                        total_quantity,
                        specs,
                        catalog,
                    });

                    if !is_title && options.acu_inputs {
                        let mut seen_inputs: HashSet<RecordId> = HashSet::default();
                        for row in &node.acus {
                            if let Some(dst) = ensure_bundle_input(
                                row.input_idx,
                                &mut resolved_bundle_inputs,
                                &mut unit_ids,
                                &mut new_units,
                                &mut cat_input_ids,
                                &mut new_cat_inputs,
                                &mut proj_input_by_cat,
                                &mut proj_input_by_key,
                                &mut new_proj_inputs,
                                &mut price_updates,
                                &mut updated_price_ids,
                            ) && seen_inputs.insert(dst.clone())
                            {
                                acus.push(BulkAcu {
                                    id: RecordId::new("project_acu", Uuid::new_v4()),
                                    project: project_id.clone(),
                                    src: id.clone(),
                                    dst,
                                    quantity: row.quantity.max(0.0),
                                    crew_size: row.crew_size.max(0.0),
                                    waste: (row.waste > 0.0).then_some(row.waste),
                                });
                            }
                        }
                    }
                    if !is_title && options.subitems {
                        let mut seen_subs: HashSet<RecordId> = HashSet::default();
                        for row in &node.subs {
                            if let Some(dst) = resolved_subitems.get(&row.subitem_idx)
                                && *dst != id
                                && seen_subs.insert(dst.clone())
                            {
                                subs.push(BulkSub {
                                    id: RecordId::new("project_sub", Uuid::new_v4()),
                                    project: project_id.clone(),
                                    src: id.clone(),
                                    dst: dst.clone(),
                                    quantity: row.quantity.max(0.0),
                                    waste: (row.waste > 0.0).then_some(row.waste),
                                });
                            }
                        }
                    }
                }
            }

            // 3. Execute writes inside the transaction.
            if do_shift {
                let shifted: Vec<(RecordId, String)> = conn
                    .sql("SELECT id, code FROM project_item WHERE project = :project AND code >= :start AND code < :end ORDER BY code DESC")
                    .bind("project", &project_id)
                    .bind("start", &start_code)
                    .bind("end", &shift_end)
                    .all()
                    .await?;
                for (rid, rcode) in shifted {
                    let Some(num) = rcode.get(shift_cut..shift_cut + 2).and_then(|s| s.parse::<usize>().ok()) else {
                        return Err(Rule::BadCode(rcode).into());
                    };
                    let head = rcode.get(..shift_cut).ok_or_else(|| Rule::BadCode(rcode.clone()))?;
                    let tail = rcode.get(shift_cut + 2..).ok_or_else(|| Rule::BadCode(rcode.clone()))?;
                    let new_code = format!("{head}{:02}{tail}", num + delta);
                    conn.sql("UPDATE project_item SET code = :code WHERE id = :id")
                        .bind("code", &new_code)
                        .bind("id", &rid)
                        .run()
                        .await?;
                }
            }
            for u in &new_units {
                conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)")
                    .bind("id", &u.id)
                    .bind("name", &u.name)
                    .run()
                    .await?;
            }
            for ci in &new_cat_inputs {
                conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded, iu) VALUES (:id, :name, :unit, :kind, :key, :folded, :iu)")
                    .bind("id", &ci.id)
                    .bind("name", &ci.name)
                    .bind("unit", &ci.unit)
                    .bind("kind", &ci.input_type)
                    .bind("key", &ci.key)
                    .bind("folded", &ci.folded)
                    .bind("iu", &ci.iu)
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
            for p in &price_updates {
                conn.sql("UPDATE project_input SET price = :price WHERE id = :id")
                    .bind("price", p.price)
                    .bind("id", &p.id)
                    .run()
                    .await?;
            }
            for ci in &new_cat_items {
                conn.sql("INSERT INTO item(id, name, unit, key, folded) VALUES (:id, :name, :unit, :key, :folded)")
                    .bind("id", &ci.id)
                    .bind("name", &ci.name)
                    .bind("unit", &ci.unit)
                    .bind("key", &ci.key)
                    .bind("folded", &ci.folded)
                    .run()
                    .await?;
            }
            for it in &new_items {
                conn.sql(
                    "INSERT INTO project_item(id, project, parent, kind, code, item, key, unit, productivity, hours_per_day, quantities, steel, total_quantity, specs, catalog)
                     VALUES (:id, :project, :parent, :kind, :code, :item, :key, :unit, :prod, :hours, :q, :s, :t, :specs, :catalog)",
                )
                .bind("id", &it.id)
                .bind("project", &it.project)
                .bind("parent", &it.parent)
                .bind("kind", &it.kind)
                .bind("code", &it.code)
                .bind("item", &it.item)
                .bind("key", &it.key)
                .bind("unit", &it.unit)
                .bind("prod", it.productivity)
                .bind("hours", it.hours_per_day)
                .bind_json("q", &it.quantities)
                .bind_json("s", &it.steel)
                .bind("t", it.total_quantity)
                .bind("specs", &it.specs)
                .bind("catalog", &it.catalog)
                .run()
                .await?;
            }
            for a in &acus {
                conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity, crew_size, waste) VALUES (:id, :src, :dst, :project, :q, :c, :w)")
                    .bind("id", &a.id)
                    .bind("src", &a.src)
                    .bind("dst", &a.dst)
                    .bind("project", &a.project)
                    .bind("q", a.quantity)
                    .bind("c", a.crew_size)
                    .bind("w", a.waste)
                    .run()
                    .await?;
            }
            for s in &subs {
                conn.sql("INSERT INTO project_sub(id, src, dst, project, quantity, waste) VALUES (:id, :src, :dst, :project, :q, :w)")
                    .bind("id", &s.id)
                    .bind("src", &s.src)
                    .bind("dst", &s.dst)
                    .bind("project", &s.project)
                    .bind("q", s.quantity)
                    .bind("w", s.waste)
                    .run()
                    .await?;
            }

            load::read(conn, &project_id).await
        })
        .await?;

    Ok(repo.snapshot(loaded))
}

fn parse_code_slot(code: &str) -> Result<(String, usize), DbError> {
    if !crate::valid_code(code) {
        return Err(Rule::BadCode(code.to_owned()).into());
    }
    let (prefix, last) = match code.rsplit_once('.') {
        Some((p, l)) => (format!("{p}."), l),
        None => (String::new(), code),
    };
    if last.len() != 2 || !last.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Rule::BadCode(code.to_owned()).into());
    }
    let num = last.parse::<usize>().map_err(|_| Rule::BadCode(code.to_owned()))?;
    Ok((prefix, num))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BudgetChange, BudgetStore, ImportMode, reportes::sheet};
    use metra_conexion::{conexion::Session, proyecto::Project};

    #[tokio::test]
    async fn shared_scope_and_cross_db_paste_with_options() {
        let mut session = Session::local(metra_comun::test_path("cross_db_paste.server"), true).await.unwrap();
        session.create_namespace("ns_a".into()).await.unwrap();
        session.create_database("db_a".into()).await.unwrap();
        let scope_a = session.current_scope().unwrap();
        session.save_project(None, Project::new("Obra A").unwrap()).await.unwrap();

        let repo_a = session.budget_in_tab(scope_a.clone(), "Obra A").await.unwrap();
        let csv_a = "1,ESTRUCTURAS,,\n1.1,Concreto fc 210,m3,12\n1.2,Encofrado,m2,25\n";
        let snap_a = repo_a
            .apply(BudgetChange::Import { rows: sheet::parse_csv(csv_a).unwrap(), mode: ImportMode::Update })
            .await
            .unwrap();
        let conc_id = snap_a.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();
        repo_a
            .apply(BudgetChange::AddAcu {
                item: conc_id.clone(),
                input: None,
                kind: RecordId::new("input_type", "material"),
                name: "Cemento Portland I".into(),
                unit: "bol".into(),
                price: 30.0,
                quantity: 9.73,
                crew: 0.0,
                waste: 2.0,
                index: None,
            })
            .await
            .unwrap();
        let snap_a = repo_a.apply(BudgetChange::SaveSpecs { item: conc_id, text: "Vibrado mecanico.".into() }).await.unwrap();
        let indexed_a = IndexedSnapshot::new(snap_a);

        // Switch session to a completely different namespace & database while repo_a stays open.
        session.create_namespace("ns_b".into()).await.unwrap();
        session.create_database("db_b".into()).await.unwrap();
        let scope_b = session.current_scope().unwrap();
        session.save_project(None, Project::new("Obra B").unwrap()).await.unwrap();
        let repo_b = session.budget_in_tab(scope_b.clone(), "Obra B").await.unwrap();

        // Interleaved reads on both open tabs over the same shared connection must stay isolated.
        assert_eq!(repo_a.load().await.unwrap().items.len(), 3);
        assert_eq!(repo_b.load().await.unwrap().items.len(), 0);

        // Copy title 01 (with its 2 child partidas, ACU, input, metrados & specs) from Obra A (ns_a/db_a).
        let title_id = indexed_a.items.iter().find(|i| i.code == "01").unwrap().id.clone();
        let bundle = ClipboardBundle::from_snapshot(&indexed_a, &[title_id], "Obra A".into(), Some(scope_a)).unwrap();
        assert_eq!(bundle.root_count(), 1);
        assert_eq!(bundle.total_nodes(), 3);
        assert_eq!(bundle.inputs.len(), 1);

        // 1. Paste ALL into Obra B (ns_b/db_b) at root "01".
        let pasted_all = repo_b.paste_bundle(&bundle, None, "01", PasteOptions::ALL).await.unwrap();
        assert_eq!(pasted_all.items.len(), 3);
        let b_conc = pasted_all.items.iter().find(|i| i.code == "01.01").unwrap();
        assert_eq!(b_conc.specs, "Vibrado mecanico.");
        assert!((b_conc.total_quantity.get() - 12.0).abs() < 1e-6);
        assert!(b_conc.unit_cost.get() > 0.0);
        assert_eq!(pasted_all.inputs.len(), 1);

        // 2. Paste structure-only (no ACU, no takeoff, no specs) at "02".
        let structure_only = PasteOptions {
            children: true,
            yields: false,
            acu_inputs: false,
            subitems: false,
            takeoff: false,
            specs: false,
            overwrite_prices: false,
        };
        let pasted_struct = repo_b.paste_bundle(&bundle, None, "02", structure_only).await.unwrap();
        assert_eq!(pasted_struct.items.len(), 6);
        let b_conc_2 = pasted_struct.items.iter().find(|i| i.code == "02.01").unwrap();
        assert!(b_conc_2.specs.is_empty());
        assert_eq!(b_conc_2.total_quantity.get(), 0.0);
        assert_eq!(b_conc_2.unit_cost.get(), 0.0);

        // 3. Paste ABOVE existing "01" (same level): shifts previous "01" -> "02" and "02" -> "03".
        let pasted_above = repo_b.paste_bundle(&bundle, None, "01", PasteOptions::ALL).await.unwrap();
        assert_eq!(pasted_above.items.len(), 9);
        let top_conc = pasted_above.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();

        // 4. Granular ClearParts: solo metrados -> solo ACU -> solo especificaciones.
        let cleared_takeoff = repo_b
            .apply_to(&pasted_above, BudgetChange::ClearParts { items: vec![top_conc.clone()], parts: crate::Parts { acu: false, takeoff: true, specs: false } })
            .await
            .unwrap();
        let after_takeoff = cleared_takeoff.items.iter().find(|i| i.id == top_conc).unwrap();
        assert_eq!(after_takeoff.total_quantity.get(), 0.0);
        assert!(after_takeoff.unit_cost.get() > 0.0);
        assert_eq!(after_takeoff.specs, "Vibrado mecanico.");

        let cleared_acu = repo_b
            .apply_to(&cleared_takeoff, BudgetChange::ClearParts { items: vec![top_conc.clone()], parts: crate::Parts { acu: true, takeoff: false, specs: false } })
            .await
            .unwrap();
        let after_acu = cleared_acu.items.iter().find(|i| i.id == top_conc).unwrap();
        assert_eq!(after_acu.unit_cost.get(), 0.0);
        assert_eq!(after_acu.specs, "Vibrado mecanico.");

        let cleared_specs = repo_b
            .apply_to(&cleared_acu, BudgetChange::ClearParts { items: vec![top_conc.clone()], parts: crate::Parts { acu: false, takeoff: false, specs: true } })
            .await
            .unwrap();
        let after_specs = cleared_specs.items.iter().find(|i| i.id == top_conc).unwrap();
        assert!(after_specs.specs.is_empty());
    }
}
