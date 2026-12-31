//! Reading a Delphin Express database: opened read-only, and only the rows of the chosen
//! presupuesto, filtered in SQL by its keys and only the columns the mapping uses.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::fmt;
use std::path::Path;

use super::sqlite::{Row, SqliteConn as Connection, Value, quote_ident};

/// The tables a database must have to be read (or written) as Delphin's.
pub const REQUIRED: [&str; 8] = ["proyecto", "presupuesto", "titulo", "costo_unitario", "subtotal_costounitario", "composicion_costounitario", "unidad", "tipo_costo"];

/// How many ids one `IN (…)` takes: well under SQLite's limit of bound parameters.
const CHUNK: usize = 500;

#[derive(Debug)]
pub enum ReadError {
    /// The file could not be opened as SQLite (missing, locked or not a database).
    Open(String),
    /// A SQLite database without Delphin's tables.
    NotDelphin(Vec<&'static str>),
    /// A query failed: a Delphin version with other columns, or a damaged file.
    Query(String),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(why) => write!(f, "no se pudo abrir como base SQLite: {why}"),
            Self::NotDelphin(missing) => write!(f, "no es una base de Delphin: le faltan las tablas {}", missing.join(", ")),
            Self::Query(why) => write!(f, "la base no se pudo leer (¿otra versión de Delphin?): {why}"),
        }
    }
}

impl From<turso::Error> for ReadError {
    fn from(error: turso::Error) -> Self {
        Self::Query(error.to_string())
    }
}

/// A presupuesto as the list shows it: one per row, named by its project (and by itself too
/// when the project has several, since Metra keeps one budget per project).
#[derive(Debug, Clone)]
pub struct BudgetRow {
    pub project: String,
    pub budget: String,
    pub name: String,
    pub client: Option<String>,
    pub date: Option<String>,
    pub total: Option<f64>,
    pub template: bool,
}

/// A presupuesto with the percentages of its pie.
#[derive(Debug, Clone, Default)]
pub struct Budget {
    pub id: String,
    pub overhead: f64,
    pub profit: f64,
    pub tax: f64,
    /// Percentages Metra's pie gets no line for: (what, percent).
    pub others: Vec<(&'static str, f64)>,
}

#[derive(Debug, Default)]
pub struct Project {
    pub name: String,
    pub client: Option<String>,
    pub department: Option<String>,
    pub province: Option<String>,
    pub district: Option<String>,
    pub locality: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub region: Option<f64>,
    pub base_month: Option<f64>,
    pub base_year: Option<f64>,
    /// Whether Saturdays and Sundays are working days (`trabaja_sabado`, `trabaja_domingo`).
    pub saturday: bool,
    pub sunday: bool,
    pub calendar: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Title {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub position: f64,
    pub number: Option<String>,
}

/// A `costo_unitario`: a partida or title of the sheet, or one used inside an analysis.
#[derive(Debug, Clone, Default)]
pub struct Cost {
    pub id: String,
    pub name: String,
    pub unit: Option<String>,
    pub unit_cost: Option<f64>,
    pub productivity: Option<f64>,
    pub hours: Option<f64>,
    pub title: Option<String>,
    pub number: Option<String>,
    pub position: f64,
    pub quantity: Option<f64>,
    pub specs: Option<String>,
    pub budget: Option<String>,
    /// The row it hangs from (`id_costopadre`): Delphin keeps its titles as `costo_unitario`
    /// rows that others hang from.
    pub parent: Option<String>,
    /// The cronograma: working days, start, finish, hito and avance (%).
    pub duration: Option<f64>,
    pub start: Option<String>,
    pub finish: Option<String>,
    pub milestone: bool,
    pub progress: Option<f64>,
}

/// A `subtotal_costounitario`: one cost type inside an analysis, or inside a composition row
/// that holds its own (`parent`).
#[derive(Debug, Clone)]
pub struct Subtotal {
    pub id: String,
    pub cost: Option<String>,
    pub kind: Option<String>,
    pub parent: Option<String>,
}

/// A `composicion_costounitario`: one row of an analysis.
#[derive(Debug, Clone)]
pub struct Component {
    pub id: String,
    pub name: String,
    pub subtotal: String,
    pub crew: Option<f64>,
    pub unit: Option<String>,
    pub quantity: Option<f64>,
    pub price: Option<f64>,
    pub partial: Option<f64>,
    pub auxiliary: Option<String>,
    pub class: Option<String>,
    pub nested: bool,
    pub position: f64,
    pub productivity: Option<f64>,
    pub hours: Option<f64>,
    pub waste: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Unit {
    pub name: String,
    /// The cost type a percentage unit is taken over (`%mo` → labor).
    pub over: Option<String>,
    pub kind: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FooterLine {
    pub name: String,
    pub percent: Option<f64>,
    pub amount: Option<f64>,
    pub formula: Option<String>,
    pub key: Option<String>,
}

/// A predecesora: `from` must happen before `to` (both `costo_unitario` ids).
#[derive(Debug, Clone)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub kind: Option<String>,
    pub lag: f64,
}

/// A day off of the project's calendar: a fixed date range, or a day of a month every year.
#[derive(Debug, Clone)]
pub struct Holiday {
    pub from: Option<String>,
    pub to: Option<String>,
    pub day: Option<f64>,
    pub month: Option<f64>,
}

/// Everything the conversion needs of one presupuesto.
#[derive(Debug, Default)]
pub struct Source {
    pub project: Project,
    pub budget: Budget,
    /// The name the file takes (`BudgetRow::name`).
    pub file_name: String,
    pub titles: Vec<Title>,
    /// The presupuesto's partidas, then the ones its analyses use from elsewhere.
    pub costs: Vec<Cost>,
    pub subtotals: Vec<Subtotal>,
    pub components: Vec<Component>,
    pub units: HashMap<String, Unit>,
    /// Cost type id → its name (`MANO DE OBRA`…).
    pub cost_types: HashMap<String, String>,
    pub footer: Vec<FooterLine>,
    pub links: Vec<Link>,
    pub holidays: Vec<Holiday>,
    /// Rows of the project that are counted, not converted: (table, rows, why).
    pub skipped: Vec<(&'static str, usize, &'static str)>,
}

pub struct Delphin {
    db: Connection,
}

impl Delphin {
    /// Opens `path` read-only (Turso never writes to it) and checks it has Delphin's tables.
    pub fn open(path: &Path) -> Result<Self, ReadError> {
        let db = Connection::open_read_only(path).map_err(|e| ReadError::Open(e.to_string()))?;
        check_tables(&db)?;
        Ok(Self { db })
    }

