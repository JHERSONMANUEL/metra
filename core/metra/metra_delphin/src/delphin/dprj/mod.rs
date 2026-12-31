//! Delphin Express `.dprj` (MS-NRBF) writer and reader.
//!
//! Exports a Metra [`ProjectFile`] directly to `.dprj` without needing a SQLite template, using
//! strict MS-NRBF records (`ClassWithMembersAndTypes` + `ClassWithId` + `MemberReference`) whose
//! schema is verified against a real Delphin Express `.dprj` (`MAPEO_DPRJ.md`).

use std::path::Path;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

#[cfg(test)]
use metra_backup::metra_files::{AcuInfo, FooterInfo, FormulaInfo, InputInfo, MeasureInfo, ProjectInfo, ScheduleInfo};
use metra_backup::metra_files::{ItemInfo, ProjectFile, TaskInfo};

use crate::costos::{self, is_percent, rounded};
use crate::fechas::{Calendar, delphin_date};

mod builder;
mod emit;
mod helpers;
mod read;

use builder::{Builder, Counters};
use emit::*;
use helpers::*;
pub use read::read_to_metra;

const LIB_ENTITIES: i32 = 2;
const LIB_PERSISTENCE: i32 = 3;
const LIB_GANTT: i32 = 644;

const ASM_ENTITIES: &str = "DelphinEntities, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";
const ASM_PERSISTENCE: &str = "DelphinPersistence, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";
const ASM_GANTT: &str = "MyGanttChartCore, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";

/// .NET `DateTime` ticks per day (`86_400 * 10_000_000`).
const TICKS_PER_DAY: i64 = 864_000_000_000;
/// Days between `0001-01-01` and Unix epoch `1970-01-01`.
const UNIX_EPOCH_DAYS: i64 = 719_162;

/// Summary of what [`write`] / [`encode`] placed into a `.dprj` file.
#[derive(Clone, Debug, Default)]
pub struct DprjWritten {
    pub titles: usize,
    pub items: usize,
    pub inputs: usize,
    pub rows: usize,
    pub footer: usize,
    pub tasks: usize,
    pub notes: Vec<String>,
}

/// Encodes `file` as `.dprj` bytes and writes them atomically to `path`.
pub fn write(file: &ProjectFile, path: &Path) -> Result<DprjWritten, String> {
    let (bytes, written) = encode(file);
    let tmp = path.with_extension("dprj.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("no se pudo guardar {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("no se pudo guardar {}: {e}", path.display())
    })?;
    Ok(written)
}

