use std::path::Path;

use super::{ConnectionError, Refusal};

/// A folder that holds a local space (SurrealKV): refused when it is not one.
pub fn validate_existing_path(path: &Path) -> Result<(), ConnectionError> {
    if !path.is_dir() {
        return Err(Refusal::NotAnExport.into());
    }
    let mut entries = std::fs::read_dir(path)?;
    match entries.next() {
        Some(Ok(_)) => {
            if !path.join("manifest").is_dir() || !path.join("wal").is_dir() {
                return Err(Refusal::NotSurrealKv.into());
            }
            Ok(())
        }
        Some(Err(error)) => Err(error.into()),
        None => Err(Refusal::FolderEmpty.into()),
    }
}
