//! `ServerSession` over embedded Turso: database isolation, reopening, app-level users, project
//! members and localized errors.

use metra_presupuesto::{BudgetChange, BudgetStore, ItemKind};

use super::*;

#[tokio::test]
async fn databases_keep_projects_apart_and_survive_reopen() {
    let path = crate::comun::test_path("session_databases.server");
    let mut session = ServerSession::local(path.clone(), true).await.unwrap();
    session.create_namespace("obra".into()).await.unwrap();
    for (database, project) in [("a", "Casa"), ("b", "Colegio")] {
        session.create_database(database.into()).await.unwrap();
        session.initialize().await.unwrap();
        session.save_project(None, Project::new(project).unwrap()).await.unwrap();
    }
    let names = |session: &ServerSession| session.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    session.select_database("a".into()).await.unwrap();
    assert_eq!(names(&session), ["Casa"], "each database keeps its own projects");
    session.select_database("b".into()).await.unwrap();
    assert_eq!(names(&session), ["Colegio"]);
    assert!(session.select_database("zz".into()).await.is_err(), "an unknown database is refused");

    session.select_database("a".into()).await.unwrap();
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 1. };
    let snapshot = session.budget("Casa").await.unwrap().apply(partida("Muro")).await.unwrap();
    assert_eq!(snapshot.items.len(), 1);
    session.close().await;

    // Reopened on the same folder: the data survived.
    let mut reopened = ServerSession::local(path, false).await.unwrap();
    reopened.select_namespace("obra".into()).await.unwrap();
    reopened.select_database("a".into()).await.unwrap();
    assert_eq!(names(&reopened), ["Casa"]);
    assert_eq!(reopened.budget("Casa").await.unwrap().load().await.unwrap().items.len(), 1);
    reopened.close().await;
}