/// Encodes `file` into a Delphin Express `.dprj` (MS-NRBF) binary stream.
pub fn encode(file: &ProjectFile) -> (Vec<u8>, DprjWritten) {
    let mut b = Builder::new();
    let mut notes = Vec::new();
    let costs = costos::of(file);

    // Report features not yet present in the reference .dprj sample (never silently dropped).
    if let Some(sched) = &file.schedule {
        let link_count: usize = sched.tasks.iter().map(|t| t.links.len()).sum();
        if link_count > 0 {
            notes.push(format!(
                "{}: cronograma: {link_count} predecesoras no se escribieron en .dprj (requiere una muestra .dprj con dependencias para verificar su esquema)",
                file.project.name
            ));
        }
        if !sched.holidays.is_empty() {
            notes.push(format!(
                "{}: calendario: {} feriados no se escribieron en .dprj (requiere una muestra .dprj con feriados para verificar su esquema)",
                file.project.name,
                sched.holidays.len()
            ));
        }
    }
    if !file.overheads.is_empty() {
        notes.push(format!("{}: gastos generales detallados ({} filas) no se escribieron en .dprj; el pie conserva el porcentaje/monto", file.project.name, file.overheads.len()));
    }

    // Reserve root ProyectoExport = 1, libraries = 2, 3, 644, and top-level objects.
    let root_id = b.alloc_id(); // 1
    b.add_library(LIB_ENTITIES, ASM_ENTITIES);
    b.add_library(LIB_PERSISTENCE, ASM_PERSISTENCE);
    b.add_library(LIB_GANTT, ASM_GANTT);

    // 1. Units: collect every unit referenced by items, inputs, plus "días" for project duration.
    let mut unit_order: Vec<String> = Vec::new();
    let mut unit_ids: HashMap<String, (String, i32)> = HashMap::default(); // unit_name -> (UN..., nrbf_id)
    let mut ensure_unit = |name: &str| {
        let key = if name.trim().is_empty() { "und" } else { name.trim() };
        if !unit_ids.contains_key(key) {
            let code = format!("UN{:010}", unit_order.len() + 1);
            let oid = b.alloc_id();
            unit_ids.insert(key.to_owned(), (code, oid));
            unit_order.push(key.to_owned());
        }
    };
    ensure_unit("días");
    ensure_unit("und");
    for item in file.items.iter().filter(|i| !i.title) {
        ensure_unit(&item.unit);
    }
    for sub in &file.subitems {
        ensure_unit(&sub.unit);
    }
    for inp in &file.inputs {
        ensure_unit(&inp.unit);
    }
    let time_unit_code = unit_ids["días"].0.clone();

    let mut unit_refs = Vec::with_capacity(unit_order.len());
    for name in &unit_order {
        let (code, oid) = &unit_ids[name];
        let percent = is_percent(name);
        let is_hour = matches!(name.to_lowercase().as_str(), "hh" | "hm" | "h" | "hr");
        let tipo = if percent { "P" } else if is_hour { "H" } else { "N" };
        let mag = if percent { 0.01 } else { 1.0 };
        let dep_tc = percent.then_some("TC0000000001");
        emit_unidad(&mut b, *oid, code, name, mag, tipo, percent, dep_tc);
        unit_refs.push(*oid);
    }

    // 2. Unified indices (Clase) & default Proveedor & Diccionario & ListaPrecio (insumos).
    let mut class_map: HashMap<String, (String, i32)> = HashMap::default();
    let mut class_refs = Vec::new();
    for inp in &file.inputs {
        let idx_code = inp.index.as_deref().unwrap_or("39").trim();
        let idx_code = if idx_code.is_empty() { "39" } else { idx_code };
        if !class_map.contains_key(idx_code) {
            let cl_id = format!("CL{:010}", class_map.len() + 1);
            let oid = b.alloc_id();
            emit_clase(&mut b, oid, &cl_id, &format!("Índice {idx_code}"), idx_code);
            class_map.insert(idx_code.to_owned(), (cl_id, oid));
            class_refs.push(oid);
        }
    }
    if class_map.is_empty() {
        let oid = b.alloc_id();
        emit_clase(&mut b, oid, "CL0000000001", "Índice general", "39");
        class_map.insert("39".into(), ("CL0000000001".into(), oid));
        class_refs.push(oid);
    }

    let prov_oid = b.alloc_id();
    emit_proveedor(&mut b, prov_oid, "SC0000000001", "SIN CLASIFICAR", "001");

    struct InputEntry {
        lp_id: String,
        lp_oid: i32,
        tc_id: &'static str,
        unit_code: String,
        unit_oid: i32,
        price: f64,
        percent: bool,
    }

    let mut dict_refs = Vec::with_capacity(file.inputs.len());
    let mut lp_refs = Vec::with_capacity(file.inputs.len());
    let mut input_map: HashMap<String, InputEntry> = HashMap::with_capacity_and_hasher(file.inputs.len(), Default::default());
    let mut utc_seen: HashSet<(String, &'static str)> = HashSet::default();
    let mut utc_refs = Vec::new();
    let today_delphin = file.project.start_date.as_deref().map(delphin_date).unwrap_or_else(|| "01/01/2026".to_owned());

    for (i, inp) in file.inputs.iter().enumerate() {
        let unit_key = if inp.unit.trim().is_empty() { "und" } else { inp.unit.trim() };
        let (unit_code, unit_oid) = unit_ids[unit_key].clone();
        let tc = tipo_costo_id(&inp.kind);
        let idx_code = inp.index.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("39");
        let cl_id = class_map[idx_code].0.clone();

        let el_id = format!("EL{:010}", i + 1);
        let dict_oid = b.alloc_id();
        emit_diccionario(&mut b, dict_oid, &el_id, &inp.name, idx_code);
        dict_refs.push(dict_oid);

        let lp_id = format!("LP{:010}", i + 1);
        let lp_code = format!("{:04}", (i + 1) % 10000);
        let lp_oid = b.alloc_id();
        emit_lista_precio(&mut b, lp_oid, &lp_id, &inp.name, rounded(inp.price, 2), &unit_code, unit_oid, &today_delphin, &cl_id, "SC0000000001", idx_code, "001", &lp_code, tc, &el_id, dict_oid);
        lp_refs.push(lp_oid);
        input_map.insert(inp.name.clone(), InputEntry { lp_id, lp_oid, tc_id: tc, unit_code: unit_code.clone(), unit_oid, price: inp.price, percent: is_percent(unit_key) });

        if utc_seen.insert((unit_code.clone(), tc)) {
            let utc_oid = b.alloc_id();
            emit_unidad_tipo_costo(&mut b, utc_oid, &unit_code, tc);
            utc_refs.push(utc_oid);
        }
    }

    // 3. Project metadata entities (Infraestructura, Propietario, Ubicación).
    let infra_oid = b.alloc_id();
    emit_simple_2(&mut b, infra_oid, "Delphin.Entidades.Infraestructura", "IN0000000001", "OBRAS CIVILES");

    let prop_oid = file.project.client.as_deref().filter(|s| !s.trim().is_empty()).map(|client| {
        let oid = b.alloc_id();
        emit_simple_2(&mut b, oid, "Delphin.Entidades.Propietario", "PT0000000001", client.trim());
        oid
    });
    let dept_oid = file.project.department.as_deref().filter(|s| !s.trim().is_empty()).map(|d| {
        let oid = b.alloc_id();
        emit_simple_2(&mut b, oid, "Delphin.Entidades.Departamento", "01", d.trim());
        oid
    });
    let prov_geo_oid = file.project.province.as_deref().filter(|s| !s.trim().is_empty()).map(|p| {
        let oid = b.alloc_id();
        emit_simple_3(&mut b, oid, "Delphin.Entidades.Provincia", "id_departamento", "0101", p.trim(), "01");
        oid
    });
    let dist_oid = file.project.district.as_deref().filter(|s| !s.trim().is_empty()).map(|d| {
        let oid = b.alloc_id();
        emit_simple_3(&mut b, oid, "Delphin.Entidades.Distrito", "id_provincia", "010101", d.trim(), "0101");
        oid
    });
    let loc_oid = file.project.address.as_deref().filter(|s| !s.trim().is_empty()).map(|l| {
        let oid = b.alloc_id();
        emit_simple_3(&mut b, oid, "Delphin.Entidades.Localidad", "id_distrito", "01010101", l.trim(), "010101");
        oid
    });

    // 4. Schedule helpers: compute start/finish/days for every leaf item.
    let project_start_iso = file.project.start_date.clone().unwrap_or_else(|| "2026-01-05".to_owned());
    let week = file.schedule.as_ref().map_or(0b011_1111, |s| s.week);
    let holidays = file.schedule.as_ref().map_or(&[][..], |s| s.holidays.as_slice());
    let cal = Calendar::new(week, holidays);
    let task_by_code: HashMap<&str, &TaskInfo> = file.schedule.as_ref().map_or_else(HashMap::default, |s| s.tasks.iter().map(|t| (t.item.as_str(), t)).collect());

    let mut leaf_dates: HashMap<String, (String, String, u32, f32)> = HashMap::default();
    let mut min_start = project_start_iso.clone();
    let mut max_finish = project_start_iso.clone();
    for item in file.items.iter().filter(|i| !i.title) {
        let t = task_by_code.get(item.code.as_str()).copied();
        let qty = metrado_total(item);
        let dur = t.and_then(|t| t.days).unwrap_or_else(|| {
            if qty > 0. && item.productivity > 0. {
                let crews = t.and_then(|t| t.crews).unwrap_or(1.).max(0.01);
                ((qty / (item.productivity * crews)) - 1e-9).ceil().max(1.) as u32
            } else {
                1
            }
        });
        let start = t.and_then(|t| t.start.clone()).unwrap_or_else(|| project_start_iso.clone());
        let finish = cal.finish(&start, dur);
        let progress = t.map_or(0.0_f32, |t| t.progress as f32);
        if start < min_start {
            min_start = start.clone();
        }
        if finish > max_finish {
            max_finish = finish.clone();
        }
        leaf_dates.insert(item.code.clone(), (start, finish, dur, progress));
    }

    // 5. Build tree structure from `file.items` (titles and partidas).
    let proyecto_oid = b.alloc_id();
    let pres_oid = b.alloc_id();
    let pres_id = "PP0000000001";
    let proj_id = "PR0000000001";

    // Compute leaf partial costs and propagate sums up to titles.
    let mut item_partials: Vec<f64> = Vec::with_capacity(file.items.len());
    let mut direct_cost = 0.0_f64;
    for item in &file.items {
        if item.title {
            item_partials.push(0.0);
        } else {
            let cu = costs.unit.get(&(item.code.clone(), false)).copied().unwrap_or(0.0);
            let qty = metrado_total(item);
            let partial = rounded(qty * cu, 2);
            direct_cost = rounded(direct_cost + partial, 2);
            item_partials.push(partial);
        }
    }

    // Build parent -> children index list based on hierarchical item codes.
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); file.items.len()];
    let mut roots: Vec<usize> = Vec::new();
    let mut code_to_idx: HashMap<&str, usize> = HashMap::default();
    for (idx, item) in file.items.iter().enumerate() {
        code_to_idx.insert(item.code.as_str(), idx);
    }
    for (idx, item) in file.items.iter().enumerate() {
        let parent = parent_code(&item.code).and_then(|p| code_to_idx.get(p).copied());
        match parent {
            Some(p) if p != idx => children[p].push(idx),
            _ => roots.push(idx),
        }
    }

    // Bottom-up title partial sums.
    let mut title_sums = item_partials.clone();
    fn sum_node(idx: usize, children: &[Vec<usize>], sums: &mut [f64], items: &[ItemInfo]) -> f64 {
        if !items[idx].title {
            return sums[idx];
        }
        let mut s = 0.0;
        for &c in &children[idx] {
            s = rounded(s + sum_node(c, children, sums, items), 2);
        }
        sums[idx] = s;
        s
    }
    for &r in &roots {
        sum_node(r, &children, &mut title_sums, &file.items);
    }

    // Index ACU and subpartida rows by owner `(code_or_name, is_subitem)`.
    let mut acus_by_owner: HashMap<(&str, bool), Vec<usize>> = HashMap::default();
    for (at, row) in file.acus.iter().enumerate() {
        acus_by_owner.entry((row.item.as_str(), row.subitem)).or_default().push(at);
    }
    let mut subs_by_owner: HashMap<(&str, bool), Vec<usize>> = HashMap::default();
    for (at, row) in file.subs.iter().enumerate() {
        subs_by_owner.entry((row.item.as_str(), row.subitem)).or_default().push(at);
    }
    let subitems_by_name: HashMap<&str, &metra_backup::metra_files::SubitemInfo> =
        file.subitems.iter().map(|s| (s.name.as_str(), s)).collect();
    let items_by_code: HashMap<&str, &ItemInfo> =
        file.items.iter().map(|i| (i.code.as_str(), i)).collect();

    // Emit CostoUnitario tree (post-order children lists, each node gets its own object_id).
    let item_oids: Vec<i32> = (0..file.items.len()).map(|_| b.alloc_id()).collect();
    let mut written = DprjWritten { inputs: file.inputs.len(), ..Default::default() };
    let mut counters = Counters::default();

    struct TreeCtx<'a> {
        file: &'a ProjectFile,
        costs: &'a costos::Costs,
        children: &'a [Vec<usize>],
        title_sums: &'a [f64],
        item_oids: &'a [i32],
        acus_by_owner: &'a HashMap<(&'a str, bool), Vec<usize>>,
        subs_by_owner: &'a HashMap<(&'a str, bool), Vec<usize>>,
        subitems_by_name: &'a HashMap<&'a str, &'a metra_backup::metra_files::SubitemInfo>,
        items_by_code: &'a HashMap<&'a str, &'a ItemInfo>,
        unit_ids: &'a HashMap<String, (String, i32)>,
        input_map: &'a HashMap<String, InputEntry>,
        leaf_dates: &'a HashMap<String, (String, String, u32, f32)>,
        pres_oid: i32,
        pres_id: &'a str,
        today: &'a str,
        project_start: &'a str,
    }

    let ctx = TreeCtx {
        file,
        costs: &costs,
        children: &children,
        title_sums: &title_sums,
        item_oids: &item_oids,
        acus_by_owner: &acus_by_owner,
        subs_by_owner: &subs_by_owner,
        subitems_by_name: &subitems_by_name,
        items_by_code: &items_by_code,
        unit_ids: &unit_ids,
        input_map: &input_map,
        leaf_dates: &leaf_dates,
        pres_oid,
        pres_id,
        today: &today_delphin,
        project_start: &project_start_iso,
    };

    fn emit_tree_node(idx: usize, pos_in_parent: usize, ctx: &TreeCtx<'_>, b: &mut Builder, counters: &mut Counters, written: &mut DprjWritten) {
        let item = &ctx.file.items[idx];
        let oid = ctx.item_oids[idx];
        counters.cu += 1;
        let cu_id = format!("CU{:010}", counters.cu);

        // Emit children first so Subcostos references valid object_ids.
        let mut child_oids = Vec::with_capacity(ctx.children[idx].len());
        for (pos, &c_idx) in ctx.children[idx].iter().enumerate() {
            emit_tree_node(c_idx, pos, ctx, b, counters, written);
            child_oids.push(ctx.item_oids[c_idx]);
        }

        let subcostos_oid = b.add_generic_list("Delphin.Entidades.CostoUnitario", LIB_ENTITIES, &child_oids);
        let metrados_oid = b.add_persistent_list("Delphin.Entidades.Metrado", LIB_ENTITIES, &[]);
        let deps_oid = b.add_persistent_list("Delphin.Entidades.DbDependencia", LIB_ENTITIES, &[]);
        let resps_oid = b.add_persistent_list("Delphin.Entidades.TareaResponsable", LIB_ENTITIES, &[]);

        if item.title {
            written.titles += 1;
            let subtotales_oid = b.add_generic_list("Delphin.Entidades.SubtotalCosto", LIB_ENTITIES, &[]);
            let progs_oid = b.add_persistent_list("Delphin.Entidades.ProgramacionCosto", LIB_ENTITIES, &[]);
            emit_costo_unitario(
                b,
                CostoUnitarioArgs {
                    oid,
                    cu_id: &cu_id,
                    name: &item.name,
                    unit_code: None,
                    unit_oid: None,
                    date_str: ctx.today,
                    code: &item.code,
                    position: pos_in_parent as i64,
                    unit_cost: 0.0,
                    quantity: 0.0,
                    partial: ctx.title_sums[idx],
                    hours: 8.0,
                    productivity: 1.0,
                    start_ticks: iso_to_dotnet_ticks(ctx.project_start),
                    end_ticks: iso_to_dotnet_ticks(ctx.project_start),
                    duration: 0,
                    progress: 0.0,
                    pres_id: ctx.pres_id,
                    pres_oid: ctx.pres_oid,
                    subtotales_oid,
                    progs_oid,
                    metrados_oid,
                    deps_oid,
                    subcostos_oid,
                    resps_oid,
                },
            );
        } else {
            written.items += 1;
            let unit_key = if item.unit.trim().is_empty() { "und" } else { item.unit.trim() };
            let (unit_code, unit_oid) = ctx.unit_ids[unit_key].clone();
            let cu = ctx.costs.unit.get(&(item.code.clone(), false)).copied().unwrap_or(0.0);
            let qty = metrado_total(item);
            let partial = ctx.title_sums[idx];
            let hours = if item.hours > 0. { item.hours } else { 8.0 };
            let prod = if item.productivity > 0. { item.productivity } else { 1.0 };

            #[allow(clippy::too_many_arguments)]
            fn emit_analysis_subtotales<'a>(
                b: &mut Builder,
                ctx: &TreeCtx<'a>,
                counters: &mut Counters,
                written: &mut DprjWritten,
                cu_id: &str,
                cu_oid: i32,
                owner_key: &'a str,
                owner_is_subitem: bool,
                hours: f64,
                productivity: f64,
                parent_co: Option<(&str, i32)>,
                factor: f64,
                open: &mut Vec<(&'a str, bool)>,
            ) -> i32 {
                let labor_base = ctx.costs.labor.get(&(owner_key.to_owned(), owner_is_subitem)).copied().unwrap_or(0.0);
                let mut by_tc: [Vec<usize>; 5] = Default::default();
                if let Some(rows) = ctx.acus_by_owner.get(&(owner_key, owner_is_subitem)) {
                    for &at in rows {
                        let row = &ctx.file.acus[at];
                        if let Some(entry) = ctx.input_map.get(&row.input) {
                            let slot = match entry.tc_id {
                                "TC0000000001" => 0,
                                "TC0000000002" => 1,
                                "TC0000000003" => 2,
                                "TC0000000004" => 3,
                                _ => 4,
                            };
                            by_tc[slot].push(at);
                        }
                    }
                }
                let sub_rows = ctx.subs_by_owner.get(&(owner_key, owner_is_subitem)).map(Vec::as_slice).unwrap_or(&[]);

                let mut subtotal_oids = Vec::with_capacity(5);
                for (slot, tc_id) in ["TC0000000001", "TC0000000002", "TC0000000003", "TC0000000004", "TC0000000005"].iter().enumerate() {
                    counters.su += 1;
                    let su_id = format!("SU{:010}", counters.su);
                    let su_oid = b.alloc_id();
                    let extra_subs = if slot == 4 { sub_rows.len() } else { 0 };
                    let mut comp_oids = Vec::with_capacity(by_tc[slot].len() + extra_subs);
                    let mut su_total = 0.0;

                    for (pos, &at) in by_tc[slot].iter().enumerate() {
                        let row = &ctx.file.acus[at];
                        let (per_unit, row_partial) = ctx.costs.rows[at];
                        let entry = &ctx.input_map[&row.input];
                        let comp_price = if entry.percent { rounded(labor_base, 2) } else { rounded(entry.price, 2) };
                        counters.co += 1;
                        let co_id = format!("CO{:010}", counters.co);
                        let co_oid = b.alloc_id();
                        let empty_sub = b.add_generic_list("Delphin.Entidades.SubtotalCosto", LIB_ENTITIES, &[]);
                        emit_composicion_costo(
                            b,
                            ComposicionArgs {
                                oid: co_oid,
                                su_oid,
                                su_id: &su_id,
                                lp: Some((&entry.lp_id, entry.lp_oid)),
                                subtotales_oid: empty_sub,
                                co_id: &co_id,
                                name: &row.input,
                                crew: row.crew,
                                unit_code: &entry.unit_code,
                                unit_oid: entry.unit_oid,
                                hours,
                                quantity: per_unit,
                                price: comp_price,
                                partial: row_partial,
                                percent: entry.percent,
                                position: pos as i32,
                                productivity,
                                waste: row.waste,
                                tipo_rendimiento: None,
                            },
                        );
                        comp_oids.push(co_oid);
                        su_total = rounded(su_total + row_partial, 2);
                        written.rows += 1;
                    }

                    // Slot 4 (TC0000000005 = SUB-PARTIDAS): emit nested ComposicionCosto + 5 SubtotalCosto.
                    if slot == 4 {
                        let base_pos = by_tc[slot].len();
                        for (s_pos, &sub_at) in sub_rows.iter().enumerate() {
                            let srow = &ctx.file.subs[sub_at];
                            let (sub_name, sub_unit_raw, sub_hours, sub_prod) = if srow.sub_is_subitem {
                                match ctx.subitems_by_name.get(srow.sub.as_str()) {
                                    Some(sub) => (
                                        sub.name.as_str(),
                                        sub.unit.as_str(),
                                        if sub.hours > 0. { sub.hours } else { 8.0 },
                                        if sub.productivity > 0. { sub.productivity } else { 1.0 },
                                    ),
                                    None => (srow.sub.as_str(), "und", 8.0, 1.0),
                                }
                            } else {
                                match ctx.items_by_code.get(srow.sub.as_str()) {
                                    Some(it) => (
                                        it.name.as_str(),
                                        it.unit.as_str(),
                                        if it.hours > 0. { it.hours } else { 8.0 },
                                        if it.productivity > 0. { it.productivity } else { 1.0 },
                                    ),
                                    None => (srow.sub.as_str(), "und", 8.0, 1.0),
                                }
                            };
                            let sub_unit_key = if sub_unit_raw.trim().is_empty() { "und" } else { sub_unit_raw.trim() };
                            let (sub_unit_code, sub_unit_oid) = ctx.unit_ids.get(sub_unit_key).or_else(|| ctx.unit_ids.get("und")).map(|(c, o)| (c.as_str(), *o)).unwrap_or(("UN0000000001", 0));
                            let sub_unit_cost = ctx.costs.unit.get(&(srow.sub.clone(), srow.sub_is_subitem)).copied().unwrap_or(0.0);
                            let sub_qty = rounded(srow.quantity, 4);
                            let sub_partial = ctx.costs.subs.get(sub_at).copied().unwrap_or(0.0);

                            counters.co += 1;
                            let co_id = format!("CO{:010}", counters.co);
                            let co_oid = b.alloc_id();

                            let target_key = (srow.sub.as_str(), srow.sub_is_subitem);
                            let nested_subtotales_oid = if !open.contains(&target_key) {
                                open.push(target_key);
                                let list_oid = emit_analysis_subtotales(
                                    b,
                                    ctx,
                                    counters,
                                    written,
                                    cu_id,
                                    cu_oid,
                                    srow.sub.as_str(),
                                    srow.sub_is_subitem,
                                    sub_hours,
                                    sub_prod,
                                    Some((&co_id, co_oid)),
                                    sub_qty,
                                    open,
                                );
                                open.pop();
                                list_oid
                            } else {
                                b.add_generic_list("Delphin.Entidades.SubtotalCosto", LIB_ENTITIES, &[])
                            };

                            emit_composicion_costo(
                                b,
                                ComposicionArgs {
                                    oid: co_oid,
                                    su_oid,
                                    su_id: &su_id,
                                    lp: None,
                                    subtotales_oid: nested_subtotales_oid,
                                    co_id: &co_id,
                                    name: sub_name,
                                    crew: 0.0,
                                    unit_code: sub_unit_code,
                                    unit_oid: sub_unit_oid,
                                    hours: sub_hours,
                                    quantity: sub_qty,
                                    price: rounded(sub_unit_cost, 2),
                                    partial: sub_partial,
                                    percent: false,
                                    position: (base_pos + s_pos) as i32,
                                    productivity: sub_prod,
                                    waste: srow.waste,
                                    tipo_rendimiento: Some("D"),
                                },
                            );
                            comp_oids.push(co_oid);
                            su_total = rounded(su_total + sub_partial, 2);
                            written.rows += 1;
                        }
                    }

                    let comps_list_oid = b.add_persistent_list("Delphin.Entidades.ComposicionCosto", LIB_ENTITIES, &comp_oids);
                    emit_subtotal_costo(b, su_oid, cu_id, cu_oid, comps_list_oid, &su_id, tc_id, su_total, parent_co, factor);
                    subtotal_oids.push(su_oid);
                }
                b.add_generic_list("Delphin.Entidades.SubtotalCosto", LIB_ENTITIES, &subtotal_oids)
            }

            let mut open = vec![(item.code.as_str(), false)];
            let subtotales_oid = emit_analysis_subtotales(b, ctx, counters, written, &cu_id, oid, item.code.as_str(), false, hours, prod, None, 1.0, &mut open);

            let (start_iso, finish_iso, dur, progress) = ctx.leaf_dates.get(&item.code).cloned().unwrap_or_else(|| (ctx.project_start.to_owned(), ctx.project_start.to_owned(), 1, 0.0));
            let start_ticks = iso_to_dotnet_ticks(&start_iso);
            let end_ticks = iso_to_dotnet_ticks(&finish_iso);
            counters.pg += 1;
            let pg_id = format!("PG{:010}", counters.pg);
            let pg_oid = b.alloc_id();
            emit_programacion_costo(b, pg_oid, &cu_id, oid, &pg_id, start_ticks, end_ticks, dur as i32, qty, progress);
            written.tasks += 1;
            let progs_oid = b.add_persistent_list("Delphin.Entidades.ProgramacionCosto", LIB_ENTITIES, &[pg_oid]);

            emit_costo_unitario(
                b,
                CostoUnitarioArgs {
                    oid,
                    cu_id: &cu_id,
                    name: &item.name,
                    unit_code: Some(&unit_code),
                    unit_oid: Some(unit_oid),
                    date_str: ctx.today,
                    code: &item.code,
                    position: pos_in_parent as i64,
                    unit_cost: cu,
                    quantity: qty,
                    partial,
                    hours: if item.hours > 0. { item.hours } else { 8.0 },
                    productivity: if item.productivity > 0. { item.productivity } else { 1.0 },
                    start_ticks,
                    end_ticks,
                    duration: dur as i32,
                    progress,
                    pres_id: ctx.pres_id,
                    pres_oid: ctx.pres_oid,
                    subtotales_oid,
                    progs_oid,
                    metrados_oid,
                    deps_oid,
                    subcostos_oid,
                    resps_oid,
                },
            );
        }
    }

    let mut root_oids = Vec::with_capacity(roots.len());
    for (pos, &r) in roots.iter().enumerate() {
        emit_tree_node(r, pos, &ctx, &mut b, &mut counters, &mut written);
        root_oids.push(item_oids[r]);
    }
    let costos_list_oid = b.add_generic_list("Delphin.Entidades.CostoUnitario", LIB_ENTITIES, &root_oids);

    // 6. Footer (TituloPie)
    let mut pie_oids = Vec::with_capacity(file.footer.len());
    let mut running_total = direct_cost;
    let mut pie_values: HashMap<String, f64> = HashMap::default();
    pie_values.insert("costo_directo".into(), direct_cost);
    pie_values.insert("cd".into(), direct_cost);
    let (mut pct_gg, mut pct_ut, mut pct_igv) = (0.0, 0.0, 0.0);
    let (mut mto_gg, mut mto_ut, mut mto_igv) = (0.0, 0.0, 0.0);

    for (pos, line) in file.footer.iter().enumerate() {
        let slug = slug_clave(&line.alias, &line.name, pos);
        let clave = format!("user_{slug}");
        let (tipo, formula, pct, amount) = match line.method.as_str() {
            "percent" | "percentage" => {
                let base = if line.formula.trim().is_empty() { direct_cost } else { eval_simple_formula(&line.formula, &pie_values, direct_cost) };
                let amt = rounded(base * line.value / 100.0, 2);
                if line.formula.trim().is_empty() || line.formula.trim().eq_ignore_ascii_case("cd") {
                    ("C", String::new(), line.value, amt)
                } else {
                    ("X", to_delphin_formula(&line.formula, &file.footer), line.value, amt)
                }
            }
            "manual" | "fixed" | "amount" => ("V", String::new(), 0.0, rounded(line.value, 2)),
            _ => {
                let amt = rounded(eval_simple_formula(&line.formula, &pie_values, running_total), 2);
                ("F", to_delphin_formula(&line.formula, &file.footer), 0.0, amt)
            }
        };
        let lower_name = line.name.to_lowercase();
        if lower_name.contains("gasto") {
            pct_gg = pct;
            mto_gg = amount;
        } else if lower_name.contains("utilidad") {
            pct_ut = pct;
            mto_ut = amount;
        } else if lower_name.contains("igv") || lower_name.contains("impuesto") {
            pct_igv = pct;
            mto_igv = amount;
        }
        pie_values.insert(line.alias.to_lowercase(), amount);
        pie_values.insert(clave.clone(), amount);
        running_total = amount;

        let pie_oid = b.alloc_id();
        emit_titulo_pie(&mut b, pie_oid, (pos + 1) as i64, amount, &line.name, &formula, (pos + 2) as i16, pres_id, tipo, pct, &clave);
        pie_oids.push(pie_oid);
        written.footer += 1;
    }

    let titulos_pie_oid = b.add_persistent_list("Delphin.Entidades.TituloPie", LIB_ENTITIES, &pie_oids);
    let titulos_indice_oid = b.add_generic_list("Delphin.Entidades.TituloIndice", LIB_ENTITIES, &[]);
    let titulos_gasto_oid = b.add_generic_list("Delphin.Entidades.TituloGasto", LIB_ENTITIES, &[]);

    let pres_start = iso_to_dotnet_ticks(&min_start);
    let pres_end = iso_to_dotnet_ticks(&max_finish);
    let pres_dur = cal.length(&min_start, &max_finish).max(1) as i32;

    emit_presupuesto(
        &mut b,
        PresupuestoArgs {
            oid: pres_oid,
            id: pres_id,
            name: &file.project.name,
            direct_cost,
            mto_gg,
            mto_igv,
            mto_ut,
            pct_gg,
            pct_igv,
            pct_ut,
            total: running_total,
            proj_id,
            titulos_indice_oid,
            titulos_gasto_oid,
            titulos_pie_oid,
            costos_list_oid,
            start_ticks: pres_start,
            end_ticks: pres_end,
            duration: pres_dur,
        },
    );

    // 7. Proyecto
    let presupuestos_oid = b.add_persistent_list("Delphin.Entidades.Presupuesto", LIB_ENTITIES, &[pres_oid]);
    let feriados_oid = b.add_persistent_list("Delphin.Persistence.INonWorkingDay", LIB_PERSISTENCE, &[]);
    let deps_proj_oid = b.add_persistent_list("MyGanttLibrary.GanttChart.ITaskDependency", LIB_GANTT, &[]);
    let (base_year, base_month) = parse_formula_month(file.formula.as_ref());
    let region = file.formula.as_ref().and_then(|f| f.area).unwrap_or(0) as i32;
    let start_str = file.project.start_date.as_deref().map(delphin_date).unwrap_or_else(|| delphin_date(&min_start));
    let end_str = file.project.end_date.as_deref().map(delphin_date).unwrap_or_else(|| delphin_date(&max_finish));
    let term = file.project.term_days.unwrap_or(pres_dur as u32) as i32;

    emit_proyecto(
        &mut b,
        ProyectoArgs {
            oid: proyecto_oid,
            id: proj_id,
            name: &file.project.name,
            has_client: prop_oid.is_some(),
            has_dept: dept_oid.is_some(),
            has_prov: prov_geo_oid.is_some(),
            has_dist: dist_oid.is_some(),
            has_loc: loc_oid.is_some(),
            date_proj: &start_str,
            date_start: &start_str,
            date_end: &end_str,
            term,
            time_unit: &time_unit_code,
            saturday: (week & (1 << 5)) != 0,
            sunday: (week & (1 << 6)) != 0,
            region,
            base_year,
            base_month,
            presupuestos_oid,
            feriados_oid,
            deps_proj_oid,
        },
    );

    // 8. Root ProyectoExport (object_id = 1)
    let insumos_list = b.add_generic_list("Delphin.Entidades.ListaPrecio", LIB_ENTITIES, &lp_refs);
    let unidades_list = b.add_persistent_list("Delphin.Entidades.Unidad", LIB_ENTITIES, &unit_refs);
    let indices_list = b.add_generic_list("Delphin.Entidades.Clase", LIB_ENTITIES, &class_refs);
    let proveedores_list = b.add_generic_list("Delphin.Entidades.Proveedor", LIB_ENTITIES, &[prov_oid]);
    let utcs_list = b.add_persistent_list("Delphin.Entidades.UnidadTipoCosto", LIB_ENTITIES, &utc_refs);
    let dicts_list = b.add_persistent_list("Delphin.Entidades.Diccionario", LIB_ENTITIES, &dict_refs);

    emit_proyecto_export(
        &mut b,
        root_id,
        insumos_list,
        unidades_list,
        indices_list,
        proveedores_list,
        utcs_list,
        dicts_list,
        proyecto_oid,
        infra_oid,
        prop_oid,
        dept_oid,
        prov_geo_oid,
        dist_oid,
        loc_oid,
    );

    let stream = b.finish(root_id);
    written.notes = notes;
    (stream.encode(), written)
}

