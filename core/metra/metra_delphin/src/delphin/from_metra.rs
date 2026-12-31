//! A `.metra` as a Delphin Express database holding that one project.
//!
//! Delphin's databases carry much more than a budget (users, price lists, the analysis library,
//! calendars, places): a database cannot be made from nothing, so the program carries an empty
//! one ([`EMPTY_BASE`]). Its copy keeps all that; the `.metra` is written as its only project:
//!
//! - `proyecto` and one `presupuesto`, with the pie's GG, utilidad and IGV percentages.
//! - Titles and partidas as `costo_unitario` rows (titles are the rows others hang from), with
//!   their metrado's total, unit cost and parcial as Metra computes them.
//! - Each analysis: five subtotals (one per cost type) and its rows; a subpartida as Delphin
//!   keeps it, an `analisis_costo` named by the row plus its copy under the row.
//! - The cronograma: each partida's days, dates (worked out over the working week),
//!   avance and predecesoras.
//!
//! Only the columns the template's tables have are written, and ids continue Delphin's
//! counters (`secuencia`), so the copy opens in the Delphin it came from.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use metra_backup::metra_files::{InputInfo, ProjectFile, TaskInfo};
use super::sqlite::{SqliteConn as Connection, Value, quote_ident, val_i64, val_str};

use super::read::{self, Delphin, ReadError};
use super::to_metra::{self, delphin_link_kind, kind_of};
use crate::costos::{self, Costs, Key, is_percent, rounded};
use crate::fechas::{self, Calendar, days, delphin_date, delphin_stamp, from_days};

/// The tables emptied in the copy: the template's projects and everything that hangs from them.
pub(super) const PROJECT_TABLES: &[&str] = &[
    "proyecto",
    "presupuesto",
    "titulo",
    "costo_unitario",
    "subtotal_costounitario",
    "composicion_costounitario",
    "programacion_costo",
    "dependencia",
    "dependencianew",
    "dependencia_costo",
    "dependencia_tarea",
    "programacion_metrado",
    "dependencia_metrado",
    "titulo_pie",
    "titulo_indice",
    "indice",
    "presupuesto_val",
    "valorizacion_programada",
    "titulo_gasto",
    "costo_unitariogasto",
];

/// The tables rows are written to (their columns are read once).
const WRITTEN: &[&str] = &[
    "proyecto",
    "presupuesto",
    "costo_unitario",
    "subtotal_costounitario",
    "composicion_costounitario",
    "analisis_costo",
    "subtotal_analisiscosto",
    "composicion_analisiscosto",
    "unidad",
    "programacion_costo",
    "dependencia_tarea",
    "propietario",
];

/// A project's settings in Delphin's own words (its options, not data), as a new project of
/// Delphin has them: the template carries no project, so they are written from here.
#[derive(Clone, Copy)]
enum Setting {
    Text(&'static str),
    Int(i64),
}

const PROJECT_DEFAULTS: &[(&str, Setting)] = &[
    ("id_usuario", Setting::Text("US0000000001")),
    ("id_infraestructura", Setting::Text("IN0000000006")),
    ("id_ubicacion", Setting::Text("Si")),
    ("tipo_gasto", Setting::Text("PP")),
    ("modalidad_ejecucion", Setting::Text("C")),
    ("decimales_cantidad", Setting::Int(4)),
    ("decimales_costo", Setting::Int(2)),
    ("id_unidadtiempo", Setting::Text("UN0000000012")),
    ("id_paisinfo", Setting::Text("es-PE")),
    ("first_id_paisinfo", Setting::Text("es-PE")),
    ("acu_mode", Setting::Text("N")),
    ("estado_proyecto", Setting::Text("R")),
];

/// An id's counter: (name in `secuencia`, prefix, table, column).
type Counter = (&'static str, &'static str, &'static str, &'static str);
const PROJECT: Counter = ("id_proyecto", "PR", "proyecto", "id_proyecto");
const BUDGET: Counter = ("id_presupuesto", "PP", "presupuesto", "id_presupuesto");
const COST: Counter = ("id_costounitario", "CU", "costo_unitario", "id_costounitario");
const SUBTOTAL: Counter = ("id_subtotal", "SU", "subtotal_costounitario", "id_subtotal");
const COMPONENT: Counter = ("id_composicion", "CO", "composicion_costounitario", "id_composicion");
const ANALYSIS: Counter = ("analisis_costo", "AC", "analisis_costo", "id_analisiscosto");
const ANALYSIS_SUBTOTAL: Counter = ("id_subtotalanalisis", "SU", "subtotal_analisiscosto", "id_subtotal");
const ANALYSIS_COMPONENT: Counter = ("id_composicionac", "CO", "composicion_analisiscosto", "id_composicion");
const UNIT: Counter = ("id_unidad", "UN", "unidad", "id_unidad");
const SCHEDULE: Counter = ("id_programacion", "PG", "programacion_costo", "id_programacion");
const LINK: Counter = ("id_dependencia", "DT", "dependencia_tarea", "id_dependencia");
const OWNER: Counter = ("id_propietario", "PT", "propietario", "id_propietario");

/// The ids of a departamento, provincia and distrito.
type Location = (Option<String>, Option<String>, Option<String>);

/// Delphin's longest project and budget name.
const NAME_MAX: usize = 255;

#[derive(Debug)]
pub enum WriteError {
    /// The base could not be written, or put in place.
    Copy(String),
    /// The template is not a Delphin database Delphin's rows fit in.
    Template(ReadError),
    /// A row could not be written.
    Db(String),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Copy(why) => write!(f, "no se pudo crear el archivo: {why}"),
            Self::Template(error) => write!(f, "base modelo: {error}"),
            Self::Db(why) => write!(f, "no se pudo escribir la base: {why}"),
        }
    }
}

impl From<turso::Error> for WriteError {
    fn from(error: turso::Error) -> Self {
        Self::Db(error.to_string())
    }
}

impl From<ReadError> for WriteError {
    fn from(error: ReadError) -> Self {
        Self::Template(error)
    }
}

/// What was written, and what the reading back found.
#[derive(Debug, Default)]
pub struct Written {
    pub titles: usize,
    pub items: usize,
    pub rows: usize,
    pub analyses: usize,
    pub tasks: usize,
    pub links: usize,
    /// What did not pass as it is, each with its reason.
    pub notes: Vec<String>,
}

/// The empty Delphin base the program carries: Delphin's own catalogs (units, cost types,
/// calendars, places, price indices, settings), no project and nothing of anyone's work.
pub const EMPTY_BASE: &[u8] = include_bytes!("../../assets/BLANCO.sqlite");

