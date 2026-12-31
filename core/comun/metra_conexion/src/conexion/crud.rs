use metra_comun::{DbError, scoped_db::SharedScope};

/// The namespaces of a space: its folders, sorted.
pub fn list_namespaces(shared: &SharedScope) -> Result<Vec<String>, DbError> {
    shared.list_namespaces()
}

/// The databases of `namespace`: its `.db` files, sorted.
pub fn list_databases(shared: &SharedScope, namespace: &str) -> Result<Vec<String>, DbError> {
    shared.list_databases(namespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_namespaces_and_databases() {
        let root = metra_comun::test_path("crud");
        std::fs::create_dir(&root).unwrap();
        let shared = SharedScope::new(&root);
        assert_eq!(list_namespaces(&shared).unwrap(), Vec::<String>::new());
        shared.create_namespace("known_ns").unwrap();
        assert_eq!(list_namespaces(&shared).unwrap(), vec!["known_ns"]);
        assert_eq!(list_databases(&shared, "known_ns").unwrap(), Vec::<String>::new());
        std::fs::write(root.join("known_ns").join("known_db.db"), b"").unwrap();
        assert_eq!(list_databases(&shared, "known_ns").unwrap(), vec!["known_db"]);
    }
}