    /// Runs `sql` with `params` and maps each row, reusing compiled SQLite statements.
    fn rows<T>(&self, sql: &str, params: &[&str], map: impl Fn(&Row) -> T) -> Result<Vec<T>, ReadError> {
        let bound: Vec<Value> = params.iter().map(|&s| Value::Text(s.to_owned())).collect();
        let raw = self.db.query_rows(sql, bound)?;
        Ok(raw.iter().map(map).collect())
    }

    /// `sql` with `{ids}` replaced by the marks of each chunk of `ids`, all rows together.
    fn rows_in<T>(&self, sql: &str, ids: &[String], map: impl Fn(&Row) -> T) -> Result<Vec<T>, ReadError> {
        let mut out = Vec::new();
        for chunk in ids.chunks(CHUNK) {
            let marks = vec!["?"; chunk.len()].join(",");
            let params: Vec<&str> = chunk.iter().map(String::as_str).collect();
            out.extend(self.rows(&sql.replace("{ids}", &marks), &params, &map)?);
        }
        Ok(out)
    }

    fn count(&self, sql: &str, params: &[&str]) -> Result<usize, ReadError> {
        let counted = self.rows(sql, params, |row| number(row, 0).unwrap_or(0.) as usize)?;
        Ok(counted.first().copied().unwrap_or(0))
    }

    /// Every presupuesto of the database, by project name, with what the list shows. A
    /// presupuesto whose project is gone (Delphin leaves some behind) is not listed.
    pub fn budgets(&self) -> Result<Vec<BudgetRow>, ReadError> {
        let sql = "SELECT p.id_proyecto, b.id_presupuesto, p.nombre_proyecto, b.nombre_presupuesto, o.nombre_propietario, p.fecha_proyecto, \
                   COALESCE(NULLIF(b.total_presupuesto, 0), b.costo_directo), p.es_plantilla, \
                   (SELECT COUNT(*) FROM presupuesto c WHERE c.id_proyecto = p.id_proyecto) \
                   FROM presupuesto b JOIN proyecto p ON p.id_proyecto = b.id_proyecto \
                   LEFT JOIN propietario o ON o.id_propietario = p.id_propietario \
                   ORDER BY p.nombre_proyecto, b.posicion_presupuesto, b.numeracion_presupuesto";
        self.rows(sql, &[], |row| {
            let project = text(row, 2).unwrap_or_default();
            let budget = text(row, 3).unwrap_or_default();
            let several = number(row, 8).unwrap_or(1.) > 1.;
            BudgetRow {
                project: text(row, 0).unwrap_or_default(),
                budget: text(row, 1).unwrap_or_default(),
                name: if several && !budget.is_empty() { format!("{project} - {budget}") } else { project },
                client: text(row, 4),
                date: text(row, 5),
                total: number(row, 6),
                template: text(row, 7).as_deref() == Some("S"),
            }
        })
    }