/// Writes `file` as the only project of a copy of `template` (a Delphin base's bytes) at `out`.
pub fn write(file: &ProjectFile, template: &[u8], out: &Path) -> Result<Written, WriteError> {
    let mut export = Export::create(template, out)?;
    export.add(file)?;
    export.finish()
}

/// Several projects into one Delphin base, added one at a time (only one in memory): the copy
/// of the template is built beside `out` in one transaction, put in its place only when
/// complete, then read back and compared project by project. Dropped unfinished, it leaves
/// nothing behind.
pub struct Export {
    db: Option<Connection>,
    partial: PathBuf,
    out: PathBuf,
    written: Written,
    expected: Vec<Expected>,
}

/// What a project written must read back as.
struct Expected {
    project: String,
    name: String,
    titles: usize,
    items: usize,
    /// Each partida's unit cost, by code.
    costs: Vec<(String, f64)>,
}

impl Export {
    pub fn create(template: &[u8], out: &Path) -> Result<Self, WriteError> {
        let partial = PathBuf::from(format!("{}.tmp", out.display()));
        std::fs::write(&partial, template).map_err(|e| WriteError::Copy(e.to_string()))?;
        // From here, dropping it removes the copy.
        let mut export = Self { db: None, partial, out: out.to_owned(), written: Written::default(), expected: Vec::new() };
        let db = match Connection::open(&export.partial) {
            Ok(db) => db,
            Err(error) => {
                let _ = std::fs::remove_file(&export.partial);
                return Err(WriteError::Template(ReadError::Open(error.to_string())));
            }
        };
        export.db = Some(db);
        let db = export.db.as_ref().expect("just set");
        read::check_tables(db)?;
        db.execute_batch("BEGIN")?;
        wipe(db)?;
        Ok(export)
    }

    /// Writes one more project; a project that fails leaves none of its rows.
    pub fn add(&mut self, file: &ProjectFile) -> Result<(), WriteError> {
        let db = self.db.as_ref().ok_or_else(|| WriteError::Db("exportación cerrada".into()))?;
        db.execute_batch("SAVEPOINT project")?;
        let (written, project) = match Writer::new(db, file).and_then(Writer::run) {
            Ok(done) => done,
            Err(error) => {
                let _ = db.execute_batch("ROLLBACK TO project; RELEASE project");
                return Err(error);
            }
        };
        db.execute_batch("RELEASE project")?;
        let total = &mut self.written;
        total.titles += written.titles;
        total.items += written.items;
        total.rows += written.rows;
        total.analyses += written.analyses;
        total.tasks += written.tasks;
        total.links += written.links;
        let name = file.project.name.trim().to_owned();
        total.notes.extend(written.notes.into_iter().map(|note| format!("{name}: {note}")));
        let unit = costos::of(file).unit;
        let costs = file.items.iter().filter(|i| !i.title).map(|i| (i.code.clone(), unit.get(&(i.code.clone(), false)).copied().unwrap_or(0.))).collect();
        let count = |title: bool| file.items.iter().filter(|i| i.title == title).count();
        self.expected.push(Expected { project, name, titles: count(true), items: count(false), costs });
        Ok(())
    }

    /// Commits, puts the base in place and reads it back.
    pub fn finish(mut self) -> Result<Written, WriteError> {
        let db = self.db.take().ok_or_else(|| WriteError::Db("exportación cerrada".into()))?;
        let committed = db.execute_batch("COMMIT");
        if committed.is_ok() {
            db.checkpoint_truncate();
        }
        drop(db);
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = self.partial.clone().into_os_string();
            sidecar.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(sidecar));
        }
        if let Err(error) = committed {
            let _ = std::fs::remove_file(&self.partial);
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = self.partial.clone().into_os_string();
                sidecar.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(sidecar));
            }
            return Err(error.into());
        }
        if self.out.exists() {
            std::fs::remove_file(&self.out).map_err(|e| WriteError::Copy(format!("no se pudo reemplazar {}: {e}", self.out.display())))?;
        }
        std::fs::rename(&self.partial, &self.out).map_err(|e| WriteError::Copy(e.to_string()))?;
        let mut written = std::mem::take(&mut self.written);
        written.notes.extend(check(&self.expected, &self.out));
        Ok(written)
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        // Unfinished (an error, or the task stopped): the copy goes away.
        if let Some(db) = self.db.take() {
            let _ = db.execute_batch("ROLLBACK");
            drop(db);
            let _ = std::fs::remove_file(&self.partial);
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = self.partial.clone().into_os_string();
                sidecar.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(sidecar));
            }
        }
    }
}

/// Reads the written base as the converter to `.metra` does and compares each project with what
/// was written.
fn check(expected: &[Expected], out: &Path) -> Vec<String> {
    let rows = Delphin::open(out).and_then(|base| Ok((base.budgets()?, base)));
    let (rows, base) = match rows {
        Ok(read) => read,
        Err(error) => return vec![format!("comprobación: la base escrita no se pudo leer de vuelta ({error})")],
    };
    let mut notes = Vec::new();
    for want in expected {
        let prefix = if expected.len() > 1 { format!("{}: ", want.name) } else { String::new() };
        let Some(row) = rows.iter().find(|row| row.project == want.project) else {
            notes.push(format!("{prefix}comprobación: la base escrita no tiene su presupuesto"));
            continue;
        };
        let back = match base.read(row) {
            Ok(source) => to_metra::convert(&source).0,
            Err(error) => {
                notes.push(format!("{prefix}comprobación: no se pudo leer de vuelta ({error})"));
                continue;
            }
        };
        let count = |title: bool| back.items.iter().filter(|i| i.title == title).count();
        if count(true) != want.titles || count(false) != want.items {
            notes.push(format!("{prefix}comprobación: se leen {} títulos y {} partidas; el .metra tiene {} y {}", count(true), count(false), want.titles, want.items));
        }
        let got = costos::of(&back).unit;
        let differ: Vec<&str> = want.costs.iter().filter(|(code, cost)| (cost - got.get(&(code.clone(), false)).copied().unwrap_or(0.)).abs() >= 0.005).map(|(code, _)| code.as_str()).collect();
        if !differ.is_empty() {
            let shown: Vec<&str> = differ.iter().take(10).copied().collect();
            notes.push(format!("{prefix}comprobación: {} partidas leen otro costo unitario: {}", differ.len(), shown.join(", ")));
        }
    }
    notes
}

