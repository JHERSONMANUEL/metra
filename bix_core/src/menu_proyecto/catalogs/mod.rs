//! The catalogs of a database: what every project of it shares. Names of inputs and partidas
//! (thousands: read by the beginning of the name, through its index, a page at a time), and the
//! short lists (unified indices, units, steel bars: read whole and filtered here). Each row says
//! how many projects and rows use it, so the screen can show the used, the unused or all, and warn before a
//! change reaches every project (`change.rs`).

use crate::comun::RecordId;
use rustc_hash::{FxHashMap, FxHashSet};
use surrealdb::{Surreal, engine::any::Any};
use surrealdb_types::SurrealValue;

use crate::comun::{DbError, error::checked};
use crate::presupuesto::search::fold;

mod change;
mod replace;
mod similar;

pub use change::{CatalogChange, change_catalog, clean_catalogs};
pub use similar::{SIMILAR_GROUPS, similar_catalog};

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

    /// The fields of a row of a long list, and its table.
    fn fields(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Inputs => Some(("id, name, key, unit.name ?? '' AS a, input_type.name ?? '' AS b, iu ?? '' AS c, '' AS d, record::id(input_type) AS kind", "input")),
            Self::Items => Some(("id, name, key, unit.name ?? '' AS a, '' AS b, '' AS c, '' AS d, '' AS kind", "item")),
            _ => None,
        }
    }

    /// Every row of a replaceable list as `$rows`, in three statements (what `uses` reads from).
    fn everything(self) -> Option<String> {
        match self {
            Self::Units => Some(self.rows(Usage::All)),
            _ if self.replaceable() => self.fields().map(|(fields, table)| format!("LET $all = NONE; LET $free = NONE; LET $rows = SELECT {fields} FROM {table};")),
            _ => None,
        }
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

    /// Read by the beginning of the name, a page at a time; the others are short and read whole.
    fn paged(self) -> bool {
        matches!(self, Self::Inputs | Self::Items)
    }

    /// The rows as `$rows`, in three statements: a page of names from `$key` (those `usage`
    /// keeps), or the whole short list (filtered once their uses are counted).
    fn rows(self, usage: Usage) -> String {
        const PAD: &str = "LET $all = NONE; LET $free = NONE;";
        let (fields, table) = match self {
            Self::Inputs | Self::Items => self.fields().expect("long lists have their fields"),
            Self::Indices => return format!("{PAD} LET $rows = SELECT id, name, code, code AS a, '' AS b, '' AS c, '' AS d, '' AS kind FROM unified_index ORDER BY code;"),
            Self::Units => return format!("{PAD} LET $rows = SELECT id, name, '' AS a, '' AS b, '' AS c, '' AS d, '' AS kind FROM unit ORDER BY name;"),
            Self::Bars => {
                return format!(
                    "{PAD} LET $rows = SELECT id, name, diameter, <string> diameter AS a, <string> weight AS b, <string> hook AS c, \
                     <string> splice AS d, '' AS kind FROM steel_bar ORDER BY diameter;"
                );
            }
        };
        let range = "WHERE key >= $key AND key < $upper";
        // The names of the range some project row points to (or none does), read at the top
        // level so the indexes serve both reads (idx_project_input_input, idx_project_item_catalog).
        let used = match self {
            Self::Inputs => "SELECT VALUE input FROM project_input WHERE input IN $all",
            _ => "SELECT VALUE catalog FROM project_item WHERE catalog IN $all",
        };
        let picked = match usage {
            Usage::All => return format!("{PAD} LET $rows = SELECT {fields} FROM {table} {range} ORDER BY key LIMIT $limit;"),
            Usage::Used => format!("array::distinct({used})"),
            Usage::Unused => format!("array::complement($all, {used})"),
        };
        format!(
            "LET $all = SELECT VALUE id FROM {table} {range};
             LET $free = {picked};
             LET $rows = SELECT {fields} FROM $free ORDER BY key LIMIT $limit;"
        )
    }

    /// What uses the rows, in four statements, the last one a list of `Use`.
    fn uses(self) -> &'static str {
        match self {
            // A project input per project that has the input, and its ACU rows: one per partida.
            Self::Inputs => {
                "LET $ids = $rows.id;
                 LET $own = SELECT id, input, project FROM project_input WHERE input IN $ids;
                 LET $own_ids = $own.id;
                 RETURN array::concat(
                   (SELECT input AS record, [] AS text, project, true AS own, 1 AS n FROM $own),
                   (SELECT out.input AS record, [] AS text, out.project AS project, false AS own, 1 AS n FROM project_acu WHERE out IN $own_ids)
                 );"
            }
            Self::Items => {
                "LET $ids = $rows.id; LET $own = NONE; LET $own_ids = NONE;
                 RETURN SELECT catalog AS record, [] AS text, project, false AS own, 1 AS n FROM project_item WHERE catalog IN $ids;"
            }
            // The inputs and partidas of the catalog with that unit, counted by the database.
            Self::Units => {
                "LET $ids = NONE;
                 LET $own = SELECT unit, count() AS n FROM input GROUP BY unit;
                 LET $own_ids = SELECT unit, count() AS n FROM item WHERE unit != NONE GROUP BY unit;
                 RETURN SELECT unit AS record, [] AS text, NONE AS project, false AS own, n FROM array::concat($own, $own_ids);"
            }
            // Inputs and pie lines name an index by its code.
            Self::Indices => {
                "LET $ids = NONE;
                 LET $own = SELECT iu, count() AS n FROM input WHERE iu != NONE GROUP BY iu;
                 LET $own_ids = SELECT iu, count() AS n FROM project_footer WHERE iu != NONE GROUP BY iu;
                 RETURN array::concat(
                   (SELECT NONE AS record, [iu] AS text, NONE AS project, false AS own, n FROM array::concat($own, $own_ids)),
                   (SELECT NONE AS record, array::complement(array::distinct(lines.iu), [NONE]) AS text, NONE AS project, false AS own, 1 AS n FROM footer_template),
                   (SELECT NONE AS record, codes AS text, project, false AS own, 1 AS n FROM project_monomial)
                 );"
            }
            // A steel row keeps the name of its bar (and its own values): one use per partida.
            Self::Bars => {
                "LET $ids = NONE; LET $own = NONE; LET $own_ids = NONE;
                 RETURN SELECT NONE AS record, array::distinct(steel.bar) AS text, project, false AS own, 1 AS n
                   FROM project_item WHERE array::len(steel) > 0;"
            }
        }
    }
}

