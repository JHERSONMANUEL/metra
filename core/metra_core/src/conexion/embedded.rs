use surrealdb::engine::any;
use surrealdb::opt::Config;

use super::Connection;
use crate::comun::DbError;

const MIB: usize = 1024 * 1024;
/// Blocks of the database kept in memory. SurrealKV's own default is a server's (half of the
/// computer's memory less 1 GiB), which a desktop app fills little by little while it is used.
const BLOCK_CACHE: usize = 32 * MIB;
/// Recent writes kept in memory before they go to disk (the default is 256 MiB to 1 GiB). A
/// commit larger than this is written straight to disk, so an import is not held back.
const MEMTABLE: usize = 16 * MIB;

/// Opens (or creates) a database stored in a folder on this computer, sized for one user.
pub async fn connect_to_path(path: &str) -> Result<Connection, DbError> {
    let url = format!("surrealkv://{}", path.replace('\\', "/"));
    let sized = Config::new().datastore_option("surrealkv_block_cache_capacity", BLOCK_CACHE).datastore_option("surrealkv_max_memtable_size", MEMTABLE);
    Ok(any::connect((url, sized)).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn schema_initializes_twice() {
        let dir = crate::comun::test_path("schema");
        std::fs::create_dir(&dir).unwrap();
        let conn = connect_to_path(dir.to_str().unwrap()).await.unwrap();
        conn.use_ns("test").use_db("test").await.unwrap();
        crate::comun::schema::initialize(&conn).await.unwrap();
        crate::comun::schema::initialize(&conn).await.unwrap();
    }

    /// What SurrealDB really answers is classified as Metra expects: a version that changes its
    /// kinds or messages fails here, not in front of the user.
    #[tokio::test]
    async fn kinds_of_real_answers() {
        use crate::comun::{error::Said, rule::Rule};

        let dir = crate::comun::test_path("kinds");
        std::fs::create_dir(&dir).unwrap();
        let conn = connect_to_path(dir.to_str().unwrap()).await.unwrap();
        conn.use_ns("test").use_db("test").await.unwrap();
        let setup = "DEFINE TABLE t SCHEMAFULL; DEFINE FIELD n ON t TYPE string; \
                     DEFINE FIELD q ON t TYPE number ASSERT $value >= 0; DEFINE INDEX u ON t FIELDS n UNIQUE; \
                     CREATE t SET n = 'a', q = 1;";
        conn.query(setup).await.unwrap().check().unwrap();
        let cases = [
            ("THROW 'rule:acu_ownership';", Said::Rule(Rule::AcuOwnership)),
            ("THROW 'otra cosa';", Said::Other("otra cosa".into())),
            ("CREATE t SET n = 'a', q = 1;", Said::Repeated("u".into())),
            ("CREATE t SET n = 1, q = 1;", Said::BadFormat(Some("n".into()))),
            ("CREATE t SET n = 'b', q = -1;", Said::OutOfRange(Some("q".into()))),
        ];
        for (sql, said) in cases {
            let error = conn.query(sql).await.unwrap().take_errors().into_values().next().expect(sql);
            assert_eq!(Said::of(&error), said, "{sql}: {:?} {error}", error.details());
        }
        let parse = conn.query("SELEC * FROM t;").await.expect_err("a parse error");
        assert!(matches!(Said::of(&parse), Said::Internal(_)), "{parse}");
        // A failed transaction: the statements that did not run read as such, and `checked` keeps the THROW.
        let failed = conn.query("BEGIN; CREATE t SET n = 'c', q = 1; THROW 'rule:temp_code'; COMMIT;").await.unwrap();
        let error = crate::comun::error::checked(failed).expect_err("refused");
        assert!(matches!(error, DbError::Rule(Rule::TempCode)), "{error:?}");
    }
}