    /// What the conversion needs of the presupuesto `row` names.
    pub fn read(&self, row: &BudgetRow) -> Result<Source, ReadError> {
        let project = self.project(&row.project)?;
        let budget = self.budget(&row.budget)?;
        let b = row.budget.as_str();
        let titles = self.rows("SELECT id_titulo, descripcion_titulo, id_titulopadre, posicion_titulo, numeracion_titulo FROM titulo WHERE id_presupuesto = ?1", &[b], |row| Title {
            id: text(row, 0).unwrap_or_default(),
            name: text(row, 1).unwrap_or_default(),
            parent: text(row, 2),
            position: number(row, 3).unwrap_or(0.),
            number: text(row, 4),
        })?;
        let cu_cols = self.columns("costo_unitario")?;
        let cu_col = |name: &'static str| if cu_cols.contains(name) { name } else { "NULL" };
        let cost_sql = format!(
            "SELECT id_costounitario, descripcion_costo, id_unidad, costo_unitario, productividad, magnitud_unidadtiempo, id_titulo, \
             numeracion_costo, posicion_costo, cantidad, {}, id_presupuesto, {}, {}, {}, {}, {}, {} FROM costo_unitario",
            cu_col("especificaciones"),
            cu_col("id_costopadre"),
            cu_col("duracion"),
            cu_col("fecha_inicio"),
            cu_col("fecha_fin"),
            cu_col("es_hito"),
            cu_col("porcentaje_completado"),
        );
        let cost = |row: &Row| Cost {
            id: text(row, 0).unwrap_or_default(),
            name: text(row, 1).unwrap_or_default(),
            unit: text(row, 2),
            unit_cost: number(row, 3),
            productivity: number(row, 4),
            hours: number(row, 5),
            title: text(row, 6),
            number: text(row, 7),
            position: number(row, 8).unwrap_or(0.),
            quantity: number(row, 9),
            specs: text(row, 10),
            budget: text(row, 11),
            parent: text(row, 12),
            duration: number(row, 13),
            start: text(row, 14),
            finish: text(row, 15),
            milestone: text(row, 16).as_deref() == Some("S"),
            progress: number(row, 17),
        };
        let mut costs = self.rows(&format!("{cost_sql} WHERE id_presupuesto = ?1"), &[b], cost)?;
        let sub_cols = self.columns("subtotal_costounitario")?;
        let sub_parent = if sub_cols.contains("id_composicionpadre") { "id_composicionpadre" } else { "NULL" };
        let subtotal_sql = format!("SELECT id_subtotal, id_costounitario, id_tipocosto, {sub_parent} FROM subtotal_costounitario");
        let subtotal = |row: &Row| Subtotal { id: text(row, 0).unwrap_or_default(), cost: text(row, 1), kind: text(row, 2), parent: text(row, 3) };
        let comp_cols = self.columns("composicion_costounitario")?;
        let comp_col = |name: &'static str| if comp_cols.contains(name) { name } else { "NULL" };
        let component_sql = format!(
            "SELECT id_composicion, descripcion_composicion, id_subtotal, personal_base, id_unidad, cantidad_composicion, \
             costo_composicion, parcial_composicion, {}, {}, {}, posicion_composicion, {}, {}, {} FROM composicion_costounitario",
            comp_col("id_costoauxiliar"),
            comp_col("codigo_clase"),
            comp_col("es_subcomposicion"),
            comp_col("productividad"),
            comp_col("magnitud_unidadtiempo"),
            comp_col("porcentaje_desperdicio"),
        );
        let component = |row: &Row| Component {
            id: text(row, 0).unwrap_or_default(),
            name: text(row, 1).unwrap_or_default(),
            subtotal: text(row, 2).unwrap_or_default(),
            crew: number(row, 3),
            unit: text(row, 4),
            quantity: number(row, 5),
            price: number(row, 6),
            partial: number(row, 7),
            auxiliary: text(row, 8),
            class: text(row, 9),
            nested: text(row, 10).as_deref() == Some("S"),
            position: number(row, 11).unwrap_or(0.),
            productivity: number(row, 12),
            hours: number(row, 13),
            waste: number(row, 14),
        };
        const OF_BUDGET: &str = "(SELECT id_costounitario FROM costo_unitario WHERE id_presupuesto = ?1)";
        let mut subtotals = self.rows(&format!("{subtotal_sql} WHERE id_costounitario IN {OF_BUDGET}"), &[b], subtotal)?;
        let mut components = self.rows(&format!("{component_sql} WHERE id_subtotal IN (SELECT id_subtotal FROM subtotal_costounitario WHERE id_costounitario IN {OF_BUDGET})"), &[b], component)?;
        // What the analyses hold beyond the presupuesto's own partidas, read by id until nothing
        // new is named. Delphin copies a subpartida's analysis under the row that uses it
        // (subtotals with `id_composicionpadre`, usually already read with their partida); only a
        // row without that copy needs its own subtotals (`es_subcomposicion`) or the
        // `costo_unitario` its `id_costoauxiliar` names.
        let mut known_costs: HashSet<String> = costs.iter().map(|c| c.id.clone()).collect();
        let mut known_subtotals: HashSet<String> = subtotals.iter().map(|s| s.id.clone()).collect();
        let mut copied: HashSet<String> = subtotals.iter().filter_map(|s| s.parent.clone()).collect();
        let mut from = 0;
        loop {
            let mut nested_frontier: Vec<String> = Vec::new();
            let mut cost_frontier: Vec<String> = Vec::new();
            for c in components[from..].iter().filter(|c| !copied.contains(&c.id)) {
                if c.nested {
                    nested_frontier.push(c.id.clone());
                }
                if let Some(aux) = &c.auxiliary
                    && known_costs.insert(aux.clone())
                {
                    cost_frontier.push(aux.clone());
                }
            }
            from = components.len();
            if nested_frontier.is_empty() && cost_frontier.is_empty() {
                break;
            }
            let new_costs = self.rows_in(&format!("{cost_sql} WHERE id_costounitario IN ({{ids}})"), &cost_frontier, cost)?;
            let mut new_subtotals = self.rows_in(&format!("{subtotal_sql} WHERE id_costounitario IN ({{ids}})"), &cost_frontier, subtotal)?;
            if sub_cols.contains("id_composicionpadre") {
                new_subtotals.extend(self.rows_in(&format!("{subtotal_sql} WHERE id_composicionpadre IN ({{ids}})"), &nested_frontier, subtotal)?);
            }
            new_subtotals.retain(|s| known_subtotals.insert(s.id.clone()));
            let ids: Vec<String> = new_subtotals.iter().map(|s| s.id.clone()).collect();
            let new_components = self.rows_in(&format!("{component_sql} WHERE id_subtotal IN ({{ids}})"), &ids, component)?;
            copied.extend(new_subtotals.iter().filter_map(|s| s.parent.clone()));
            costs.extend(new_costs);
            subtotals.extend(new_subtotals);
            components.extend(new_components);
        }
        let unit_ids: Vec<String> = costs.iter().filter_map(|c| c.unit.clone()).chain(components.iter().filter_map(|c| c.unit.clone())).collect::<HashSet<_>>().into_iter().collect();
        let units = self
            .rows_in("SELECT id_unidad, descripcion_unidad, abreviatura_unidad, id_tipocostodependencia, tipo_unidad FROM unidad WHERE id_unidad IN ({ids})", &unit_ids, |row| {
                let name = text(row, 1).or_else(|| text(row, 2)).unwrap_or_default();
                (text(row, 0).unwrap_or_default(), Unit { name, over: text(row, 3), kind: text(row, 4) })
            })?
            .into_iter()
            .collect();
        let cost_types =
            self.rows("SELECT id_tipocosto, descripcion_tipocosto FROM tipo_costo", &[], |row| (text(row, 0).unwrap_or_default(), text(row, 1).unwrap_or_default()))?.into_iter().collect();
        let footer = if self.has_table("titulo_pie")? {
            self.rows("SELECT descripcion_titulo, porcentaje_titulo, costo_titulo, formula, clave FROM titulo_pie WHERE id_presupuesto = ?1 ORDER BY posicion_titulo", &[b], |row| FooterLine {
                name: text(row, 0).unwrap_or_default(),
                percent: number(row, 1),
                amount: number(row, 2),
                formula: text(row, 3),
                key: text(row, 4),
            })?
        } else {
            Vec::new()
        };
        let links = self.links(b)?;
        let holidays = match &project.calendar {
            Some(calendar) if self.has_table("excepcion")? => {
                self.rows("SELECT fecha_inicio, fecha_fin, dia_mes, numero_mes FROM excepcion WHERE CAST(id_calendario AS TEXT) = ?1", &[calendar.as_str()], |row| Holiday {
                    from: text(row, 0),
                    to: text(row, 1),
                    day: number(row, 2),
                    month: number(row, 3),
                })?
            }
            _ => Vec::new(),
        };
        let mut skipped = Vec::new();
        for (table, sql, why) in [
            ("titulo_gasto", "SELECT COUNT(*) FROM titulo_gasto WHERE id_presupuesto = ?1", GG_WHY),
            ("costo_unitariogasto", "SELECT COUNT(*) FROM costo_unitariogasto WHERE id_titulo IN (SELECT id_titulo FROM titulo_gasto WHERE id_presupuesto = ?1)", GG_WHY),
            ("titulo_indice", "SELECT COUNT(*) FROM titulo_indice WHERE id_presupuesto = ?1", "fórmula polinómica: el .metra no lleva monomios; Metra propone los suyos"),
        ] {
            if self.has_table(table)? {
                let rows = self.count(sql, &[b])?;
                if rows > 0 {
                    skipped.push((table, rows, why));
                }
            }
        }
        Ok(Source { project, budget, file_name: row.name.clone(), titles, costs, subtotals, components, units, cost_types, footer, links, holidays, skipped })
    }

