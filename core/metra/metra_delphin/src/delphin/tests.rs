//! The mapping on a small Delphin database the test writes in a temporary folder: two projects,
//! so what belongs to the other one must never be read; and the way back, `.metra` → Delphin.

use std::path::{Path, PathBuf};

use super::sqlite::{SqliteConn as Connection, val_i64, val_str};

use super::from_metra;
use super::read::{Delphin, ReadError, Source};
use super::to_metra::{self, Counts};
use super::verify;
use crate::costos;

const SCHEMA: &str = "
CREATE TABLE proyecto (id_proyecto, id_propietario, nombre_proyecto, id_departamento, id_provincia, id_distrito, id_localidad,
  total_proyecto, es_plantilla, fecha_proyecto, fecha_inicio, fecha_fin, numero_region, mes_base, anio_base,
  trabaja_sabado, trabaja_domingo, id_calendario, id_usuario, duracion);
CREATE TABLE propietario (id_propietario, nombre_propietario);
CREATE TABLE departamento (id_departamento, nombre_departamento);
CREATE TABLE provincia (id_provincia, nombre_provincia, id_departamento);
CREATE TABLE distrito (id_distrito, nombre_distrito, id_provincia);
CREATE TABLE localidad (id_localidad, nombre_localidad, id_distrito);
CREATE TABLE presupuesto (id_presupuesto, nombre_presupuesto, costo_directo, porcentaje_gasto, porcentaje_utilidad, porcentaje_igv,
  total_presupuesto, id_proyecto, posicion_presupuesto, numeracion_presupuesto, porcentaje_supervision, porcentaje_impuestootro, monto_gastootro);
CREATE TABLE titulo (id_titulo, descripcion_titulo, id_titulopadre, posicion_titulo, id_presupuesto, numeracion_titulo);
CREATE TABLE costo_unitario (id_costounitario, descripcion_costo, id_unidad, costo_unitario, especificaciones, productividad,
  magnitud_unidadtiempo, id_titulo, numeracion_costo, posicion_costo, cantidad, id_presupuesto, id_costopadre,
  duracion, fecha_inicio, fecha_fin, es_hito, porcentaje_completado, parcial_costo);
CREATE TABLE subtotal_costounitario (id_subtotal, id_costounitario, id_tipocosto, id_composicionpadre, subtotal, factor_cantidad);
CREATE TABLE composicion_costounitario (id_composicion, descripcion_composicion, id_subtotal, personal_base, id_unidad,
  cantidad_composicion, costo_composicion, parcial_composicion, id_costoauxiliar, codigo_clase, es_subcomposicion,
  posicion_composicion, productividad, magnitud_unidadtiempo, porcentaje_desperdicio);
CREATE TABLE analisis_costo (id_analisiscosto, descripcion_costo, id_unidad, costo_unitario, productividad, magnitud_unidadtiempo);
CREATE TABLE subtotal_analisiscosto (id_subtotal, id_analisiscosto, id_tipocosto, id_composicionpadre, subtotal);
CREATE TABLE composicion_analisiscosto (id_composicion, descripcion_composicion, id_subtotal, personal_base, id_unidad,
  cantidad_composicion, costo_composicion, parcial_composicion, id_costoauxiliar);
CREATE TABLE metrado (id_metrado, id_costounitario);
CREATE TABLE unidad (id_unidad, descripcion_unidad, abreviatura_unidad, magnitud_unidad, id_tipocostodependencia, tipo_unidad);
CREATE TABLE tipo_costo (id_tipocosto, descripcion_tipocosto);
CREATE TABLE titulo_pie (id_titulo, descripcion_titulo, posicion_titulo, id_presupuesto, porcentaje_titulo, costo_titulo, formula, clave);
CREATE TABLE dependencia_tarea (id_dependencia, id_costounitarioorigen, id_programaciondestino, tipo, id_costounitariodestino, id_proyecto, lag_size);
CREATE TABLE programacion_costo (id_programacion, id_costounitario, duracion, cantidad, porcentaje, numero_periodo, start_date, end_date);
CREATE TABLE calendario (id_calendario INTEGER PRIMARY KEY AUTOINCREMENT, nombre_calendario, id_proyecto);
CREATE TABLE excepcion (id_excepcion, nombre_excepcion, fecha_inicio, fecha_fin, id_calendario, tipo_excepcion, dia_mes, numero_mes);
CREATE TABLE secuencia (nombre_secuencia, ultimo_numero);
";