/// Empties the template's projects and all that hangs from them, metrados included.
fn wipe(db: &Connection) -> Result<(), WriteError> {
    let metrados: Vec<String> = db
        .query_rows("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'metrado%'", Vec::new())?
        .iter()
        .filter_map(|r| val_str(r, 0))
        .collect();
    for table in PROJECT_TABLES.iter().map(|&t| t.to_owned()).chain(metrados) {
        if read::has_table(db, &table)? {
            db.execute(&format!("DELETE FROM {}", quote_ident(&table)), Vec::new())?;
        }
    }
    Ok(())
}

/// Where an analysis is written: under a partida of the budget, or in the analysis library;
/// `parent` is the composition row a subpartida's copy hangs from.
#[derive(Clone)]
enum Place {
    Budget { cost: String, parent: Option<String> },
    Library { analysis: String, parent: Option<String> },
}

/// A partida's or subpartida's own data, by its key.
struct Owner<'a> {
    name: &'a str,
    unit: &'a str,
    productivity: f64,
    hours: f64,
    specs: &'a str,
}

/// A partida's dates as Delphin keeps them: start, finish (day numbers) and working days.
#[derive(Clone, Copy)]
struct Dates {
    start: i64,
    finish: i64,
    length: u32,
}

struct Writer<'a> {
    db: &'a Connection,
    file: &'a ProjectFile,
    costs: Costs,
    columns: HashMap<&'static str, HashSet<String>>,
    counters: HashMap<&'static str, i64>,
    /// Units: (id, description, abbreviation), both lower case.
    units: Vec<(String, String, String)>,
    /// Cost types in Delphin's order: (id, Metra's kind).
    types: Vec<(String, &'static str)>,
    owners: HashMap<Key, Owner<'a>>,
    inputs: HashMap<&'a str, &'a InputInfo>,
    acus_of: HashMap<Key, Vec<usize>>,
    subs_of: HashMap<Key, Vec<usize>>,
    library_of: HashMap<Key, String>,
    user: Option<String>,
    infrastructure: Option<String>,
    today: String,
    out: Written,
}

impl<'a> Writer<'a> {
    fn new(db: &'a Connection, file: &'a ProjectFile) -> Result<Self, WriteError> {
        let mut columns = HashMap::default();
        for &table in WRITTEN {
            let names: HashSet<String> = db
                .query_rows(&format!("PRAGMA table_info({})", quote_ident(table)), Vec::new())?
                .iter()
                .filter_map(|r| val_str(r, 1))
                .collect();
            columns.insert(table, names);
        }
        let units: Vec<(String, String, String)> = db
            .query_rows("SELECT id_unidad, descripcion_unidad, abreviatura_unidad FROM unidad", Vec::new())?
            .iter()
            .filter_map(|r| {
                let id = val_str(r, 0)?;
                let d = val_str(r, 1).unwrap_or_default().trim().to_lowercase();
                let a = val_str(r, 2).unwrap_or_default().trim().to_lowercase();
                Some((id, d, a))
            })
            .collect();
        let types = db
            .query_rows("SELECT id_tipocosto, descripcion_tipocosto FROM tipo_costo ORDER BY id_tipocosto", Vec::new())?
            .iter()
            .filter_map(|r| {
                let id = val_str(r, 0)?;
                let name = val_str(r, 1).unwrap_or_default();
                Some((id, kind_of(&name)?))
            })
            .collect();
        let first = |sql: &str| db.query_one(sql, Vec::new()).ok().flatten().and_then(|r| val_str(&r, 0));
        let user = first("SELECT id_usuario FROM usuario ORDER BY id_usuario LIMIT 1");
        let infrastructure = if read::has_table(db, "infraestructura")? { first("SELECT id_infraestructura FROM infraestructura ORDER BY id_infraestructura LIMIT 1") } else { None };

        let mut owners = HashMap::default();
        for item in file.items.iter().filter(|i| !i.title) {
            owners.insert((item.code.clone(), false), Owner { name: &item.name, unit: &item.unit, productivity: item.productivity, hours: item.hours, specs: &item.specs });
        }
        for sub in &file.subitems {
            owners.insert((sub.name.clone(), true), Owner { name: &sub.name, unit: &sub.unit, productivity: sub.productivity, hours: sub.hours, specs: &sub.specs });
        }
        let mut acus_of: HashMap<Key, Vec<usize>> = HashMap::default();
        for (at, row) in file.acus.iter().enumerate() {
            acus_of.entry((row.item.clone(), row.subitem)).or_default().push(at);
        }
        let mut subs_of: HashMap<Key, Vec<usize>> = HashMap::default();
        for (at, row) in file.subs.iter().enumerate() {
            subs_of.entry((row.item.clone(), row.subitem)).or_default().push(at);
        }
        Ok(Self {
            db,
            file,
            costs: costos::of(file),
            columns,
            counters: HashMap::default(),
            units,
            types,
            owners,
            inputs: file.inputs.iter().map(|i| (i.name.as_str(), i)).collect(),
            acus_of,
            subs_of,
            library_of: HashMap::default(),
            user,
            infrastructure,
            today: fechas::today(),
            out: Written::default(),
        })
    }