    /// The predecesoras between the presupuesto's partidas: `dependencia_tarea` (with its
    /// desfase) and the older `dependencia_costo`, whichever the database has.
    fn links(&self, budget: &str) -> Result<Vec<Link>, ReadError> {
        const OF_BUDGET: &str = "(SELECT id_costounitario FROM costo_unitario WHERE id_presupuesto = ?1)";
        let mut links = Vec::new();
        if self.has_table("dependencia_tarea")? {
            let sql = format!("SELECT id_costounitarioorigen, id_costounitariodestino, tipo, lag_size FROM dependencia_tarea WHERE id_costounitariodestino IN {OF_BUDGET}");
            links.extend(self.rows(&sql, &[budget], link)?.into_iter().flatten());
        }
        if self.has_table("dependencia_costo")? {
            let mut seen: rustc_hash::FxHashSet<(String, String)> = links.iter().map(|l| (l.from.clone(), l.to.clone())).collect();
            let sql = format!("SELECT id_costounitario, id_costounitariodestino, tipo, 0 FROM dependencia_costo WHERE id_costounitariodestino IN {OF_BUDGET}");
            for found in self.rows(&sql, &[budget], link)?.into_iter().flatten() {
                if seen.insert((found.from.clone(), found.to.clone())) {
                    links.push(found);
                }
            }
        }
        Ok(links)
    }

