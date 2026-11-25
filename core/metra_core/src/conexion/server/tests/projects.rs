//! Projects of a database and preparing it (schema versions, old tables).

use super::*;
use crate::conexion::ConnectionError;

/// What quitting Metra does (`Home::close_session`): the space is written and its folder free,
/// so it opens again at once with everything in it.
#[tokio::test]
async fn closing_a_local_space_keeps_its_data_and_frees_its_folder() {
    let path = crate::comun::test_path("closed.server");
    let mut session = Session::local(path.clone(), true).await.unwrap();
    session.create_namespace("test".into()).await.unwrap();
    session.create_database("test".into()).await.unwrap();
    session.save_project(None, Project::new("Antes de cerrar").unwrap()).await.unwrap();
    let budget_handle = session.connection.clone();
    session.close().await.unwrap();
    assert!(budget_handle.query("RETURN 1").await.is_err(), "every clone is closed with it");
    drop(budget_handle);
    let mut reopened = Session::local(path, false).await.unwrap();
    reopened.select_namespace("test".into()).await.unwrap();
    reopened.select_database("test".into()).await.unwrap();
    assert!(reopened.read_project("Antes de cerrar").await.is_ok());
}

#[tokio::test]
async fn project_crud_supports_rename_and_cascading_delete() {
    let mut session = session().await;
    let mut project = Project::new("Original").unwrap();
    project.client = Some("Cliente".into());
    session.save_project(None, project.clone()).await.unwrap();
    assert_eq!(session.read_project("Original").await.unwrap().client.as_deref(), Some("Cliente"));
    assert!(session.save_project(None, project.clone()).await.is_err());
    // An edit writes every field: the name (trimmed), a new value and an emptied one.
    project.name = "  Renamed ".into();
    project.client = None;
    project.term_days = Some(120);
    project.start_date = Some("2026-01-15".into());
    session.save_project(Some("Original".into()), project).await.unwrap();
    assert!(session.read_project("Original").await.is_err());
    let renamed = session.read_project("Renamed").await.unwrap();
    assert_eq!(renamed.name, "Renamed");
    assert_eq!(renamed.client, None, "an emptied field is cleared");
    assert_eq!(renamed.term_days, Some(120));
    assert_eq!(renamed.start_date.as_deref(), Some("2026-01-15"));
    session
        .connection
        .query(
            r#"
        LET $project = (SELECT VALUE id FROM projects WHERE name = "Renamed")[0];
        CREATE unit:test SET name = "unit";
        CREATE input:test SET name = "material", unit = unit:test, input_type = input_type:material;
        CREATE project_input:test SET project = $project, input = input:test, price = 10;
        CREATE project_item:test SET project = $project, item = "partida", total_quantity = 2;
        RELATE project_item:test->project_acu:test->project_input:test SET quantity = 3;
    "#,
        )
        .await
        .unwrap()
        .check()
        .unwrap();
    session.remove_project("Renamed").await.unwrap();
    assert!(session.read_project("Renamed").await.is_err());
    for table in ["project_acu", "project_item", "project_input", "projects"] {
        let mut response = session.connection.query(format!("SELECT * FROM {table};")).await.unwrap();
        let rows: Vec<serde_json::Value> = response.take(0).unwrap();
        assert!(rows.is_empty(), "{table} must not contain orphaned project data: {rows:?}");
    }
    let mut response = session.connection.query("SELECT * FROM input;").await.unwrap();
    let rows: Vec<serde_json::Value> = response.take(0).unwrap();
    assert_eq!(rows.len(), 1, "the shared catalog must remain intact");
    assert!(session.remove_project("Renamed").await.is_err());
}

#[tokio::test]
async fn project_search_and_cursor_pages_are_bounded_and_repeatable() {
    let mut session = session().await;
    for index in 0..65 {
        let mut project = Project::new(&format!("Project {index:03}")).unwrap();
        project.client = Some(if index % 2 == 0 { "CLIENTE" } else { "Other" }.into());
        session.save_project(None, project).await.unwrap();
    }
    session.refresh_projects().await.unwrap();
    assert_eq!(session.projects.len(), 30);
    assert_eq!(session.projects[0].name, "Project 000");
    session.next_projects().await.unwrap();
    assert_eq!(session.projects[0].name, "Project 030");
    session.next_projects().await.unwrap();
    assert_eq!(session.projects.len(), 5);
    assert!(!session.has_more_projects);
    session.previous_projects().await.unwrap();
    assert_eq!(session.projects[0].name, "Project 030");
    session.search_projects("cliente".into()).await.unwrap();
    assert_eq!(session.projects.len(), 30);
    session.next_projects().await.unwrap();
    assert_eq!(session.projects.len(), 3);
    session.search_projects("not present".into()).await.unwrap();
    assert!(session.projects.is_empty());
    assert!(session.project_history.is_empty());
}

/// The old shared-ACU table was never filled: preparing removes it while empty, and a database
/// that did hold rows keeps them.
/// What the database refuses comes back as data: Metra's own `THROW`s as their rule, without
/// SurrealDB's English prefix, and unique indexes as what is repeated.
#[tokio::test]
async fn refusals_reach_the_user_in_their_words() {
    use crate::presupuesto::{BudgetChange, ItemKind};
    let mut session = session().await;
    session.initialize().await.unwrap();
    session.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    let repeated = session.save_project(None, Project::new("Casa").unwrap()).await.err().unwrap();
    let said = match &repeated {
        ConnectionError::Db(error) => error.said(),
        _ => None,
    };
    assert_eq!(said, Some(crate::comun::error::Said::Repeated("idx_projects_name".into())), "a repeated name: {repeated:?}");
    let missing = session.budget("Nada").await.err().unwrap();
    assert!(matches!(missing, crate::comun::DbError::Rule(crate::comun::Rule::ProjectNotFound)), "{missing:?}");
    let budget = session.budget("Casa").await.unwrap();
    let title = BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Title, code: None, name: "Obras".into(), unit: String::new(), productivity: 1. };
    let title = budget.apply(title).await.unwrap().items[0].id.clone();
    let row = BudgetChange::AddAcu {
        item: title,
        input: None,
        kind: crate::comun::RecordId::new("input_type", "material"),
        name: "Cemento".into(),
        unit: "bls".into(),
        price: 1.,
        quantity: 1.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let refused = budget.apply(row).await.err().unwrap();
    assert!(matches!(refused, crate::comun::DbError::Rule(crate::comun::Rule::TitleNoAcu)), "{refused:?}");
}
