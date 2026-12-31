//! Row ids and shared short strings, interned: each distinct id or unit lives once for the whole
//! run in contiguous static slabs, and a `RecordId` (or `&'static str`) points straight at it.
//! Copying a `RecordId` copies 8 bytes, comparing two compares addresses, hashing hashes an
//! address, and the table and key are read through it with no lock (`Deref`).
//!
//! In the database an id is the text `table:key` (the `id` column and every link column), so a
//! link is compared, indexed and joined as plain text. Keys never contain `:` problems: the id is
//! split at the first `:`.

use std::{
    cmp::Ordering,
    fmt,
    hash::{BuildHasher, Hash, Hasher},
    ops::Deref,
    sync::{Arc, LazyLock, PoisonError, RwLock, Weak},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const SHARDS: usize = 16;
const STR_SLAB: usize = 4096;

/// The table of a row id, stored interned (only a dozen distinct table names exist).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Table(&'static str);

impl Table {
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0
    }
}

impl From<&str> for Table {
    fn from(table: &str) -> Self {
        Self(intern_str(table))
    }
}

impl From<String> for Table {
    fn from(table: String) -> Self {
        Self(intern_str(&table))
    }
}

/// The key of a row id. Numbers are kept as text on the way to the database (ids are `table:key`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RecordIdKey {
    String(String),
    Number(i64),
}

impl From<&str> for RecordIdKey {
    fn from(key: &str) -> Self {
        Self::String(key.to_owned())
    }
}

impl From<String> for RecordIdKey {
    fn from(key: String) -> Self {
        Self::String(key)
    }
}

impl From<&String> for RecordIdKey {
    fn from(key: &String) -> Self {
        Self::String(key.clone())
    }
}

impl From<i64> for RecordIdKey {
    fn from(key: i64) -> Self {
        Self::Number(key)
    }
}

impl From<crate::Uuid> for RecordIdKey {
    fn from(key: crate::Uuid) -> Self {
        Self::String(key.to_string())
    }
}

impl fmt::Display for RecordIdKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(key) => f.write_str(key),
            Self::Number(key) => write!(f, "{key}"),
        }
    }
}

/// An id as the program holds it: table and key. The interned [`RecordId`] points at one of these.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Raw {
    pub table: Table,
    pub key: RecordIdKey,
}

impl Raw {
    pub fn new(table: impl Into<Table>, key: impl Into<RecordIdKey>) -> Self {
        let key = match key.into() {
            // One canonical form: what is read back from the database is always text.
            RecordIdKey::Number(number) => RecordIdKey::String(number.to_string()),
            key => key,
        };
        Self { table: table.into(), key }
    }

    /// `table:key`, the text stored in the database.
    pub fn text(&self) -> String {
        format!("{}:{}", self.table.as_str(), self.key)
    }
}

#[repr(align(64))]
struct AlignedLock<T>(RwLock<T>);

#[derive(Default)]
struct RawShard {
    table: hashbrown::HashTable<(u64, Weak<Raw>)>,
    inserts: usize,
}

struct StrShard {
    table: hashbrown::HashTable<&'static str>,
    free: &'static mut [u8],
}

impl Default for StrShard {
    fn default() -> Self {
        Self { table: hashbrown::HashTable::new(), free: &mut [] }
    }
}

static INTERNED: LazyLock<[AlignedLock<RawShard>; SHARDS]> = LazyLock::new(|| std::array::from_fn(|_| AlignedLock(RwLock::new(RawShard::default()))));
static INTERNED_STRS: LazyLock<[AlignedLock<StrShard>; SHARDS]> = LazyLock::new(|| std::array::from_fn(|_| AlignedLock(RwLock::new(StrShard::default()))));

#[inline]
fn parts_hash(table: &str, key: &str) -> u64 {
    rustc_hash::FxBuildHasher.hash_one((table, key))
}

#[inline]
fn raw_hash(raw: &Raw) -> u64 {
    match &raw.key {
        RecordIdKey::String(s) => parts_hash(raw.table.as_str(), s.as_str()),
        RecordIdKey::Number(n) => parts_hash(raw.table.as_str(), &n.to_string()),
    }
}

#[inline]
fn raw_matches_parts(raw: &Raw, table: &str, key: &str) -> bool {
    raw.table.as_str() == table && matches!(&raw.key, RecordIdKey::String(s) if s == key)
}

#[inline]
fn str_hash(text: &str) -> u64 {
    rustc_hash::FxBuildHasher.hash_one(text)
}

