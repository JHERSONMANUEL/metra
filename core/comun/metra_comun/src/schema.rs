//! The Metra schema in Turso (SQLite dialect): tables and indexes (`tables.sql`), the hierarchy
//! triggers (`hierarchy.sql`), the fixed input types and steel bars (`catalog.sql`) and the unique
//! indexes of the shared catalogs (`unique.sql`).
//!
//! A database is signed (`bix_meta`, key `schema`) with the Metra version, the integer schema
//! version and the fingerprint of these files; a database opens only with the schema it was
//! prepared with (there are no migrations yet: add them to [`migrations`] when the schema changes).

pub mod migrations;

use super::{DbError, db::Conn};
use migrations::{SCHEMA_VERSION, StampKind, classify_stamp, format_stamp};

const TABLES: &str = include_str!("schema/tables.sql");
const HIERARCHY: &str = include_str!("schema/hierarchy.sql");
const CATALOG: &str = include_str!("schema/catalog.sql");
const UNIQUE: &str = include_str!("schema/unique.sql");

/// Applies the whole schema in one transaction. Idempotent: every statement is `IF NOT EXISTS`
/// or an upsert, so it also repairs a database that lacks something.
pub async fn initialize(conn: &Conn) -> Result<(), DbError> {
    conn.tx(async |conn| {
        for script in [TABLES, HIERARCHY, UNIQUE, CATALOG] {
            conn.batch(script).await?;
        }
        conn.sql("INSERT INTO bix_meta(key, value) VALUES ('schema', :stamp) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind("stamp", stamp()).run().await?;
        Ok(())
    })
    .await
}

/// Same as [`initialize`], for a brand-new empty database.
pub async fn initialize_fresh(conn: &Conn) -> Result<(), DbError> {
    initialize(conn).await
}

/// The Metra version this build is: written in the signature of the databases it prepares.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The fingerprint of the definitions (FNV-1a), worked out when compiling: nothing at run time.
/// Line ends do not count, so a checkout with CRLF and one with LF give the same.
const SCHEMA: u64 = fingerprint(&[TABLES, HIERARCHY, CATALOG, UNIQUE]);

const fn fingerprint(texts: &[&str]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut text = 0;
    while text < texts.len() {
        let bytes = texts[text].as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] != b'\r' {
                hash = (hash ^ bytes[at] as u64).wrapping_mul(0x0100_0000_01b3);
            }
            at += 1;
        }
        text += 1;
    }
    hash
}

/// The signature: `2026.9.0+v1+1f3a…`, app version, integer schema version and fingerprint.
fn stamp() -> String {
    format_stamp(VERSION, SCHEMA_VERSION, SCHEMA)
}

/// Inspects the stored schema stamp read-only without running migrations or opening a write tx.
pub async fn inspect_signature(conn: &Conn) -> migrations::StampKind {
    let found = match conn.has_table("bix_meta").await {
        Ok(true) => conn.sql("SELECT value FROM bix_meta WHERE key = 'schema'").one::<String>().await.ok().flatten(),
        _ => None,
    };
    classify_stamp(found.as_deref(), SCHEMA)
}

/// Whether this build opens the database: `Ok` with the version that prepared it when its schema
/// matches this build or after running pending migrations; `Err` when incompatible.
pub async fn signature(conn: &Conn) -> Result<String, Option<String>> {
    signature_checked(conn, false).await
}

