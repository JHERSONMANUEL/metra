//! Schema versions. No migrations yet: the first Turso schema is version 1. When the schema
//! changes, bump `SCHEMA_VERSION`, add a `Migration` (SQL run in one transaction) and keep the
//! chain contiguous from `MIN_SUPPORTED_VERSION`.

use crate::db::Conn;

/// Current integer schema version of this Metra build (clean v1 baseline during initial creation).
pub const SCHEMA_VERSION: u32 = 1;

/// Lowest schema version this build can auto-migrate in place.
pub const MIN_SUPPORTED_VERSION: u32 = 1;

/// One atomic, forward-only schema migration step.
pub struct Migration {
    /// Expected database schema version before applying this step.
    pub from: u32,
    /// Target database schema version after this step commits.
    pub to: u32,
    /// Short identifier for logs and diagnostics.
    pub name: &'static str,
    /// SQL statements (executed inside a transaction managed by the runner).
    pub sql: &'static str,
}

/// All supported forward migrations, strictly ordered (`from` -> `to = from + 1`).
/// Empty during initial creation stage; add steps here when bumping `SCHEMA_VERSION` beyond 1.
pub const MIGRATIONS: &[Migration] = &[];

/// Parsed representation of the stored signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StampKind {
    /// Matches this build's exact `SCHEMA_VERSION` and fingerprint.
    Current { app_version: String },
    /// Older supported schema version that can be upgraded via `MIGRATIONS`.
    Older { app_version: String, schema_version: u32 },
    /// Incompatible schema (newer than this build, below `MIN_SUPPORTED_VERSION`, or unknown).
    Incompatible(Option<String>),
}

/// Formats the canonical stamp: `<app_version>+v<schema_version>+<fingerprint_16hex>`.
pub fn format_stamp(app_version: &str, schema_version: u32, fingerprint: u64) -> String {
    format!("{app_version}+v{schema_version}+{fingerprint:016x}")
}

/// Classifies the stored signature. Pure function, zero database calls.
pub fn classify_stamp(found: Option<&str>, current_fingerprint: u64) -> StampKind {
    let Some(found) = found else {
        return StampKind::Incompatible(None);
    };
    let mut parts = found.split('+');
    let Some(app_version) = parts.next() else {
        return StampKind::Incompatible(None);
    };
    match (parts.next(), parts.next(), parts.next()) {
        (Some(ver_tag), Some(hash_hex), None) => {
            let parsed_ver = ver_tag.strip_prefix('v').and_then(|s| s.parse::<u32>().ok());
            let parsed_hash = u64::from_str_radix(hash_hex, 16).ok();
            match (parsed_ver, parsed_hash) {
                (Some(v), Some(h)) if v == SCHEMA_VERSION && h == current_fingerprint => StampKind::Current { app_version: app_version.to_owned() },
                (Some(v), Some(_)) if (MIN_SUPPORTED_VERSION..SCHEMA_VERSION).contains(&v) => StampKind::Older { app_version: app_version.to_owned(), schema_version: v },
                _ => StampKind::Incompatible(Some(app_version.to_owned())),
            }
        }
        _ => StampKind::Incompatible(found.contains('.').then(|| app_version.to_owned())),
    }
}

/// Runs all pending migrations from `from_version` up to `SCHEMA_VERSION`, each in its own
/// transaction, stamping the database after the last one. `true` when all succeeded.
pub async fn upgrade(conn: &Conn, from_version: u32, app_version: &str, current_fingerprint: u64) -> bool {
    let mut current = from_version;
    while current < SCHEMA_VERSION {
        let Some(step) = MIGRATIONS.iter().find(|m| m.from == current) else {
            return false;
        };
        let stamp = format_stamp(app_version, step.to, if step.to == SCHEMA_VERSION { current_fingerprint } else { 0 });
        let done = conn
            .tx(async |conn| {
                conn.batch(step.sql).await?;
                conn.sql("INSERT INTO bix_meta(key, value) VALUES ('schema', :stamp) ON CONFLICT(key) DO UPDATE SET value = excluded.value").bind("stamp", stamp).run().await?;
                Ok(())
            })
            .await;
        if done.is_err() {
            return false;
        }
        current = step.to;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_chain_is_contiguous_and_valid() {
        let mut expected = MIN_SUPPORTED_VERSION;
        for step in MIGRATIONS {
            assert_eq!(step.from, expected, "gap or out-of-order migration at {}", step.name);
            assert_eq!(step.to, expected + 1);
            assert!(!step.sql.trim().is_empty());
            expected = step.to;
        }
        assert_eq!(expected, SCHEMA_VERSION, "MIGRATIONS must reach SCHEMA_VERSION");
    }

    #[test]
    fn classify_stamp_handles_current_newer_and_unknown() {
        let fp = 0xdead_beef_cafe_babe_u64;
        let current = format_stamp("2026.9.0", SCHEMA_VERSION, fp);
        assert_eq!(classify_stamp(Some(&current), fp), StampKind::Current { app_version: "2026.9.0".into() });
        let future = format_stamp("2027.1.0", SCHEMA_VERSION + 1, 0x1234);
        assert_eq!(classify_stamp(Some(&future), fp), StampKind::Incompatible(Some("2027.1.0".into())));
        assert_eq!(classify_stamp(None, fp), StampKind::Incompatible(None));
    }
}
