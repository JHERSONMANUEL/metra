//! «Verificar antes de imprimir»: what was verified is remembered as a fingerprint of the data
//! (a hash of all of it), stored with the project. Printing compares it with the data on
//! screen: any edit since changes the fingerprint, and printing asks to verify again. Undoing
//! the edit gives the old fingerprint back, so nothing is asked twice for the same data.

use std::fmt::{self, Debug, Write};
use std::hash::Hasher;

use rustc_hash::FxHasher;
use surrealdb::types::SurrealValue;

use crate::comun::DbError;
use crate::comun::error::checked;
use crate::presupuesto::BudgetRepository;

/// What a fingerprint is of: the budget or the schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verified {
    Budget,
    Schedule,
}

impl Verified {
    fn field(self) -> &'static str {
        match self {
            Self::Budget => "verified_budget",
            Self::Schedule => "verified_schedule",
        }
    }
}

/// Feeds what `Debug` writes into the hasher without building the text.
struct Feed(FxHasher);

impl Write for Feed {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.write(text.as_bytes());
        Ok(())
    }
}

/// The fingerprint of everything `parts` hold: equal data, equal fingerprint. Parts are hashed
/// as their `Debug` says, so a map must come sorted.
pub fn fingerprint(parts: &[&dyn Debug]) -> String {
    let mut feed = Feed(FxHasher::default());
    for part in parts {
        let _ = write!(feed, "{part:?}\u{1f}");
    }
    format!("{:016x}", feed.0.finish())
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_data_gives_the_same_fingerprint() {
        let (one, two) = (vec![1., 2.5], "a");
        assert_eq!(fingerprint(&[&one, &two]), fingerprint(&[&vec![1., 2.5], &"a"]));
        assert_ne!(fingerprint(&[&one, &two]), fingerprint(&[&vec![1., 2.6], &"a"]));
        assert_ne!(fingerprint(&[&"ab", &""]), fingerprint(&[&"a", &"b"]), "parts are kept apart");
        assert_eq!(fingerprint(&[]).len(), 16);
    }
}
