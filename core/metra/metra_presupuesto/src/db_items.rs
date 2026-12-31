//! Paginated database partida browser and lazy ACU preview across all projects.
//!
//! Designed for maximum performance even with millions of `project_item` rows:
//! - Browsing uses keyset pagination (`key > :cursor` on `idx_item_catalog`, or `code > :cursor`
//!   on `idx_project_item_code`), never `OFFSET` and never `COUNT(*)`.
//! - Searching uses bounded prefix (`key`) and accent-folded (`folded`) queries on `item`.
//! - Project versions (`db_item_sources`) and ACU details (`db_item_preview`) are fetched lazily
//!   only for the single highlighted row.

use metra_comun::{DbError, RecordId, texto};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};

use crate::{BudgetRepository, change::check_id, search};

/// Number of rows returned per page in the database partida browser.
pub const DB_ITEMS_PAGE: usize = 50;

/// A lightweight project entry for the optional project filter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbProject {
    pub id: RecordId,
    pub name: String,
}

/// Cursor for keyset pagination of catalog or project partidas.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DbCursor {
    #[default]
    Start,
    /// Keyset cursor on `item` (`key`, `id`) for empty-search catalog browse.
    Catalog { key: String, id: RecordId },
    /// Keyset cursor on `project_item` (`code`) when filtering by a specific project.
    Project { code: String },
    /// Offset into bounded ranked search results (at most a few hundred candidates).
    Search { offset: usize },
}

/// One row in the paginated list of database partidas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbItemHit {
    /// Master catalog `item` id.
    pub catalog: RecordId,
    /// Display name of the partida.
    pub name: String,
    /// Unit name (empty if none).
    pub unit: String,
    /// Specific `project_item` source when browsing a single project.
    pub source: Option<RecordId>,
    /// Item code when browsing a single project.
    pub code: Option<String>,
}

/// One page of database partidas plus the cursor for the next page (if any).
#[derive(Clone, Debug, Default)]
pub struct DbItemsPage {
    pub rows: Vec<DbItemHit>,
    pub next: Option<DbCursor>,
}

/// A project that holds a non-empty ACU for a catalog partida.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbItemSource {
    pub source: RecordId,
    pub project_name: String,
    pub rows: u64,
}

/// One ACU input row in the lazy preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DbPreviewAcu {
    pub name: String,
    pub key: String,
    pub unit: String,
    pub input_type: String,
    pub type_pos: i64,
    pub price: f64,
    pub crew_size: f64,
    pub quantity: f64,
    pub waste: f64,
}

/// One subpartida row in the lazy preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DbPreviewSub {
    pub name: String,
    pub unit: String,
    pub quantity: f64,
    pub waste: f64,
}

/// Header fields of a previewed source partida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DbPreviewHeader {
    pub id: RecordId,
    pub name: String,
    pub unit: String,
    pub project_name: String,
    pub productivity: f64,
    pub hours_per_day: f64,
    pub specs: String,
}

/// Full lazy preview of one source partida's ACU, subpartidas, and specs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DbItemPreview {
    pub header: Option<DbPreviewHeader>,
    pub acus: Vec<DbPreviewAcu>,
    pub subs: Vec<DbPreviewSub>,
}

#[derive(Deserialize)]
struct BrowseRow {
    id: RecordId,
    name: String,
    key: String,
    unit: String,
}

#[derive(Deserialize)]
struct ProjectItemRow {
    id: RecordId,
    catalog: Option<RecordId>,
    name: String,
    unit: String,
    code: String,
}

/// Lists projects in the database (bounded to 200, ordered by name).
pub(crate) async fn list_db_projects(repo: &BudgetRepository) -> Result<Vec<DbProject>, DbError> {
    let conn = repo.scoped().await?;
    conn.sql("SELECT id, reference_name FROM projects ORDER BY reference_name ASC LIMIT 200").all().await
}

