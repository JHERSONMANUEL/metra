//! The project's `budget_total`: a mirror of the budget's footer TOTAL for the project list.
//! The truth is always the total on screen; this row is written only when that total changes
//! (when the budget is left, before printing and when verifying) and is never read back as one.

use crate::BudgetRepository;
use metra_comun::DbError;

impl BudgetRepository {
    /// Writes `total` into the project's `budget_total`, only when it differs. A reader does not
    /// write: the mirror stays as it was.
    pub async fn save_budget_total(&self, total: f64) -> Result<(), DbError> {
        if self.is_read_only() || !total.is_finite() {
            return Ok(());
        }
        let conn = self.scoped().await?;
        conn.sql("UPDATE projects SET budget_total = :total WHERE id = :project AND (budget_total IS NULL OR budget_total != :total)").bind("project", self.project_id()).bind("total", total).run().await?;
        Ok(())
    }
}
