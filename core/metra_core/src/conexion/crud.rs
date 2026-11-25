use super::Connection;
use crate::comun::{
    DbError,
    rule::{Field, Rule},
};

pub fn validate_name(value: &str, field: Field) -> Result<String, DbError> {
    let v = value.trim().to_string();
    if v.is_empty() {
        return Err(Rule::Empty(field).into());
    }
    Ok(v)
}

pub async fn list_namespaces(db: &Connection) -> Result<Vec<String>, DbError> {
    let info: Option<serde_json::Value> = db.query("INFO FOR ROOT;").await?.take(0)?;
    let obj = info.ok_or(Rule::ServerInfo)?;
    let namespaces = obj.get("namespaces").and_then(|v| v.as_object()).ok_or(Rule::ServerInfo)?;
    Ok(namespaces.keys().cloned().collect())
}

pub async fn list_databases(db: &Connection, namespace: &str) -> Result<Vec<String>, DbError> {
    let namespace = validate_name(namespace, Field::Namespace)?;
    db.use_ns(namespace).await?;
    let info: Option<serde_json::Value> = db.query("INFO FOR NS;").await?.take(0)?;
    let obj = info.ok_or(Rule::ServerInfo)?;
    let databases = obj.get("databases").and_then(|v| v.as_object()).ok_or(Rule::ServerInfo)?;
    Ok(databases.keys().cloned().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_name_trims_whitespace() {
        assert_eq!(validate_name("  hello  ", Field::Namespace).unwrap(), "hello");
    }

    #[test]
    fn validate_name_rejects_empty_or_blank() {
        for value in ["", "   "] {
            assert!(matches!(validate_name(value, Field::Namespace), Err(DbError::Rule(Rule::Empty(Field::Namespace)))));
        }
    }

    async fn connect_test_db() -> Connection {
        let dir = crate::comun::test_path("crud");
        std::fs::create_dir(&dir).unwrap();
        super::super::embedded::connect_to_path(&dir.to_string_lossy()).await.unwrap()
    }

    #[tokio::test]
    async fn lists_namespaces_and_databases() {
        let db = connect_test_db().await;
        db.query("DEFINE NAMESPACE known_ns;").await.unwrap().check().unwrap();
        assert_eq!(list_namespaces(&db).await.unwrap(), vec!["known_ns"]);
        db.use_ns("known_ns").await.unwrap();
        db.query("DEFINE DATABASE known_db;").await.unwrap().check().unwrap();
        db.use_ns("other_ns").await.unwrap();
        assert_eq!(list_databases(&db, "known_ns").await.unwrap(), vec!["known_db"]);
        assert!(matches!(list_databases(&db, "").await, Err(DbError::Rule(Rule::Empty(Field::Namespace)))));
    }
}
