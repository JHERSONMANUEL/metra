//! Automatic origin detection for external `.db` / `.sqlite` files (Metra vs Delphin Express
//! vs unknown SQLite vs non-SQLite) using read-only Turso inspection.

use std::io::Read;
use std::path::Path;

use metra_comun::db::Conn;
use metra_comun::schema::{inspect_signature, migrations::StampKind};

use super::ConnectionError;

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

const DELPHIN_TABLES: [&str; 8] = [
    "proyecto",
    "presupuesto",
    "titulo",
    "costo_unitario",
    "subtotal_costounitario",
    "composicion_costounitario",
    "unidad",
    "tipo_costo",
];

#[derive(Clone, Debug)]
pub struct MetraProjectSummary {
    pub name: String,
    pub client: Option<String>,
    pub budget_total: Option<f64>,
}

#[derive(Clone, Debug)]
pub enum SqliteOrigin {
    /// Valid Metra SQLite/Turso database.
    Metra {
        version: Option<String>,
        compatible: bool,
        projects: Vec<MetraProjectSummary>,
    },
    /// Valid Delphin Express SQLite database (has the 8 required Delphin tables).
    Delphin,
    /// Valid SQLite file, but neither Metra nor Delphin schema.
    UnknownSqlite { table_count: usize },
    /// Not a SQLite file (missing `"SQLite format 3\0"` magic header).
    NotSqlite,
}

/// Inspects a `.db` / `.sqlite` file strictly read-only and classifies its origin.
pub async fn inspect_sqlite(path: &Path) -> Result<SqliteOrigin, ConnectionError> {
    let mut header = [0u8; 16];
    {
        let mut file = std::fs::File::open(path)?;
        if file.read_exact(&mut header).is_err() || &header != SQLITE_MAGIC {
            return Ok(SqliteOrigin::NotSqlite);
        }
    }

    let (db, conn) = Conn::open_file_read_only(&path.to_string_lossy()).await?;
    let tables: Vec<String> = conn.sql("SELECT name FROM sqlite_master WHERE type = 'table'").all().await?;

    let has_table = |target: &str| tables.iter().any(|t| t.eq_ignore_ascii_case(target));
    let is_metra = has_table("projects") && has_table("bix_meta") && has_table("project_item");
    if is_metra {
        let (version, compatible) = match inspect_signature(&conn).await {
            StampKind::Current { app_version } | StampKind::Older { app_version, .. } => (Some(app_version), true),
            StampKind::Incompatible(found) => (found, false),
        };
        let projects = if compatible {
            #[derive(serde::Deserialize)]
            struct Row {
                name: String,
                client: Option<String>,
                budget_total: Option<f64>,
            }
            conn.sql("SELECT reference_name AS name, client, budget_total FROM projects ORDER BY reference_name ASC")
                .all::<Row>()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|r| MetraProjectSummary { name: r.name, client: r.client, budget_total: r.budget_total })
                .collect()
        } else {
            Vec::new()
        };
        drop(conn);
        drop(db);
        return Ok(SqliteOrigin::Metra { version, compatible, projects });
    }

    let is_delphin = DELPHIN_TABLES.iter().all(|req| has_table(req));
    drop(conn);
    drop(db);
    if is_delphin {
        return Ok(SqliteOrigin::Delphin);
    }

    Ok(SqliteOrigin::UnknownSqlite { table_count: tables.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use metra_comun::schema::initialize_fresh;

    #[tokio::test]
    async fn detects_not_sqlite_unknown_metra_and_delphin() {
        let root = metra_comun::test_path("inspect_sqlite");
        std::fs::create_dir_all(&root).unwrap();

        let not_sqlite = root.join("plain.txt");
        std::fs::write(&not_sqlite, b"not a sqlite header").unwrap();
        assert!(matches!(inspect_sqlite(&not_sqlite).await.unwrap(), SqliteOrigin::NotSqlite));

        let unknown = root.join("custom.sqlite");
        {
            let (db, conn) = Conn::open_file(unknown.to_str().unwrap()).await.unwrap();
            conn.batch("CREATE TABLE foo(a INTEGER); CREATE TABLE bar(b TEXT);").await.unwrap();
            conn.checkpoint_truncate().await.unwrap();
            drop(conn);
            drop(db);
        }
        assert!(matches!(inspect_sqlite(&unknown).await.unwrap(), SqliteOrigin::UnknownSqlite { table_count: 2 }));

        let metra_db = root.join("obra.db");
        {
            let (db, conn) = Conn::open_file(metra_db.to_str().unwrap()).await.unwrap();
            initialize_fresh(&conn).await.unwrap();
            conn.sql("INSERT INTO projects(id, reference_name, client, budget_total) VALUES ('projects:1', 'Colegio Norte', 'GORE', 125000.5)")
                .run()
                .await
                .unwrap();
            conn.checkpoint_truncate().await.unwrap();
            drop(conn);
            drop(db);
        }
        match inspect_sqlite(&metra_db).await.unwrap() {
            SqliteOrigin::Metra { compatible: true, projects, version } => {
                assert!(version.is_some());
                assert_eq!(projects.len(), 1);
                assert_eq!(projects[0].name, "Colegio Norte");
                assert_eq!(projects[0].client.as_deref(), Some("GORE"));
                assert_eq!(projects[0].budget_total, Some(125000.5));
            }
            other => panic!("expected Metra origin, got {other:?}"),
        }

        let delphin_db = root.join("delphin.sqlite");
        {
            let (db, conn) = Conn::open_file(delphin_db.to_str().unwrap()).await.unwrap();
            conn.batch(
                "CREATE TABLE proyecto(id TEXT); CREATE TABLE presupuesto(id TEXT); CREATE TABLE titulo(id TEXT); \
                 CREATE TABLE costo_unitario(id TEXT); CREATE TABLE subtotal_costounitario(id TEXT); \
                 CREATE TABLE composicion_costounitario(id TEXT); CREATE TABLE unidad(id TEXT); CREATE TABLE tipo_costo(id TEXT);",
            )
            .await
            .unwrap();
            conn.checkpoint_truncate().await.unwrap();
            drop(conn);
            drop(db);
        }
        assert!(matches!(inspect_sqlite(&delphin_db).await.unwrap(), SqliteOrigin::Delphin));
    }
}
