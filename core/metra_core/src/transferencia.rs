//! A project as one `.metra` file: its export from the database and its import as a new project.
//! The file's data and bytes (`ProjectFile`, `encode`, `decode`) are the `metra_backup` crate; this
//! module reads and writes them through the budget, and says the file's errors as `Rule`s.
//!
//! Importing writes a new project, never over one that exists (a name taken gets " (2)"), and
//! removes it again if any part fails, so no half-written project is left behind.

mod export;
mod import;

pub use export::{encode, export_project};
pub use import::{decode, import_project};

use metra_backup::metra_files::FileError;

use crate::comun::{DbError, rule::Rule};

/// A file error as the rule Metra has always given for it (a file too large reads as damaged).
fn said(error: FileError) -> DbError {
    match error {
        FileError::NotMetra => Rule::NotProjectFile,
        FileError::Broken | FileError::TooLarge => Rule::ProjectFileBroken,
        FileError::Inconsistent(what) => Rule::ProjectFileInconsistent(what),
    }
    .into()
}
