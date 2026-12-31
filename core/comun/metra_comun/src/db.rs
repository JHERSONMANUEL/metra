//! The database engine behind one small, serde-based API: `Conn` runs SQL with named parameters
//! (`:name`) and reads each row into any `Deserialize` type, so a row struct is just
//! `#[derive(Deserialize)]` with the same names as the selected columns.
//!
//! Conventions every query of Metra follows:
//! - A row id, and every link to another row, is the text `table:key` (`RecordId`).
//! - A list or an object inside a row (measurements, steel, links…) is JSON text in one column;
//!   reading it into a `Vec<T>` or a struct parses it (`Json` writes it).
//! - Booleans are `0`/`1`; absent values are `NULL` (`Option<T>`).
//! - A rule a statement refuses is raised by the schema's triggers or by Rust as
//!   `rule:<key>|<data>` and comes back as `DbError::Rule`.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use serde::{
    Serialize,
    de::{self, DeserializeOwned, IntoDeserializer, Visitor},
};
pub use turso::Value;

use crate::{DbError, RecordId, Uuid};

// ----------------------------------------------------------------------------------------------
// Values going in
// ----------------------------------------------------------------------------------------------

/// What can be bound to a `:name` of a statement.
pub trait ToSql {
    fn to_sql(&self) -> Value;
}

macro_rules! int_to_sql {
    ($($ty:ty),*) => {$(
        impl ToSql for $ty {
            #[inline]
            fn to_sql(&self) -> Value {
                Value::Integer(*self as i64)
            }
        }
    )*};
}
int_to_sql!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

impl ToSql for f64 {
    fn to_sql(&self) -> Value {
        Value::Real(*self)
    }
}

impl ToSql for f32 {
    fn to_sql(&self) -> Value {
        Value::Real(f64::from(*self))
    }
}

impl ToSql for bool {
    fn to_sql(&self) -> Value {
        Value::Integer(i64::from(*self))
    }
}

impl ToSql for str {
    fn to_sql(&self) -> Value {
        Value::Text(self.to_owned())
    }
}

impl ToSql for String {
    fn to_sql(&self) -> Value {
        Value::Text(self.clone())
    }
}

impl ToSql for RecordId {
    fn to_sql(&self) -> Value {
        Value::Text(self.text())
    }
}

impl ToSql for Uuid {
    fn to_sql(&self) -> Value {
        Value::Text(self.to_string())
    }
}

impl ToSql for Value {
    fn to_sql(&self) -> Value {
        self.clone()
    }
}

impl<T: ToSql + ?Sized> ToSql for &T {
    fn to_sql(&self) -> Value {
        (**self).to_sql()
    }
}

impl<T: ToSql> ToSql for Option<T> {
    fn to_sql(&self) -> Value {
        self.as_ref().map_or(Value::Null, ToSql::to_sql)
    }
}

/// A list or object written as JSON text (a column of measurements, steel rows, links…).
pub struct Json<T>(pub T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self) -> Value {
        Value::Text(serde_json::to_string(&self.0).unwrap_or_else(|_| "null".to_owned()))
    }
}