/// Reads a `.dprj` (MS-NRBF) byte buffer back into a Metra [`ProjectFile`] (for verification and
#[cfg(test)]
mod tests {
    use super::*;
    use crate::delphin::{read::Delphin, to_metra};

    #[test]
    fn metra_round_trips_through_dprj_with_exact_costs_and_schedule() {
        let original = ProjectFile {
            app: "test".into(),
            project: ProjectInfo {
                name: "Puente Peatonal".into(),
                client: Some("Municipalidad".into()),
                department: Some("AMAZONAS".into()),
                province: Some("CHACHAPOYAS".into()),
                district: Some("BALSAS".into()),
                address: Some("Anexo Norte".into()),
                start_date: Some("2026-03-02".into()),
                end_date: Some("2026-03-20".into()),
                term_days: Some(19),
                ..Default::default()
            },
            formula: Some(FormulaInfo { area: Some(2), month: Some("2026-03".into()) }),
            inputs: vec![
                InputInfo { name: "Operario".into(), unit: "hh".into(), kind: "labor".into(), price: 25.0, index: Some("47".into()) },
                InputInfo { name: "Cemento Portland".into(), unit: "bls".into(), kind: "material".into(), price: 28.0, index: Some("21".into()) },
                InputInfo { name: "Herramientas manuales".into(), unit: "%mo".into(), kind: "equipment".into(), price: 0.0, index: Some("37".into()) },
            ],
            items: vec![
                ItemInfo { code: "01".into(), name: "OBRAS PRELIMINARES".into(), title: true, ..Default::default() },
                ItemInfo {
                    code: "01.01".into(),
                    name: "Concreto f'c=210 kg/cm2".into(),
                    unit: "m3".into(),
                    title: false,
                    productivity: 10.0,
                    hours: 8.0,
                    quantities: vec![MeasureInfo { description: "Zapata".into(), times: 1.0, count: 20.0, ..Default::default() }],
                    ..Default::default()
                },
            ],
            acus: vec![
                AcuInfo { item: "01.01".into(), subitem: false, input: "Operario".into(), quantity: 0.8, crew: 1.0, waste: 0.0 },
                AcuInfo { item: "01.01".into(), subitem: false, input: "Cemento Portland".into(), quantity: 9.5, crew: 0.0, waste: 0.0 },
                AcuInfo { item: "01.01".into(), subitem: false, input: "Herramientas manuales".into(), quantity: 3.0, crew: 0.0, waste: 0.0 },
            ],
            footer: vec![
                FooterInfo { alias: "GG".into(), name: "Gastos Generales".into(), method: "percent".into(), value: 10.0, formula: String::new(), highlight: false, index: None },
                FooterInfo { alias: "UT".into(), name: "Utilidad".into(), method: "percent".into(), value: 8.0, formula: String::new(), highlight: false, index: None },
            ],
            schedule: Some(ScheduleInfo {
                week: 0b011_1111,
                holidays: Vec::new(),
                tasks: vec![TaskInfo { item: "01.01".into(), days: Some(4), crews: None, links: Vec::new(), start: Some("2026-03-04".into()), progress: 25.0 }],
                ..Default::default()
            }),
            ..Default::default()
        };

        let (bytes, written) = encode(&original);
        assert_eq!(written.titles, 1);
        assert_eq!(written.items, 1);
        assert_eq!(written.inputs, 3);
        assert_eq!(written.rows, 3);
        assert_eq!(written.footer, 2);
        assert_eq!(written.tasks, 1);
        assert!(written.notes.is_empty(), "unexpected notes: {:?}", written.notes);

        // Must parse cleanly as strict NRBF and round-trip back to Metra with identical costs & schedule.
        let back = read_to_metra(&bytes).expect("read back .dprj");
        assert_eq!(back.project.name, original.project.name);
        assert_eq!(back.project.client, original.project.client);
        assert_eq!(back.items.len(), 2);
        assert!(back.items[0].title);
        assert_eq!(back.items[1].code, "01.01");
        assert_eq!(back.inputs.len(), 3);
        assert_eq!(back.acus.len(), 3);
        assert_eq!(back.footer.len(), 2);

        let orig_costs = costos::of(&original);
        let back_costs = costos::of(&back);
        assert_eq!(back_costs.unit.get(&("01.01".into(), false)), orig_costs.unit.get(&("01.01".into(), false)));

        let sched = back.schedule.as_ref().expect("schedule preserved");
        assert_eq!(sched.week, 0b011_1111);
        assert_eq!(sched.tasks[0].days, Some(4));
        assert_eq!(sched.tasks[0].start.as_deref(), Some("2026-03-04"));
        assert!((sched.tasks[0].progress - 25.0).abs() < 1e-3);
    }