/// Interns a short repeated domain string (such as a measurement unit `"m2"`, `"kg"`, `"%mo"` or
/// fixed catalog label) into a contiguous static byte slab. Empty string returns `""` without
/// touching any lock.
#[inline]
pub fn intern_str(text: &str) -> &'static str {
    if text.is_empty() {
        return "";
    }
    let hash = str_hash(text);
    let bucket = &INTERNED_STRS[(hash as usize) & (SHARDS - 1)].0;
    if let Some(&found) = bucket.read().unwrap_or_else(PoisonError::into_inner).table.find(hash, |&kept| kept == text) {
        return found;
    }
    let mut shard = bucket.write().unwrap_or_else(PoisonError::into_inner);
    if let Some(&found) = shard.table.find(hash, |&kept| kept == text) {
        return found;
    }
    let bytes = text.as_bytes();
    let leaked: &'static str = if bytes.len() > STR_SLAB / 2 {
        Box::leak(text.to_owned().into_boxed_str())
    } else {
        if shard.free.len() < bytes.len() {
            shard.free = Box::leak(Box::new([0u8; STR_SLAB]));
        }
        let free = std::mem::take(&mut shard.free);
        let (slot, rest) = free.split_at_mut(bytes.len());
        shard.free = rest;
        slot.copy_from_slice(bytes);
        std::str::from_utf8(slot).expect("copied from valid UTF-8 &str")
    };
    shard.table.insert_unique(hash, leaked, |&kept| str_hash(kept));
    leaked
}

/// A row's id: `table:key`, reference-counted and weakly interned so unused project/database ids
/// are freed as soon as their snapshots drop. `Clone` bumps a refcount (8 bytes inline).
#[derive(Clone)]
pub struct RecordId(Arc<Raw>);

impl RecordId {
    /// The id `table:key`.
    #[inline]
    pub fn new(table: impl Into<Table>, key: impl Into<RecordIdKey>) -> Self {
        Self::intern(Raw::new(table, key))
    }

    /// The live copy of `raw`, allocated on first sight and reclaimed once all owners drop.
    pub fn intern(raw: Raw) -> Self {
        let hash = raw_hash(&raw);
        let bucket = &INTERNED[(hash as usize) & (SHARDS - 1)].0;
        {
            let guard = bucket.read().unwrap_or_else(PoisonError::into_inner);
            let mut hit = None;
            let _ = guard.table.find(hash, |(_, kept)| {
                if let Some(arc) = kept.upgrade()
                    && *arc == raw
                {
                    hit = Some(arc);
                    return true;
                }
                false
            });
            if let Some(found) = hit {
                return Self(found);
            }
        }
        let mut shard = bucket.write().unwrap_or_else(PoisonError::into_inner);
        let mut hit = None;
        let _ = shard.table.find(hash, |(_, kept)| {
            if let Some(arc) = kept.upgrade()
                && *arc == raw
            {
                hit = Some(arc);
                return true;
            }
            false
        });
        if let Some(found) = hit {
            return Self(found);
        }
        shard.inserts += 1;
        if shard.inserts >= 128 {
            shard.table.retain(|(_, w)| w.strong_count() > 0);
            shard.inserts = 0;
        }
        let arc = Arc::new(raw);
        shard.table.insert_unique(hash, (hash, Arc::downgrade(&arc)), |&(h, _)| h);
        Self(arc)
    }

    /// Zero-allocation interning fast-path for `&str` pairs (the 99% case when reading DB rows).
    pub fn intern_parts(table: &str, key: &str) -> Self {
        let hash = parts_hash(table, key);
        let bucket = &INTERNED[(hash as usize) & (SHARDS - 1)].0;
        {
            let guard = bucket.read().unwrap_or_else(PoisonError::into_inner);
            let mut hit = None;
            let _ = guard.table.find(hash, |(_, kept)| {
                if let Some(arc) = kept.upgrade()
                    && raw_matches_parts(&arc, table, key)
                {
                    hit = Some(arc);
                    return true;
                }
                false
            });
            if let Some(found) = hit {
                return Self(found);
            }
        }
        let mut shard = bucket.write().unwrap_or_else(PoisonError::into_inner);
        let mut hit = None;
        let _ = shard.table.find(hash, |(_, kept)| {
            if let Some(arc) = kept.upgrade()
                && raw_matches_parts(&arc, table, key)
            {
                hit = Some(arc);
                return true;
            }
            false
        });
        if let Some(found) = hit {
            return Self(found);
        }
        shard.inserts += 1;
        if shard.inserts >= 128 {
            shard.table.retain(|(_, w)| w.strong_count() > 0);
            shard.inserts = 0;
        }
        let arc = Arc::new(Raw::new(table, key));
        shard.table.insert_unique(hash, (hash, Arc::downgrade(&arc)), |&(h, _)| h);
        Self(arc)
    }

