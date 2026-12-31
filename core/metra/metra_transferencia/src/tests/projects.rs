//! Projects of a database and preparing it (schema versions, old tables).

use super::*;
use metra_conexion::conexion::ConnectionError;

/// What quitting Metra does (`Home::close_session`): the space is written and its folder free,
/// so it opens again at once with everything in it.
#[tokio::test]
async fn closing_a_local_space_keeps_its_data_and_frees_its_folder() {
    let path = metra_comun::test_path("closed.server");
    let mut session = Session::local(path.clone(), true).await.unwrap();
    session.create_namespace("test".into()).await.unwrap();
    session.create_database("test".into()).await.unwrap();
    session.save_project(None, Project::new("Antes de cerrar").unwrap()).await.unwrap();
    session.close().await.unwrap();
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
    {
        let conn = session.scoped_conn().await.unwrap();
        conn.tx(async |conn| {
            let project: metra_comun::RecordId = conn.sql("SELECT id FROM projects WHERE reference_name = 'Renamed'").one().await?.unwrap();
            conn.sql("INSERT INTO unit(id, name) VALUES ('unit:test', 'unit')").run().await?;
            conn.sql("INSERT INTO input(id, name, unit, input_type, key, folded) VALUES ('input:test', 'material', 'unit:test', 'input_type:material', 'material', 'material')")
                .run()
                .await?;
            conn.sql("INSERT INTO project_input(id, project, input, price) VALUES ('project_input:test', :project, 'input:test', 10)")
                .bind("project", &project)
                .run()
                .await?;
            conn.sql("INSERT INTO project_item(id, project, item, key, total_quantity) VALUES ('project_item:test', :project, 'partida', 'partida', 2)")
                .bind("project", &project)
                .run()
                .await?;
            conn.sql("INSERT INTO project_acu(id, src, dst, project, quantity) VALUES ('project_acu:test', 'project_item:test', 'project_input:test', :project, 3)")
                .bind("project", &project)
                .run()
                .await?;
            Ok(())
        })
        .await
        .unwrap();
    }
    session.remove_project("Renamed").await.unwrap();
    assert!(session.read_project("Renamed").await.is_err());
    {
        let conn = session.scoped_conn().await.unwrap();
        for table in ["project_acu", "project_item", "project_input", "projects"] {
            let rows: i64 = conn.sql(format!("SELECT count(*) FROM {table}")).one().await.unwrap().unwrap_or(0);
            assert_eq!(rows, 0, "{table} must not contain orphaned project data");
        }
        let inputs: i64 = conn.sql("SELECT count(*) FROM input").one().await.unwrap().unwrap_or(0);
        assert_eq!(inputs, 1, "the shared catalog must remain intact");
    }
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

/// What the database refuses comes back as data: Metra's own `RAISE`s as their rule, and unique
/// indexes as what is repeated.
#[tokio::test]
async fn refusals_reach_the_user_in_their_words() {
    use metra_presupuesto::{BudgetChange, ItemKind};
    let mut session = session().await;
    session.initialize().await.unwrap();
    session.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    let repeated = session.save_project(None, Project::new("Casa").unwrap()).await.err().unwrap();
    let said = match &repeated {
        ConnectionError::Db(error) => error.said(),
        _ => None,
    };
    assert!(
        matches!(said, Some(metra_comun::error::Said::Repeated(ref name)) if name == "idx_projects_name" || name == "projects.name"),
        "a repeated name: {repeated:?}"
    );
    let missing = session.budget("Nada").await.err().unwrap();
    assert!(matches!(missing, metra_comun::DbError::Rule(metra_comun::Rule::ProjectNotFound)), "{missing:?}");
    let budget = session.budget("Casa").await.unwrap();
    let title = BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Title, code: None, name: "Obras".into(), unit: String::new(), productivity: 1. };
    let title = budget.apply(title).await.unwrap().items[0].id.clone();
    let row = BudgetChange::AddAcu {
        item: title,
        input: None,
        kind: metra_comun::RecordId::new("input_type", "material"),
        name: "Cemento".into(),
        unit: "bls".into(),
        price: 1.,
        quantity: 1.,
        crew: 0.,
        waste: 0.,
        index: None,
    };
    let refused = budget.apply(row).await.err().unwrap();
    assert!(matches!(refused, metra_comun::DbError::Rule(metra_comun::Rule::TitleNoAcu)), "{refused:?}");
}
