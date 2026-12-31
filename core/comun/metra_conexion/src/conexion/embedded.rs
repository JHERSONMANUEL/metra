//! A space stored in a folder on this computer: each database is a Turso file, opened on demand
//! by the [`SharedScope`].

use metra_comun::scoped_db::SharedScope;

/// Opens (or creates) the space whose files live in `path`.
pub fn scope_at(path: &str) -> SharedScope {
    SharedScope::new(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use metra_comun::scoped_db::DbScope;

    #[tokio::test]
    async fn schema_initializes_twice() {
        let dir = metra_comun::test_path("schema");
        std::fs::create_dir(&dir).unwrap();
        let space = scope_at(dir.to_str().unwrap());
        let scope = DbScope::new("test", "test");
        let conn = space.acquire(&scope).await.unwrap();
        metra_comun::schema::initialize(&conn).await.unwrap();
        metra_comun::schema::initialize(&conn).await.unwrap();
    }

    #[tokio::test]
    async fn schema_initialize_fresh_single_tx_works_and_enforces_unique() {
        let dir = metra_comun::test_path("schema_fresh");
        std::fs::create_dir(&dir).unwrap();
        let space = scope_at(dir.to_str().unwrap());
        let scope = DbScope::new("test", "fresh");
        let conn = space.acquire(&scope).await.unwrap();
        metra_comun::schema::initialize_fresh(&conn).await.unwrap();
        assert_eq!(metra_comun::schema::signature(&conn).await, Ok(metra_comun::schema::VERSION.to_owned()));
        conn.sql("INSERT INTO unit(id, name) VALUES ('unit:a', 'm3')").run().await.unwrap();
        assert!(conn.sql("INSERT INTO unit(id, name) VALUES ('unit:b', 'm3')").run().await.is_err(), "idx_unit_name must reject duplicates");
        conn.sql("INSERT INTO projects(id, reference_name) VALUES ('projects:p', 'Obra Test')").run().await.unwrap();
        // The space holds its database while a connection is open: let go before opening it again.
        drop(conn);
        let (repo, snapshot) = metra_datos::BudgetRepository::open_and_load_shared(std::sync::Arc::new(space), scope.clone(), "Obra Test").await.unwrap();
        assert_eq!(repo.project_id(), &snapshot.project);
        assert!(metra_datos::BudgetRepository::open_shared(std::sync::Arc::new(scope_at(dir.to_str().unwrap())), scope, "No Existe").await.is_err());
    }

    #[tokio::test]
    async fn kinds_of_real_answers() {
        use metra_comun::{error::Said, rule::Rule};

        let dir = metra_comun::test_path("kinds");
        std::fs::create_dir(&dir).unwrap();
        let space = scope_at(dir.to_str().unwrap());
        let conn = space.acquire(&metra_comun::scoped_db::DbScope::new("test", "test")).await.unwrap();
        conn.batch("CREATE TABLE t(x INTEGER); INSERT INTO t VALUES (1);").await.unwrap();
        assert_eq!(conn.sql("SELECT x FROM t").one::<i64>().await.unwrap(), Some(1));
        assert!(matches!(conn.sql("SELECT * FROM missing").all::<i64>().await.unwrap_err(), metra_comun::DbError::Db(_)));
        let _ = (Rule::AcuOwnership, Said::Rule(Rule::AcuOwnership));
    }
}
