//! Where the fórmula polinómica's data lives, read and written apart from the budget: the
//! budget's load never reads it, so opening or editing a budget costs the same with or without
//! a formula. The formula's page reads it when it opens (`formula`), and each write here reads
//! it back in the same transaction.
//!
//! - The unified indices are the database's (every project shares them): names by code
//!   (`unified_index:21`), values by month and area (`unified_index_value`), and the months
//!   that have values (`unified_index_month`). A month imported again replaces its values.
//! - The area, base month and grouping are the project's (`projects.formula_*`,
//!   `project_monomial`). Each input's index is the catalog input's (`BudgetChange::SetInputIndices`).

use metra_comun::{
    DbError, RecordId, Uuid,
    db::{Conn, Json},
    rule::Rule,
};

use crate::BudgetRepository;
use crate::formula::indices::{IndexImport, write_import};
use crate::formula::{AREAS, FormulaData, FormulaSettings, IndexValue, MonomialRow, UnifiedIndex, index_code, normalize_symbol};

struct StoredMonomial {
    position: i64,
    symbol: String,
    codes: Vec<String>,
}

async fn read_formula(conn: &Conn, project: &RecordId) -> Result<FormulaData, DbError> {
    let settings: FormulaSettings = conn
        .sql("SELECT formula_area AS area, formula_month AS month FROM projects WHERE id = :project")
        .bind("project", project)
        .one()
        .await?
        .unwrap_or_default();
    let indices: Vec<UnifiedIndex> = conn.sql("SELECT code, name FROM unified_index ORDER BY code").all().await?;
    let months: Vec<String> = conn.sql("SELECT month FROM unified_index_month ORDER BY month DESC").all().await?;
    let monomials: Vec<MonomialRow> = conn
        .sql("SELECT symbol, codes FROM project_monomial WHERE project = :project ORDER BY position")
        .bind("project", project)
        .all()
        .await?;
    let base: Vec<IndexValue> = match (settings.month.as_deref(), settings.area) {
        (Some(month), Some(area)) => {
            conn.sql("SELECT code, value FROM unified_index_value WHERE month = :month AND area = :area")
                .bind("month", month)
                .bind("area", area)
                .all()
                .await?
        }
        _ => Vec::new(),
    };
    Ok(FormulaData { settings, indices, months, monomials, base })
}

pub(crate) async fn formula(repo: &BudgetRepository) -> Result<FormulaData, DbError> {
    let conn = repo.scoped().await?;
    read_formula(&conn, repo.project_id()).await
}

/// Lightweight read of only the project's formula settings (`area` and `month`), avoiding
/// loading the 4 shared INEI index tables during project export.
pub(crate) async fn formula_settings(repo: &BudgetRepository) -> Result<FormulaSettings, DbError> {
    let conn = repo.scoped().await?;
    Ok(conn
        .sql("SELECT formula_area AS area, formula_month AS month FROM projects WHERE id = :project")
        .bind("project", repo.project_id())
        .one()
        .await?
        .unwrap_or_default())
}

pub(crate) async fn unified_indices(repo: &BudgetRepository) -> Result<Vec<UnifiedIndex>, DbError> {
    let conn = repo.scoped().await?;
    conn.sql("SELECT code, name FROM unified_index ORDER BY code").all().await
}

pub(crate) async fn index_values(repo: &BudgetRepository, month: &str, area: i64) -> Result<Vec<IndexValue>, DbError> {
    let conn = repo.scoped().await?;
    conn.sql("SELECT code, value FROM unified_index_value WHERE month = :month AND area = :area")
        .bind("month", month)
        .bind("area", area)
        .all()
        .await
}

pub(crate) async fn save_formula(repo: &BudgetRepository, monomials: Vec<MonomialRow>) -> Result<FormulaData, DbError> {
    if repo.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    let mut rows = Vec::with_capacity(monomials.len());
    let mut codes_seen: Vec<String> = Vec::new();
    for (position, row) in monomials.into_iter().enumerate() {
        let symbol = normalize_symbol(&row.symbol).ok_or(Rule::MonomialSymbol)?;
        if rows.iter().any(|known: &StoredMonomial| known.symbol == symbol) {
            return Err(Rule::MonomialRepeated(symbol).into());
        }
        let mut codes = Vec::with_capacity(row.codes.len());
        for code in &row.codes {
            let code = index_code(code).ok_or_else(|| Rule::BadIndex(code.to_owned()))?;
            if codes_seen.contains(&code) {
                return Err(Rule::IndexInTwoMonomials(code).into());
            }
            codes_seen.push(code.clone());
            codes.push(code);
        }
        if codes.is_empty() {
            continue;
        }
        rows.push(StoredMonomial { position: position as i64, symbol, codes });
    }
    let project = repo.project_id().clone();
    repo.tx(async |conn| {
        conn.sql("DELETE FROM project_monomial WHERE project = :project").bind("project", &project).run().await?;
        for row in &rows {
            let id = RecordId::new("project_monomial", Uuid::new_v4().to_string());
            conn.sql("INSERT INTO project_monomial(id, project, position, symbol, codes) VALUES (:id, :project, :position, :symbol, :codes)")
                .bind("id", &id)
                .bind("project", &project)
                .bind("position", row.position)
                .bind("symbol", &row.symbol)
                .bind("codes", Json(&row.codes))
                .run()
                .await?;
        }
        read_formula(conn, &project).await
    })
    .await
}

pub(crate) async fn save_formula_settings(repo: &BudgetRepository, area: Option<i64>, month: Option<String>) -> Result<FormulaData, DbError> {
    if repo.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    if area.is_some_and(|area| !(1..=AREAS).contains(&area)) {
        return Err(Rule::Area.into());
    }
    let month = match month.as_deref().map(str::trim).filter(|month| !month.is_empty()) {
        Some(text) => Some(crate::formula::indices::parse_month(text).ok_or(Rule::BaseMonth)?),
        None => None,
    };
    let project = repo.project_id().clone();
    repo.tx(async |conn| {
        conn.sql("UPDATE projects SET formula_area = :area, formula_month = :month WHERE id = :project")
            .bind("area", area)
            .bind("month", month.as_deref())
            .bind("project", &project)
            .run()
            .await?;
        read_formula(conn, &project).await
    })
    .await
}

pub(crate) async fn import_indices(repo: &BudgetRepository, import: IndexImport) -> Result<FormulaData, DbError> {
    if repo.is_read_only() {
        return Err(Rule::ReadOnly.into());
    }
    import.check()?;
    let project = repo.project_id().clone();
    repo.tx(async |conn| {
        write_import(conn, &import).await?;
        read_formula(conn, &project).await
    })
    .await
}