    /// Writes the project; returns what was written and the project's id.
    fn run(mut self) -> Result<(Written, String), WriteError> {
        let defaults = self.project_defaults();
        let project_id = self.next(PROJECT)?;
        let budget_id = self.next(BUDGET)?;

        // The cronograma first: the budget's and the project's dates come from it.
        let week = self.file.schedule.as_ref().map_or(0b001_1111, |s| s.week);
        let holidays = self.file.schedule.as_ref().map(|s| s.holidays.clone()).unwrap_or_default();
        let calendar = Calendar::new(week, &holidays);
        let plan = self.plan(&calendar);
        if week & 0b001_1111 != 0b001_1111 {
            self.out.notes.push("cronograma: Delphin trabaja de lunes a viernes (más sábado o domingo); la semana de Metra tiene días de lunes a viernes libres".into());
        }
        if !holidays.is_empty() {
            self.out.notes.push(format!("cronograma: {} feriados no se escribieron; Delphin usa los de su calendario «Predeterminado»", holidays.len()));
        }

        // Metrados, costs and parciales, as Metra computes them.
        let mut quantity: HashMap<&str, f64> = HashMap::default();
        let mut formulas = 0;
        for item in self.file.items.iter().filter(|i| !i.title) {
            let (total, skipped) = costos::quantity(item);
            formulas += skipped;
            quantity.insert(item.code.as_str(), total);
        }
        if formulas > 0 {
            self.out.notes.push(format!("metrado: {formulas} filas con fórmula propia no se sumaron (Metra las calcula al abrir)"));
        }
        let unit_costs = self.costs.unit.clone();
        let unit_cost = |code: &str| unit_costs.get(&(code.to_owned(), false)).copied().unwrap_or(0.);
        let partial: HashMap<&str, f64> = quantity.iter().map(|(&code, &q)| (code, rounded(q * unit_cost(code), 2))).collect();
        let direct = rounded(partial.values().sum(), 2);

        let (overhead, profit, tax) = self.percents();
        let overhead_amount = rounded(direct * overhead / 100., 2);
        let profit_amount = rounded(direct * profit / 100., 2);
        let subtotal = rounded(direct + overhead_amount + profit_amount, 2);
        let tax_amount = rounded(subtotal * tax / 100., 2);
        let total = rounded(subtotal + tax_amount, 2);

        // Project dates: the .metra's, else the cronograma's span.
        let p = &self.file.project;
        let first = plan.values().map(|d| d.start).min();
        let last = plan.values().map(|d| d.finish).max();
        let start = p.start_date.clone().or_else(|| first.map(from_days));
        let end = p.end_date.clone().or_else(|| last.map(from_days));
        let name = clip(if p.name.trim().is_empty() { "Proyecto Metra" } else { p.name.trim() });
        let owner = match p.client.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(client) => Some(self.owner(client)?),
            None => None,
        };
        let (department, province, district) = self.place(p.department.as_deref(), p.province.as_deref(), p.district.as_deref())?;
        let calendar_id: Option<i64> = self
            .db
            .query_one("SELECT id_calendario FROM calendario WHERE id_proyecto IS NULL ORDER BY id_calendario LIMIT 1", Vec::new())
            .ok()
            .flatten()
            .and_then(|r| val_i64(&r, 0));
        let formula = self.file.formula.as_ref();
        let (base_year, base_month) = formula
            .and_then(|f| f.month.as_deref())
            .and_then(|m| Some((m.get(..4)?.parse::<i64>().ok()?, m.get(5..7)?.parse::<i64>().ok()?)))
            .map_or((Value::Null, Value::Null), |(y, m)| (int(y), int(m)));
        let mut row = vec![
            ("id_proyecto", txt(&project_id)),
            ("id_propietario", opt(owner.as_deref())),
            ("nombre_proyecto", txt(&name)),
            ("id_departamento", opt(department.as_deref())),
            ("id_provincia", opt(province.as_deref())),
            ("id_distrito", opt(district.as_deref())),
            ("total_proyecto", real(total)),
            ("es_plantilla", txt("N")),
            ("fecha_proyecto", txt(delphin_date(&self.today))),
            ("fecha_inicio", opt(start.as_deref().map(delphin_date).as_deref())),
            ("fecha_fin", opt(end.as_deref().map(delphin_date).as_deref())),
            ("duracion", p.term_days.map_or(Value::Null, |d| int(i64::from(d)))),
            ("trabaja_sabado", txt(if week & (1 << 5) != 0 { "S" } else { "N" })),
            ("trabaja_domingo", txt(if week & (1 << 6) != 0 { "S" } else { "N" })),
            ("mes_base", base_month),
            ("anio_base", base_year),
            ("numero_region", formula.and_then(|f| f.area).map_or(Value::Null, int)),
            ("id_calendario", calendar_id.map_or(Value::Null, int)),
            ("selected_presupuesto", txt(&budget_id)),
        ];
        for (column, value) in defaults {
            if !row.iter().any(|(c, _)| *c == column) {
                row.push((column, value));
            }
        }
        if !row.iter().any(|(c, _)| *c == "id_usuario") {
            row.push(("id_usuario", opt(self.user.as_deref())));
        }
        if !row.iter().any(|(c, _)| *c == "id_infraestructura") {
            row.push(("id_infraestructura", txt(self.infrastructure.clone().unwrap_or_else(|| "IN0000000001".into()))));
        }
        if !row.iter().any(|(c, _)| *c == "id_ubicacion") {
            row.push(("id_ubicacion", txt("Si")));
        }
        self.insert("proyecto", &row)?;
        if let Some(address) = p.address.as_deref().filter(|a| !a.trim().is_empty()) {
            self.out.notes.push(format!("proyecto: la dirección «{address}» no tiene campo en Delphin (usa localidades)"));
        }

        let span = first.zip(last);
        self.insert(
            "presupuesto",
            &[
                ("id_presupuesto", txt(&budget_id)),
                ("nombre_presupuesto", txt(&name)),
                ("costo_directo", real(direct)),
                ("porcentaje_gasto", real(overhead)),
                ("monto_gasto", real(overhead_amount)),
                ("porcentaje_utilidad", real(profit)),
                ("monto_utilidad", real(profit_amount)),
                ("porcentaje_igv", real(tax)),
                ("monto_igv", real(tax_amount)),
                ("parcial_presupuesto", real(subtotal)),
                ("total_presupuesto", real(total)),
                ("id_proyecto", txt(&project_id)),
                ("estado_expandido", txt("S")),
                ("posicion_presupuesto", int(1)),
                ("numeracion_presupuesto", txt("1")),
                ("duration", span.map_or(Value::Null, |(a, b)| int(calendar.length(&from_days(a), &from_days(b)).into()))),
                ("start_date", span.map_or(Value::Null, |(a, _)| txt(delphin_stamp(&from_days(a))))),
                ("end_date", span.map_or(Value::Null, |(_, b)| txt(delphin_stamp(&from_days(b))))),
                ("porcentaje_completado", real(0.)),
            ],
        )?;

        // Pre-index task progress, title partial sums and title date spans in O(N) instead of O(T*N).
        let task_progress: HashMap<&str, f64> = self.file.schedule.as_ref().map(|s| s.tasks.iter().map(|t| (t.item.as_str(), t.progress)).collect()).unwrap_or_default();
        let mut title_sum: HashMap<&str, f64> = HashMap::default();
        let mut title_span: HashMap<&str, (i64, i64)> = HashMap::default();
        for item in &self.file.items {
            if item.title {
                continue;
            }
            let p = partial.get(item.code.as_str()).copied().unwrap_or(0.);
            let d = plan.get(item.code.as_str()).copied();
            let mut ancestor = item.code.as_str();
            while let Some((parent, _)) = ancestor.rsplit_once('.') {
                *title_sum.entry(parent).or_insert(0.) += p;
                if let Some(d) = d {
                    title_span
                        .entry(parent)
                        .and_modify(|(lo, hi)| {
                            *lo = (*lo).min(d.start);
                            *hi = (*hi).max(d.finish);
                        })
                        .or_insert((d.start, d.finish));
                }
                ancestor = parent;
            }
        }