/// Fetches one paginated slice of database partidas, optionally filtered by `typed`, `unit`, and
/// `project`. Always bounded and index-backed.
pub(crate) async fn search_db_items(
    repo: &BudgetRepository,
    typed: &str,
    unit: &str,
    project: Option<&RecordId>,
    cursor: DbCursor,
) -> Result<DbItemsPage, DbError> {
    let typed_trim = typed.trim();
    let unit_key = texto::key(unit);
    if let Some(project_id) = project {
        check_id(Some(project_id), "projects")?;
        return search_project_items_page(repo, project_id, typed_trim, &unit_key, cursor).await;
    }
    if typed_trim.is_empty() {
        return browse_catalog_page(repo, &unit_key, cursor).await;
    }
    search_catalog_page(repo, typed_trim, &unit_key, cursor).await
}

async fn browse_catalog_page(repo: &BudgetRepository, unit_key: &str, cursor: DbCursor) -> Result<DbItemsPage, DbError> {
    let (cursor_key, cursor_id) = match cursor {
        DbCursor::Catalog { key, id } => (key, Some(id)),
        _ => (String::new(), None),
    };
    let fetch = DB_ITEMS_PAGE + 1;
    let conn = repo.scoped().await?;
    let unit_id: Option<RecordId> = if unit_key.is_empty() {
        None
    } else {
        match conn.sql("SELECT id FROM unit WHERE name = :unit LIMIT 1").bind("unit", unit_key).one().await? {
            Some(id) => Some(id),
            None => return Ok(DbItemsPage::default()),
        }
    };

    let mut conds: Vec<&'static str> = Vec::new();
    if unit_id.is_some() {
        conds.push("i.unit = :unit_id");
    }
    if cursor_id.is_some() {
        conds.push("(i.key > :cursor OR (i.key = :cursor AND i.id > :cursor_id))");
    }
    let where_clause = if conds.is_empty() { String::new() } else { format!("WHERE {}", conds.join(" AND ")) };
    let mut rows: Vec<BrowseRow> = conn
        .sql(format!(
            "SELECT i.id AS id, i.name AS name, i.key AS key, ifnull(u.name, '') AS unit \
             FROM item i \
             LEFT JOIN unit u ON u.id = i.unit \
             {where_clause} \
             ORDER BY i.key ASC, i.id ASC \
             LIMIT :limit"
        ))
        .bind("unit_id", unit_id.as_ref())
        .bind("cursor", &cursor_key)
        .bind("cursor_id", cursor_id.as_ref())
        .bind("limit", fetch)
        .all()
        .await?;

    let has_more = rows.len() > DB_ITEMS_PAGE;
    if has_more {
        rows.truncate(DB_ITEMS_PAGE);
    }
    let next = if has_more {
        rows.last().map(|last| DbCursor::Catalog { key: last.key.clone(), id: last.id.clone() })
    } else {
        None
    };
    let hits = rows
        .into_iter()
        .map(|r| DbItemHit { catalog: r.id, name: r.name, unit: r.unit, source: None, code: None })
        .collect();
    Ok(DbItemsPage { rows: hits, next })
}

async fn search_catalog_page(repo: &BudgetRepository, typed: &str, unit_key: &str, cursor: DbCursor) -> Result<DbItemsPage, DbError> {
    let offset = match cursor {
        DbCursor::Search { offset } => offset,
        _ => 0,
    };
    let raw = {
        let conn = repo.scoped().await?;
        search::query_catalog_items(&conn, typed).await?
    };

    // Deduplicate by record id (pre-sized hash set, zero rehashing) and apply optional unit filter.
    let mut seen = FxHashSet::with_capacity_and_hasher(raw.len(), Default::default());
    let candidates: Vec<crate::CatalogItem> = raw
        .into_iter()
        .filter(|r| seen.insert(r.id.clone()))
        .filter(|r| unit_key.is_empty() || r.unit.eq_ignore_ascii_case(unit_key))
        .collect();

    // Rank candidates using Metra's folded token scoring (computed once per candidate, O(n)).
    let folded_query = search::fold(typed);
    let words: Vec<&str> = folded_query.split_whitespace().collect();
    let mut ranked: Vec<(u8, crate::CatalogItem)> = candidates
        .into_iter()
        .map(|row| (rank_score(&row.name, &folded_query, &words), row))
        .collect();
    ranked.sort_by(|(sa, a), (sb, b)| sb.cmp(sa).then_with(|| a.name.len().cmp(&b.name.len())).then_with(|| a.name.cmp(&b.name)));

    let total = ranked.len();
    let end = (offset + DB_ITEMS_PAGE).min(total);
    let next = if end < total { Some(DbCursor::Search { offset: end }) } else { None };
    let hits = ranked
        .into_iter()
        .skip(offset)
        .take(DB_ITEMS_PAGE)
        .map(|(_, r)| DbItemHit { catalog: r.id, name: r.name, unit: r.unit, source: None, code: None })
        .collect();
    Ok(DbItemsPage { rows: hits, next })
}