    /// Sweeps dropped `RecordId` weak entries across all shards and shrinks hash-table capacity.
    pub fn shrink_cache() {
        for shard in INTERNED.iter() {
            let mut guard = shard.0.write().unwrap_or_else(PoisonError::into_inner);
            guard.table.retain(|(_, w)| w.strong_count() > 0);
            guard.table.shrink_to_fit(|&(h, _)| h);
            guard.inserts = 0;
        }
    }

    /// Reads `table:key` (split at the first `:`); `None` when there is no table or no key.
    pub fn parse(text: &str) -> Option<Self> {
        let (table, key) = text.split_once(':')?;
        (!table.is_empty() && !key.is_empty()).then(|| Self::intern_parts(table, key))
    }

    /// The id as the program holds it.
    #[inline]
    pub fn raw(&self) -> &Raw {
        &self.0
    }

    /// `table:key`: the text stored in the database.
    pub fn text(&self) -> String {
        self.0.text()
    }

    /// The key when it is text (`input_type:labor` → `labor`), else `""`: how the fixed rows
    /// (input types, catalogs) are told apart.
    #[inline]
    pub fn key_str(&self) -> &str {
        match &self.0.key {
            RecordIdKey::String(key) => key.as_str(),
            RecordIdKey::Number(_) => "",
        }
    }

    /// Whether this is `table:key` with a text key.
    #[inline]
    pub fn is(&self, table: &str, key: &str) -> bool {
        self.0.table.as_str() == table && self.key_str() == key
    }
}

impl Deref for RecordId {
    type Target = Raw;

    #[inline]
    fn deref(&self) -> &Raw {
        &self.0
    }
}

impl From<Raw> for RecordId {
    #[inline]
    fn from(raw: Raw) -> Self {
        Self::intern(raw)
    }
}

impl PartialEq for RecordId {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for RecordId {}

impl Hash for RecordId {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::ptr::hash(Arc::as_ptr(&self.0), state);
    }
}

/// By table, then key, not by address: sorting by id stays the same.
impl Ord for RecordId {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        if self == other { Ordering::Equal } else { self.0.cmp(&other.0) }
    }
}

impl PartialOrd for RecordId {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.0.table.as_str(), self.0.key)
    }
}

impl fmt::Display for RecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.0.table.as_str(), self.0.key)
    }
}

/// An id is its text `table:key`, in the database and in JSON.
impl Serialize for RecordId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RecordId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl serde::de::Visitor<'_> for Visit {
            type Value = RecordId;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a row id `table:key`")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<RecordId, E> {
                RecordId::parse(text).ok_or_else(|| E::custom(format!("not a row id: {text:?}")))
            }
        }
        deserializer.deserialize_str(Visit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_copy_per_id_and_the_table_then_key_order() {
        let (a, b) = (RecordId::new("project_item", "a1"), RecordId::new("project_item", "a1"));
        assert_eq!(a, b);
        assert!(std::ptr::eq(a.raw(), b.raw()), "the same id is made once");
        assert_ne!(a, RecordId::new("project_acu", "a1"));
        assert_eq!(a.table.as_str(), "project_item");
        assert!(matches!(&a.key, RecordIdKey::String(key) if key == "a1"));
        let mut ids = [RecordId::new("t", "c"), RecordId::new("t", "a"), RecordId::new("s", "z")];
        ids.sort();
        assert_eq!(ids.map(|id| id.text()), ["s:z", "t:a", "t:c"]);
        assert_eq!(std::mem::size_of::<RecordId>(), 8);
        assert!(std::ptr::eq(intern_str("m2"), intern_str("m2")));
        assert_eq!(intern_str(""), "");
    }

    #[test]
    fn it_goes_to_the_database_and_back_as_the_same_id() {
        let id = RecordId::new("input", "cemento");
        assert_eq!(id.text(), "input:cemento");
        assert_eq!(RecordId::parse(&id.text()).unwrap(), id);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(serde_json::from_str::<RecordId>(&json).unwrap(), id);
        assert_eq!(RecordId::new("n", 7_i64), RecordId::new("n", "7"));
        assert!(RecordId::parse("nokey").is_none());
        assert_eq!(RecordId::parse("a:b:c").unwrap().key_str(), "b:c");
    }
}
