//! `.dprj` reader (`read_to_metra`) for Delphin Express project import and verification.

use std::collections::{HashMap, HashSet};

use metra_backup::metra_files::{AcuInfo, FooterInfo, FormulaInfo, InputInfo, ItemInfo, MeasureInfo, ProjectFile, ProjectInfo, ScheduleInfo, TaskInfo};

use super::helpers::{dotnet_ticks_to_iso, metra_kind_of};
use crate::delphin::nrbf::{ArrayData, ArrayItem, GraphIndex, NrbfStream, Primitive, Record, Value};
use crate::fechas::iso_date;

pub fn read_to_metra(bytes: &[u8]) -> Result<ProjectFile, String> {
    let stream = NrbfStream::parse(bytes).map_err(|e| format!("no se pudo leer el archivo .dprj: {e}"))?;
    let idx = stream.index();
    let root = idx.objects.get(&stream.root_id).copied().ok_or("el .dprj no tiene objeto raíz")?;
    if idx.class_name(root) != Some("Delphin.Entidades.ProyectoExport") {
        return Err(format!("el objeto raíz no es ProyectoExport (es {:?})", idx.class_name(root)));
    }

    let proj_rec = idx.field(root, "proyecto").and_then(|v| idx.resolve_record(v)).ok_or("falta proyecto en ProyectoExport")?;
    let mut file = ProjectFile { app: env!("CARGO_PKG_VERSION").into(), ..Default::default() };

    file.project = ProjectInfo {
        name: str_field(&idx, proj_rec, "nombre_proyecto").unwrap_or_default().trim().to_owned(),
        project_name: None,
        client: idx.field(root, "propietario").and_then(|v| idx.resolve_record(v)).and_then(|r| str_field(&idx, r, "descripcion")).map(str::to_owned),
        department: idx.field(root, "departamento").and_then(|v| idx.resolve_record(v)).and_then(|r| str_field(&idx, r, "descripcion")).map(str::to_owned),
        province: idx.field(root, "provincia").and_then(|v| idx.resolve_record(v)).and_then(|r| str_field(&idx, r, "descripcion")).map(str::to_owned),
        district: idx.field(root, "distrito").and_then(|v| idx.resolve_record(v)).and_then(|r| str_field(&idx, r, "descripcion")).map(str::to_owned),
        address: idx.field(root, "localidad").and_then(|v| idx.resolve_record(v)).and_then(|r| str_field(&idx, r, "descripcion")).map(str::to_owned),
        start_date: str_field(&idx, proj_rec, "fecha_inicio").and_then(iso_date),
        end_date: str_field(&idx, proj_rec, "fecha_fin").and_then(iso_date),
        status: None,
        term_days: int_field(&idx, proj_rec, "duracion").and_then(|v| (v > 0).then_some(v as u32)),
        elaboration_date: None,
    };

    let region = int_field(&idx, proj_rec, "numero_region").unwrap_or(0);
    let base_year = int_field(&idx, proj_rec, "anio_base").unwrap_or(0);
    let base_month = int_field(&idx, proj_rec, "mes_base").unwrap_or(0);
    if region > 0 || (base_year > 0 && base_month > 0) {
        file.formula = Some(FormulaInfo {
            area: (region > 0).then_some(region),
            month: (base_year > 0 && (1..=12).contains(&base_month)).then(|| format!("{base_year:04}-{base_month:02}")),
        });
    }

    // Units lookup by id_unidad.
    let mut unit_by_id: HashMap<&str, &str> = HashMap::new();
    for u in list_records(&idx, idx.field(root, "unidades")) {
        if let (Some(id), Some(desc)) = (str_field(&idx, u, "id_unidad"), str_field(&idx, u, "descripcion_unidad")) {
            unit_by_id.insert(id, desc);
        }
    }

    // Read inputs from ProyectoExport.insumos.
    let mut seen_inputs: HashSet<String> = HashSet::new();
    for lp in list_records(&idx, idx.field(root, "insumos")) {
        let Some(name) = str_field(&idx, lp, "descripcion_listaprecio") else { continue };
        if !seen_inputs.insert(name.to_owned()) {
            continue;
        }
        let unit = idx
            .field(lp, "unidad_export")
            .and_then(|v| idx.resolve_record(v))
            .and_then(|u| str_field(&idx, u, "descripcion_unidad"))
            .or_else(|| str_field(&idx, lp, "id_unidad").and_then(|id| unit_by_id.get(id).copied()))
            .unwrap_or("und")
            .to_owned();
        let tc = str_field(&idx, lp, "id_tipocosto").unwrap_or("TC0000000002");
        let kind = metra_kind_of(tc).to_owned();
        let price = num_field(&idx, lp, "costo_unitariolista").unwrap_or(0.0);
        let index = str_field(&idx, lp, "codigo_clase").filter(|s| !s.is_empty()).map(str::to_owned);
        file.inputs.push(InputInfo { name: name.to_owned(), unit, kind, price, index });
    }

    // First Presupuesto in Proyecto.Presupuestos.
    let pres_list = list_records(&idx, idx.field(proj_rec, "Presupuestos"));
    let Some(pres_rec) = pres_list.first().copied() else {
        return Ok(file);
    };

    // Walk CostoUnitario tree recursively with cycle protection.
    let mut tasks = Vec::new();
    let mut visited: rustc_hash::FxHashSet<*const Record> = rustc_hash::FxHashSet::default();
    fn walk_cu<'a>(
        rec: &'a Record,
        idx: &GraphIndex<'a>,
        unit_by_id: &HashMap<&'a str, &'a str>,
        file: &mut ProjectFile,
        tasks: &mut Vec<TaskInfo>,
        seen_subitems: &mut rustc_hash::FxHashSet<String>,
        visited: &mut rustc_hash::FxHashSet<*const Record>,
    ) {
        if !visited.insert(std::ptr::from_ref(rec)) {
            return;
        }
        let code = str_field(idx, rec, "numeracion_costo").unwrap_or("").to_owned();
        let name = str_field(idx, rec, "descripcion_costo").unwrap_or("").to_owned();
        let subcostos = list_records(idx, idx.field(rec, "Subcostos"));
        let subtotales = list_records(idx, idx.field(rec, "Subtotales"));
        let unit_opt = idx
            .field(rec, "unidad_export")
            .and_then(|v| idx.resolve_record(v))
            .and_then(|u| str_field(idx, u, "descripcion_unidad"))
            .or_else(|| str_field(idx, rec, "id_unidad").and_then(|id| unit_by_id.get(id).copied()));
        let is_title = unit_opt.is_none() && subtotales.is_empty();

        if is_title {
            file.items.push(ItemInfo { code, name, unit: String::new(), title: true, productivity: 0., hours: 0., specs: String::new(), quantity: 0., quantities: Vec::new(), steel: Vec::new() });
            for child in subcostos {
                walk_cu(child, idx, unit_by_id, file, tasks, seen_subitems, visited);
            }
            visited.remove(&std::ptr::from_ref(rec));
            return;
        }

        let qty = num_field(idx, rec, "cantidad").unwrap_or(0.0);
        let productivity = num_field(idx, rec, "productividad").unwrap_or(1.0);
        let hours = num_field(idx, rec, "magnitud_unidadtiempo").unwrap_or(8.0);
        let quantities = if qty != 0.0 {
            vec![MeasureInfo { description: name.trim().to_lowercase(), times: 1.0, count: qty, length: None, width: None, height: None, formula: None }]
        } else {
            Vec::new()
        };
        file.items.push(ItemInfo { code: code.clone(), name, unit: unit_opt.unwrap_or("und").to_owned(), title: false, productivity, hours, specs: String::new(), quantity: 0., quantities, steel: Vec::new() });

        fn read_subtotales<'a>(
            owner: &str,
            owner_is_subitem: bool,
            subtotales: Vec<&'a Record>,
            idx: &GraphIndex<'a>,
            unit_by_id: &HashMap<&'a str, &'a str>,
            file: &mut ProjectFile,
            seen_subitems: &mut rustc_hash::FxHashSet<String>,
        ) {
            for su in subtotales {
                let tc_id = str_field(idx, su, "id_tipocosto").unwrap_or("");
                for co in list_records(idx, idx.field(su, "Composiciones")) {
                    let Some(comp_name) = str_field(idx, co, "descripcion_composicion") else { continue };
                    let nested = list_records(idx, idx.field(co, "Subtotales"));
                    let has_lp = str_field(idx, co, "id_listaprecio").is_some_and(|s| !s.is_empty());
                    let is_subpart = tc_id == "TC0000000005" || (!has_lp && !nested.is_empty());
                    let quantity = num_field(idx, co, "cantidad_composicion").unwrap_or(0.0);
                    let waste = num_field(idx, co, "porcentaje_desperdicio").unwrap_or(0.0);
                    if is_subpart {
                        let sub_name = comp_name.to_owned();
                        file.subs.push(metra_backup::metra_files::SubInfo {
                            item: owner.to_owned(),
                            subitem: owner_is_subitem,
                            sub: sub_name.clone(),
                            sub_is_subitem: true,
                            quantity,
                            waste,
                        });
                        if seen_subitems.insert(sub_name.clone()) {
                            let unit_code = str_field(idx, co, "id_unidad").unwrap_or("");
                            let unit = unit_by_id.get(unit_code).copied().unwrap_or("und").to_owned();
                            let productivity = num_field(idx, co, "productividad").unwrap_or(1.0);
                            let hours = num_field(idx, co, "magnitud_unidadtiempo").unwrap_or(8.0);
                            file.subitems.push(metra_backup::metra_files::SubitemInfo {
                                name: sub_name.clone(),
                                unit,
                                productivity,
                                hours,
                                specs: String::new(),
                            });
                            if !nested.is_empty() {
                                read_subtotales(&sub_name, true, nested, idx, unit_by_id, file, seen_subitems);
                            }
                        }
                    } else {
                        let crew = num_field(idx, co, "personal_base").unwrap_or(0.0);
                        file.acus.push(AcuInfo {
                            item: owner.to_owned(),
                            subitem: owner_is_subitem,
                            input: comp_name.to_owned(),
                            quantity,
                            crew,
                            waste,
                        });
                    }
                }
            }
        }

        read_subtotales(&code, false, subtotales, idx, unit_by_id, file, seen_subitems);

        let dur = int_field(idx, rec, "duracion").map(|d| d.max(0) as u32);
        let start = datetime_field(idx, rec, "start_date");
        let progress = num_field(idx, rec, "porcentaje_avance").unwrap_or(0.0);
        tasks.push(TaskInfo { item: code, days: dur, crews: None, links: Vec::new(), start, progress });
        visited.remove(&std::ptr::from_ref(rec));
    }

    let mut seen_subitems: rustc_hash::FxHashSet<String> = Default::default();
    for root_cu in list_records(&idx, idx.field(pres_rec, "Costos")) {
        walk_cu(root_cu, &idx, &unit_by_id, &mut file, &mut tasks, &mut seen_subitems, &mut visited);
    }

    // Footer (TituloPie)
    for pie in list_records(&idx, idx.field(pres_rec, "TitulosPie")) {
        let name = str_field(&idx, pie, "descripcion_titulo").unwrap_or("").to_owned();
        let clave = str_field(&idx, pie, "clave").unwrap_or("");
        let alias = clave.strip_prefix("user_").unwrap_or(clave).to_owned();
        let tipo = str_field(&idx, pie, "tipo_titulo").unwrap_or("F");
        let pct = num_field(&idx, pie, "porcentaje_titulo").unwrap_or(0.0);
        let costo = num_field(&idx, pie, "costo_titulo").unwrap_or(0.0);
        let formula = str_field(&idx, pie, "formula").unwrap_or("").to_owned();
        let (method, value) = match tipo {
            "C" | "X" => ("percent".to_owned(), pct),
            "V" => ("manual".to_owned(), costo),
            _ => ("formula".to_owned(), 0.0),
        };
        file.footer.push(FooterInfo { alias, name, method, value, formula, highlight: false, index: None });
    }

    // Schedule
    let sat = str_field(&idx, proj_rec, "trabaja_sabado") == Some("S");
    let sun = str_field(&idx, proj_rec, "trabaja_domingo") == Some("S");
    let week = 0b001_1111 | (u8::from(sat) << 5) | (u8::from(sun) << 6);
    if !tasks.is_empty() {
        file.schedule = Some(ScheduleInfo { week, holidays: Vec::new(), tasks, workers_limit: None, machines_limit: None, crews_limit: None, workers_least: None });
    }

    Ok(file)
}

