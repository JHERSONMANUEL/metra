//! Where the fórmula polinómica's data lives, read and written apart from the budget: the
//! budget's load never reads it, so opening or editing a budget costs the same with or without
//! a formula. The formula's page reads it when it opens (`formula`), and each write here reads
//! it back in the same request.
//!
//! - The unified indices are the database's (every project shares them): names by code
//!   (`unified_index:⟨21⟩`), values by month and area (`unified_index_value`), and the months
//!   that have values (`unified_index_month`). A month imported again replaces its values.
//! - The area, base month and grouping are the project's (`projects.formula_*`,
//!   `project_monomial`). Each input's index is the catalog input's (`BudgetChange::SetInputIndices`).

use surrealdb::types::SurrealValue;

use crate::comun::rule::Rule;
use crate::comun::{DbError, error::checked};
use crate::presupuesto::formula::indices::IndexImport;
use crate::presupuesto::formula::{AREAS, FormulaData, IndexValue, MonomialRow, index_code, normalize_symbol};
use crate::presupuesto::{BudgetRepository, Pending};

/// The formula's data of `$project`: 7 statements, the answers at 2 to 6.
const READ: &str = r#"LET $formula_area = $project.formula_area;
LET $formula_month = $project.formula_month;
RETURN { area: $formula_area, month: $formula_month };
SELECT code, name FROM unified_index ORDER BY code;
SELECT VALUE month FROM unified_index_month ORDER BY month DESC;
SELECT symbol, codes FROM project_monomial WHERE project = $project ORDER BY position;
SELECT code, value FROM unified_index_value WHERE month = $formula_month AND area = $formula_area;"#;
const READ_STATEMENTS: usize = 7;

#[derive(SurrealValue)]
struct StoredMonomial {
    position: i64,
    symbol: String,
    codes: Vec<String>,
}

impl BudgetRepository {
    /// The formula's data: the project's area, base month and grouping, the indices of the
    /// database and their values in that month and area.
    pub async fn formula(&self) -> Result<FormulaData, DbError> {
        let response = self.connection.query(READ).bind(("project", self.project.clone())).await?;
        formula_data(checked(response)?)
    }

    /// The database's list of indices (code and name), for the IU fields' suggestions.
    pub async fn unified_indices(&self) -> Result<Vec<crate::presupuesto::formula::UnifiedIndex>, DbError> {
        let mut response = self.connection.query("SELECT code, name FROM unified_index ORDER BY code;").await?.check()?;
        Ok(response.take(0)?)
    }

    /// The values of every index in `month` and `area`: what a K is computed with.
    pub async fn index_values(&self, month: &str, area: i64) -> Result<Vec<IndexValue>, DbError> {
        let mut response =
            self.connection.query("SELECT code, value FROM unified_index_value WHERE month = $month AND area = $area;").bind(("month", month.to_owned())).bind(("area", area)).await?.check()?;
        Ok(response.take(0)?)
    }

    /// The project's monomials, in order; empty goes back to the grouping BIX proposes.
    pub async fn save_formula(&self, monomials: Vec<MonomialRow>) -> Result<FormulaData, DbError> {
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
        let query = self
            .write(
                "DELETE project_monomial WHERE project = $project;
                FOR $row IN $rows {
                  CREATE project_monomial SET project = $project, position = $row.position, symbol = $row.symbol, codes = $row.codes;
                };",
            )?
            .bind(("rows", rows));
        formula_data(checked(query.query(READ).await?)?)
    }

    /// The geographic area (1 to 6) and base month (`2025-03`) whose indices are Io.
    pub async fn save_formula_settings(&self, area: Option<i64>, month: Option<String>) -> Result<FormulaData, DbError> {
        if area.is_some_and(|area| !(1..=AREAS).contains(&area)) {
            return Err(Rule::Area.into());
        }
        let month = match month.as_deref().map(str::trim).filter(|month| !month.is_empty()) {
            Some(text) => Some(crate::presupuesto::formula::indices::parse_month(text).ok_or(Rule::BaseMonth)?),
            None => None,
        };
        let query = self.write("UPDATE $project SET formula_area = $area, formula_month = $month;")?.bind(("area", area)).bind(("month", month));
        formula_data(checked(query.query(READ).await?)?)
    }

    /// Indices read from a file, for every project of the database: names by code, values by
    /// month and area (one already there takes the new value).
    pub async fn import_indices(&self, import: IndexImport) -> Result<FormulaData, DbError> {
        import.check()?;
        let months = import.months();
        let query = self.write(crate::presupuesto::formula::indices::WRITE_IMPORT)?.bind(("names", import.names)).bind(("values", import.values)).bind(("months", months));
        formula_data(checked(query.query(READ).await?)?)
    }

    /// `body` in a transaction, refused for a user who only reads.
    fn write(&self, body: &'static str) -> Result<Pending<'_>, DbError> {
        if self.read_only {
            return Err(Rule::ReadOnly.into());
        }
        Ok(self.transaction(body))
    }
}

/// `FormulaData` from the last `READ_STATEMENTS` answers of a response.
fn formula_data(mut response: surrealdb::IndexedResults) -> Result<FormulaData, DbError> {
    let start = response.num_statements() - READ_STATEMENTS;
    let settings: Option<crate::presupuesto::formula::FormulaSettings> = response.take(start + 2)?;
    Ok(FormulaData {
        settings: settings.unwrap_or_default(),
        indices: response.take(start + 3)?,
        months: response.take(start + 4)?,
        monomials: response.take(start + 5)?,
        base: response.take(start + 6)?,
    })
}