fn rank_score(name: &str, folded_query: &str, words: &[&str]) -> u8 {
    let f = search::fold(name);
    if f == folded_query {
        4
    } else if f.starts_with(folded_query) {
        3
    } else if !words.is_empty() && words.iter().all(|w| f.contains(w)) {
        2
    } else {
        1
    }
}

async fn search_project_items_page(
    repo: &BudgetRepository,
    project_id: &RecordId,
    typed: &str,
    unit_key: &str,
    cursor: DbCursor,
) -> Result<DbItemsPage, DbError> {
    let mut code_cursor = match cursor {
        DbCursor::Project { code } => code,
        _ => String::new(),
    };
    let folded = search::fold(typed);
    let words: Vec<&str> = folded.split_whitespace().collect();
    let mut collected = Vec::with_capacity(DB_ITEMS_PAGE + 1);
    let chunk_limit = if words.is_empty() && unit_key.is_empty() { DB_ITEMS_PAGE + 1 } else { 150 };
    let mut exhausted = false;

    // Bounded loop (max 8 keyset chunks) so searching within a huge project stays fast and capped.
    let conn = repo.scoped().await?;
    for _ in 0..8 {
        let chunk: Vec<ProjectItemRow> = conn
            .sql(
                "SELECT id, catalog, item AS name, ifnull(unit, '') AS unit, ifnull(code, '') AS code \
                 FROM project_item \
                 WHERE project = :project AND code IS NOT NULL AND catalog IS NOT NULL \
                   AND (:cursor = '' OR code > :cursor) \
                 ORDER BY code ASC \
                 LIMIT :limit",
            )
            .bind("project", project_id)
            .bind("cursor", &code_cursor)
            .bind("limit", chunk_limit)
            .all()
            .await?;
        if chunk.is_empty() {
            exhausted = true;
            break;
        }
        let chunk_len = chunk.len();
        for row in chunk {
            let row_code = row.code.clone();
            code_cursor = row_code.clone();
            let Some(catalog) = row.catalog else {
                continue;
            };
            if !unit_key.is_empty() && texto::key(&row.unit) != unit_key {
                continue;
            }
            if !words.is_empty() {
                let folded_name = search::fold(&row.name);
                if !words.iter().all(|w| row.code.contains(w) || folded_name.contains(w)) {
                    continue;
                }
            }
            collected.push(DbItemHit { catalog, name: row.name, unit: row.unit, source: Some(row.id), code: Some(row_code) });
            if collected.len() > DB_ITEMS_PAGE {
                break;
            }
        }
        if collected.len() > DB_ITEMS_PAGE || chunk_len < chunk_limit {
            if chunk_len < chunk_limit {
                exhausted = true;
            }
            break;
        }
    }

    let has_more = collected.len() > DB_ITEMS_PAGE || !exhausted;
    if collected.len() > DB_ITEMS_PAGE {
        collected.truncate(DB_ITEMS_PAGE);
    }
    let next = if has_more && !code_cursor.is_empty() {
        Some(DbCursor::Project { code: code_cursor })
    } else {
        None
    };
    Ok(DbItemsPage { rows: collected, next })
}

/// Fetches the projects that have a non-empty ACU for `catalog` (lazy, bounded).
pub(crate) async fn db_item_sources(repo: &BudgetRepository, catalog: &RecordId) -> Result<Vec<DbItemSource>, DbError> {
    check_id(Some(catalog), "item")?;
    let conn = repo.scoped().await?;
    conn.sql(
        "SELECT source, project_name, rows FROM ( \
           SELECT pi.id AS source, ifnull(p.reference_name, '') AS project_name, \
                  (SELECT COUNT(*) FROM project_acu a WHERE a.src = pi.id) \
                  + (SELECT COUNT(*) FROM project_sub s WHERE s.src = pi.id) AS rows \
           FROM ( \
             SELECT id, project FROM project_item \
             WHERE catalog = :catalog AND kind <> 'title' \
             LIMIT 80 \
           ) pi \
           LEFT JOIN projects p ON p.id = pi.project \
         ) \
         WHERE rows > 0 \
         ORDER BY rows DESC \
         LIMIT 20",
    )
    .bind("catalog", catalog)
    .all()
    .await
}

