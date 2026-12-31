//! The fingerprint of the last clean verification (`comun::verificado`), read from and stored
//! with the project.

use serde::{Deserialize, Serialize};

use crate::BudgetRepository;
use metra_comun::DbError;
use metra_comun::verificado::Verified;

#[derive(Serialize, Deserialize)]
struct StoredVerified {
    verified_budget: Option<String>,
    verified_schedule: Option<String>,
}

impl BudgetRepository {
    /// The fingerprint of the last clean verification of `what`; none: never verified.
    pub async fn verified(&self, what: Verified) -> Result<Option<String>, DbError> {
        let conn = self.scoped().await?;
        let stored: Option<StoredVerified> = conn.sql("SELECT verified_budget, verified_schedule FROM projects WHERE id = :project").bind("project", self.project_id()).one().await?;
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
        let conn = self.scoped().await?;
        let query = format!("UPDATE projects SET {} = :print WHERE id = :project", what.field());
        conn.sql(query).bind("project", self.project_id()).bind("print", fingerprint).run().await?;
        Ok(())
    }
}
