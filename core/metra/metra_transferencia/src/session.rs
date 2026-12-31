//! Extension trait `TransferStore` on `metra_conexion::Session` for `.metra` export and import.

use std::future::Future;

use metra_backup::metra_files::ProjectFile;
use metra_comun::scoped_db::DbScope;
use metra_conexion::conexion::{ConnectionError, Refusal, Session};

use crate::{decode, encode, export_project, import_project};

pub trait TransferStore {
    /// The project `name` as the bytes of a `.metra` file: its data, budget, gastos generales, pie,
    /// fórmula's settings and schedule.
    fn export_project(&self, name: &str) -> impl Future<Output = Result<Vec<u8>, ConnectionError>> + Send;

    /// Same as [`Self::export_project`], pinned to an explicit `(namespace, database)` scope
    /// (so exporting from an open project tab never depends on the Start tab's active scope).
    fn export_project_in_scope(&self, scope: &DbScope, name: &str) -> impl Future<Output = Result<Vec<u8>, ConnectionError>> + Send;

    /// The project `name` as an in-memory [`ProjectFile`] (skips zstd encode/decode round-trip
    /// when converting directly to Delphin `.dprj`).
    fn export_project_file(&self, name: &str) -> impl Future<Output = Result<ProjectFile, ConnectionError>> + Send;

    /// Same as [`Self::export_project_file`], pinned to an explicit `(namespace, database)` scope.
    fn export_project_file_in_scope(&self, scope: &DbScope, name: &str) -> impl Future<Output = Result<ProjectFile, ConnectionError>> + Send;

    /// Imports the bytes of a `.metra` file as a new project; returns the name it got.
    fn import_project(&mut self, bytes: &[u8]) -> impl Future<Output = Result<String, ConnectionError>> + Send;

    /// Imports an already-decoded [`ProjectFile`] directly (skips zstd encode/decode round-trip).
    fn import_project_file(&mut self, file: ProjectFile) -> impl Future<Output = Result<String, ConnectionError>> + Send;
}

impl TransferStore for Session {
    async fn export_project(&self, name: &str) -> Result<Vec<u8>, ConnectionError> {
        let file = self.export_project_file(name).await?;
        Ok(encode(&file)?)
    }

    async fn export_project_in_scope(&self, scope: &DbScope, name: &str) -> Result<Vec<u8>, ConnectionError> {
        let file = self.export_project_file_in_scope(scope, name).await?;
        Ok(encode(&file)?)
    }

    async fn export_project_file(&self, name: &str) -> Result<ProjectFile, ConnectionError> {
        self.require_project_database()?;
        let scope = self.current_scope().ok_or(Refusal::PickDatabase)?;
        self.export_project_file_in_scope(&scope, name).await
    }

    async fn export_project_file_in_scope(&self, scope: &DbScope, name: &str) -> Result<ProjectFile, ConnectionError> {
        let project = self.read_project_in_scope(scope, name).await?;
        let repository = self.budget_in_tab(scope.clone(), name).await?;
        Ok(export_project(&repository, &project).await?)
    }

    async fn import_project(&mut self, bytes: &[u8]) -> Result<String, ConnectionError> {
        let file = decode(bytes)?;
        self.import_project_file(file).await
    }

    async fn import_project_file(&mut self, file: ProjectFile) -> Result<String, ConnectionError> {
        self.require_project_database()?;
        self.require_writer()?;
        if self.member_edits.is_some() {
            return Err(Refusal::MemberCannotCreate.into());
        }
        let conn = self.scoped_conn().await?;
        Ok(import_project(&conn, file).await?)
    }
}
