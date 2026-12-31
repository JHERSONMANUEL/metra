//! Synchronous SQLite file reader/writer backed by pure-Rust `turso` (zero C `libsqlite3-sys`
//! dependency, zero extra OS threads via `current_thread` Tokio runtime).

use std::future::Future;
use std::path::Path;

pub use turso::Value;

/// One row read from a Delphin SQLite database.
pub type Row = Vec<Value>;

/// Synchronous handle over a local SQLite file opened with Turso.
pub struct SqliteConn {
    rt: tokio::runtime::Runtime,
    _db: turso::Database,
    conn: turso::Connection,
}

impl SqliteConn {
    fn build_runtime() -> Result<tokio::runtime::Runtime, turso::Error> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(|e| turso::Error::Error(format!("runtime init failed: {e}")))
    }

    #[inline]
    fn run_rt<F: Future>(rt: &tokio::runtime::Runtime, fut: F) -> F::Output {
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| rt.block_on(fut))
        } else {
            rt.block_on(fut)
        }
    }

    #[inline]
    fn run<F: Future>(&self, fut: F) -> F::Output {
        Self::run_rt(&self.rt, fut)
    }

    /// Opens `path` read-only (Turso never modifies the file or creates sidecar files).
    pub fn open_read_only(path: &Path) -> Result<Self, turso::Error> {
        let rt = Self::build_runtime()?;
        let path_str = path.to_string_lossy().into_owned();
        let (db, conn) = Self::run_rt(&rt, async move {
            let db = turso::Builder::new_local(&path_str).read_only(true).build().await?;
            let conn = db.connect()?;
            let _ = conn.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cache_size = -8192;").await;
            Ok::<_, turso::Error>((db, conn))
        })?;
        Ok(Self { rt, _db: db, conn })
    }

    /// Opens (or creates) `path` for reading and writing.
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self, turso::Error> {
        let rt = Self::build_runtime()?;
        let path_str = path.to_string_lossy().into_owned();
        let (db, conn) = Self::run_rt(&rt, async move {
            let db = turso::Builder::new_local(&path_str).build().await?;
            let conn = db.connect()?;
            let _ = conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -8192;").await;
            Ok::<_, turso::Error>((db, conn))
        })?;
        Ok(Self { rt, _db: db, conn })
    }

    #[cfg(test)]
    pub fn execute_batch(&self, sql: &str) -> Result<(), turso::Error> {
        self.run(self.conn.execute_batch(sql))
    }

    #[cfg(test)]
    pub fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, turso::Error> {
        self.run(async {
            let mut stmt = self.conn.prepare_cached(sql).await?;
            stmt.execute(params).await
        })
    }

    pub fn query_rows(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Row>, turso::Error> {
        self.run(async {
            let mut stmt = self.conn.prepare_cached(sql).await?;
            let mut rows = stmt.query(params).await?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await? {
                let mut vals = Vec::with_capacity(row.column_count());
                for at in 0..row.column_count() {
                    vals.push(row.get_value(at)?);
                }
                out.push(vals);
            }
            Ok(out)
        })
    }

    pub fn query_one(&self, sql: &str, params: Vec<Value>) -> Result<Option<Row>, turso::Error> {
        self.run(async {
            let mut stmt = self.conn.prepare_cached(sql).await?;
            let mut rows = stmt.query(params).await?;
            let Some(row) = rows.next().await? else {
                return Ok(None);
            };
            let mut vals = Vec::with_capacity(row.column_count());
            for at in 0..row.column_count() {
                vals.push(row.get_value(at)?);
            }
            Ok(Some(vals))
        })
    }

    /// Flushes WAL into the main `.sqlite` file so Delphin Express opens a single clean file.
    #[cfg(test)]
    pub fn checkpoint_truncate(&self) {
        let _ = self.run(self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);"));
    }
}

#[cfg(test)]
pub fn val_str(row: &Row, at: usize) -> Option<String> {
    match row.get(at)? {
        Value::Text(s) => Some(s.clone()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Real(n) => Some(n.to_string()),
        Value::Null | Value::Blob(_) => None,
    }
}

#[cfg(test)]
pub fn val_i64(row: &Row, at: usize) -> Option<i64> {
    match row.get(at)? {
        Value::Integer(n) => Some(*n),
        Value::Real(n) => Some(*n as i64),
        Value::Text(s) => s.trim().parse().ok(),
        Value::Null | Value::Blob(_) => None,
    }
}

/// Quotes a dynamic SQLite identifier (table or column name) safely by doubling internal `"`.
#[inline]
pub fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_ident_escapes_embedded_quotes() {
        assert_eq!(quote_ident("proyecto"), "\"proyecto\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }
}
