use super::Session;
use crate::comun::DbError;
use crate::presupuesto::BudgetRepository;

impl Session {
    /// Keeps the `DbError`: the view says it in words (`explain`).
    pub async fn budget(&self, project: &str) -> Result<BudgetRepository, DbError> {
        if self.database.is_none() {
            return Err(DbError::NoConfig);
        }
        Ok(BudgetRepository::open(self.connection.clone(), project).await?.read_only(!self.may_edit(project)))
    }
}