    #[test]
    fn sqlite_to_metra_to_dprj_round_trips_real_project() {
        let sqlite_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../ejemplos/IMAZA 26-06-2026.sqlite");
        if !sqlite_path.exists() {
            return;
        }
        let base = Delphin::open(&sqlite_path).expect("open sqlite");
        let budgets = base.budgets().expect("budgets");
        let target = budgets.iter().find(|b| b.name.contains("VIRGEN DE LAS MERCEDES")).expect("find sample project in sqlite");
        let source = base.read(target).expect("read project from sqlite");
        let (metra_file, _) = to_metra::convert(&source);
        let (dprj_bytes, written) = encode(&metra_file);
        assert_eq!(written.titles, 76);
        assert_eq!(written.items, 168);

        let back = read_to_metra(&dprj_bytes).expect("read back real .dprj");
        assert_eq!(back.items.len(), metra_file.items.len());
        let orig_costs = costos::of(&metra_file);
        let back_costs = costos::of(&back);
        let mut diffs = 0usize;
        for (k, v) in &orig_costs.unit {
            if !k.1 {
                let bv = back_costs.unit.get(k).copied().unwrap_or(0.0);
                if (v - bv).abs() > 0.02 {
                    diffs += 1;
                }
            }
        }
        assert_eq!(diffs, 0, "all 168 partida unit costs must match after SQLite -> Metra -> .dprj -> Metra");
    }
}
