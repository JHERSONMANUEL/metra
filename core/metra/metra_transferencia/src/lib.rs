//! A project as one `.metra` file: its export from the database and its import as a new project.
//! The file's data and bytes (`ProjectFile`, `encode`, `decode`) are the `metra_backup` crate; this
//! crate bridges `metra_presupuesto` and `metra_cronograma` for `metra.exe`.

mod export;
mod import;
mod session;
#[cfg(test)]
mod tests;

pub use export::{encode, export_project, export_project_from_file};
pub use import::{decode, import_project};
pub use session::TransferStore;

use metra_backup::metra_files::FileError;
use metra_comun::{DbError, rule::Rule};

/// A file error as the rule Metra has always given for it (a file too large reads as damaged).
fn said(error: FileError) -> DbError {
    match error {
        FileError::NotMetra => Rule::NotProjectFile,
        FileError::Broken | FileError::TooLarge => Rule::ProjectFileBroken,
        FileError::Inconsistent(what) => Rule::ProjectFileInconsistent(what),
    }
    .into()
}