/// One JSON value as a SQL value: numbers and text as they are, booleans as 0/1, lists and
/// objects as JSON text.
fn from_json(value: &serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(flag) => Value::Integer(i64::from(*flag)),
        serde_json::Value::Number(number) => number.as_i64().map(Value::Integer).unwrap_or_else(|| Value::Real(number.as_f64().unwrap_or(0.0))),
        serde_json::Value::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

// ----------------------------------------------------------------------------------------------
// The connection
// ----------------------------------------------------------------------------------------------

/// A connection to one database. Cheap to clone (the clones share the same engine connection).
#[derive(Clone)]
pub struct Conn {
    inner: turso::Connection,
    /// Open transactions on this connection: 0 starts a real one, deeper ones are savepoints.
    depth: Arc<AtomicU32>,
    /// Depth of outer `read_tx` snapshots so nested writes trigger `on_write` on outer commit.
    read_depth: Arc<AtomicU32>,
    /// Tracks whether a nested write ran inside an outer `read_tx`.
    read_wrote: Arc<AtomicBool>,
    /// Set if an async `tx`/`read_tx` future was dropped mid-flight before finishing COMMIT/ROLLBACK.
    needs_rollback: Arc<AtomicBool>,
    /// Optional hook invoked after a top-level write commits (used by remote replicas to schedule
    /// automatic background `push()` without coupling SQL callers to sync).
    on_write: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct TxGuard<'a> {
    depth: &'a AtomicU32,
    read_depth: Option<&'a AtomicU32>,
    needs_rollback: &'a AtomicBool,
    armed: bool,
    outer: bool,
}

impl Drop for TxGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.depth.fetch_sub(1, Ordering::SeqCst);
            if let Some(rd) = self.read_depth {
                rd.fetch_sub(1, Ordering::SeqCst);
            }
            if self.outer {
                self.needs_rollback.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl Conn {
    pub fn new(inner: turso::Connection) -> Self {
        Self {
            inner,
            depth: Arc::new(AtomicU32::new(0)),
            read_depth: Arc::new(AtomicU32::new(0)),
            read_wrote: Arc::new(AtomicBool::new(false)),
            needs_rollback: Arc::new(AtomicBool::new(false)),
            on_write: None,
        }
    }

    pub(crate) fn with_on_write(inner: turso::Connection, on_write: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            inner,
            depth: Arc::new(AtomicU32::new(0)),
            read_depth: Arc::new(AtomicU32::new(0)),
            read_wrote: Arc::new(AtomicBool::new(false)),
            needs_rollback: Arc::new(AtomicBool::new(false)),
            on_write: Some(on_write),
        }
    }

    #[inline]
    fn notify_write(&self) {
        if self.read_depth.load(Ordering::SeqCst) > 0 {
            self.read_wrote.store(true, Ordering::SeqCst);
            return;
        }
        if let Some(hook) = &self.on_write {
            hook();
        }
    }

    /// Ensures any transaction orphaned by a dropped async future is rolled back before reuse.
    async fn clean_abandoned_tx(&self) {
        if self.depth.load(Ordering::SeqCst) == 0 && self.needs_rollback.swap(false, Ordering::SeqCst) {
            let _ = self.inner.execute_batch("ROLLBACK").await;
        }
    }

    /// Runs each PRAGMA individually so one unsupported engine PRAGMA never aborts subsequent ones.
    async fn apply_pragmas(inner: &turso::Connection, pragmas: &[&str]) {
        for pragma in pragmas {
            if let Err(error) = inner.execute_batch(pragma).await {
                tracing::debug!("PRAGMA skipped ({pragma}): {error}");
            }
        }
    }

    /// Configures a fresh connection for desktop responsiveness and low RAM/disk footprint
    /// (WAL normal sync, 8 MiB page cache, compact 500-page WAL autocheckpoint, no mmap RSS
    /// bloat, in-memory temp sorts, 10s busy timeout).
    pub(crate) async fn tune(inner: &turso::Connection) -> Result<(), DbError> {
        inner.busy_timeout(std::time::Duration::from_secs(10))?;
        Self::apply_pragmas(
            inner,
            &[
                "PRAGMA synchronous = NORMAL;",
                "PRAGMA cache_size = -8192;",
                "PRAGMA mmap_size = 0;",
                "PRAGMA wal_autocheckpoint = 500;",
                "PRAGMA temp_store = MEMORY;",
            ],
        )
        .await;
        Ok(())
    }

    /// Switches a local read-write database file to WAL journal mode cleanly.
    pub(crate) async fn enable_wal(inner: &turso::Connection) {
        Self::apply_pragmas(inner, &["PRAGMA journal_mode = WAL;"]).await;
    }

    /// Updates query-planner statistics and releases cached page memory without closing.
    pub async fn shrink_memory(&self) {
        Self::apply_pragmas(&self.inner, &["PRAGMA optimize;", "PRAGMA shrink_memory;"]).await;
    }

    /// Opens (or creates) the database file at `path` and a connection to it.
    pub async fn open_file(path: &str) -> Result<(turso::Database, Self), DbError> {
        let database = turso::Builder::new_local(path).build().await?;
        let conn = database.connect()?;
        Self::enable_wal(&conn).await;
        Self::tune(&conn).await?;
        Ok((database, Self::new(conn)))
    }

    /// Opens an existing SQLite/Turso file at `path` strictly read-only.
    pub async fn open_file_read_only(path: &str) -> Result<(turso::Database, Self), DbError> {
        let database = turso::Builder::new_local(path).read_only(true).build().await?;
        let conn = database.connect()?;
        Self::apply_pragmas(&conn, &["PRAGMA query_only = ON;", "PRAGMA temp_store = MEMORY;", "PRAGMA cache_size = -8192;"]).await;
        Ok((database, Self::new(conn)))
    }

    /// Flushes WAL pages into the main database file and truncates the WAL file.
    pub async fn checkpoint_truncate(&self) -> Result<(), DbError> {
        self.inner.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").await?;
        Ok(())
    }

    /// A statement to run: bind its `:names`, then read it (`all`, `one`, `run`, `exists`).
    pub fn sql<'c>(&'c self, sql: impl Into<std::borrow::Cow<'c, str>>) -> Query<'c> {
        Query { conn: self, sql: sql.into(), args: Vec::new() }
    }

    /// Several statements with no parameters, in one go (the schema, a script).
    pub async fn batch(&self, sql: &str) -> Result<(), DbError> {
        self.clean_abandoned_tx().await;
        self.inner.execute_batch(sql).await?;
        let depth = self.depth.load(Ordering::SeqCst);
        if depth == 0 || depth == self.read_depth.load(Ordering::SeqCst) {
            self.notify_write();
        }
        Ok(())
    }

    /// Runs `body` in a transaction: committed when it returns `Ok`, rolled back when it fails.
    /// Inside another transaction it is a savepoint, so it nests cleanly.
    pub async fn tx<T>(&self, body: impl AsyncFnOnce(&Conn) -> Result<T, DbError>) -> Result<T, DbError> {
        self.clean_abandoned_tx().await;
        let depth = self.depth.fetch_add(1, Ordering::SeqCst);
        let mut guard = TxGuard {
            depth: &self.depth,
            read_depth: None,
            needs_rollback: &self.needs_rollback,
            armed: true,
            outer: depth == 0,
        };
        let (begin, commit, rollback) = if depth == 0 {
            ("BEGIN IMMEDIATE".to_owned(), "COMMIT".to_owned(), "ROLLBACK".to_owned())
        } else {
            (format!("SAVEPOINT sp{depth}"), format!("RELEASE sp{depth}"), format!("ROLLBACK TO sp{depth}; RELEASE sp{depth}"))
        };
        if let Err(error) = self.inner.execute_batch(&begin).await {
            guard.armed = false;
            self.depth.fetch_sub(1, Ordering::SeqCst);
            return Err(error.into());
        }
        let result = body(self).await;
        let finished = match &result {
            Ok(_) => self.inner.execute_batch(&commit).await,
            Err(_) => self.inner.execute_batch(&rollback).await,
        };
        guard.armed = false;
        self.depth.fetch_sub(1, Ordering::SeqCst);
        match (result, finished) {
            (Ok(value), Ok(())) => {
                if depth == 0 {
                    self.notify_write();
                } else if self.read_depth.load(Ordering::SeqCst) > 0 {
                    self.read_wrote.store(true, Ordering::SeqCst);
                }
                Ok(value)
            }
            (Ok(_), Err(error)) => Err(error.into()),
            (Err(error), _) => Err(error),
        }
    }

    /// Runs `body` inside a single read-only `BEGIN DEFERRED` snapshot so multi-query loads
    /// acquire the WAL read lock once instead of per statement, without triggering write sync.
    pub async fn read_tx<T>(&self, body: impl AsyncFnOnce(&Conn) -> Result<T, DbError>) -> Result<T, DbError> {
        self.clean_abandoned_tx().await;
        if self.depth.load(Ordering::SeqCst) > 0 {
            return body(self).await;
        }
        self.depth.fetch_add(1, Ordering::SeqCst);
        self.read_depth.fetch_add(1, Ordering::SeqCst);
        self.read_wrote.store(false, Ordering::SeqCst);
        let mut guard = TxGuard {
            depth: &self.depth,
            read_depth: Some(&self.read_depth),
            needs_rollback: &self.needs_rollback,
            armed: true,
            outer: true,
        };
        if let Err(error) = self.inner.execute_batch("BEGIN DEFERRED").await {
            guard.armed = false;
            self.read_depth.fetch_sub(1, Ordering::SeqCst);
            self.depth.fetch_sub(1, Ordering::SeqCst);
            return Err(error.into());
        }
        let result = body(self).await;
        let finished = self.inner.execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" }).await;
        guard.armed = false;
        self.read_depth.fetch_sub(1, Ordering::SeqCst);
        self.depth.fetch_sub(1, Ordering::SeqCst);
        let dirty = self.read_wrote.swap(false, Ordering::SeqCst);
        match (result, finished) {
            (Ok(value), Ok(())) => {
                if dirty {
                    self.notify_write();
                }
                Ok(value)
            }
            (Ok(_), Err(error)) => Err(error.into()),
            (Err(error), _) => Err(error),
        }
    }

    /// Whether a table exists in this database.
    pub async fn has_table(&self, name: &str) -> Result<bool, DbError> {
        self.sql("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = :name").bind("name", name).exists().await
    }
}

/// A statement with its parameters, not sent yet.
pub struct Query<'c> {
    conn: &'c Conn,
    sql: std::borrow::Cow<'c, str>,
    args: Vec<(String, Value)>,
}