        // The sheet: titles and partidas as `costo_unitario` rows, each hanging from its title.
        let mut id_of: HashMap<&str, String> = HashMap::default();
        let mut position: HashMap<&str, i64> = HashMap::default();
        for item in &self.file.items {
            let id = self.next(COST)?;
            let parent_code = item.code.rsplit_once('.').map(|(p, _)| p);
            let parent = parent_code.and_then(|p| id_of.get(p)).cloned();
            let at = position.entry(parent_code.unwrap_or("")).or_insert(0);
            let order = *at;
            *at += 1;
            let dates = if item.title {
                title_span.get(item.code.as_str()).map(|&(start, finish)| Dates { start, finish, length: calendar.length(&from_days(start), &from_days(finish)) })
            } else {
                plan.get(item.code.as_str()).copied()
            };
            let progress = task_progress.get(item.code.as_str()).map_or(Value::Null, |&p| real(p));
            let mut row = vec![
                ("id_costounitario", txt(&id)),
                ("descripcion_costo", txt(clip(&item.name))),
                ("numeracion_costo", txt(&item.code)),
                ("numeracion_norma", txt(&item.code)),
                ("posicion_costo", int(order)),
                ("id_presupuesto", txt(&budget_id)),
                ("id_costopadre", opt(parent.as_deref())),
                ("estado_expandido", txt("S")),
                ("tiene_composicion", txt("N")),
                ("estado_ajustado", txt("N")),
                ("duracion", dates.map_or(Value::Null, |d| int(d.length.into()))),
                ("fecha_inicio", dates.map_or(Value::Null, |d| txt(delphin_stamp(&from_days(d.start))))),
                ("fecha_fin", dates.map_or(Value::Null, |d| txt(delphin_stamp(&from_days(d.finish))))),
                ("es_hito", txt(if dates.is_some_and(|d| d.length == 0) { "S" } else { "N" })),
                ("porcentaje_completado", progress.clone()),
            ];
            if item.title {
                let sum = title_sum.get(item.code.as_str()).copied().unwrap_or(0.);
                row.extend([("costo_unitario", real(0.)), ("parcial_costo", real(rounded(sum, 2))), ("cantidad", real(0.)), ("productividad", real(0.)), ("magnitud_unidadtiempo", real(0.))]);
            } else {
                let q = quantity.get(item.code.as_str()).copied().unwrap_or(0.);
                row.extend([
                    ("id_unidad", opt(self.unit(&item.unit)?.as_deref())),
                    ("costo_unitario", real(unit_cost(&item.code))),
                    ("cantidad", real(q)),
                    ("cantidad_metrado", real(q)),
                    ("parcial_costo", real(partial.get(item.code.as_str()).copied().unwrap_or(0.))),
                    ("productividad", real(item.productivity)),
                    ("magnitud_unidadtiempo", real(item.hours)),
                    ("especificaciones", opt(Some(item.specs.as_str()))),
                    ("especificaciones_texto", txt(if item.specs.trim().is_empty() { "N" } else { "S" })),
                    ("fecha_costo", txt(delphin_date(&self.today))),
                    ("tiene_metrado", txt("N")),
                    ("tipo_rendimiento", txt("D")),
                    ("id_usuariocreate", opt(self.user.as_deref())),
                ]);
            }
            self.insert("costo_unitario", &row)?;
            if item.title {
                self.out.titles += 1;
            } else {
                self.out.items += 1;
                let key = (item.code.clone(), false);
                self.analysis(&key, &Place::Budget { cost: id.clone(), parent: None }, 1., &mut Vec::new())?;
                if let Some(d) = dates {
                    let schedule_id = self.next(SCHEDULE)?;
                    let start = txt(delphin_stamp(&from_days(d.start)));
                    let finish = txt(delphin_stamp(&from_days(d.finish)));
                    let length = int(d.length.into());
                    self.insert(
                        "programacion_costo",
                        &[
                            ("id_programacion", txt(&schedule_id)),
                            ("id_costounitario", txt(&id)),
                            ("duracion", length.clone()),
                            ("cantidad", real(quantity.get(item.code.as_str()).copied().unwrap_or(0.))),
                            ("porcentaje", real(100.)),
                            ("numero_periodo", int(0)),
                            ("porcentaje_avance", progress),
                            ("duracion_opt", length.clone()),
                            ("duracion_pes", length),
                            ("start_date", start.clone()),
                            ("end_date", finish.clone()),
                            ("start_date_opt", start.clone()),
                            ("end_date_opt", finish.clone()),
                            ("start_date_pes", start),
                            ("end_date_pes", finish),
                        ],
                    )?;
                    self.out.tasks += 1;
                }
            }
            id_of.insert(item.code.as_str(), id);
        }
        if !self.file.overheads.is_empty() {
            self.out.notes.push(format!("gastos generales: {} filas de detalle no se escribieron; el presupuesto lleva su porcentaje", self.file.overheads.len()));
        }

