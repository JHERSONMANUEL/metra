//! Full budget load queries and field lists shared between `BudgetRepository::load` and the
//! incremental reloads in `metra_presupuesto::reload`.
//!
//! Every query is complete SQL with `:project`; callers that read only part of a budget append a
//! `AND …` to the `WHERE` or reuse the select lists.

use metra_comun::{DbError, RecordId, db::Conn, rule::{Rule, Thing}};

use crate::{
    BudgetItem, FooterRow, FooterTemplate, OverheadRow, OverheadTemplate, SteelBar,
    model::{AcuRow, InputType, ProjectInput, SubRow},
};

/// Partidas and titles (select list; add `FROM project_item WHERE project = :project`).
pub const ITEMS: &str = "SELECT id, item, ifnull(code, '') AS code, kind, parent,
  ifnull(unit, '') AS unit, ifnull(specs, '') AS specs, productivity, ifnull(hours_per_day, 8) AS hours_per_day,
  total_quantity, 0.0 AS unit_cost, 0.0 AS total_cost, quantities, steel";

/// Same as [`ITEMS`], omitting `specs` (loaded lazily on demand in the UI to save 30-50 % RAM on large budgets).
pub const ITEMS_LITE: &str = "SELECT id, item, ifnull(code, '') AS code, kind, parent,
  ifnull(unit, '') AS unit, '' AS specs, productivity, ifnull(hours_per_day, 8) AS hours_per_day,
  total_quantity, 0.0 AS unit_cost, 0.0 AS total_cost, quantities, steel";

/// The project's inputs with the catalog's name, unit, type and index.
pub const INPUTS: &str = "SELECT pi.id AS id, pi.input AS input, i.name AS name, u.name AS unit_name,
  i.input_type AS type_id, t.name AS type_name, pi.price AS price, i.iu AS \"index\"
  FROM project_input pi
  JOIN input i ON i.id = pi.input
  JOIN unit u ON u.id = i.unit
  JOIN input_type t ON t.id = i.input_type";

/// ACU rows (select list; add `FROM project_acu a …`).
pub const ACUS: &str = "SELECT a.id AS id, a.src AS item_id, a.dst AS input_id, a.quantity AS quantity, a.crew_size AS crew_size,
  ifnull(a.waste, 0) AS waste, 0.0 AS labor_base, 0.0 AS applied_price, 0.0 AS partial_cost";

/// Subpartida rows (select list; add `FROM project_sub s …`).
pub const SUBS: &str = "SELECT s.id AS id, s.src AS item_id, s.dst AS sub_id, s.quantity AS quantity, ifnull(s.waste, 0) AS waste,
  0.0 AS applied_price, 0.0 AS partial_cost";

pub const OVERHEADS: &str = "SELECT id, section, position, kind, name, ifnull(unit, '') AS unit, quantity, months, share, price
  FROM project_overhead WHERE project = :project ORDER BY section, position";

pub const TERM: &str = "SELECT term_days FROM projects WHERE id = :project";

pub const FOOTER: &str = "SELECT id, position, alias, name, method, value, formula, highlight, iu AS \"index\"
  FROM project_footer WHERE project = :project ORDER BY position";

pub const TEMPLATES: &str = "SELECT id, name, json_array_length(lines) AS lines,
  (SELECT json_group_array(json_extract(j.value, '$.alias')) FROM json_each(footer_template.lines) j) AS aliases
  FROM footer_template ORDER BY name";

pub const OVERHEAD_TEMPLATES: &str = "SELECT id, name, json_array_length(rows) AS lines FROM overhead_template ORDER BY name";

pub const BARS: &str = "SELECT id, name, diameter, weight, hook, splice FROM steel_bar ORDER BY diameter, name";

pub const TYPES: &str = "SELECT id, name FROM input_type ORDER BY position";

/// Everything a budget is made of, as read from the database (before costing).
pub struct Loaded {
    pub items: Vec<BudgetItem>,
    pub inputs: Vec<ProjectInput>,
    pub input_types: Vec<InputType>,
    pub acus: Vec<AcuRow>,
    pub subs: Vec<SubRow>,
    pub term_days: Option<i64>,
    pub overheads: Vec<OverheadRow>,
    pub footer: Vec<FooterRow>,
    pub footer_templates: Vec<FooterTemplate>,
    pub overhead_templates: Vec<OverheadTemplate>,
    pub steel_bars: Vec<SteelBar>,
}

/// Reads the whole budget of `project` inside one atomic `read_tx` snapshot (acquires the WAL
/// read lock once instead of 12 times). `Rule::Gone(Project)` when it no longer exists.
pub async fn read(conn: &Conn, project: &RecordId) -> Result<Loaded, DbError> {
    read_with_items(conn, project, ITEMS).await
}

/// Same as [`read`], omitting `project_item.specs` so interactive UI tabs keep minimal RAM.
pub async fn read_lite(conn: &Conn, project: &RecordId) -> Result<Loaded, DbError> {
    read_with_items(conn, project, ITEMS_LITE).await
}

/// Reads the technical specifications (`specs`) of a single `project_item` on demand.
pub async fn read_item_specs(conn: &Conn, item: &RecordId) -> Result<String, DbError> {
    Ok(conn.sql("SELECT ifnull(specs, '') FROM project_item WHERE id = :id").bind("id", item).one::<String>().await?.unwrap_or_default())
}

async fn read_with_items(conn: &Conn, project: &RecordId, items_sql: &str) -> Result<Loaded, DbError> {
    conn.read_tx(async |conn| {
        // Single query checks project existence AND reads `term_days`.
        let term_days = conn
            .sql(TERM)
            .bind("project", project)
            .one::<Option<i64>>()
            .await?
            .ok_or(Rule::Gone(Thing::Project))?;
        let mut items: Vec<BudgetItem> = conn.sql(format!("{items_sql} FROM project_item WHERE project = :project ORDER BY code")).bind("project", project).all().await?;
        // Guarantee that every non-zero metrado lives in the Metrados (or Acero) table, even for
        // legacy databases created before import normalized scalar quantities.
        for item in &mut items {
            if !item.is_title() && item.quantities.is_empty() && item.steel.is_empty() && item.total_quantity.get() > 0. {
                item.quantities.push(crate::Measurement {
                    description: item.item.clone(),
                    times: crate::Amount::new(1.0),
                    count: item.total_quantity,
                    length: None,
                    width: None,
                    height: None,
                    formula: None,
                });
            }
        }
        let inputs = conn.sql(format!("{INPUTS} WHERE pi.project = :project ORDER BY i.name")).bind("project", project).all().await?;
        let input_types = conn.sql(TYPES).all().await?;
        // Direct index scan on `idx_project_acu_project` (IndexedSnapshot groups by `item_id` in O(N)).
        let acus = conn
            .sql(format!("{ACUS} FROM project_acu a WHERE a.project = :project"))
            .bind("project", project)
            .all()
            .await?;
        let subs = conn.sql(format!("{SUBS} FROM project_sub s WHERE s.project = :project")).bind("project", project).all().await?;
        let overheads = conn.sql(OVERHEADS).bind("project", project).all().await?;
        Ok(Loaded {
            items,
            inputs,
            input_types,
            acus,
            subs,
            term_days,
            overheads,
            footer: conn.sql(FOOTER).bind("project", project).all().await?,
            footer_templates: conn.sql(TEMPLATES).all().await?,
            overhead_templates: conn.sql(OVERHEAD_TEMPLATES).all().await?,
            steel_bars: conn.sql(BARS).all().await?,
        })
    })
    .await
}