    fn budget(&self, id: &str) -> Result<Budget, ReadError> {
        let cols = self.columns("presupuesto")?;
        let col = |name: &'static str| if cols.contains(name) { name } else { "NULL" };
        let sql = format!(
            "SELECT id_presupuesto, porcentaje_gasto, porcentaje_utilidad, porcentaje_igv, {}, {}, {} FROM presupuesto WHERE id_presupuesto = ?1",
            col("porcentaje_supervision"),
            col("porcentaje_impuestootro"),
            col("monto_gastootro"),
        );
        let mut found = self.rows(&sql, &[id], |row| {
            let others = [("supervisión (%)", number(row, 4)), ("otro impuesto (%)", number(row, 5)), ("otros gastos (monto)", number(row, 6))]
                .into_iter()
                .filter_map(|(what, value)| value.filter(|v| *v != 0.).map(|v| (what, v)))
                .collect();
            Budget { id: text(row, 0).unwrap_or_default(), overhead: number(row, 1).unwrap_or(0.), profit: number(row, 2).unwrap_or(0.), tax: number(row, 3).unwrap_or(0.), others }
        })?;
        found.pop().ok_or_else(|| ReadError::Query(format!("el presupuesto {id} no existe")))
    }

    fn project(&self, id: &str) -> Result<Project, ReadError> {
        let cols = self.columns("proyecto")?;
        let pcol = |name: &str| if cols.contains(name) { format!("p.{name}") } else { "NULL".to_owned() };
        let sql = format!(
            "SELECT p.nombre_proyecto, o.nombre_propietario, d.nombre_departamento, v.nombre_provincia, t.nombre_distrito, l.nombre_localidad, \
             {}, {}, {}, {}, {}, {}, {}, {} \
             FROM proyecto p \
             LEFT JOIN propietario o ON o.id_propietario = p.id_propietario \
             LEFT JOIN departamento d ON d.id_departamento = p.id_departamento \
             LEFT JOIN provincia v ON v.id_provincia = p.id_provincia \
             LEFT JOIN distrito t ON t.id_distrito = p.id_distrito \
             LEFT JOIN localidad l ON l.id_localidad = p.id_localidad \
             WHERE p.id_proyecto = ?1",
            pcol("fecha_inicio"),
            pcol("fecha_fin"),
            pcol("numero_region"),
            pcol("mes_base"),
            pcol("anio_base"),
            pcol("trabaja_sabado"),
            pcol("trabaja_domingo"),
            pcol("id_calendario"),
        );
        let mut found = self.rows(&sql, &[id], |row| Project {
            name: text(row, 0).unwrap_or_default(),
            client: text(row, 1),
            department: text(row, 2),
            province: text(row, 3),
            district: text(row, 4),
            locality: text(row, 5),
            start: text(row, 6),
            end: text(row, 7),
            region: number(row, 8),
            base_month: number(row, 9),
            base_year: number(row, 10),
            saturday: text(row, 11).as_deref() == Some("S"),
            sunday: text(row, 12).as_deref() == Some("S"),
            calendar: text(row, 13),
        })?;
        found.pop().ok_or_else(|| ReadError::Query(format!("el proyecto {id} no existe")))
    }