fn str_field<'a>(idx: &GraphIndex<'a>, rec: &'a Record, name: &str) -> Option<&'a str> {
    idx.field(rec, name).and_then(|v| idx.resolve_string(v))
}

fn num_field(idx: &GraphIndex<'_>, rec: &Record, name: &str) -> Option<f64> {
    match idx.field(rec, name)? {
        Value::Primitive(p) | Value::TypedPrimitive(p) => p.as_f64(),
        _ => None,
    }
}

fn int_field(idx: &GraphIndex<'_>, rec: &Record, name: &str) -> Option<i64> {
    match idx.field(rec, name)? {
        Value::Primitive(Primitive::Int32(v)) => Some(i64::from(*v)),
        Value::Primitive(Primitive::Int64(v)) => Some(*v),
        Value::Primitive(Primitive::Int16(v)) => Some(i64::from(*v)),
        _ => None,
    }
}

fn datetime_field(idx: &GraphIndex<'_>, rec: &Record, name: &str) -> Option<String> {
    match idx.field(rec, name)? {
        Value::Primitive(Primitive::DateTime(ticks)) => dotnet_ticks_to_iso(*ticks),
        _ => None,
    }
}

fn list_records<'a>(idx: &GraphIndex<'a>, val: Option<&'a Value>) -> Vec<&'a Record> {
    let Some(list_rec) = val.and_then(|v| idx.resolve_record(v)) else { return Vec::new() };
    let size = int_field(idx, list_rec, "_size").or_else(|| int_field(idx, list_rec, "List`1+_size")).unwrap_or(0).max(0) as usize;
    let arr_val = idx.field(list_rec, "_items").or_else(|| idx.field(list_rec, "List`1+_items"));
    let Some(arr_rec) = arr_val.and_then(|v| idx.resolve_record(v)) else { return Vec::new() };
    let items = match arr_rec {
        Record::BinaryArray { data: ArrayData::Items(items), .. } | Record::ArraySingleObject { items, .. } => items,
        _ => return Vec::new(),
    };
    let mut out = Vec::with_capacity(size);
    let mut seen = 0usize;
    for item in items {
        if seen >= size {
            break;
        }
        match item {
            ArrayItem::Value(v) => {
                if let Some(r) = idx.resolve_record(v) {
                    out.push(r);
                }
                seen += 1;
            }
            ArrayItem::NullMultiple256(n) => seen += usize::from(*n),
            ArrayItem::NullMultiple(n) => seen += usize::try_from(*n).unwrap_or(0),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delphin::dprj::encode;
    use metra_backup::metra_files::{ProjectInfo, SubInfo, SubitemInfo};

    #[test]
    fn dprj_round_trip_preserves_subpartidas_and_nested_acus() {
        let mut src = ProjectFile {
            project: ProjectInfo {
                name: "Obra Subpartidas".into(),
                elaboration_date: None,
                ..Default::default()
            },
            ..Default::default()
        };
        src.items = vec![
            ItemInfo { code: "01".into(), name: "ESTRUCTURAS".into(), unit: String::new(), title: true, productivity: 0., hours: 0., specs: String::new(), quantity: 0., quantities: Vec::new(), steel: Vec::new() },
            ItemInfo {
                code: "01.01".into(),
                name: "Concreto en columnas".into(),
                unit: "m3".into(),
                title: false,
                productivity: 10.0,
                hours: 8.0,
                specs: String::new(),
                quantity: 0.,
                quantities: vec![MeasureInfo { description: "col".into(), times: 1.0, count: 5.0, length: None, width: None, height: None, formula: None }],
                steel: Vec::new(),
            },
        ];
        src.subitems = vec![SubitemInfo { name: "Preparacion de mezcla".into(), unit: "m3".into(), productivity: 12.0, hours: 8.0, specs: String::new() }];
        src.inputs = vec![
            InputInfo { name: "Cemento Portland I".into(), unit: "bol".into(), kind: "material".into(), price: 30.0, index: Some("21".into()) },
            InputInfo { name: "Peon".into(), unit: "hh".into(), kind: "labor".into(), price: 18.0, index: Some("47".into()) },
        ];
        src.acus = vec![
            AcuInfo { item: "01.01".into(), subitem: false, input: "Peon".into(), quantity: 0.0, crew: 1.0, waste: 0.0 },
            AcuInfo { item: "Preparacion de mezcla".into(), subitem: true, input: "Cemento Portland I".into(), quantity: 9.73, crew: 0.0, waste: 2.0 },
        ];
        src.subs = vec![SubInfo { item: "01.01".into(), subitem: false, sub: "Preparacion de mezcla".into(), sub_is_subitem: true, quantity: 1.05, waste: 0.0 }];

        let src_costs = crate::costos::of(&src);
        let (bytes, _written) = encode(&src);
        let parsed = read_to_metra(&bytes).expect("read dprj");
        assert_eq!(parsed.subitems.len(), 1, "subitem must survive .dprj round-trip");
        assert_eq!(parsed.subitems[0].name, "Preparacion de mezcla");
        assert_eq!(parsed.subs.len(), 1, "sub link must survive .dprj round-trip");
        assert_eq!(parsed.subs[0].item, "01.01");
        assert_eq!(parsed.subs[0].sub, "Preparacion de mezcla");
        assert!((parsed.subs[0].quantity - 1.05).abs() < 1e-4);
        assert!(parsed.acus.iter().any(|a| a.subitem && a.item == "Preparacion de mezcla" && a.input == "Cemento Portland I"));

        let parsed_costs = crate::costos::of(&parsed);
        let orig_cu = src_costs.unit[&("01.01".into(), false)];
        let new_cu = parsed_costs.unit[&("01.01".into(), false)];
        assert!((orig_cu - new_cu).abs() < 0.02, "unit cost mismatch: orig={orig_cu} parsed={new_cu}");
    }
}