        // Predecesoras.
        if let Some(schedule) = &self.file.schedule {
            for task in &schedule.tasks {
                for link in &task.links {
                    let (Some(to), Some(from)) = (id_of.get(task.item.as_str()), id_of.get(link.from.as_str())) else { continue };
                    let link_id = self.next(LINK)?;
                    self.insert(
                        "dependencia_tarea",
                        &[
                            ("id_dependencia", txt(&link_id)),
                            ("id_costounitarioorigen", txt(from)),
                            ("id_costounitariodestino", txt(to)),
                            ("tipo", int(delphin_link_kind(&link.kind))),
                            ("id_proyecto", txt(&project_id)),
                            ("lag_size", int(link.lag.into())),
                        ],
                    )?;
                    self.out.links += 1;
                }
            }
        }
        if !self.file.footer.is_empty() {
            self.out.notes.push("pie: Delphin lleva gastos generales, utilidad e IGV del presupuesto; las demás líneas del pie de Metra no se escribieron".into());
        }
        self.save_counters()?;
        Ok((self.out, project_id))
    }

    /// Delphin's settings for a new project, the ones the template's `proyecto` has columns for.
    fn project_defaults(&self) -> Vec<(&'static str, Value)> {
        let columns = &self.columns["proyecto"];
        PROJECT_DEFAULTS
            .iter()
            .filter(|(column, _)| columns.contains(*column))
            .map(|&(column, setting)| {
                let value = match setting {
                    Setting::Text(text) => Value::Text(text.to_owned()),
                    Setting::Int(n) => Value::Integer(n),
                };
                (column, value)
            })
            .collect()
    }

    /// The next id of `counter`: past both Delphin's counter and the ids its table holds.
    fn next(&mut self, counter: Counter) -> Result<String, WriteError> {
        let (name, prefix, table, column) = counter;
        let last = match self.counters.get(name) {
            Some(&n) => n,
            None => {
                let stored: i64 = self
                    .db
                    .query_one("SELECT ultimo_numero FROM secuencia WHERE nombre_secuencia = ?1", vec![Value::Text(name.to_owned())])
                    .ok()
                    .flatten()
                    .and_then(|r| val_i64(&r, 0))
                    .unwrap_or(0);
                let held: i64 = if self.columns.get(table).is_some_and(|c| c.contains(column)) {
                    self.db
                        .query_one(&format!("SELECT COALESCE(MAX(CAST(SUBSTR({}, 3) AS INTEGER)), 0) FROM {}", quote_ident(column), quote_ident(table)), Vec::new())
                        .ok()
                        .flatten()
                        .and_then(|r| val_i64(&r, 0))
                        .unwrap_or(0)
                } else {
                    0
                };
                stored.max(held)
            }
        };
        let n = last + 1;
        self.counters.insert(name, n);
        Ok(format!("{prefix}{n:010}"))
    }

    fn save_counters(&self) -> Result<(), WriteError> {
        if !read::has_table(self.db, "secuencia")? {
            return Ok(());
        }
        for (name, &n) in &self.counters {
            let updated = self
                .db
                .execute("UPDATE secuencia SET ultimo_numero = ?2 WHERE nombre_secuencia = ?1", vec![Value::Text((*name).to_owned()), Value::Integer(n)])?;
            if updated == 0 {
                self.db
                    .execute("INSERT INTO secuencia (nombre_secuencia, ultimo_numero) VALUES (?1, ?2)", vec![Value::Text((*name).to_owned()), Value::Integer(n)])?;
            }
        }
        Ok(())
    }

    /// Inserts the columns of `row` the table has.
    fn insert(&self, table: &'static str, row: &[(&str, Value)]) -> Result<(), WriteError> {
        let Some(columns) = self.columns.get(table) else { return Ok(()) };
        let kept: Vec<&(&str, Value)> = row.iter().filter(|(c, _)| columns.contains(*c)).collect();
        if kept.is_empty() {
            return Ok(());
        }
        let names: Vec<String> = kept.iter().map(|(c, _)| quote_ident(c)).collect();
        let marks = ",?".repeat(kept.len());
        let sql = format!("INSERT INTO {} ({}) VALUES ({})", quote_ident(table), names.join(","), &marks[1..]);
        // Cached: a table's rows share their statement, compiled once, not per row.
        self.db.execute(&sql, kept.into_iter().map(|(_, v)| v.clone()).collect())?;
        Ok(())
    }

    fn has(&self, table: &str) -> bool {
        self.columns.get(table).is_some_and(|c| !c.is_empty())
    }

    /// The unit named `name` (by its description or abbreviation), added when Delphin has none.
    fn unit(&mut self, name: &str) -> Result<Option<String>, WriteError> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        let lower = name.to_lowercase();
        if let Some((id, ..)) = self.units.iter().find(|(_, d, a)| *a == lower || *d == lower) {
            return Ok(Some(id.clone()));
        }
        let id = self.next(UNIT)?;
        let percent = is_percent(name);
        let labor = self.types.iter().find(|(_, k)| *k == "labor").map(|(id, _)| id.clone());
        self.insert(
            "unidad",
            &[
                ("id_unidad", txt(&id)),
                ("descripcion_unidad", txt(name)),
                ("abreviatura_unidad", txt(name)),
                ("magnitud_unidad", real(if percent { 0.01 } else { 1. })),
                ("id_unidadbase", txt(&id)),
                ("es_unidadcosto", txt("S")),
                ("es_unidadtiempo", txt("N")),
                ("en_cronograma", txt("N")),
                ("es_unidadgasto", txt("N")),
                ("es_dependiente", txt(if percent { "S" } else { "N" })),
                ("id_tipocostodependencia", if percent { opt(labor.as_deref()) } else { Value::Null }),
                ("tipo_unidad", txt(if percent { "P" } else { "N" })),
                ("divisible", txt("N")),
            ],
        )?;
        self.units.push((id.clone(), lower.clone(), lower));
        Ok(Some(id))
    }

    /// The propietario named `name`, added when Delphin has none.
    fn owner(&mut self, name: &str) -> Result<String, WriteError> {
        let lower = name.to_lowercase();
        let found = self
            .db
            .query_rows("SELECT id_propietario, nombre_propietario FROM propietario", Vec::new())?
            .iter()
            .filter_map(|r| Some((val_str(r, 0)?, val_str(r, 1))))
            .find(|(_, n)| n.as_deref().is_some_and(|n| n.trim().to_lowercase() == lower));
        if let Some((id, _)) = found {
            return Ok(id);
        }
        let id = self.next(OWNER)?;
        self.insert("propietario", &[("id_propietario", txt(&id)), ("nombre_propietario", txt(clip(name)))])?;
        Ok(id)
    }

    /// The departamento, provincia and distrito Delphin has by those names (each inside the one
    /// before); a name it does not have is noted.
    fn place(&mut self, department: Option<&str>, province: Option<&str>, district: Option<&str>) -> Result<Location, WriteError> {
        let find = |db: &Connection, sql: &str, parent: Option<&str>, name: Option<&str>| -> Result<Option<String>, WriteError> {
            let Some(name) = name.map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty()) else { return Ok(None) };
            let rows = db.query_rows(sql, vec![Value::Text(parent.unwrap_or_default().to_owned())])?;
            Ok(rows
                .iter()
                .filter_map(|r| Some((val_str(r, 0)?, val_str(r, 1))))
                .find(|(_, n)| n.as_deref().is_some_and(|n| n.trim().to_lowercase() == name))
                .map(|(id, _)| id))
        };
        let tables = ["departamento", "provincia", "distrito"].iter().all(|t| read::has_table(self.db, t).unwrap_or(false));
        if !tables {
            return Ok((None, None, None));
        }
        let d = find(self.db, "SELECT id_departamento, nombre_departamento FROM departamento WHERE ?1 = ?1", None, department)?;
        let p = match &d {
            Some(d) => find(self.db, "SELECT id_provincia, nombre_provincia FROM provincia WHERE id_departamento = ?1", Some(d), province)?,
            None => None,
        };
        let t = match &p {
            Some(p) => find(self.db, "SELECT id_distrito, nombre_distrito FROM distrito WHERE id_provincia = ?1", Some(p), district)?,
            None => None,
        };
        for (what, name, id) in [("departamento", department, &d), ("provincia", province, &p), ("distrito", district, &t)] {
            if let (Some(name), None) = (name.filter(|n| !n.trim().is_empty()), id) {
                self.out.notes.push(format!("proyecto: {what} «{name}» no está en la base de Delphin; quedó vacío"));
            }
        }
        Ok((d, p, t))
    }

    /// GG, utilidad and IGV in %, from the pie's percentage lines.
    fn percents(&mut self) -> (f64, f64, f64) {
        let (mut overhead, mut profit, mut tax) = (0., 0., 0.);
        for line in &self.file.footer {
            if line.method != "percent" {
                continue;
            }
            let alias = line.alias.to_uppercase();
            let name = line.name.to_lowercase();
            if alias == "GG" || name.contains("gasto") {
                overhead += line.value;
            } else if alias == "UT" || name.contains("utilidad") {
                profit += line.value;
            } else if alias == "IGV" || name.contains("igv") {
                tax += line.value;
            } else {
                self.out.notes.push(format!("pie: «{}» ({}%) no tiene lugar en el presupuesto de Delphin", line.name, line.value));
            }
        }
        (overhead, profit, tax)
    }

    /// Each partida's dates, worked out in O(N + E) via Kahn's topological sort after its
    /// predecesoras, from the project's start or its «no empezar antes de».
    fn plan(&self, calendar: &Calendar) -> HashMap<&'a str, Dates> {
        let mut out = HashMap::default();
        let file: &'a ProjectFile = self.file;
        let Some(schedule) = &file.schedule else { return out };
        let origin = file.project.start_date.as_deref().map(days).unwrap_or_else(|| days(&self.today));
        let n = schedule.tasks.len();
        let index: HashMap<&str, usize> = schedule.tasks.iter().enumerate().map(|(i, t)| (t.item.as_str(), i)).collect();
        let mut indegree = vec![0usize; n];
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, task) in schedule.tasks.iter().enumerate() {
            for link in &task.links {
                if let Some(&from) = index.get(link.from.as_str()) {
                    indegree[i] += 1;
                    succ[from].push(i);
                }
            }
        }
        let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
        let mut done = vec![false; n];
        while let Some(i) = queue.pop_front() {
            let task = &schedule.tasks[i];
            out.insert(task.item.as_str(), dates_of(task, origin, calendar, &out));
            done[i] = true;
            for &next in &succ[i] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    queue.push_back(next);
                }
            }
        }
        // Any remaining tasks are in a cycle of predecesoras: start them with the project.
        for (i, task) in schedule.tasks.iter().enumerate() {
            if !done[i] {
                let length = task.days.unwrap_or(1);
                let start = calendar.next_work(origin);
                out.insert(task.item.as_str(), Dates { start, finish: finish_of(calendar, start, length), length });
            }
        }
        out
    }

    /// Writes the analysis of `owner` at `place`: one subtotal per cost type, then its rows.
    fn analysis(&mut self, owner: &Key, place: &Place, factor: f64, open: &mut Vec<Key>) -> Result<(), WriteError> {
        if open.contains(owner) {
            self.out.notes.push(format!("«{}» se usa dentro de sí misma; esa copia quedó vacía", owner.0));
            return Ok(());
        }
        open.push(owner.clone());
        let (subtotal_counter, component_counter, subtotal_table, component_table, owner_column, owner_id, parent) = match place {
            Place::Budget { cost, parent } => (SUBTOTAL, COMPONENT, "subtotal_costounitario", "composicion_costounitario", "id_costounitario", cost.clone(), parent.clone()),
            Place::Library { analysis, parent } => (ANALYSIS_SUBTOTAL, ANALYSIS_COMPONENT, "subtotal_analisiscosto", "composicion_analisiscosto", "id_analisiscosto", analysis.clone(), parent.clone()),
        };
        let acus = self.acus_of.get(owner).cloned().unwrap_or_default();
        let subs = self.subs_of.get(owner).cloned().unwrap_or_default();
        for &at in &acus {
            let kind = self.row_kind(at);
            if !self.types.iter().any(|(_, k)| *k == kind) {
                self.out.notes.push(format!("«{}»: Delphin no tiene el tipo de costo de «{}»; la fila no se escribió", owner.0, self.file.acus[at].input));
            }
        }
        let labor = self.costs.labor.get(owner).copied().unwrap_or(0.);
        for (type_id, kind) in self.types.clone() {
            let rows: Vec<usize> = acus.iter().copied().filter(|&at| self.row_kind(at) == kind).collect();
            let sub_rows: Vec<usize> = if kind == "subitem" { subs.clone() } else { Vec::new() };
            let total = rows.iter().map(|&at| self.costs.rows[at].1).sum::<f64>() + sub_rows.iter().map(|&at| self.costs.subs[at]).sum::<f64>();
            let subtotal_id = self.next(subtotal_counter)?;
            self.insert(
                subtotal_table,
                &[
                    ("id_subtotal", txt(&subtotal_id)),
                    (owner_column, txt(&owner_id)),
                    ("id_tipocosto", txt(&type_id)),
                    ("subtotal", real(rounded(total, 2))),
                    ("id_composicionpadre", opt(parent.as_deref())),
                    ("estado_expandido", txt("S")),
                    ("factor_cantidad", real(factor)),
                ],
            )?;
            let mut position = 0;
            for at in rows {
                let row = &self.file.acus[at];
                let Some(&input) = self.inputs.get(row.input.as_str()) else { continue };
                let percent = is_percent(&input.unit);
                let (per_unit, partial) = self.costs.rows[at];
                let unit = self.unit(&input.unit)?;
                let component_id = self.next(component_counter)?;
                self.insert(
                    component_table,
                    &[
                        ("id_composicion", txt(&component_id)),
                        ("descripcion_composicion", txt(clip(&input.name))),
                        ("id_subtotal", txt(&subtotal_id)),
                        ("personal_base", real(row.crew)),
                        ("id_unidad", opt(unit.as_deref())),
                        ("magnitud_unidadcomposicion", real(if percent { 0.01 } else { 1. })),
                        ("cantidad_composicion", real(per_unit)),
                        ("costo_composicion", real(if percent { rounded(labor, 2) } else { rounded(input.price, 2) })),
                        ("parcial_composicion", real(partial)),
                        ("codigo_clase", opt(input.index.as_deref())),
                        ("es_composiciondependiente", txt(if percent { "S" } else { "N" })),
                        ("es_subcomposicion", txt("N")),
                        ("posicion_composicion", int(position)),
                        ("porcentaje_desperdicio", real(row.waste)),
                        ("es_presupuestado", txt("S")),
                    ],
                )?;
                position += 1;
                self.out.rows += 1;
            }
            for at in sub_rows {
                let row = &self.file.subs[at];
                let key = (row.sub.clone(), row.sub_is_subitem);
                let Some(sub) = self.owners.get(&key) else { continue };
                let (name, unit_name, productivity, hours) = (sub.name.to_owned(), sub.unit.to_owned(), sub.productivity, sub.hours);
                let library = self.library(&key, open)?;
                let unit = self.unit(&unit_name)?;
                let component_id = self.next(component_counter)?;
                let price = self.costs.unit.get(&key).copied().unwrap_or(0.);
                self.insert(
                    component_table,
                    &[
                        ("id_composicion", txt(&component_id)),
                        ("descripcion_composicion", txt(clip(&name))),
                        ("id_subtotal", txt(&subtotal_id)),
                        ("personal_base", real(0.)),
                        ("id_unidad", opt(unit.as_deref())),
                        ("magnitud_unidadcomposicion", real(1.)),
                        ("cantidad_composicion", real(rounded(row.quantity, 4))),
                        ("costo_composicion", real(price)),
                        ("parcial_composicion", real(self.costs.subs[at])),
                        ("id_costoauxiliar", opt(library.as_deref())),
                        ("es_composiciondependiente", txt("N")),
                        ("es_subcomposicion", txt("N")),
                        ("posicion_composicion", int(position)),
                        ("productividad", real(productivity)),
                        ("magnitud_unidadtiempo", real(hours)),
                        ("porcentaje_desperdicio", real(row.waste)),
                        ("es_presupuestado", txt("S")),
                        ("tipo_rendimiento", txt("D")),
                    ],
                )?;
                position += 1;
                self.out.rows += 1;
                // Delphin keeps the subpartida's analysis under the row too.
                let nested = match place {
                    Place::Budget { cost, .. } => Place::Budget { cost: cost.clone(), parent: Some(component_id) },
                    Place::Library { analysis, .. } => Place::Library { analysis: analysis.clone(), parent: Some(component_id) },
                };
                self.analysis(&key, &nested, rounded(row.quantity, 4), open)?;
            }
        }
        open.pop();
        Ok(())
    }

    /// Metra's input type of an analysis row.
    fn row_kind(&self, at: usize) -> &'a str {
        let file: &'a ProjectFile = self.file;
        self.inputs.get(file.acus[at].input.as_str()).map_or("material", |i| i.kind.as_str())
    }

    /// The `analisis_costo` of a subpartida, written once with its analysis.
    fn library(&mut self, key: &Key, open: &mut Vec<Key>) -> Result<Option<String>, WriteError> {
        if !self.has("analisis_costo") {
            return Ok(None);
        }
        if let Some(id) = self.library_of.get(key) {
            return Ok(Some(id.clone()));
        }
        let Some(owner) = self.owners.get(key) else { return Ok(None) };
        let (name, unit_name, productivity, hours, specs) = (owner.name.to_owned(), owner.unit.to_owned(), owner.productivity, owner.hours, owner.specs.to_owned());
        let id = self.next(ANALYSIS)?;
        self.library_of.insert(key.clone(), id.clone());
        let unit = self.unit(&unit_name)?;
        self.insert(
            "analisis_costo",
            &[
                ("id_analisiscosto", txt(&id)),
                ("descripcion_costo", txt(clip(&name))),
                ("id_unidad", opt(unit.as_deref())),
                ("costo_unitario", real(self.costs.unit.get(key).copied().unwrap_or(0.))),
                ("fecha_costo", txt(delphin_date(&self.today))),
                ("especificaciones", opt(Some(specs.as_str()))),
                ("especificaciones_texto", txt(if specs.trim().is_empty() { "N" } else { "S" })),
                ("productividad", real(productivity)),
                ("magnitud_unidadtiempo", real(hours)),
                ("id_infraestructura", opt(self.infrastructure.as_deref())),
                ("tiene_composicion", txt("N")),
                ("id_usuariocreate", opt(self.user.as_deref())),
                ("tipo_rendimiento", txt("D")),
                ("cantidad", real(1.)),
            ],
        )?;
        self.out.analyses += 1;
        // A subpartida whose own analysis is being written (a cycle) keeps its id, no rows.
        if !open.contains(key) {
            self.analysis(key, &Place::Library { analysis: id.clone(), parent: None }, 1., open)?;
        }
        Ok(Some(id))
    }
}

