//! A project as a `.bix` file: the session's export (any reader) and import (a writer, as a new
//! project). The file's format is the `bix_backup` crate; writing it, `presupuesto::reportes::transfer`.

use super::Session;
use crate::conexion::{ConnectionError, Refusal};
use crate::presupuesto::reportes::transfer::{decode, encode, import_project};

impl Session {
    /// The project `name` as the bytes of a `.bix` file: its data, budget, gastos generales, pie
    /// and the fórmula's settings.
    pub async fn export_project(&self, name: &str) -> Result<Vec<u8>, ConnectionError> {
        self.require_project_database()?;
        let project = self.read_project(name).await?;
        let repository = self.budget(name).await?;
        let file = repository.export_project(&project).await?;
        Ok(encode(&file)?)
    }

    /// The names of the projects this session sees, in order: what an export may offer.
    pub async fn project_list(&self) -> Result<Vec<String>, ConnectionError> {
        self.require_project_database()?;
        let mut response = self.connection.query("SELECT VALUE name FROM projects ORDER BY name;").await?;
        Ok(response.take(0)?)
    }

    /// Imports the bytes of a `.bix` file as a new project; returns the name it got (its own, or
    /// the first free one after it, like "Casa (2)").
    pub async fn import_project(&mut self, bytes: &[u8]) -> Result<String, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotCreate.into());
        }
        let file = decode(bytes)?;
        Ok(import_project(&self.connection, file).await?)
    }
}
