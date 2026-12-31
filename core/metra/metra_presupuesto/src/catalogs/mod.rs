//! The catalogs of a database: what every project of it shares. Names of inputs and partidas
//! (thousands: read by the beginning of the name, through its index, a page at a time), and the
//! short lists (unified indices, units, steel bars: read whole and filtered here). Each row says
//! how many projects and rows use it, so the screen can show the used, the unused or all, and warn before a
//! change reaches every project (`change.rs`).

use std::future::Future;

use metra_comun::{
    DbError, RecordId,
    db::Conn,
    texto::{fold, key as catalog_key},
};
use metra_conexion::conexion::{ConnectionError, Refusal, Session};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Deserialize;

mod change;
mod replace;

pub use change::{CatalogChange, CleanReport, change_catalog, clean_catalogs};

/// Catalog queries and mutations on `metra_conexion::Session`.
pub trait CatalogStore {
    fn catalog(&self, list: CatalogList, typed: &str, usage: Usage, page: usize) -> impl Future<Output = Result<CatalogPage, ConnectionError>> + Send;
    fn may_edit_catalogs(&self) -> bool;
    fn change_catalog(&self, change: CatalogChange) -> impl Future<Output = Result<usize, ConnectionError>> + Send;
    fn clean_catalogs(&self) -> impl Future<Output = Result<CleanReport, ConnectionError>> + Send;
}

impl CatalogStore for Session {
    async fn catalog(&self, list: CatalogList, typed: &str, usage: Usage, page: usize) -> Result<CatalogPage, ConnectionError> {
        let conn = self.scoped_conn().await?;
        Ok(list_catalog(&conn, list, typed, usage, page).await?)
    }

    fn may_edit_catalogs(&self) -> bool {
        self.may_manage_projects()
    }

    async fn change_catalog(&self, change: CatalogChange) -> Result<usize, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotEditCatalogs.into());
        }
        let conn = self.scoped_conn().await?;
        Ok(change_catalog(&conn, change).await?)
    }

    async fn clean_catalogs(&self) -> Result<CleanReport, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotEditCatalogs.into());
        }
        let conn = self.scoped_conn().await?;
        Ok(clean_catalogs(&conn).await?)
    }
}

/// Which rows of a list are shown: those some project uses (the default), those nothing uses
/// (they leave without touching anything), or all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Usage {
    #[default]
    Used,
    Unused,
    All,
}

impl Usage {
    pub const ALL: [Self; 3] = [Self::Used, Self::Unused, Self::All];

    /// Its key: what its texts are named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::Used => "used",
            Self::Unused => "unused",
            Self::All => "all",
        }
    }

    /// A row that `uses` uses is shown.
    fn keeps(self, uses: u32) -> bool {
        match self {
            Self::Used => uses > 0,
            Self::Unused => uses == 0,
            Self::All => true,
        }
    }
}

/// The lists a database has, in the order they are offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogList {
    Inputs,
    Items,
    Indices,
    Units,
    Bars,
}

impl CatalogList {
    pub const ALL: [Self; 5] = [Self::Inputs, Self::Items, Self::Indices, Self::Units, Self::Bars];

    /// Its key: what its texts are named after.
    pub fn key(self) -> &'static str {
        match self {
            Self::Inputs => "inputs",
            Self::Items => "items",
            Self::Indices => "indices",
            Self::Units => "units",
            Self::Bars => "bars",
        }
    }

    /// How many columns it shows besides the name (`a`, `b`, `c`, `d` in that order).
    pub fn columns(self) -> usize {
        match self {
            Self::Bars => 4,
            Self::Inputs => 3,
            Self::Items | Self::Indices => 1,
            Self::Units => 0,
        }
    }

    /// Its rows belong to projects (inputs and partidas): the list says in how many.
    pub fn per_project(self) -> bool {
        matches!(self, Self::Inputs | Self::Items)
    }

    /// Its entries can be replaced by another one everywhere (and looked for written twice):
    /// inputs, partidas and units. Indices are known by their code, bars are copied into rows.
    pub fn replaceable(self) -> bool {
        matches!(self, Self::Inputs | Self::Items | Self::Units)
    }

    /// The table its records are in.
    pub(crate) fn table(self) -> &'static str {
        match self {
            Self::Inputs => "input",
            Self::Items => "item",
            Self::Indices => "unified_index",
            Self::Units => "unit",
            Self::Bars => "steel_bar",
        }
    }
}

/// A row as read, before what uses it is counted.
#[derive(Deserialize)]
struct Row {
    id: RecordId,
    name: String,
    a: String,
    b: String,
    c: String,
    d: String,
    kind: String,
}

#[derive(Deserialize)]
struct BarRow {
    id: RecordId,
    name: String,
    diameter: f64,
    weight: f64,
    hook: f64,
    splice: f64,
}