/// What uses a row of a list, `n` times: known by the row's record, or by the codes or names it
/// keeps as text (indices, bars). `own` marks a project's own copy (a project input), which
/// counts its project but is no use by itself.
#[derive(SurrealValue)]
struct Use {
    record: Option<RecordId>,
    text: Vec<String>,
    project: Option<RecordId>,
    own: bool,
    n: u32,
}

/// A row as read, before what uses it is counted.
#[derive(SurrealValue)]
struct Row {
    id: RecordId,
    name: String,
    a: String,
    b: String,
    c: String,
    d: String,
    kind: String,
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

/// The most rows shown at once: more than fit a screen many times over, and one quick read.
pub const CATALOG_PAGE: usize = 1000;

/// The rows of `list` for what is `typed` (all, when empty), those `usage` keeps, and whether
/// there are more than the page shown.
pub async fn list_catalog(connection: &Surreal<Any>, list: CatalogList, typed: &str, usage: Usage) -> Result<(Vec<CatalogEntry>, bool), DbError> {
    let key = typed.trim().to_lowercase();
    // Three statements read the rows, the fourth returns them; four more read what uses them.
    let query = format!("{}\nRETURN $rows;\n{}", list.rows(usage), list.uses());
    let response = connection.query(query).bind(("upper", format!("{key}{}", char::MAX))).bind(("key", key)).bind(("limit", CATALOG_PAGE + 1)).await?;
    let mut response = checked(response)?;
    let rows: Vec<Row> = response.take(3)?;
    let mut rows: Vec<CatalogEntry> = rows.into_iter().map(CatalogEntry::from).collect();
    let uses: Vec<Use> = response.take(7)?;
    count_uses(list, &mut rows, &uses);
    if !list.paged() {
        let wanted = fold(typed);
        rows.retain(|row| (wanted.is_empty() || fold(&row.name).contains(&wanted) || fold(&row.a).contains(&wanted)) && usage.keeps(row.uses));
    }
    let more = rows.len() > CATALOG_PAGE;
    rows.truncate(CATALOG_PAGE);
    Ok((rows, more))
}

/// How much uses one row: its uses and the projects they are in.
#[derive(Default)]
struct Tally {
    uses: u32,
    projects: FxHashSet<RecordId>,
}

/// Fills `projects` and `uses` of `rows` from what was read.
fn count_uses(list: CatalogList, rows: &mut [CatalogEntry], uses: &[Use]) {
    let mut by_record: FxHashMap<&RecordId, Tally> = FxHashMap::default();
    let mut by_text: FxHashMap<&str, Tally> = FxHashMap::default();
    let add = |tally: &mut Tally, each: &Use| {
        tally.uses += if each.own { 0 } else { each.n };
        tally.projects.extend(each.project.clone());
    };
    for each in uses {
        if let Some(record) = &each.record {
            add(by_record.entry(record).or_default(), each);
        }
        for text in &each.text {
            add(by_text.entry(text).or_default(), each);
        }
    }
    for row in rows {
        // Indices are kept by their code, bars by their name, the rest by their record.
        let tally = match list {
            CatalogList::Indices => by_text.get(row.a.as_str()),
            CatalogList::Bars => by_text.get(row.name.as_str()),
            _ => by_record.get(&row.id),
        };
        if let Some(tally) = tally {
            row.uses = tally.uses;
            row.projects = if list.per_project() { tally.projects.len() as u32 } else { 0 };
        }
    }
}
