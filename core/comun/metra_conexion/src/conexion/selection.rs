//! Validation and marker file for local Turso space folders (`*.turso`).
//!
//! Each local space created by Metra carries a small `metra-turso.json` marker so Metra can tell
//! its own spaces apart from old SurrealDB `.server` folders, individual files (`.metra`, `.db`),
//! empty folders or unrelated directories like Documents/Desktop.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{ConnectionError, Refusal};

/// Default folder extension for a local Turso space.
pub const SPACE_EXTENSION: &str = "turso";

/// Marker file written at the root of every local Turso space.
pub const SPACE_MARKER: &str = "metra-turso.json";

#[derive(Serialize, Deserialize)]
struct SpaceMarker {
    engine: String,
    version: u32,
}

/// Writes `metra-turso.json` into a newly created local space folder.
pub fn write_space_marker(path: &Path) -> Result<(), ConnectionError> {
    let marker = SpaceMarker { engine: "turso".into(), version: 1 };
    let json = serde_json::to_string_pretty(&marker)?;
    std::fs::write(path.join(SPACE_MARKER), format!("{json}\n")).map_err(ConnectionError::FolderNotCreated)
}

/// Returns `true` when `path` contains typical SurrealKV storage entries (`manifest`, `wal`,
/// `vlog`, `sst`, `CURRENT`, `LOCK`).
fn looks_like_surrealkv(path: &Path) -> bool {
    const SURREAL_ENTRIES: &[&str] = &["manifest", "wal", "vlog", "sst", "CURRENT", "LOCK"];
    SURREAL_ENTRIES.iter().any(|name| path.join(name).exists())
}

/// Returns `true` when a directory contains at least one `.db` file inside a namespace subfolder
/// and no loose non-marker files at the root.
fn has_turso_databases(path: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(path) else {
        return false;
    };
    let mut found_db = false;
    for entry in entries.flatten() {
        let entry_path = entry.path();
        if entry_path.is_dir() {
            if let Ok(inner) = std::fs::read_dir(&entry_path) {
                for file in inner.flatten() {
                    if file.path().extension().is_some_and(|ext| ext == "db") {
                        found_db = true;
                        break;
                    }
                }
            }
        } else {
            // Loose files at the root mean this is probably not a Metra Turso space.
            return false;
        }
    }
    found_db
}

/// Refuses only legacy SurrealKV `.server` folders so any normal Windows folder can be used
/// directly as a Metra workspace (each subfolder is a Group with its `.db` databases).
pub fn validate_folder_not_legacy(path: &Path) -> Result<(), ConnectionError> {
    if !path.exists() {
        return Err(Refusal::PathNotFound.into());
    }
    if !path.is_dir() {
        return Err(Refusal::NotAnExport.into());
    }
    if looks_like_surrealkv(path) {
        return Err(Refusal::LegacySurrealSpace.into());
    }
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("server")) && !has_turso_databases(path) {
        return Err(Refusal::LegacySurrealSpace.into());
    }
    Ok(())
}

/// Validates an existing path chosen by the user to open as a local Turso space.
pub fn validate_existing_path(path: &Path) -> Result<(), ConnectionError> {
    if !path.exists() {
        return Err(Refusal::PathNotFound.into());
    }
    if !path.is_dir() {
        return Err(Refusal::NotAnExport.into());
    }

    let marker_path = path.join(SPACE_MARKER);
    if marker_path.is_file() {
        let raw = std::fs::read_to_string(&marker_path).map_err(|_| ConnectionError::from(Refusal::InvalidTursoSpace))?;
        let parsed: SpaceMarker = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|_| ConnectionError::from(Refusal::InvalidTursoSpace))?;
        if parsed.engine == "turso" && parsed.version == 1 {
            return Ok(());
        }
        return Err(Refusal::InvalidTursoSpace.into());
    }

    // Detect old SurrealDB / SurrealKV folders clearly so the user knows why it is refused.
    if looks_like_surrealkv(path) {
        return Err(Refusal::LegacySurrealSpace.into());
    }
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("server")) && !has_turso_databases(path) {
        return Err(Refusal::LegacySurrealSpace.into());
    }

    let mut entries = std::fs::read_dir(path).map_err(|_| ConnectionError::from(Refusal::InvalidTursoSpace))?;
    if entries.next().is_none() {
        return Err(Refusal::FolderEmpty.into());
    }

    // Accept markerless Turso folders that already hold `<namespace>/<database>.db`.
    if has_turso_databases(path) {
        return Ok(());
    }

    Err(Refusal::InvalidTursoSpace.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(result: Result<(), ConnectionError>) -> Refusal {
        match result {
            Err(ConnectionError::Refused(r)) => r,
            other => panic!("expected Refusal, got {other:?}"),
        }
    }

    #[test]
    fn validates_turso_spaces_and_refuses_wrong_files_or_surreal_folders() {
        let root = metra_comun::test_path("selection_check");
        std::fs::create_dir_all(&root).unwrap();

        // Missing path.
        assert_eq!(refusal(validate_existing_path(&root.join("missing"))), Refusal::PathNotFound);

        // Plain file instead of folder (e.g. .metra or .db).
        let file = root.join("obra.metra");
        std::fs::write(&file, b"not a folder").unwrap();
        assert_eq!(refusal(validate_existing_path(&file)), Refusal::NotAnExport);

        // Empty folder.
        let empty = root.join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!(refusal(validate_existing_path(&empty)), Refusal::FolderEmpty);

        // Random folder with unrelated files (like Documents).
        let random = root.join("documents");
        std::fs::create_dir(&random).unwrap();
        std::fs::write(random.join("notas.txt"), b"hola").unwrap();
        assert_eq!(refusal(validate_existing_path(&random)), Refusal::InvalidTursoSpace);

        // Old SurrealKV .server folder (with manifest/wal).
        let surreal = root.join("viejo.server");
        std::fs::create_dir_all(surreal.join("manifest")).unwrap();
        std::fs::create_dir_all(surreal.join("wal")).unwrap();
        assert_eq!(refusal(validate_existing_path(&surreal)), Refusal::LegacySurrealSpace);

        // Corrupt marker file.
        let corrupt = root.join("roto.turso");
        std::fs::create_dir(&corrupt).unwrap();
        std::fs::write(corrupt.join(SPACE_MARKER), b"{bad json").unwrap();
        assert_eq!(refusal(validate_existing_path(&corrupt)), Refusal::InvalidTursoSpace);

        // Valid Turso space with marker.
        let valid = root.join("nuevo.turso");
        std::fs::create_dir(&valid).unwrap();
        write_space_marker(&valid).unwrap();
        assert!(validate_existing_path(&valid).is_ok());

        // Markerless Turso space that already contains `<ns>/<db>.db`.
        let legacy_turso = root.join("sin_marker");
        std::fs::create_dir_all(legacy_turso.join("obra")).unwrap();
        std::fs::write(legacy_turso.join("obra").join("principal.db"), b"").unwrap();
        assert!(validate_existing_path(&legacy_turso).is_ok());
    }
}