#[derive(Deserialize)]
struct RecordUse {
    record: RecordId,
    project: Option<RecordId>,
    n: u32,
}

#[derive(Deserialize)]
struct TextUse {
    text: String,
    n: u32,
}

#[derive(Deserialize)]
struct TemplateLineIu {
    iu: Option<String>,
}

#[derive(Deserialize)]
struct SteelBarRef {
    bar: String,
}

/// A row of a list: its name, what its columns show (unit, type, IU…) as text, and how much
/// of the database uses it.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogEntry {
    pub id: RecordId,
    pub name: String,
    pub a: String,
    pub b: String,
    pub c: String,
    pub d: String,
    /// An input's type (`labor`, `material`…); empty in the other lists.
    pub kind: String,
    /// Projects that use it (inputs and partidas only).
    pub projects: u32,
    /// What uses it: partidas (inputs, partidas, bars), catalog inputs and partidas (units),
    /// inputs and pie lines (indices). Zero: nothing, it can leave without touching anything.
    pub uses: u32,
}

impl From<Row> for CatalogEntry {
    fn from(Row { id, name, a, b, c, d, kind }: Row) -> Self {
        Self { id, name, a, b, c, d, kind, projects: 0, uses: 0 }
    }
}

/// Rows per page in the catalogs table: fast async queries and snappy UI rendering.
pub const CATALOG_PAGE: usize = 100;

/// One page of catalog rows along with the exact total matching rows and pagination flags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogPage {
    pub rows: Vec<CatalogEntry>,
    pub total: usize,
    pub page: usize,
    pub more: bool,
}

struct PageQuery<'a> {
    key: &'a str,
    upper: &'a str,
    filtered: bool,
    usage: Usage,
    page: usize,
    start: usize,
    limit: usize,
}

/// One page (`0`-based) of `list` for what is `typed` (all, when empty) and those `usage` keeps,
/// with the exact total matching count.
pub async fn list_catalog(connection: &Conn, list: CatalogList, typed: &str, usage: Usage, page: usize) -> Result<CatalogPage, DbError> {
    let key = catalog_key(typed);
    let filtered = !key.is_empty();
    let upper = format!("{key}{}", char::MAX);
    let start = page.saturating_mul(CATALOG_PAGE);
    let limit = CATALOG_PAGE + 1;
    let query = PageQuery { key: &key, upper: &upper, filtered, usage, page, start, limit };

    match list {
        CatalogList::Inputs => list_inputs(connection, &query).await,
        CatalogList::Items => list_items(connection, &query).await,
        CatalogList::Indices => list_indices(connection, typed, usage, page, start).await,
        CatalogList::Units => list_units(connection, typed, usage, page, start).await,
        CatalogList::Bars => list_bars(connection, typed, usage, page, start).await,
    }
}

async fn list_inputs(conn: &Conn, q: &PageQuery<'_>) -> Result<CatalogPage, DbError> {
    let mut conds: Vec<&'static str> = Vec::new();
    if q.filtered {
        conds.push("i.key >= :key AND i.key < :upper");
    }
    match q.usage {
        Usage::Used => conds.push("EXISTS (SELECT 1 FROM project_input pi WHERE pi.input = i.id)"),
        Usage::Unused => conds.push("NOT EXISTS (SELECT 1 FROM project_input pi WHERE pi.input = i.id)"),
        Usage::All => {}
    }
    let where_clause = if conds.is_empty() { String::new() } else { format!("WHERE {}", conds.join(" AND ")) };

    let total = conn
        .sql(format!("SELECT COUNT(*) FROM input i {where_clause}"))
        .bind("key", q.key)
        .bind("upper", q.upper)
        .one::<i64>()
        .await?
        .unwrap_or(0) as usize;

    let raw: Vec<Row> = conn
        .sql(format!(
            "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS a, ifnull(t.name, '') AS b, \
             ifnull(i.iu, '') AS c, '' AS d, \
             CASE WHEN instr(i.input_type, ':') > 0 THEN substr(i.input_type, instr(i.input_type, ':') + 1) ELSE i.input_type END AS kind \
             FROM input i \
             LEFT JOIN unit u ON u.id = i.unit \
             LEFT JOIN input_type t ON t.id = i.input_type \
             {where_clause} \
             ORDER BY i.key LIMIT :limit OFFSET :start"
        ))
        .bind("key", q.key)
        .bind("upper", q.upper)
        .bind("limit", q.limit)
        .bind("start", q.start)
        .all()
        .await?;

    let more = raw.len() > CATALOG_PAGE;
    let mut rows: Vec<CatalogEntry> = raw.into_iter().take(CATALOG_PAGE).map(CatalogEntry::from).collect();
    if !rows.is_empty() {
        let ids: Vec<RecordId> = rows.iter().map(|r| r.id.clone()).collect();
        let owns: Vec<RecordUse> = conn
            .sql("SELECT input AS record, project, 1 AS n FROM project_input WHERE input IN (SELECT value FROM json_each(:ids))")
            .bind_json("ids", &ids)
            .all()
            .await?;
        let acus: Vec<RecordUse> = conn
            .sql(
                "SELECT pi.input AS record, pi.project AS project, COUNT(*) AS n \
                 FROM project_acu a \
                 JOIN project_input pi ON pi.id = a.dst \
                 WHERE pi.input IN (SELECT value FROM json_each(:ids)) \
                 GROUP BY pi.input, pi.project",
            )
            .bind_json("ids", &ids)
            .all()
            .await?;
        let mut by_record: FxHashMap<&RecordId, Tally<'_>> = FxHashMap::with_capacity_and_hasher(rows.len(), Default::default());
        for own in &owns {
            by_record.entry(&own.record).or_default().add(0, own.project.as_ref());
        }
        for acu in &acus {
            by_record.entry(&acu.record).or_default().add(acu.n, acu.project.as_ref());
        }
        for row in &mut rows {
            if let Some(tally) = by_record.get(&row.id) {
                row.uses = tally.uses;
                row.projects = tally.projects.len() as u32;
            }
        }
    }
    Ok(CatalogPage { rows, total, page: q.page, more })
}

