//! What every crate of the core shares: errors and rules, row ids, the schema, the words the
//! app gives (`Words`), plain text helpers (`texto`) and the verification fingerprint.

pub mod db;
mod domain_error;
pub mod error;
mod id;
pub mod rule;
pub mod schema;
pub mod scoped_db;
pub mod texto;
pub mod verificado;

pub use domain_error::DomainError;
pub use error::DbError;
/// The database's own types the other crates name (row ids), so only the core depends on the engine.
pub use id::{RecordId, intern_str};
pub use rule::Rule;
pub use id::{Raw, RecordIdKey, Table};
pub use uuid::Uuid;

/// What the core writes for people (report titles, column names) in the user's language: the
/// app gives the words for each key (`report.budget`). The core never holds a language of its own.
pub type Words = fn(&'static str) -> std::borrow::Cow<'static, str>;

/// The keys themselves as words: tests check what the core asks for, in no language.
#[cfg(any(test, feature = "test-support"))]
pub fn keys(key: &'static str) -> std::borrow::Cow<'static, str> {
    std::borrow::Cow::Borrowed(key)
}

/// A fresh path for a test's files, under `temp/metra_tests/<process>`. The first call of a run
/// removes what earlier runs left there (their databases are closed by now), so test files never
/// pile up. Desktop's tests use it too (feature `test-support`).
#[cfg(any(test, feature = "test-support"))]
pub fn test_path(name: &str) -> std::path::PathBuf {
    use std::sync::{
        Once,
        atomic::{AtomicU64, Ordering},
    };
    static SWEEP: Once = Once::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join("metra_tests");
    let own = root.join(std::process::id().to_string());
    SWEEP.call_once(|| {
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            if entry.path() != own {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let _ = std::fs::create_dir_all(&own);
    });
    own.join(format!("{}_{name}", NEXT.fetch_add(1, Ordering::Relaxed)))
}