/// An Owner manages users from Metra: database users with a role and project users, who see or
/// edit only the projects listed for them, with clear localized errors otherwise.
#[tokio::test]
async fn owners_manage_users_and_project_users_reach_only_their_projects() {
    use super::super::Role;
    use metra_comun::RecordId;

    let path = crate::comun::test_path("session_users.server");
    let mut root = ServerSession::local(path, true).await.unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    root.create_database("a".into()).await.unwrap();
    for name in ["Casa", "Colegio", "Oficina"] {
        root.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 1. };
    root.budget("Casa").await.unwrap().apply(partida("Muro")).await.unwrap();
    root.budget("Oficina").await.unwrap().apply(partida("Piso")).await.unwrap();
    assert!(root.can_manage_users, "a local session is an Owner");

    // Database users: created, listed, their role changed keeping the password.
    assert_eq!(SessionError::from(root.save_database_user("ana perez", "ana-pass-123", Role::Editor, true).await.err().unwrap()), t!("users.bad_name"));
    assert_eq!(SessionError::from(root.save_database_user("ana", "corta", Role::Editor, true).await.err().unwrap()), t!("users.short_password"));
    root.save_database_user("ana", "ana-pass-123", Role::Editor, true).await.unwrap();
    root.save_database_user("jefe", "jefe-pass-123", Role::Owner, true).await.unwrap();
    assert_eq!(SessionError::from(root.save_database_user("ana", "otra-pass-123", Role::Viewer, true).await.err().unwrap()), t!("users.exists"));
    let users = root.database_users().await.unwrap();
    let roles: Vec<(&str, Role)> = users.iter().map(|user| (user.name.as_str(), user.role)).collect();
    assert_eq!(roles, [("ana", Role::Editor), ("jefe", Role::Owner)]);
    root.save_database_user("ana", "", Role::Viewer, false).await.unwrap();
    let users = root.database_users().await.unwrap();
    assert_eq!(users.iter().find(|u| u.name == "ana").unwrap().role, Role::Viewer);
    root.remove_database_user("ana").await.unwrap();
    assert_eq!(root.database_users().await.unwrap().len(), 1);

    // Project users: Luis edits Casa and only sees Colegio; Oficina is out of reach.
    assert!(root.project_members().await.unwrap().is_empty());
    assert_eq!(root.project_names().await.unwrap(), ["Casa", "Colegio", "Oficina"]);
    root.save_project_member("luis", "luis-pass-123", &["Colegio".into()], &["Casa".into()], true).await.unwrap();
    let members = root.project_members().await.unwrap();
    assert_eq!(members.len(), 1);
    let (mut sees, edits) = (members[0].sees.clone(), members[0].edits.clone());
    sees.sort();
    assert_eq!((sees, edits), (vec!["Casa".to_string(), "Colegio".into()], vec!["Casa".to_string()]));

    let mut luis = root.clone();
    assert!(luis.read_member_edits("luis", "wrong-pass").await.is_err());
    luis.read_member_edits("luis", "luis-pass-123").await.unwrap();
    luis.refresh_projects().await.unwrap();
    let mut seen: Vec<String> = luis.projects.iter().map(|p| p.name.clone()).collect();
    seen.sort();
    assert_eq!(seen, ["Casa", "Colegio"], "lists only his projects");
    assert_eq!(luis.member_edits.as_deref(), Some(&["Casa".to_string()][..]));
    assert!(!luis.read_only && !luis.can_initialize && !luis.can_manage_users);

    // Casa: he works on it, with catalogs and ACU, and deletes what he made.
    let casa = luis.budget("Casa").await.unwrap();
    assert!(!casa.is_read_only());
    let snapshot = casa.apply(partida("Viga")).await.unwrap();
    assert_eq!(snapshot.items.len(), 2);
    let muro = snapshot.items.iter().find(|item| item.item == "Muro").unwrap().id.clone();
    let viga = snapshot.items.iter().find(|item| item.item == "Viga").unwrap().id.clone();
    let snapshot = casa
        .apply(BudgetChange::AddAcu {
            item: muro.clone(),
            input: None,
            kind: RecordId::new("input_type", "labor"),
            name: "Operario".into(),
            unit: "hh".into(),
            price: 25.,
            quantity: 0.,
            crew: 1.,
            waste: 0.,
            index: None,
        })
        .await
        .unwrap();
    assert_eq!(snapshot.acus.len(), 1, "a new input, its price and its ACU row");
    let indices = metra_presupuesto::formula::indices::parse_indices("Mes,Código,Descripción,1\n2025-03,47,Mano de obra,500\n").unwrap();
    casa.import_indices(indices.import).await.unwrap();
    let operario = snapshot.inputs[0].id.clone();
    let indexed = casa.apply(BudgetChange::SetInputIndices(vec![metra_presupuesto::formula::InputIndex { input: operario, index: Some("47".into()) }])).await.unwrap();
    assert_eq!(indexed.inputs[0].index.as_deref(), Some("47"));
    casa.save_formula_settings(Some(1), Some("2025-03".into())).await.unwrap();
    let grouping = vec![metra_presupuesto::formula::MonomialRow { symbol: "J".into(), codes: vec!["47".into()] }];
    let formula = casa.save_formula(grouping.clone()).await.unwrap();
    assert_eq!((formula.base_value("47"), formula.monomials), (Some(500.), grouping));
    casa.apply(BudgetChange::DeleteItem(viga)).await.unwrap();
    let left = casa.apply(BudgetChange::DeleteItem(muro)).await.unwrap();
    assert!(left.items.is_empty() && left.acus.is_empty());
    let casa_as_root = root.budget("Casa").await.unwrap().load().await.unwrap();
    assert!(casa_as_root.items.is_empty() && casa_as_root.acus.is_empty(), "really deleted, ACU rows too");

    // Colegio: seen, not changed. Oficina: out of reach. Projects: neither created nor deleted.
    let colegio = luis.budget("Colegio").await.unwrap();
    assert!(colegio.is_read_only());
    assert!(matches!(colegio.apply(partida("Muro")).await.err(), Some(metra_comun::DbError::Rule(metra_comun::Rule::ReadOnly))));
    assert_eq!(colegio.formula().await.unwrap().indices.len(), 1, "the indices are read from any project");
    assert!(colegio.save_formula(Vec::new()).await.is_err());
    assert!(luis.budget("Oficina").await.is_err(), "another project is out of reach");
    assert_eq!(luis.save_project(None, Project::new("Nuevo").unwrap()).await.err().unwrap(), t!("session.member_cannot_create"));
    assert_eq!(luis.remove_project("Casa").await.err().unwrap(), t!("session.member_cannot_delete"));
    assert_eq!(luis.save_project(Some("Colegio".into()), Project::new("Colegio 2").unwrap()).await.err().unwrap(), t!("session.read_only_project"));

    // A new password replaces the old one; «Preparar» keeps the members; removed, he is out.
    root.save_project_member("luis", "luis-nueva-123", &[], &["Casa".into()], false).await.unwrap();
    let mut check = root.clone();
    assert!(check.read_member_edits("luis", "luis-pass-123").await.is_err());
    root.initialize().await.unwrap();
    check.read_member_edits("luis", "luis-nueva-123").await.unwrap();
    check.refresh_projects().await.unwrap();
    assert_eq!(check.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Casa"], "now only Casa");
    assert_eq!(SessionError::from(root.save_project_member("nadie", "nadie-pass-123", &[], &[], false).await.err().unwrap()), t!("users.gone"));
    root.remove_project_member("luis").await.unwrap();
    assert!(check.read_member_edits("luis", "luis-nueva-123").await.is_err());
    root.close().await;
}
