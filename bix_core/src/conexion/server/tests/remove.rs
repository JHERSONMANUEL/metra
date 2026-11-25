//! Removing databases and namespaces: gone from the server and from the session.

use super::*;

#[tokio::test]
async fn a_removed_database_and_namespace_are_gone() {
    let path = crate::comun::test_path("remove.server");
    let mut session = Session::local(path, true).await.unwrap();
    session.create_namespace("obra".into()).await.unwrap();
    session.create_database("a".into()).await.unwrap();
    session.create_database("b".into()).await.unwrap();
    assert_eq!(session.database.as_deref(), Some("b"));

    // Another one: the one in use stays.
    session.remove_database("a").await.unwrap();
    assert_eq!(session.databases, ["b"]);
    assert_eq!(session.database.as_deref(), Some("b"));

    // The one in use: no database chosen.
    session.remove_database("b").await.unwrap();
    assert!(session.databases.is_empty() && session.database.is_none());
    assert!(session.remove_database("b").await.is_err(), "not listed any more");

    session.create_database("c".into()).await.unwrap();
    session.remove_namespace("obra").await.unwrap();
    assert!(session.namespace.is_none() && session.database.is_none() && session.databases.is_empty());
    assert!(!session.namespaces.contains(&"obra".to_string()));

    // Read back from the server: not there.
    session.refresh_catalog().await.unwrap();
    assert!(!session.namespaces.contains(&"obra".to_string()));
}