    /// Column names of `table` (lowercased), used to fall back to `NULL` on older Delphin schemas.
    fn columns(&self, table: &str) -> Result<HashSet<String>, ReadError> {
        let raw = self.db.query_rows(&format!("PRAGMA table_info({})", quote_ident(table)), Vec::new())?;
        let mut names = HashSet::default();
        for row in &raw {
            if let Some(name) = text(row, 1) {
                names.insert(name.to_lowercase());
            }
        }
        Ok(names)
    }

    fn has_table(&self, name: &str) -> Result<bool, ReadError> {
        has_table(&self.db, name)
    }
}

const GG_WHY: &str = "gastos generales detallados: su estructura no se comprobó con datos reales; el pie lleva el porcentaje de GG";

/// A link row, if it names both ends.
fn link(row: &Row) -> Option<Link> {
    Some(Link { from: text(row, 0)?, to: text(row, 1)?, kind: text(row, 2), lag: number(row, 3).unwrap_or(0.) })
}

/// Refuses a database without Delphin's tables, naming the missing ones (one `sqlite_master` scan).
pub fn check_tables(db: &Connection) -> Result<(), ReadError> {
    let raw = db.query_rows("SELECT name FROM sqlite_master WHERE type = 'table'", Vec::new()).map_err(|e| ReadError::Open(e.to_string()))?;
    let mut present: rustc_hash::FxHashSet<String> = rustc_hash::FxHashSet::default();
    for row in &raw {
        if let Some(name) = text(row, 0) {
            present.insert(name);
        }
    }
    let missing: Vec<&'static str> = REQUIRED.iter().copied().filter(|&name| !present.contains(name)).collect();
    if missing.is_empty() { Ok(()) } else { Err(ReadError::NotDelphin(missing)) }
}

pub fn has_table(db: &Connection, name: &str) -> Result<bool, ReadError> {
    let row = db.query_one("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1", vec![Value::Text(name.to_owned())])?;
    Ok(row.is_some())
}

/// A column as text: UTF-8 (Delphin's), trimmed; empty is none.
pub fn text(row: &Row, at: usize) -> Option<String> {
    match row.get(at)? {
        Value::Text(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Integer(n) => Some(n.to_string()),
        Value::Real(n) => Some(n.to_string()),
        Value::Null | Value::Blob(_) => None,
    }
}

/// A column as a number: Delphin's NUMERIC columns hold integers, reals or text.
pub fn number(row: &Row, at: usize) -> Option<f64> {
    match row.get(at)? {
        Value::Integer(n) => Some(*n as f64),
        Value::Real(n) => Some(*n),
        Value::Text(s) => s.trim().replace(',', ".").parse().ok(),
        Value::Null | Value::Blob(_) => None,
    }
}