/// Whether `sql` uses `bound_name` (already prefixed with `:`, e.g. `:project`) outside string
/// literals, quoted identifiers, and SQL comments. Zero heap allocations.
fn uses(sql: &str, bound_name: &str) -> bool {
    let bytes = sql.as_bytes();
    let needle = bound_name.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'\'' {
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'"' {
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b':' => {
                if bytes[i..].starts_with(needle) {
                    let after = &sql[i + needle.len()..];
                    if !after.chars().next().is_some_and(|next| next.is_alphanumeric() || next == '_') {
                        return true;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

impl Query<'_> {
    /// Binds `:name`.
    #[must_use]
    pub fn bind(mut self, name: &str, value: impl ToSql) -> Self {
        let mut key = String::with_capacity(name.len() + 1);
        key.push(':');
        key.push_str(name);
        self.args.push((key, value.to_sql()));
        self
    }

    /// Binds `:name` to a list or object as JSON text. Read it in SQL with `json_each(:name)`
    /// (`WHERE id IN (SELECT value FROM json_each(:ids))`) or `json_extract`.
    #[must_use]
    pub fn bind_json<T: Serialize + ?Sized>(self, name: &str, value: &T) -> Self {
        self.bind(name, Json(value))
    }

    /// Binds every top-level field of `value` by its name (`:name`, `:client`…); lists and
    /// objects go as JSON text. For writing a whole row from a struct.
    #[must_use]
    pub fn bind_struct<T: Serialize>(mut self, value: &T) -> Self {
        if let Ok(serde_json::Value::Object(fields)) = serde_json::to_value(value) {
            self.args.reserve(fields.len());
            for (name, field) in fields {
                let mut key = String::with_capacity(name.len() + 1);
                key.push(':');
                key.push_str(&name);
                self.args.push((key, from_json(&field)));
            }
        }
        self
    }

    /// Consumes `args` keeping only parameters actually referenced in `sql` — zero clones.
    fn take_params(sql: &str, args: Vec<(String, Value)>) -> Vec<(String, Value)> {
        args.into_iter().filter(|(name, _)| uses(sql, name)).collect()
    }

    /// Runs it, for the rows it changed. Uses the connection's prepared-statement cache so
    /// loops and repeated queries skip SQL parsing and planning.
    pub async fn run(self) -> Result<u64, DbError> {
        self.conn.clean_abandoned_tx().await;
        let params = Self::take_params(self.sql.as_ref(), self.args);
        let mut stmt = self.conn.inner.prepare_cached(self.sql.as_ref()).await?;
        let changed = stmt.execute(params).await?;
        let depth = self.conn.depth.load(Ordering::SeqCst);
        if depth == 0 || depth == self.conn.read_depth.load(Ordering::SeqCst) {
            self.conn.notify_write();
        }
        Ok(changed)
    }

    /// Every row, each read as `T`: a struct (columns by name), a tuple (by position) or a single
    /// value (the first column). Reuses a single `Vec<Value>` buffer across all rows (zero
    /// per-row `Vec` allocations).
    pub async fn all<T: DeserializeOwned>(self) -> Result<Vec<T>, DbError> {
        self.conn.clean_abandoned_tx().await;
        let params = Self::take_params(self.sql.as_ref(), self.args);
        let mut stmt = self.conn.inner.prepare_cached(self.sql.as_ref()).await?;
        let mut rows = stmt.query(params).await?;
        let names = rows.column_names();
        let mut values = Vec::with_capacity(names.len());
        let mut out = Vec::new();
        while let Some(row) = rows.next().await? {
            values.clear();
            for at in 0..row.column_count() {
                values.push(row.get_value(at)?);
            }
            out.push(T::deserialize(RowDe { names: &names, values: &mut values }).map_err(|error| DbError::Decode(format!("{error} (in `{}`)", self.sql.trim())))?);
        }
        Ok(out)
    }

    /// The first row, if any. Stops scanning after row 1 (zero extra rows fetched or decoded).
    pub async fn one<T: DeserializeOwned>(self) -> Result<Option<T>, DbError> {
        self.conn.clean_abandoned_tx().await;
        let params = Self::take_params(self.sql.as_ref(), self.args);
        let mut stmt = self.conn.inner.prepare_cached(self.sql.as_ref()).await?;
        let mut rows = stmt.query(params).await?;
        let Some(row) = rows.next().await? else {
            return Ok(None);
        };
        let names = rows.column_names();
        let mut values = Vec::with_capacity(row.column_count());
        for at in 0..row.column_count() {
            values.push(row.get_value(at)?);
        }
        T::deserialize(RowDe { names: &names, values: &mut values })
            .map(Some)
            .map_err(|error| DbError::Decode(format!("{error} (in `{}`)", self.sql.trim())))
    }

    /// Whether the query gives at least one row. Zero value extraction, zero serde overhead.
    pub async fn exists(self) -> Result<bool, DbError> {
        self.conn.clean_abandoned_tx().await;
        let params = Self::take_params(self.sql.as_ref(), self.args);
        let mut stmt = self.conn.inner.prepare_cached(self.sql.as_ref()).await?;
        let mut rows = stmt.query(params).await?;
        Ok(rows.next().await?.is_some())
    }
}

// ----------------------------------------------------------------------------------------------
// Rows coming out: a serde deserializer over one row (reuses caller's `Vec<Value>` buffer)
// ----------------------------------------------------------------------------------------------

struct RowDe<'a> {
    names: &'a [String],
    values: &'a mut Vec<Value>,
}

impl<'de> de::Deserializer<'de> for RowDe<'_> {
    type Error = de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        // Not a struct, a map or a tuple: the first column (a scalar query).
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_any(visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_option(visitor),
            None => visitor.visit_none(),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        let first = self.values.drain(..).next();
        match first {
            Some(value) => ValueDe(value).deserialize_seq(visitor),
            None => visitor.visit_seq(EmptySeq),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_bool(visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_i64(visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_u64(visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_f64(visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_f64(visitor)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_i64(visitor)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_u64(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, name: &'static str, variants: &'static [&'static str], visitor: V) -> Result<V::Value, Self::Error> {
        match self.values.drain(..).next() {
            Some(value) => ValueDe(value).deserialize_enum(name, variants, visitor),
            None => visitor.visit_unit(),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_map(RowMap { names: self.names.iter(), values: self.values.drain(..), pending: None })
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _: usize, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(RowSeq(self.values.drain(..)))
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, _: &'static str, len: usize, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _: &'static str, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    serde::forward_to_deserialize_any! {
        i8 i16 i128 u8 u16 u128 char str string bytes byte_buf
        unit unit_struct identifier ignored_any
    }
}

struct RowMap<'a> {
    names: std::slice::Iter<'a, String>,
    values: std::vec::Drain<'a, Value>,
    pending: Option<Value>,
}

impl<'de> de::MapAccess<'de> for RowMap<'_> {
    type Error = de::value::Error;

    fn next_key_seed<K: de::DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
        match (self.names.next(), self.values.next()) {
            (Some(name), Some(value)) => {
                self.pending = Some(value);
                seed.deserialize(name.as_str().into_deserializer()).map(Some)
            }
            _ => Ok(None),
        }
    }

    fn next_value_seed<V: de::DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
        seed.deserialize(ValueDe(self.pending.take().unwrap_or(Value::Null)))
    }
}

struct RowSeq<'a>(std::vec::Drain<'a, Value>);

impl<'de> de::SeqAccess<'de> for RowSeq<'_> {
    type Error = de::value::Error;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error> {
        self.0.next().map(|value| seed.deserialize(ValueDe(value))).transpose()
    }
}

struct EmptySeq;

impl<'de> de::SeqAccess<'de> for EmptySeq {
    type Error = de::value::Error;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(&mut self, _seed: T) -> Result<Option<T::Value>, Self::Error> {
        Ok(None)
    }
}

/// One column's value as whatever the field asks for. Text read as a list or object is JSON.
struct ValueDe(Value);

impl<'de> de::Deserializer<'de> for ValueDe {
    type Error = de::value::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Null => visitor.visit_unit(),
            Value::Integer(number) => visitor.visit_i64(number),
            Value::Real(number) => visitor.visit_f64(number),
            Value::Text(text) => visitor.visit_string(text),
            Value::Blob(bytes) => visitor.visit_byte_buf(bytes),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Null => visitor.visit_none(),
            other => visitor.visit_some(ValueDe(other)),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Integer(number) => visitor.visit_bool(number != 0),
            Value::Real(number) => visitor.visit_bool(number != 0.0),
            Value::Text(text) => visitor.visit_bool(matches!(text.as_str(), "1" | "true" | "TRUE")),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    // A whole real read as an integer (a count that came out as `3.0`), and the reverse.
    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Real(number) if number.fract() == 0.0 => visitor.visit_i64(number as i64),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Real(number) if number.fract() == 0.0 && number >= 0.0 => visitor.visit_u64(number as u64),
            Value::Integer(number) if number >= 0 => visitor.visit_u64(number as u64),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Integer(number) => visitor.visit_f64(number as f64),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_f64(visitor)
    }

    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_i64(visitor)
    }

    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_i64(visitor)
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_i64(visitor)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_u64(visitor)
    }

    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_u64(visitor)
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_u64(visitor)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Text(ref text) if text == "[]" || text.is_empty() => visitor.visit_seq(EmptySeq),
            Value::Text(text) => {
                let mut de = serde_json::Deserializer::from_reader(text.as_bytes());
                let out = de::Deserializer::deserialize_seq(&mut de, visitor).map_err(|error| de::Error::custom(format!("{error}: {text:.80}")))?;
                de.end().map_err(|error| de::Error::custom(format!("{error}: {text:.80}")))?;
                Ok(out)
            }
            Value::Null => visitor.visit_seq(EmptySeq),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Text(text) => {
                let mut de = serde_json::Deserializer::from_reader(text.as_bytes());
                let out = de::Deserializer::deserialize_map(&mut de, visitor).map_err(|error| de::Error::custom(format!("{error}: {text:.80}")))?;
                de.end().map_err(|error| de::Error::custom(format!("{error}: {text:.80}")))?;
                Ok(out)
            }
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _: usize, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(self, _: &'static str, _: usize, visitor: V) -> Result<V::Value, Self::Error> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(self, _: &'static str, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(self, _: &'static str, _: &'static [&'static str], visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Text(text) => visitor.visit_enum(text.into_deserializer()),
            other => ValueDe(other).deserialize_any(visitor),
        }
    }

    serde::forward_to_deserialize_any! {
        i128 u128 char str string bytes byte_buf unit unit_struct identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Line {
        id: RecordId,
        name: String,
        price: f64,
        count: i64,
        note: Option<String>,
        on: bool,
        tags: Vec<String>,
        parts: Vec<Part>,
    }

    #[derive(Debug, Deserialize, Serialize, PartialEq)]
    struct Part {
        what: String,
        n: f64,
    }

    async fn memory() -> Conn {
        let path = crate::test_path("db");
        let (database, conn) = Conn::open_file(path.to_str().unwrap()).await.unwrap();
        std::mem::forget(database);
        conn
    }

    #[tokio::test]
    async fn rows_read_as_structs_tuples_and_scalars() {
        let conn = memory().await;
        conn.batch("CREATE TABLE t(id TEXT PRIMARY KEY, name TEXT NOT NULL, price REAL, count INTEGER, note TEXT, \"on\" INTEGER, tags TEXT, parts TEXT, CHECK(price >= 0));").await.unwrap();
        let id = RecordId::new("t", "a");
        let parts = vec![Part { what: "x".into(), n: 1.5 }];
        let inserted = conn
            .sql("INSERT INTO t VALUES (:id, :name, :price, :count, :note, :on, :tags, :parts)")
            .bind("id", &id)
            .bind("name", "Casa")
            .bind("price", 2.0)
            .bind("count", 3)
            .bind("note", None::<String>)
            .bind("on", true)
            .bind_json("tags", &["a", "b"])
            .bind_json("parts", &parts)
            .bind("unused", 1)
            .run()
            .await
            .unwrap();
        assert_eq!(inserted, 1);
        let rows: Vec<Line> = conn.sql("SELECT id, name, price, count, note, \"on\" AS \"on\", tags, parts FROM t").all().await.unwrap();
        assert_eq!(rows, vec![Line { id: id.clone(), name: "Casa".into(), price: 2.0, count: 3, note: None, on: true, tags: vec!["a".into(), "b".into()], parts }]);
        let name: Option<String> = conn.sql("SELECT name FROM t WHERE id = :id").bind("id", &id).one().await.unwrap();
        assert_eq!(name.as_deref(), Some("Casa"));
        let (count, total): (i64, f64) = conn.sql("SELECT count(*), sum(price) FROM t").one().await.unwrap().unwrap();
        assert_eq!((count, total), (1, 2.0));
        let ids: Vec<RecordId> = conn.sql("SELECT id FROM t WHERE id IN (SELECT value FROM json_each(:ids))").bind_json("ids", &[&id]).all().await.unwrap();
        assert_eq!(ids, vec![id]);
        assert!(conn.sql("SELECT 1 FROM t WHERE name = :n").bind("n", "Nada").one::<i64>().await.unwrap().is_none());
        assert!(conn.has_table("t").await.unwrap());
        assert!(!conn.has_table("nope").await.unwrap());
    }

    #[tokio::test]
    async fn transactions_nest_and_roll_back_and_constraints_are_classified() {
        use crate::error::Said;
        let conn = memory().await;
        conn.batch("CREATE TABLE t(id TEXT PRIMARY KEY, name TEXT NOT NULL, price REAL CHECK(price >= 0)); CREATE UNIQUE INDEX idx_t_name ON t(name);\
                    CREATE TRIGGER bad BEFORE INSERT ON t WHEN NEW.name = 'bad' BEGIN SELECT RAISE(ABORT, 'rule:acu_ownership'); END;")
            .await
            .unwrap();
        let add = async |conn: &Conn, id: &str, name: &str, price: f64| conn.sql("INSERT INTO t VALUES (:id, :name, :price)").bind("id", id).bind("name", name).bind("price", price).run().await;
        conn.tx(async |conn| {
            add(conn, "a", "A", 1.0).await?;
            let nested: Result<(), DbError> = conn
                .tx(async |conn| {
                    add(conn, "b", "B", 1.0).await?;
                    Err(DbError::NoConfig)
                })
                .await;
            assert!(nested.is_err());
            Ok(())
        })
        .await
        .unwrap();
        let names: Vec<String> = conn.sql("SELECT name FROM t ORDER BY name").all().await.unwrap();
        assert_eq!(names, ["A"], "the nested one rolled back, the outer one committed");
        let failed: Result<(), DbError> = conn.tx(async |conn| add(conn, "c", "C", 1.0).await.map(|_| ()).and(Err(DbError::NoConfig))).await;
        assert!(failed.is_err());
        assert_eq!(conn.sql("SELECT count(*) FROM t").one::<i64>().await.unwrap(), Some(1));
        assert_eq!(add(&conn, "d", "A", 1.0).await.unwrap_err().said(), Some(Said::Repeated("t.name".into())));
        assert!(matches!(add(&conn, "e", "E", -1.0).await.unwrap_err().said(), Some(Said::OutOfRange(_))));
        assert!(matches!(add(&conn, "f", "bad", 1.0).await.unwrap_err(), DbError::Rule(crate::Rule::AcuOwnership)));
    }
}