async fn list_items(conn: &Conn, q: &PageQuery<'_>) -> Result<CatalogPage, DbError> {
    let mut conds: Vec<&'static str> = Vec::new();
    if q.filtered {
        conds.push("i.key >= :key AND i.key < :upper");
    }
    match q.usage {
        Usage::Used => conds.push("EXISTS (SELECT 1 FROM project_item pi WHERE pi.catalog = i.id)"),
        Usage::Unused => conds.push("NOT EXISTS (SELECT 1 FROM project_item pi WHERE pi.catalog = i.id)"),
        Usage::All => {}
    }
    let where_clause = if conds.is_empty() { String::new() } else { format!("WHERE {}", conds.join(" AND ")) };

    let total = conn
        .sql(format!("SELECT COUNT(*) FROM item i {where_clause}"))
        .bind("key", q.key)
        .bind("upper", q.upper)
        .one::<i64>()
        .await?
        .unwrap_or(0) as usize;

    let raw: Vec<Row> = conn
        .sql(format!(
            "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS a, '' AS b, '' AS c, '' AS d, '' AS kind \
             FROM item i \
             LEFT JOIN unit u ON u.id = i.unit \
             {where_clause} \
             ORDER BY i.key LIMIT :limit OFFSET :start"
        ))
        .bind("key", q.key)
        .bind("upper", q.upper)
        .bind("limit", q.limit)
        .bind("start", q.start)
        .all()
        .await?;

    let more = raw.len() > CATALOG_PAGE;
    let mut rows: Vec<CatalogEntry> = raw.into_iter().take(CATALOG_PAGE).map(CatalogEntry::from).collect();
    if !rows.is_empty() {
        let ids: Vec<RecordId> = rows.iter().map(|r| r.id.clone()).collect();
        let uses: Vec<RecordUse> = conn
            .sql(
                "SELECT catalog AS record, project, COUNT(*) AS n \
                 FROM project_item \
                 WHERE catalog IN (SELECT value FROM json_each(:ids)) \
                 GROUP BY catalog, project",
            )
            .bind_json("ids", &ids)
            .all()
            .await?;
        let mut by_record: FxHashMap<&RecordId, Tally<'_>> = FxHashMap::with_capacity_and_hasher(rows.len(), Default::default());
        for each in &uses {
            by_record.entry(&each.record).or_default().add(each.n, each.project.as_ref());
        }
        for row in &mut rows {
            if let Some(tally) = by_record.get(&row.id) {
                row.uses = tally.uses;
                row.projects = tally.projects.len() as u32;
            }
        }
    }
    Ok(CatalogPage { rows, total, page: q.page, more })
}

