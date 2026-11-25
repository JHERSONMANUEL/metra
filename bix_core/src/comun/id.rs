//! Row ids, interned: each distinct id lives once for the whole run and a `RecordId` points at
//! it. Copying one copies 8 bytes (SurrealDB's own id is two heap strings, copied on every
//! clone), comparing two compares addresses, hashing hashes an address, and the table and key
//! are read through it with no lock (`Deref`). Only making one, when a row is read or a new key
//! drawn, takes the lock.
//!
//! The ids are never freed: one copy of each id the run has seen (about 100 bytes), whatever
//! number of rows, snapshots and lists refer to it.

use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    ops::Deref,
    sync::{LazyLock, Mutex, PoisonError},
};

use surrealdb::types::{Kind, RecordIdKey, SurrealValue, Table, Value};

/// SurrealDB's id, as the database reads and writes it.
type Raw = surrealdb::types::RecordId;

/// Every id made so far, once each.
static INTERNED: LazyLock<Mutex<hashbrown::HashSet<&'static Raw, rustc_hash::FxBuildHasher>>> = LazyLock::new(Default::default);

/// A row's id: `table:key`, shared by every copy. `Clone` copies the pointer (not `Copy` only so
/// the code's many `.clone()` stay as they were).
#[derive(Clone)]
pub struct RecordId(&'static Raw);

impl RecordId {
    /// The id `table:key`.
    pub fn new(table: impl Into<Table>, key: impl Into<RecordIdKey>) -> Self {
        Self::intern(Raw::new(table, key))
    }

    /// The one copy of `raw`, made the first time it is seen.
    pub fn intern(raw: Raw) -> Self {
        let mut interned = INTERNED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&found) = interned.get(&raw) {
            return Self(found);
        }
        let leaked: &'static Raw = Box::leak(Box::new(raw));
        interned.insert(leaked);
        Self(leaked)
    }

    /// SurrealDB's id, to hand to the database.
    pub fn raw(&self) -> &'static Raw {
        self.0
    }

    /// The key when it is text (`input_type:labor` → `labor`), else `""`: how the fixed rows
    /// (input types, catalogs) are told apart.
    pub fn key_str(&self) -> &'static str {
        match &self.0.key {
            RecordIdKey::String(key) => key.as_str(),
            _ => "",
        }
    }

    /// Whether this is `table:key` with a text key.
    pub fn is(&self, table: &str, key: &str) -> bool {
        self.0.table.as_str() == table && self.key_str() == key
    }
}

impl Deref for RecordId {
    type Target = Raw;

    fn deref(&self) -> &Raw {
        self.0
    }
}

impl From<Raw> for RecordId {
    fn from(raw: Raw) -> Self {
        Self::intern(raw)
    }
}

impl PartialEq for RecordId {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for RecordId {}

impl Hash for RecordId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::ptr::hash(self.0, state);
    }
}

/// In SurrealDB's order (table, then key), not by address: sorting by id stays the same.
impl Ord for RecordId {
    fn cmp(&self, other: &Self) -> Ordering {
        if self == other { Ordering::Equal } else { self.0.cmp(other.0) }
    }
}

impl PartialOrd for RecordId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl SurrealValue for RecordId {
    fn kind_of() -> Kind {
        Raw::kind_of()
    }

    fn is_value(value: &Value) -> bool {
        Raw::is_value(value)
    }

    fn into_value(self) -> Value {
        self.0.clone().into_value()
    }

    fn from_value(value: Value) -> Result<Self, surrealdb::types::Error> {
        Raw::from_value(value).map(Self::intern)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_copy_per_id_and_the_database_order() {
        let (a, b) = (RecordId::new("project_item", "a1"), RecordId::new("project_item", "a1"));
        assert_eq!(a, b);
        assert!(std::ptr::eq(a.raw(), b.raw()), "the same id is made once");
        assert_ne!(a, RecordId::new("project_acu", "a1"));
        assert_eq!(a.table.as_str(), "project_item");
        assert!(matches!(&a.key, RecordIdKey::String(key) if key == "a1"));
        let mut ids = [RecordId::new("t", "c"), RecordId::new("t", "a"), RecordId::new("s", "z")];
        ids.sort();
        assert_eq!(ids.map(|id| format!("{:?}", id.key)), [r#"String("z")"#, r#"String("a")"#, r#"String("c")"#]);
        assert_eq!(std::mem::size_of::<RecordId>(), 8);
    }

    #[test]
    fn it_goes_to_the_database_and_back_as_the_same_id() {
        let id = RecordId::new("input", "cemento");
        assert_eq!(RecordId::from_value(id.clone().into_value()).unwrap(), id);
    }
}
