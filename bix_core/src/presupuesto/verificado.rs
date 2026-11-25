//! The fingerprint of the last clean verification (`comun::verificado`), read from and stored
//! with the project.

use surrealdb::types::SurrealValue;

use crate::comun::DbError;
use crate::comun::error::checked;
use crate::comun::verificado::Verified;
use crate::presupuesto::BudgetRepository;

#[derive(SurrealValue)]
struct StoredVerified {
    verified_budget: Option<String>,
    verified_schedule: Option<String>,
}

impl BudgetRepository {
    /// The fingerprint of the last clean verification of `what`; none: never verified.
    pub async fn verified(&self, what: Verified) -> Result<Option<String>, DbError> {
        let response = self.connection().query("SELECT verified_budget, verified_schedule FROM ONLY $project;").bind(("project", self.project_id().clone())).await?;
        let stored: Option<StoredVerified> = checked(response)?.take(0)?;
        Ok(stored.and_then(|stored| match what {
            Verified::Budget => stored.verified_budget,
            Verified::Schedule => stored.verified_schedule,
        }))
    }

    /// Remembers `fingerprint` as the last clean verification of `what` (none: forget it). A
    /// reader cannot write: it keeps it for the session only, so this does nothing.
    pub async fn save_verified(&self, what: Verified, fingerprint: Option<String>) -> Result<(), DbError> {
        if self.is_read_only() {
            return Ok(());
        }
        let query = format!("UPDATE $project SET {} = $print;", what.field());
        checked(self.connection().query(query).bind(("project", self.project_id().clone())).bind(("print", fingerprint)).await?)?;
        Ok(())
    }
}