/// Like [`signature`], skipping write migrations when `read_only` is true.
pub async fn signature_checked(conn: &Conn, read_only: bool) -> Result<String, Option<String>> {
    let found = match conn.has_table("bix_meta").await {
        Ok(true) => conn.sql("SELECT value FROM bix_meta WHERE key = 'schema'").one::<String>().await.ok().flatten(),
        _ => None,
    };
    match classify_stamp(found.as_deref(), SCHEMA) {
        StampKind::Current { app_version } => Ok(app_version),
        StampKind::Older { app_version, schema_version } => {
            if !read_only && migrations::upgrade(conn, schema_version, VERSION, SCHEMA).await {
                Ok(app_version)
            } else {
                Err(Some(app_version))
            }
        }
        StampKind::Incompatible(found) => Err(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_opens_by_its_schema_not_its_version() {
        assert_eq!(classify_stamp(Some(&stamp()), SCHEMA), StampKind::Current { app_version: VERSION.to_owned() });
        assert_eq!(
            classify_stamp(Some(&format_stamp("1999.0.1", SCHEMA_VERSION, SCHEMA)), SCHEMA),
            StampKind::Current { app_version: "1999.0.1".to_owned() },
            "an older Metra with the same schema opens"
        );
        assert_eq!(classify_stamp(Some("1999.0.1+0123456789abcdef"), SCHEMA), StampKind::Incompatible(Some("1999.0.1".to_owned())));
        assert_eq!(classify_stamp(None, SCHEMA), StampKind::Incompatible(None));
        assert_eq!(fingerprint(&["a\r\nb"]), fingerprint(&["a\nb"]), "line ends do not count");
    }

    #[tokio::test]
    async fn the_schema_initializes_twice_and_enforces_its_rules() {
        use crate::error::Said;
        let path = crate::test_path("schema");
        let (_database, conn) = Conn::open_file(path.to_str().unwrap()).await.unwrap();
        initialize_fresh(&conn).await.unwrap();
        initialize(&conn).await.unwrap();
        assert_eq!(signature(&conn).await, Ok(VERSION.to_owned()));
        assert_eq!(conn.sql("SELECT count(*) FROM input_type").one::<i64>().await.unwrap(), Some(5));
        assert_eq!(conn.sql("SELECT count(*) FROM steel_bar").one::<i64>().await.unwrap(), Some(9), "seeded once");

        let unit = async |id: &str, name: &str| conn.sql("INSERT INTO unit(id, name) VALUES (:id, :name)").bind("id", id).bind("name", name).run().await;
        unit("unit:a", "m3").await.unwrap();
        assert!(matches!(unit("unit:b", "m3").await.unwrap_err().said(), Some(Said::Repeated(_))), "idx_unit_name rejects duplicates");

        let project = async |id: &str, name: &str| conn.sql("INSERT INTO projects(id, reference_name) VALUES (:id, :name)").bind("id", id).bind("name", name).run().await;
        project("projects:p", "Obra").await.unwrap();
        project("projects:q", "Otra").await.unwrap();
        let row = async |id: &str, project: &str, kind: &str, code: Option<&str>, parent: Option<&str>| {
            conn.sql("INSERT INTO project_item(id, project, item, key, kind, code, parent) VALUES (:id, :project, 'x', 'x', :kind, :code, :parent)")
                .bind("id", id)
                .bind("project", project)
                .bind("kind", kind)
                .bind("code", code)
                .bind("parent", parent)
                .run()
                .await
        };
        row("project_item:t", "projects:p", "title", Some("01"), None).await.unwrap();
        row("project_item:i", "projects:p", "item", Some("01.01"), Some("project_item:t")).await.unwrap();
        assert!(matches!(row("project_item:bad", "projects:p", "item", Some("1.1"), None).await.unwrap_err().said(), Some(Said::OutOfRange(_))), "a code is two digits a level");
        assert!(matches!(row("project_item:c", "projects:p", "item", Some("02.01"), Some("project_item:t")).await.unwrap_err(), DbError::Rule(_)), "the child's code starts with its parent's");
        assert!(matches!(row("project_item:d", "projects:q", "item", Some("01.02"), Some("project_item:t")).await.unwrap_err(), DbError::Rule(_)), "parent of another project");
        assert!(matches!(row("project_item:e", "projects:p", "item", Some("01.01.01"), Some("project_item:i")).await.unwrap_err(), DbError::Rule(_)), "only titles contain");
        let acu = async |id: &str, src: &str, dst: &str| conn.sql("INSERT INTO project_acu(id, src, dst) VALUES (:id, :src, :dst)").bind("id", id).bind("src", src).bind("dst", dst).run().await;
        conn.sql("INSERT INTO project_input(id, project, input) VALUES ('project_input:i', 'projects:p', 'input:x')").run().await.unwrap();
        assert!(matches!(acu("project_acu:1", "project_item:t", "project_input:i").await.unwrap_err(), DbError::Rule(_)), "titles have no ACU");
        acu("project_acu:2", "project_item:i", "project_input:i").await.unwrap();
        assert_eq!(conn.sql("SELECT project FROM project_acu WHERE id = 'project_acu:2'").one::<String>().await.unwrap().as_deref(), Some("projects:p"), "the ACU row takes its project");
        assert!(matches!(acu("project_acu:bad", "project_item:missing", "project_input:missing").await.unwrap_err(), DbError::Rule(_)), "dangling refs rejected");
    }

    #[tokio::test]
    async fn current_v1_schema_validates_cleanly() {
        let path = crate::test_path("schema_v1_check");
        let (_db, conn) = Conn::open_file(path.to_str().unwrap()).await.unwrap();
        initialize_fresh(&conn).await.unwrap();
        assert!(signature_checked(&conn, true).await.is_ok(), "fresh v1 schema opens read-only");
        assert!(signature_checked(&conn, false).await.is_ok(), "fresh v1 schema opens read-write");
    }
}
