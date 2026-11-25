//! The Metra schema in SurrealDB 4: tables and indexes (`tables.surql`), the hierarchy checks
//! (`hierarchy.surql`), the fixed input types and catalog functions (`catalog.surql`) and the
//! unique indexes of the shared catalogs (`unique.surql`). There are no migrations: a database
//! is signed (`fn::bix_schema`) with the Metra version that prepared it and the fingerprint of
//! these definitions. It opens while the fingerprint is this build's, whatever the version (a
//! new Metra that did not touch the schema opens it); one with another is refused, naming the
//! version that made it. Costs are not part of it: they are computed when a budget is read.

use surrealdb::{Surreal, engine::any::Any};

use super::{DbError, error::checked};

const TABLES: &str = include_str!("schema/tables.surql");
const HIERARCHY: &str = include_str!("schema/hierarchy.surql");
const CATALOG: &str = include_str!("schema/catalog.surql");
const UNIQUE: &str = include_str!("schema/unique.surql");

/// Applies the whole schema in one transaction, then the unique catalog indexes in a second
/// (an index built in the transaction that seeds its table would still see what it replaced).
pub async fn initialize(connection: &Surreal<Any>) -> Result<(), DbError> {
    let schema = connection.query("BEGIN TRANSACTION;").query(TABLES).query(HIERARCHY).query(CATALOG).query("COMMIT TRANSACTION;").await?;
    checked(schema)?;
    let unique = connection.query("BEGIN TRANSACTION;").query(UNIQUE).query(format!("DEFINE FUNCTION OVERWRITE fn::bix_schema() {{ RETURN '{}'; }};", stamp())).query("COMMIT TRANSACTION;").await?;
    checked(unique)?;
    Ok(())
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

/// The signature: `2026.0.2+1f3a…`, the version that prepared it and the schema's fingerprint.
fn stamp() -> String {
    format!("{VERSION}+{SCHEMA:016x}")
}

/// Whether this build opens the database: `Ok` with the version that prepared it when its
/// schema is this build's; `Err` with that version when not (`None`: signed before versions
/// were, or not signed). One small query when a database is chosen.
pub async fn signature(connection: &Surreal<Any>) -> Result<String, Option<String>> {
    let found = match connection.query("RETURN fn::bix_schema();").await {
        Ok(mut response) => response.take::<Option<String>>(0).ok().flatten(),
        Err(_) => None,
    };
    read_signature(found.as_deref())
}

fn read_signature(found: Option<&str>) -> Result<String, Option<String>> {
    let found = found.ok_or(None)?;
    match found.split_once('+') {
        Some((version, schema)) if u64::from_str_radix(schema, 16) == Ok(SCHEMA) => Ok(version.to_owned()),
        Some((version, _)) => Err(Some(version.to_owned())),
        None => Err(found.contains('.').then(|| found.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_opens_by_its_schema_not_its_version() {
        assert_eq!(read_signature(Some(&stamp())), Ok(VERSION.to_owned()));
        assert_eq!(read_signature(Some(&format!("1999.0.1+{SCHEMA:016x}"))), Ok("1999.0.1".to_owned()), "an older Metra with the same schema opens");
        assert_eq!(read_signature(Some("1999.0.1+0123456789abcdef")), Err(Some("1999.0.1".to_owned())));
        assert_eq!(read_signature(Some("2026.0.1")), Err(Some("2026.0.1".to_owned())));
        assert_eq!(read_signature(Some("0123456789abcdef")), Err(None), "signed before versions were");
        assert_eq!(read_signature(None), Err(None));
        assert_eq!(fingerprint(&["a\r\nb"]), fingerprint(&["a\nb"]), "line ends do not count");
    }
}