async fn list_indices(conn: &Conn, typed: &str, usage: Usage, page: usize, start: usize) -> Result<CatalogPage, DbError> {
    let raw: Vec<Row> = conn
        .sql("SELECT id, name, code AS a, '' AS b, '' AS c, '' AS d, '' AS kind FROM unified_index ORDER BY code")
        .all()
        .await?;
    let mut rows: Vec<CatalogEntry> = raw.into_iter().map(CatalogEntry::from).collect();

    let mut counts: FxHashMap<String, u32> = FxHashMap::default();
    let input_uses: Vec<TextUse> = conn
        .sql("SELECT iu AS text, COUNT(*) AS n FROM input WHERE iu IS NOT NULL GROUP BY iu")
        .all()
        .await?;
    for u in input_uses {
        *counts.entry(u.text).or_default() += u.n;
    }
    let footer_uses: Vec<TextUse> = conn
        .sql("SELECT iu AS text, COUNT(*) AS n FROM project_footer WHERE iu IS NOT NULL GROUP BY iu")
        .all()
        .await?;
    for u in footer_uses {
        *counts.entry(u.text).or_default() += u.n;
    }
    let templates: Vec<Vec<TemplateLineIu>> = conn.sql("SELECT lines FROM footer_template").all().await?;
    for lines in templates {
        let distinct: FxHashSet<String> = lines.into_iter().filter_map(|l| l.iu).collect();
        for code in distinct {
            *counts.entry(code).or_default() += 1;
        }
    }
    let monomials: Vec<Vec<String>> = conn.sql("SELECT codes FROM project_monomial").all().await?;
    for codes in monomials {
        for code in codes {
            *counts.entry(code).or_default() += 1;
        }
    }
    for row in &mut rows {
        if let Some(&uses) = counts.get(row.a.as_str()) {
            row.uses = uses;
        }
    }
    Ok(filter_short_list(rows, typed, usage, page, start))
}

async fn list_units(conn: &Conn, typed: &str, usage: Usage, page: usize, start: usize) -> Result<CatalogPage, DbError> {
    let raw: Vec<Row> = conn
        .sql("SELECT id, name, '' AS a, '' AS b, '' AS c, '' AS d, '' AS kind FROM unit ORDER BY name")
        .all()
        .await?;
    let mut rows: Vec<CatalogEntry> = raw.into_iter().map(CatalogEntry::from).collect();

    let mut counts: FxHashMap<RecordId, u32> = FxHashMap::default();
    let input_uses: Vec<RecordUse> = conn
        .sql("SELECT unit AS record, NULL AS project, COUNT(*) AS n FROM input GROUP BY unit")
        .all()
        .await?;
    for u in input_uses {
        *counts.entry(u.record).or_default() += u.n;
    }
    let item_uses: Vec<RecordUse> = conn
        .sql("SELECT unit AS record, NULL AS project, COUNT(*) AS n FROM item WHERE unit IS NOT NULL GROUP BY unit")
        .all()
        .await?;
    for u in item_uses {
        *counts.entry(u.record).or_default() += u.n;
    }
    for row in &mut rows {
        if let Some(&uses) = counts.get(&row.id) {
            row.uses = uses;
        }
    }
    Ok(filter_short_list(rows, typed, usage, page, start))
}

async fn list_bars(conn: &Conn, typed: &str, usage: Usage, page: usize, start: usize) -> Result<CatalogPage, DbError> {
    let raw: Vec<BarRow> = conn
        .sql("SELECT id, name, diameter, weight, hook, splice FROM steel_bar ORDER BY diameter")
        .all()
        .await?;
    let mut rows: Vec<CatalogEntry> = raw
        .into_iter()
        .map(|b| CatalogEntry {
            id: b.id,
            name: b.name,
            a: b.diameter.to_string(),
            b: b.weight.to_string(),
            c: b.hook.to_string(),
            d: b.splice.to_string(),
            kind: String::new(),
            projects: 0,
            uses: 0,
        })
        .collect();

    let mut counts: FxHashMap<String, u32> = FxHashMap::default();
    let steels: Vec<Vec<SteelBarRef>> = conn
        .sql("SELECT steel FROM project_item WHERE json_array_length(steel) > 0")
        .all()
        .await?;
    for bars in steels {
        let distinct: FxHashSet<String> = bars.into_iter().map(|s| s.bar).collect();
        for bar in distinct {
            *counts.entry(bar).or_default() += 1;
        }
    }
    for row in &mut rows {
        if let Some(&uses) = counts.get(row.name.as_str()) {
            row.uses = uses;
        }
    }
    Ok(filter_short_list(rows, typed, usage, page, start))
}

fn filter_short_list(mut rows: Vec<CatalogEntry>, typed: &str, usage: Usage, page: usize, start: usize) -> CatalogPage {
    let wanted = fold(typed);
    rows.retain(|row| (wanted.is_empty() || fold(&row.name).contains(&wanted) || fold(&row.a).contains(&wanted)) && usage.keeps(row.uses));
    let total = rows.len();
    let page_rows: Vec<CatalogEntry> = rows.into_iter().skip(start).take(CATALOG_PAGE).collect();
    let more = start + page_rows.len() < total;
    CatalogPage { rows: page_rows, total, page, more }
}

/// How much uses one row: its uses and the distinct projects they are in (zero-clone borrowed IDs).
#[derive(Default)]
struct Tally<'a> {
    uses: u32,
    projects: FxHashSet<&'a RecordId>,
}

impl<'a> Tally<'a> {
    fn add(&mut self, uses: u32, project: Option<&'a RecordId>) {
        self.uses += uses;
        if let Some(project) = project {
            self.projects.insert(project);
        }
    }
}