const DATA: &str = "
INSERT INTO propietario VALUES ('PT1', 'Cliente SAC'), ('PT2', 'Otro');
INSERT INTO departamento VALUES ('14', 'LAMBAYEQUE');
INSERT INTO provincia VALUES ('1401', 'CHICLAYO', '14');
INSERT INTO distrito VALUES ('140101', 'CHICLAYO', '1401');
INSERT INTO calendario (id_calendario, nombre_calendario, id_proyecto) VALUES (1, 'Predeterminado', NULL), (2, 'Del otro', 'PR2');
INSERT INTO excepcion VALUES (1, 'Navidad', NULL, NULL, 1, 4, 25, 12), (2, 'Del otro', NULL, NULL, 2, 4, 1, 5);
INSERT INTO secuencia VALUES ('id_costounitario', 40);
INSERT INTO proyecto VALUES
  ('PR1', 'PT1', 'Casa Ñaña', '14', '1401', '140101', NULL, NULL, 'N', '01/02/2024', '01/02/2024', '30/04/2024', 2, 3, 2024, 'N', 'N', 1, 'US1', 90),
  ('PR2', 'PT2', 'Otro proyecto', NULL, NULL, NULL, NULL, 99, 'N', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 2, 'US1', NULL);
INSERT INTO presupuesto VALUES
  ('PP1', 'PRESUPUESTO', 592.31, 10, 5, 18, 0, 'PR1', 0, '1', NULL, 0, 0),
  ('PP2', 'OTRO', 0, 12, 10, 18, 99, 'PR2', 0, '1', NULL, 0, 0);
INSERT INTO titulo VALUES
  ('T1', 'OBRAS PRELIMINARES', NULL, 0, 'PP1', '1.1'),
  ('T2', 'TRAZOS', 'T1', 0, 'PP1', '1.1.1'),
  ('T3', 'CONCRETO', '', 1, 'PP1', '1.2'),
  ('TX', 'DEL OTRO', NULL, 0, 'PP2', '1.1');
INSERT INTO unidad VALUES
  ('U1', 'm²', 'm²', 1, NULL, 'N'), ('U2', 'm³', 'm³', 1, NULL, 'N'), ('UH', 'hh', 'hh', 1, NULL, 'H'),
  ('UK', 'kg', 'kg', 1, NULL, 'N'), ('UB', 'bls', 'bls', 1, NULL, 'N'),
  ('UMO', '%mo', '%mo', 0.01, 'TC1', 'P'), ('UMT', '%mt', '%mt', 0.01, 'TC2', 'P');
INSERT INTO tipo_costo VALUES ('TC1', 'MANO DE OBRA'), ('TC2', 'MATERIALES'), ('TC3', 'EQUIPO'), ('TC4', 'SUB-CONTRATOS'),
  ('TC5', 'SUB-PARTIDAS'), ('TC9', 'OTROS');
