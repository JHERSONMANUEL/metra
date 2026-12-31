//! Catalog search over Turso; pure folding/ranking lives in `metra_datos::search`.

use metra_comun::{DbError, db::Conn, texto};

pub use metra_datos::search::*;

/// Maximum typed words turned into `instr(folded, :wN) > 0` predicates.
const MAX_WORDS: usize = 12;

/// Searches catalog partidas by prefix on `key` (index-backed) and all typed words on `folded`
/// (case- and accent-insensitive), bounded to a few hundred candidates.
pub(crate) async fn query_catalog_items(conn: &Conn, typed: &str) -> Result<Vec<crate::CatalogItem>, DbError> {
    let key = texto::key(typed);
    let folded = fold(typed);
    if folded.is_empty() {
        return Ok(Vec::new());
    }
    let upper = format!("{key}{}", char::MAX);
    let mut rows: Vec<crate::CatalogItem> = conn
        .sql(
            "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS unit \
             FROM item i \
             LEFT JOIN unit u ON u.id = i.unit \
             WHERE i.key >= :key AND i.key < :upper \
             ORDER BY i.key LIMIT 40",
        )
        .bind("key", &key)
        .bind("upper", &upper)
        .all()
        .await?;

    let words: Vec<&str> = folded.split_whitespace().take(MAX_WORDS).collect();
    let conds: String = (0..words.len()).map(|idx| format!("instr(i.folded, :w{idx}) > 0")).collect::<Vec<_>>().join(" AND ");
    let sql = format!(
        "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS unit \
         FROM item i \
         LEFT JOIN unit u ON u.id = i.unit \
         WHERE {conds} \
         ORDER BY length(i.folded) ASC LIMIT 160"
    );
    let mut q = conn.sql(sql);
    for (idx, word) in words.iter().enumerate() {
        q = q.bind(&format!("w{idx}"), *word);
    }
    rows.extend(q.all::<crate::CatalogItem>().await?);
    Ok(rows)
}

async fn query_catalog_inputs(conn: &Conn, typed: &str) -> Result<Vec<crate::CatalogInput>, DbError> {
    let key = texto::key(typed);
    let folded = fold(typed);
    if folded.is_empty() {
        return Ok(Vec::new());
    }
    let upper = format!("{key}{}", char::MAX);
    let mut rows: Vec<crate::CatalogInput> = conn
        .sql(
            "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS unit, \
                    i.input_type AS type_id, ifnull(t.name, '') AS type_name, i.iu AS \"index\" \
             FROM input i \
             LEFT JOIN unit u ON u.id = i.unit \
             LEFT JOIN input_type t ON t.id = i.input_type \
             WHERE i.key >= :key AND i.key < :upper AND i.input_type <> 'input_type:subitem' \
             ORDER BY i.key LIMIT 40",
        )
        .bind("key", &key)
        .bind("upper", &upper)
        .all()
        .await?;

    let words: Vec<&str> = folded.split_whitespace().take(MAX_WORDS).collect();
    let conds: String = (0..words.len()).map(|idx| format!("instr(i.folded, :w{idx}) > 0")).collect::<Vec<_>>().join(" AND ");
    let sql = format!(
        "SELECT i.id AS id, i.name AS name, ifnull(u.name, '') AS unit, \
                i.input_type AS type_id, ifnull(t.name, '') AS type_name, i.iu AS \"index\" \
         FROM input i \
         LEFT JOIN unit u ON u.id = i.unit \
         LEFT JOIN input_type t ON t.id = i.input_type \
         WHERE i.input_type <> 'input_type:subitem' AND {conds} \
         ORDER BY length(i.folded) ASC LIMIT 160"
    );
    let mut q = conn.sql(sql);
    for (idx, word) in words.iter().enumerate() {
        q = q.bind(&format!("w{idx}"), *word);
    }
    rows.extend(q.all::<crate::CatalogInput>().await?);
    Ok(rows)
}

/// Catalog names (every project's) for what is `typed`: those that start with it and those
/// containing every typed word (case- and accent-insensitive), a few hundred at most.
pub(crate) async fn search_catalog(repo: &crate::BudgetRepository, kind: crate::CatalogKind, typed: &str) -> Result<crate::Catalog, DbError> {
    use crate::{Catalog, CatalogKind};
    if typed.trim().is_empty() {
        return Ok(Catalog::default());
    }
    let conn = repo.scoped().await?;
    Ok(match kind {
        CatalogKind::Items => Catalog::new(Vec::new(), query_catalog_items(&conn, typed).await?),
        CatalogKind::Inputs => Catalog::new(query_catalog_inputs(&conn, typed).await?, Vec::new()),
    })
}