/// Fetches the lazy ACU + subpartidas + specs preview of one source `project_item`.
pub(crate) async fn db_item_preview(repo: &BudgetRepository, source: &RecordId) -> Result<DbItemPreview, DbError> {
    check_id(Some(source), "project_item")?;
    let conn = repo.scoped().await?;
    let header: Option<DbPreviewHeader> = conn
        .sql(
            "SELECT pi.id AS id, pi.item AS name, ifnull(pi.unit, '') AS unit, \
                    ifnull(p.reference_name, '') AS project_name, \
                    pi.productivity AS productivity, \
                    ifnull(pi.hours_per_day, 8.0) AS hours_per_day, \
                    ifnull(pi.specs, '') AS specs \
             FROM project_item pi \
             LEFT JOIN projects p ON p.id = pi.project \
             WHERE pi.id = :source",
        )
        .bind("source", source)
        .one()
        .await?;
    let acus: Vec<DbPreviewAcu> = conn
        .sql(
            "SELECT ifnull(i.name, '') AS name, \
                    ifnull(i.key, '') AS key, \
                    ifnull(u.name, '') AS unit, \
                    ifnull(t.name, '') AS input_type, \
                    ifnull(t.position, 99) AS type_pos, \
                    ifnull(pinp.price, 0.0) AS price, \
                    a.crew_size AS crew_size, \
                    a.quantity AS quantity, \
                    ifnull(a.waste, 0.0) AS waste \
             FROM project_acu a \
             LEFT JOIN project_input pinp ON pinp.id = a.dst \
             LEFT JOIN input i ON i.id = pinp.input \
             LEFT JOIN unit u ON u.id = i.unit \
             LEFT JOIN input_type t ON t.id = i.input_type \
             WHERE a.src = :source \
             ORDER BY type_pos ASC, name ASC",
        )
        .bind("source", source)
        .all()
        .await?;
    let subs: Vec<DbPreviewSub> = conn
        .sql(
            "SELECT ifnull(sub.item, '') AS name, \
                    ifnull(sub.unit, '') AS unit, \
                    s.quantity AS quantity, \
                    ifnull(s.waste, 0.0) AS waste \
             FROM project_sub s \
             LEFT JOIN project_item sub ON sub.id = s.dst \
             WHERE s.src = :source \
             ORDER BY name ASC",
        )
        .bind("source", source)
        .all()
        .await?;
    Ok(DbItemPreview { header, acus, subs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BudgetChange, BudgetStore, ImportMode, reportes::sheet};
    use metra_conexion::{conexion::Session, proyecto::Project};

    #[tokio::test]
    async fn db_items_browse_search_preview_and_insert_work_across_projects() {
        let mut session = Session::local(metra_comun::test_path("db_items.server"), true).await.unwrap();
        session.create_namespace("test".into()).await.unwrap();
        session.create_database("test".into()).await.unwrap();

        let csv_a = "1,ESTRUCTURAS,,\n1.1,Concreto fc 210 en columnas,m3,10\n1.2,Encofrado de columnas,m2,20\n";
        let csv_b = "1,OBRAS,,\n1.1,Excavacion manual,m3,5\n";

        for (name, csv) in [("Obra A", csv_a), ("Obra B", csv_b)] {
            session.save_project(None, Project::new(name).unwrap()).await.unwrap();
            let repo = session.budget(name).await.unwrap();
            let snap = repo.apply(BudgetChange::Import { rows: sheet::parse_csv(csv).unwrap(), mode: ImportMode::Update }).await.unwrap();
            if name == "Obra A" {
                let conc = snap.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();
                repo.apply(BudgetChange::AddAcu {
                    item: conc.clone(),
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
                repo.apply(BudgetChange::SaveSpecs { item: conc, text: "Mezcla vibrada.".into() }).await.unwrap();
            }
        }

        let repo_b = session.budget("Obra B").await.unwrap();

        // 1. Projects list
        let projects = repo_b.list_db_projects().await.unwrap();
        assert_eq!(projects.len(), 2);

        // 2. Empty-search catalog browse
        let page = repo_b.search_db_items("", "", None, DbCursor::Start).await.unwrap();
        assert_eq!(page.rows.len(), 3);
        assert!(page.next.is_none());

        // 3. Folded search + unit filter
        let found = repo_b.search_db_items("concreto 210", "m3", None, DbCursor::Start).await.unwrap();
        assert_eq!(found.rows.len(), 1);
        let hit = &found.rows[0];
        assert_eq!(hit.name, "Concreto fc 210 en columnas");

        // 4. Lazy sources + lazy ACU preview
        let sources = repo_b.db_item_sources(&hit.catalog).await.unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].project_name, "Obra A");
        assert_eq!(sources[0].rows, 1);

        let preview = repo_b.db_item_preview(&sources[0].source).await.unwrap();
        assert_eq!(preview.acus.len(), 1);
        assert_eq!(preview.acus[0].name, "Cemento Portland I");
        assert_eq!(preview.header.as_ref().unwrap().specs, "Mezcla vibrada.");

        // 5. Project-filtered browse
        let proj_a = projects.iter().find(|p| p.name == "Obra A").unwrap();
        let proj_page = repo_b.search_db_items("", "", Some(&proj_a.id), DbCursor::Start).await.unwrap();
        assert_eq!(proj_page.rows.len(), 2);
        assert!(proj_page.rows[0].source.is_some());

        // 6. InsertFromDb into Obra B (with ACU + takeoff + specs) using incremental reload!
        let base = repo_b.load().await.unwrap();
        let title_b = base.items.iter().find(|i| i.code == "01").unwrap().id.clone();
        let inserted = repo_b
            .apply_to(
                &base,
                BudgetChange::insert_from_db(
                    Some(title_b),
                    "01.02".into(),
                    hit.name.clone(),
                    hit.unit.clone(),
                    Some(sources[0].source.clone()),
                    crate::Parts::ALL,
                ),
            )
            .await
            .unwrap();
        let new_item = inserted.items.iter().find(|i| i.code == "01.02").unwrap();
        assert_eq!(new_item.item, "Concreto fc 210 en columnas");
        assert_eq!(new_item.specs, "Mezcla vibrada.");
        assert_eq!(new_item.total_quantity.get(), 10.0);
        assert!(inserted.acus.iter().any(|a| a.item_id == new_item.id));
        assert!(inserted.inputs.iter().any(|inp| inp.name == "Cemento Portland I"));

        // 7. ApplyFromDb onto existing partida 01.01 in Obra B
        let existing_b = inserted.items.iter().find(|i| i.code == "01.01").unwrap().id.clone();
        let applied = repo_b
            .apply_to(
                &inserted,
                BudgetChange::ApplyFromDb {
                    item: existing_b.clone(),
                    source: sources[0].source.clone(),
                    parts: crate::Parts::ALL,
                },
            )
            .await
            .unwrap();
        let updated = applied.items.iter().find(|i| i.id == existing_b).unwrap();
        assert_eq!(updated.specs, "Mezcla vibrada.");
        assert_eq!(updated.total_quantity.get(), 10.0);
        assert!(applied.acus.iter().any(|a| a.item_id == existing_b));

        // 8. Duplicate project atomically and verify full independent clone
        session.duplicate_project("Obra A", "Obra A (copia)").await.unwrap();
        let repo_copy = session.budget("Obra A (copia)").await.unwrap();
        let copy_snap = repo_copy.load().await.unwrap();
        assert_eq!(copy_snap.items.len(), 3);
        let copy_conc = copy_snap.items.iter().find(|i| i.code == "01.01").unwrap();
        assert_eq!(copy_conc.item, "Concreto fc 210 en columnas");
        assert_eq!(copy_conc.specs, "Mezcla vibrada.");
        assert_eq!(copy_conc.total_quantity.get(), 10.0);
        assert_eq!(copy_snap.acus.len(), 1);
        assert_eq!(copy_snap.inputs.len(), 1);
    }
}