INSERT INTO costo_unitario VALUES
  ('C1', 'Trazo y replanteo', 'U1', 1.53, 'Con equipo topográfico', 500, 8, 'T2', '1.1.1.1', 0, 120, 'PP1', NULL,
     3, '2024-02-01 00:00:00', '2024-02-05 00:00:00', 'N', 40, NULL),
  ('C2', 'Concreto f''c=175', 'U2', 273.19, NULL, 20, 8, 'T3', '1.2.1', 0, 10.5, 'PP1', NULL,
     2, '2024-02-06 00:00:00', '2024-02-07 00:00:00', 'N', 0, NULL),
  ('C3', 'Muro de concreto', 'U2', 319.18, '{\\rtf1 texto}', 1, 8, 'T3', '1.2.3', 2, 0, 'PP1', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
  ('CG', 'MOVIMIENTO DE TIERRAS', NULL, 0, NULL, 1, 8, NULL, '1.3', 3, 0, 'PP1', NULL, NULL, NULL, NULL, NULL, NULL, NULL),
  ('CH', 'Excavación', 'U2', 0, NULL, 1, 8, NULL, '1.3.1', 0, 5, 'PP1', 'CG', NULL, NULL, NULL, NULL, NULL, NULL),
  ('C9', 'Mortero 1:4', 'U2', 63.4, NULL, 1, 8, NULL, NULL, 0, 0, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
  ('CX', 'Del otro', 'U1', 99, NULL, 1, 8, 'TX', '1.1.1', 0, 1, 'PP2', NULL, NULL, NULL, NULL, NULL, NULL, NULL);
INSERT INTO subtotal_costounitario (id_subtotal, id_costounitario, id_tipocosto, id_composicionpadre) VALUES
  ('S11', 'C1', 'TC1', NULL), ('S12', 'C1', 'TC2', NULL), ('S13', 'C1', 'TC3', NULL), ('S19', 'C1', 'TC9', NULL),
  ('S21', 'C2', 'TC1', NULL), ('S22', 'C2', 'TC2', NULL), ('S25', 'C2', 'TC5', NULL), ('SG1', 'C2', 'TC2', 'KG'),
  ('S32', 'C3', 'TC2', NULL), ('S35', 'C3', 'TC5', NULL), ('SH1', 'C3', 'TC2', 'KH'),
  ('SN2', NULL, 'TC2', 'KD'),
  ('S92', 'C9', 'TC2', NULL),
  ('SX2', 'CX', 'TC2', NULL);
INSERT INTO composicion_costounitario VALUES
  ('K1', 'Operario', 'S11', 1, 'UH', 0.016, 25, 0.4, NULL, '47', 'N', 0, NULL, NULL, 0),
  ('K2', 'Peón', 'S11', 2, 'UH', 0.032, 18, 0.58, NULL, '47', 'N', 1, NULL, NULL, 0),
  ('K3', 'Yeso', 'S12', NULL, 'UK', 0.05, 10, 0.5, NULL, '30', 'N', 0, NULL, NULL, 0),
  ('K4', 'Desgaste de materiales', 'S12', NULL, 'UMT', 4, 0.5, 0.02, NULL, NULL, 'N', 1, NULL, NULL, 0),
  ('K5', 'Herramientas manuales', 'S13', NULL, 'UMO', 3, 0.98, 0.03, NULL, '37', 'N', 0, NULL, NULL, 0),
  ('K6', 'Cosa rara', 'S19', NULL, 'UK', 1, 1, 1, NULL, NULL, 'N', 0, NULL, NULL, 0),
  ('K7', 'Operario', 'S21', 1, 'UH', 0.4, 25, 10, NULL, '47', 'N', 0, NULL, NULL, 0),
  ('K8', 'Cemento', 'S22', NULL, 'UB', 8, 28, 224, NULL, '21', 'N', 0, NULL, NULL, 0),
  ('K9', 'Cemento', 'S22', NULL, 'UB', 0.5, 28, 14, NULL, '21', 'N', 1, NULL, NULL, 0),
  ('KA', 'Arena', 'S22', NULL, 'U2', 0.5, 50, 25, NULL, '04', 'N', 2, NULL, NULL, 0),
  ('KB', 'Arena', 'S32', NULL, 'U2', 0.2, 55, 11, NULL, '04', 'N', 0, NULL, NULL, 0),
  ('KC', 'Mortero 1:4', 'S35', NULL, 'U2', 0.03, 63.4, 1.9, 'C9', NULL, 'N', 0, NULL, NULL, 0),
  ('KD', 'Concreto premezclado', 'S35', NULL, 'U2', 1, 306, 306, NULL, NULL, 'S', 1, 1, 8, 0),
  ('KG', 'Agua puesta en obra', 'S25', NULL, 'U2', 0.02, 9.55, 0.19, 'AC1', NULL, 'N', 0, 50, 8, 0),
  ('KG1', 'Agua', 'SG1', NULL, 'U2', 1, 9.55, 9.55, NULL, '39', 'N', 0, NULL, NULL, 0),
  ('KH', 'Agua puesta en obra', 'S35', NULL, 'U2', 0.02, 9.55, 0.19, 'AC1', NULL, 'N', 2, 50, 8, 0),
  ('KH1', 'Agua', 'SH1', NULL, 'U2', 1, 9.55, 9.55, NULL, '39', 'N', 0, NULL, NULL, 0),
  ('N1x', 'Concreto premezclado', 'SN2', NULL, 'U2', 1.02, 300, 306, NULL, '43', 'N', 0, NULL, NULL, 0),
  ('KE', 'Cemento', 'S92', NULL, 'UB', 0.3, 28, 8.4, NULL, '21', 'N', 0, NULL, NULL, 0),
  ('KF', 'Arena', 'S92', NULL, 'U2', 1.1, 50, 55, NULL, '04', 'N', 1, NULL, NULL, 0),
  ('KI', ' CEMENTO ', 'S92', NULL, 'UB', 0.1, 30, 3, NULL, '21', 'N', 2, NULL, NULL, 0),
  ('KX', 'Del otro', 'SX2', NULL, 'UK', 1, 99, 99, NULL, NULL, 'N', 0, NULL, NULL, 0);
INSERT INTO dependencia_tarea VALUES ('DT1', 'C1', NULL, 1, 'C2', 'PR1', 0);
";

/// A fresh folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("metra_conversiones_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fresh database in its own temporary folder.
fn database(name: &str) -> PathBuf {
    let path = folder(name).join("delphin.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute_batch(DATA).unwrap();
    db.checkpoint_truncate();
    path
}

fn source(path: &Path) -> Source {
    let delphin = Delphin::open(path).unwrap();
    let budgets = delphin.budgets().unwrap();
    let row = budgets.iter().find(|b| b.name == "Casa Ñaña").unwrap();
    delphin.read(row).unwrap()
}

#[test]
fn a_small_project_converts_with_its_hierarchy_inputs_analyses_and_cronograma() {
    let path = database("convert");
    let source = source(&path);
    let (file, report) = to_metra::convert(&source);

    let codes: Vec<(&str, bool)> = file.items.iter().map(|i| (i.code.as_str(), i.title)).collect();
    // «MOVIMIENTO DE TIERRAS» is a costo_unitario another hangs from (`id_costopadre`): a title.
    assert_eq!(codes, [("01", true), ("01.01", true), ("01.01.01", false), ("02", true), ("02.01", false), ("02.02", false), ("03", true), ("03.01", false)]);
    let trazo = &file.items[2];
    assert_eq!((trazo.name.as_str(), trazo.unit.as_str(), trazo.productivity, trazo.hours), ("Trazo y replanteo", "m²", 500., 8.));
    assert_eq!(trazo.specs, "Con equipo topográfico");
    // The metrado: one row named after the partida in lower case, with the total.
    assert_eq!(trazo.quantities.len(), 1);
    assert_eq!((trazo.quantities[0].description.as_str(), trazo.quantities[0].count, trazo.quantities[0].times), ("trazo y replanteo", 120., 1.));
    assert_eq!((file.items[4].quantities[0].description.as_str(), file.items[4].quantities[0].count), ("concreto f'c=175", 10.5));
    assert_eq!((file.items[7].name.as_str(), file.items[7].quantities[0].count), ("Excavación", 5.));
    assert!(file.items[5].quantities.is_empty(), "no metrado, no row");
    assert!(file.items[5].specs.is_empty(), "RTF specs stay out");

    let input = |name: &str| file.inputs.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("{name}"));
    assert_eq!((input("Operario").kind.as_str(), input("Operario").index.as_deref()), ("labor", Some("47")));
    assert_eq!(input("Herramientas manuales").unit, "%mo");
    assert_eq!(input("Arena (2)").price, 55.);
    assert_eq!(input("Cemento").price, 28.);
    // Metra keeps one input per trimmed, lower-case name: « CEMENTO » at another price is apart.
    assert_eq!(input("CEMENTO (2)").price, 30.);
    assert_eq!(file.inputs.len(), 10);

    let cement = file.acus.iter().find(|a| a.item == "02.01" && a.input == "Cemento").unwrap();
    assert_eq!(cement.quantity, 8.5);
    assert_eq!(file.acus.iter().find(|a| a.input == "Peón").unwrap().crew, 2.);
    assert!(report.skipped.iter().any(|s| s.contains("%mt")));
    assert!(report.skipped.iter().any(|s| s.contains("OTROS")));
    assert!(report.skipped.iter().any(|s| s.contains("RTF")));

    let subs: Vec<(&str, &str, bool)> = file.subs.iter().map(|s| (s.item.as_str(), s.sub.as_str(), s.sub_is_subitem)).collect();
    // «Agua puesta en obra» names an analysis outside the project (`AC1`); Delphin copied it under
    // each row that uses it, and the two equal copies are one subpartida.
    assert_eq!(subs, [("02.01", "Agua puesta en obra", true), ("02.02", "Mortero 1:4", true), ("02.02", "Concreto premezclado", true), ("02.02", "Agua puesta en obra", true)]);
    assert_eq!(file.subitems.len(), 3);
    assert!(!report.skipped.iter().any(|s| s.contains("sin análisis")));

    let footer: Vec<&str> = file.footer.iter().map(|f| f.alias.as_str()).collect();
    assert_eq!(footer, ["GG", "UT", "ST", "IGV", "TOTAL"]);
    assert_eq!(file.footer[2].formula, "CD + GG + UT");

    assert_eq!(file.project.name, "Casa Ñaña");
    assert_eq!(file.project.client.as_deref(), Some("Cliente SAC"));
    assert_eq!(file.project.department.as_deref(), Some("LAMBAYEQUE"));
    assert_eq!((file.project.start_date.as_deref(), file.project.end_date.as_deref()), (Some("2024-02-01"), Some("2024-04-30")));
    assert_eq!(file.project.term_days, Some(90));
    let formula = file.formula.as_ref().unwrap();
    assert_eq!((formula.area, formula.month.as_deref()), (Some(2), Some("2024-03")));

    // The cronograma: Monday to Friday, the calendar's yearly holiday, days, avance, predecesoras.
    let schedule = file.schedule.as_ref().unwrap();
    assert_eq!(schedule.week, 0b001_1111);
    assert_eq!(schedule.holidays, ["2024-12-25"]);
    type Task<'a> = (&'a str, Option<u32>, Option<&'a str>, usize, f64);
    let tasks: Vec<Task> = schedule.tasks.iter().map(|t| (t.item.as_str(), t.days, t.start.as_deref(), t.links.len(), t.progress)).collect();
    assert_eq!(tasks, [("01.01.01", Some(3), Some("2024-02-01"), 0, 40.), ("02.01", Some(2), None, 1, 0.)]);
    let link = &schedule.tasks[1].links[0];
    assert_eq!((link.from.as_str(), link.kind.as_str(), link.lag), ("01.01.01", "fs", 0));
    assert!(report.finishes.is_empty(), "Metra's finishes are Delphin's: {:?}", report.finishes);

    assert_eq!(report.file, Counts { titles: 4, items: 4, inputs: 10, acus: 13, subs: 4, subitems: 3, footer: 5, tasks: 2, links: 1 });
}

#[test]
fn only_the_chosen_project_is_read() {
    let path = database("reads");
    let source = source(&path);
    assert_eq!(source.titles.len(), 3);
    assert_eq!(source.costs.len(), 6, "five partidas and titles, and the subpartida they use");
    assert_eq!(source.components.len(), 21, "the copies of a subpartida's analysis come with their partida");
    assert!(source.components.iter().all(|c| c.name != "Del otro"));
    assert_eq!(source.holidays.len(), 1, "only the project's calendar");
    let budgets = Delphin::open(&path).unwrap().budgets().unwrap();
    assert_eq!(budgets.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Casa Ñaña", "Otro proyecto"]);
}

#[test]
fn the_file_decodes_and_its_costs_come_near_delphins() {
    let path = database("verify");
    let source = source(&path);
    let (file, report) = to_metra::convert(&source);
    let bytes = file.encode().unwrap();
    let differences = verify::verify(&bytes, &file, &report).unwrap();
    let costs = costos::of(&file).unit;
    assert_eq!(costs[&("02.01".to_owned(), false)], 273.19);
    assert_eq!(costs[&("02.02".to_owned(), false)], 319.18);
    assert_eq!(costs[&("01.01.01".to_owned(), false)], 1.51);
    assert_eq!(report.delphin_costs.len(), 3);
    // The only one apart is the partida with the %mt row Metra cannot compute.
    assert_eq!(differences.len(), 1);
    let (code, _, delphin, metra) = &differences[0];
    assert_eq!(code, "01.01.01");
    assert!((delphin - metra - 0.02).abs() < 1e-9);
}

/// `.metra` → Delphin → `.metra`: the sheet, analyses' costs, pie and cronograma come back the same.
#[test]
fn a_metra_written_to_delphin_reads_back_the_same() {
    let path = database("roundtrip");
    let (file, _) = to_metra::convert(&source(&path));
    let out = path.with_file_name("escrito.sqlite");
    let template_before = std::fs::read(&path).unwrap();
    let written = from_metra::write(&file, &template_before, &out).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), template_before, "the template is never changed");
    assert!(!written.notes.iter().any(|n| n.starts_with("comprobación")), "{:?}", written.notes);
    assert_eq!((written.titles, written.items, written.tasks, written.links), (4, 4, 2, 1));

    let delphin = Delphin::open(&out).unwrap();
    let budgets = delphin.budgets().unwrap();
    assert_eq!(budgets.len(), 1, "only the written project is left");
    let (back, report) = to_metra::convert(&delphin.read(&budgets[0]).unwrap());
    assert_eq!(back.items, file.items);
    assert_eq!(back.footer, file.footer);
    assert_eq!(back.schedule, file.schedule);
    assert_eq!(back.project, file.project);
    assert_eq!(back.formula, file.formula);
    let names = |f: &metra_backup::metra_files::ProjectFile| {
        let mut n: Vec<(String, String, String)> = f.inputs.iter().map(|i| (i.name.clone(), i.unit.clone(), i.kind.clone())).collect();
        n.sort();
        n
    };
    assert_eq!(names(&back), names(&file));
    assert_eq!(costos::of(&back).unit, costos::of(&file).unit);
    // Delphin's stored unit costs are Metra's: the check against them finds nothing apart.
    let differences = verify::verify(&back.encode().unwrap(), &back, &report).unwrap();
    assert!(differences.is_empty(), "{differences:?}");

    // The ids continue Delphin's counter.
    let db = Connection::open(&out).unwrap();
    let last: i64 = db
        .query_one("SELECT ultimo_numero FROM secuencia WHERE nombre_secuencia = 'id_costounitario'", Vec::new())
        .unwrap()
        .and_then(|r| val_i64(&r, 0))
        .unwrap();
    assert_eq!(last, 48);
}

/// The base the program carries opens as Delphin and takes a project.
#[test]
fn the_carried_base_takes_a_project() {
    let path = database("carried");
    let (file, _) = to_metra::convert(&source(&path));
    let out = path.with_file_name("nueva.sqlite");
    let written = from_metra::write(&file, from_metra::EMPTY_BASE, &out).unwrap();
    assert!(!written.notes.iter().any(|n| n.starts_with("comprobación")), "{:?}", written.notes);
    let budgets = Delphin::open(&out).unwrap().budgets().unwrap();
    assert_eq!(budgets.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Casa Ñaña"]);
}

/// Several projects go into one base, each read back whole; an export left unfinished leaves
/// no file behind.
#[test]
fn several_projects_share_one_base() {
    let path = database("several");
    let (file, _) = to_metra::convert(&source(&path));
    let mut second = file.clone();
    second.project.name = "Segunda obra".into();
    let out = path.with_file_name("exportdbmetra.sqlite");
    let mut export = from_metra::Export::create(from_metra::EMPTY_BASE, &out).unwrap();
    export.add(&file).unwrap();
    export.add(&second).unwrap();
    let written = export.finish().unwrap();
    assert!(!written.notes.iter().any(|n| n.contains("comprobación")), "{:?}", written.notes);
    let budgets = Delphin::open(&out).unwrap().budgets().unwrap();
    assert_eq!(budgets.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Casa Ñaña", "Segunda obra"]);

    let left = path.with_file_name("sin_terminar.sqlite");
    let mut unfinished = from_metra::Export::create(from_metra::EMPTY_BASE, &left).unwrap();
    unfinished.add(&file).unwrap();
    drop(unfinished);
    assert!(!left.exists() && !path.with_file_name("sin_terminar.sqlite.tmp").exists());
}

/// Makes the empty base the program carries from a real one: its catalogs and the first
/// project's options, no budgets.
/// `$env:DELPHIN_DB="ruta"; cargo test -p metra_conversiones make_empty_base -- --ignored`
#[test]
#[ignore]
fn make_empty_base() {
    let from = PathBuf::from(std::env::var("DELPHIN_DB").expect("DELPHIN_DB"));
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("delphin_vacia.sqlite");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&out);
    std::fs::copy(&from, &out).unwrap();
    let db = Connection::open(&out).unwrap();
    let tables: Vec<String> = db
        .query_rows("SELECT name FROM sqlite_master WHERE type = 'table'", Vec::new())
        .unwrap()
        .iter()
        .filter_map(|r| val_str(r, 0))
        .collect();
    for table in &tables {
        let project = from_metra::PROJECT_TABLES.contains(&table.as_str()) && table != "proyecto";
        // The clients are the base's owner's own; the writer adds the project's.
        if project || table.starts_with("metrado") || table == "propietario" {
            db.execute(&format!("DELETE FROM \"{table}\""), Vec::new()).unwrap();
        }
    }
    // No project, and nothing of the base owner's work: only what Delphin itself brings (its
    // tool line «HERRAMIENTAS MANUALES» among the insumos).
    db.execute_batch(
        "DELETE FROM proyecto;
         DELETE FROM producto WHERE UPPER(descripcion_producto) <> 'HERRAMIENTAS MANUALES' OR rowid <> (SELECT MIN(rowid) FROM producto WHERE UPPER(descripcion_producto) = 'HERRAMIENTAS MANUALES');
         DELETE FROM unidad_map WHERE id_producto IS NOT NULL AND id_producto NOT IN (SELECT id_producto FROM producto);
         DELETE FROM composicion_analisiscosto; DELETE FROM subtotal_analisiscosto; DELETE FROM analisis_costo;
         DELETE FROM subclase_costo; DELETE FROM detalle_planilla; DELETE FROM hoja_planilla; DELETE FROM planilla;
         DELETE FROM id_table;
         VACUUM;",
    )
    .unwrap();
    let mut kept: Vec<(i64, &String)> = tables
        .iter()
        .map(|t| {
            let n = db.query_one(&format!("SELECT COUNT(*) FROM \"{t}\""), Vec::new()).unwrap().and_then(|r| val_i64(&r, 0)).unwrap_or(0);
            (n, t)
        })
        .filter(|(n, _)| *n > 0)
        .collect();
    kept.sort_unstable_by(|a, b| b.cmp(a));
    println!("{kept:?}");
}

#[test]
fn reading_never_changes_the_database() {
    let path = database("readonly");
    let before = std::fs::read(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let _ = source(&path);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), modified);
}

#[test]
fn what_is_not_delphin_is_refused() {
    let dir = folder("refused");
    let other = dir.join("otra.sqlite");
    Connection::open(&other).unwrap().execute_batch("CREATE TABLE proyecto (id);").unwrap();
    assert!(matches!(Delphin::open(&other), Err(ReadError::NotDelphin(missing)) if missing.contains(&"costo_unitario")));
    let text = dir.join("texto.sqlite");
    std::fs::write(&text, b"esto no es una base de datos, solo texto suficiente para que SQLite lo lea").unwrap();
    assert!(Delphin::open(&text).is_err());
}

#[test]
fn link_kinds_go_both_ways() {
    for kind in ["fs", "ss", "ff", "sf"] {
        assert_eq!(to_metra::link_kind(Some(&to_metra::delphin_link_kind(kind).to_string())), Some(kind));
    }
    assert_eq!(to_metra::link_kind(None), Some("fs"));
    assert_eq!(to_metra::link_kind(Some("CC")), Some("ss"));
    assert_eq!(to_metra::link_kind(Some("x")), None);
}

#[test]
fn delphins_pie_variables_become_metra_aliases() {
    let mut taken: rustc_hash::FxHashSet<String> = ["CD".to_owned()].into_iter().collect();
    let aliases: Vec<String> = [Some("porcentaje_gsgs"), Some("porcentaje_utilidad"), Some("user_sub_total"), Some("user_costo_de_obra"), Some("user_cd"), None]
        .into_iter()
        .enumerate()
        .map(|(at, key)| to_metra::footer_alias(key, at, &mut taken))
        .collect();
    assert_eq!(aliases, ["GG", "UT", "SUB_TOTAL", "CDO", "CD2", "L6"]);
    let names: rustc_hash::FxHashMap<String, &str> = [("costo_directo".to_owned(), "CD"), ("monto_gsgs".to_owned(), "GG"), ("user_sub_total".to_owned(), "SUB_TOTAL")].into_iter().collect();
    assert_eq!(to_metra::metra_formula("[costo_directo] + [monto_gsgs]", &names).as_deref(), Ok("CD + GG"));
    assert_eq!(to_metra::metra_formula("0.18 * [User_Sub_Total]", &names).as_deref(), Ok("0.18 * SUB_TOTAL"));
    assert_eq!(to_metra::metra_formula("[porcentaje_gsgs] * 2", &names), Err("porcentaje_gsgs".to_owned()));
}

/// On request, a real Delphin database (`DELPHIN_DB`, read-only): each budget converted, checked,
/// written back to Delphin and read again.
/// `$env:DELPHIN_DB="ruta"; cargo test -p metra_conversiones real_database -- --ignored --nocapture`
#[test]
#[ignore]
fn real_database() {
    let path = PathBuf::from(std::env::var("DELPHIN_DB").expect("DELPHIN_DB"));
    let delphin = Delphin::open(&path).unwrap();
    for row in delphin.budgets().unwrap() {
        let source = delphin.read(&row).unwrap();
        let (file, report) = to_metra::convert(&source);
        let differences = verify::verify(&file.encode().unwrap(), &file, &report).unwrap();
        println!("{}", file.project.name);
        println!("  .metra: {:?}", report.file);
        println!("  costos comparados {}, distintos {:?}", report.delphin_costs.len(), differences);
        println!("  fines distintos {:?}", report.finishes);
        println!("  no convertido: {:?}", report.skipped);
        let out = folder("real").join("vuelta.sqlite");
        let written = from_metra::write(&file, from_metra::EMPTY_BASE, &out).unwrap();
        println!("  vuelta a Delphin: {written:?}");
    }
}