/// A task's dates after its predecesoras (already placed in `placed`).
fn dates_of(task: &TaskInfo, origin: i64, calendar: &Calendar, placed: &HashMap<&str, Dates>) -> Dates {
    let length = task.days.unwrap_or(1);
    let mut earliest = task.start.as_deref().map(days).unwrap_or(origin).max(origin);
    for link in &task.links {
        let Some(p) = placed.get(link.from.as_str()) else { continue };
        let lag = i64::from(link.lag);
        let back = |finish: i64| if length == 0 { finish } else { calendar.add(finish, -(i64::from(length) - 1)) };
        let bound = match link.kind.as_str() {
            "ss" => calendar.add(p.start, lag),
            "ff" => back(calendar.add(p.finish, lag)),
            "sf" => back(calendar.add(p.start, lag)),
            _ => calendar.add(p.finish, 1 + lag),
        };
        earliest = earliest.max(bound);
    }
    let start = if length == 0 { earliest } else { calendar.next_work(earliest) };
    Dates { start, finish: finish_of(calendar, start, length), length }
}

fn finish_of(calendar: &Calendar, start: i64, length: u32) -> i64 {
    if length == 0 { start } else { calendar.add(start, i64::from(length) - 1) }
}

/// A name as long as Delphin takes.
fn clip(name: &str) -> String {
    name.trim().chars().take(NAME_MAX).collect()
}

fn txt(value: impl Into<String>) -> Value {
    Value::Text(value.into())
}

fn opt(value: Option<&str>) -> Value {
    value.map(str::trim).filter(|v| !v.is_empty()).map_or(Value::Null, |v| Value::Text(v.to_owned()))
}

fn real(value: f64) -> Value {
    Value::Real(value)
}

fn int(value: i64) -> Value {
    Value::Integer(value)
}
