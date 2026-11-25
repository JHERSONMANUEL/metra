//! A real SurrealDB server (the `surreal` CLI): roles, databases and reconnection.

use super::*;

/// Against a real SurrealDB server (the `surreal` CLI): switching databases keeps each one's
/// projects apart; Owner, Editor and Viewer users get what their role allows, with a clear
/// error otherwise; after the server stops, calls fail instead of hanging, and a new session
/// after a restart finds the data.
#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn remote_roles_databases_and_reconnection_on_a_real_server() {
    use crate::conexion::hosting::{HostOptions, HostedServer};
    use metra_core::presupuesto::{BudgetChange, ItemKind};
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::Duration;

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let path = crate::comun::test_path("remote.server");
    let options = |create: bool| HostOptions { path: path.clone(), create, port, username: "root_admin".into(), password: "remote-test-password-123".into(), network: false };
    let server = HostedServer::start(options(true)).await.unwrap();
    let url = format!("ws://127.0.0.1:{port}");
    let login = |mode: AuthMode, user: &str, secret: &str, database: &str| RemoteLogin {
        url: url.clone(),
        mode,
        namespace: if mode == AuthMode::Root { String::new() } else { "obra".into() },
        database: database.into(),
        username: user.into(),
        secret: secret.into(),
        access: String::new(),
        params: "{}".into(),
    };

    // Root: two databases, each with its own schema and projects.
    let mut root = ServerSession::remote(login(AuthMode::Root, "root_admin", "remote-test-password-123", "")).await.unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    for (database, project) in [("a", "Casa"), ("b", "Colegio")] {
        root.create_database(database.into()).await.unwrap();
        root.initialize().await.unwrap();
        root.save_project(None, Project::new(project).unwrap()).await.unwrap();
    }
    let names = |session: &ServerSession| session.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    root.select_database("a".into()).await.unwrap();
    assert_eq!(names(&root), ["Casa"], "each database keeps its own projects");
    root.select_database("b".into()).await.unwrap();
    assert_eq!(names(&root), ["Colegio"]);
    assert!(root.select_database("zz".into()).await.is_err(), "an unknown database is refused");
    root.select_database("a".into()).await.unwrap();
    root.connection()
        .query(
            "DEFINE USER owner_u ON DATABASE PASSWORD 'owner-pass-123' ROLES OWNER;
             DEFINE USER editor_u ON DATABASE PASSWORD 'editor-pass-123' ROLES EDITOR;
             DEFINE USER viewer_u ON DATABASE PASSWORD 'viewer-pass-123' ROLES VIEWER;",
        )
        .await
        .unwrap()
        .check()
        .unwrap();
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 1. };

    // Viewer: reads the projects and the budget; every write is refused.
    let wrong = ServerSession::remote(login(AuthMode::Database, "viewer_u", "bad-password", "a")).await;
    let wrong = wrong.err().unwrap();
    assert_eq!(wrong, t!("db.bad_credentials"), "a wrong password is refused, in the user's language");
    let mut viewer = ServerSession::remote(login(AuthMode::Database, "viewer_u", "viewer-pass-123", "a")).await.unwrap();
    assert_eq!(names(&viewer), ["Casa"]);
    let budget = viewer.budget("Casa").await.unwrap();
    assert!(budget.load().await.unwrap().items.is_empty());
    assert!(viewer.read_only && viewer.notice.is_some(), "the session knows it can only read");
    // SurrealDB skips a viewer's writes without an error: Metra refuses them first, clearly.
    let refused = budget.apply(partida("Muro")).await.err().unwrap();
    assert!(matches!(refused, metra_core::comun::DbError::Rule(metra_core::comun::Rule::ReadOnly)), "{refused:?}");
    let read_only = t!("session.read_only");
    assert_eq!(viewer.save_project(None, Project::new("Nuevo").unwrap()).await.err().unwrap(), read_only);
    assert_eq!(viewer.remove_project("Casa").await.err().unwrap(), read_only);
    assert_eq!(viewer.initialize().await.err().unwrap(), read_only);
    // And what SurrealDB itself does with a viewer's write, sent around Metra: nothing.
    viewer.connection().query("CREATE projects SET name = 'Colado';").await.unwrap().check().unwrap();
    let mut response = root.connection().query("SELECT VALUE name FROM projects WHERE name = 'Colado';").await.unwrap();
    assert!(response.take::<Vec<String>>(0).unwrap().is_empty(), "skipped, without an error");
    assert!(ServerSession::remote(login(AuthMode::Database, "viewer_u", "viewer-pass-123", "b")).await.is_err(), "users of a are not users of b");

    // Editor: works on budgets and projects, cannot manage users.
    let mut editor = ServerSession::remote(login(AuthMode::Database, "editor_u", "editor-pass-123", "a")).await.unwrap();
    assert!(!editor.read_only);
    let budget = editor.budget("Casa").await.unwrap();
    let snapshot = budget.apply(partida("Muro")).await.unwrap();
    assert_eq!(snapshot.items.len(), 1);
    editor.save_project(None, Project::new("Oficina").unwrap()).await.unwrap();
    let users = editor.connection().query("DEFINE USER other ON DATABASE PASSWORD 'x-pass-1234' ROLES OWNER;").await.unwrap().check();
    assert!(users.is_err(), "an editor cannot create users");
    editor.initialize().await.unwrap();

    // Owner: also manages users. The viewer sees the editor's work.
    let owner = ServerSession::remote(login(AuthMode::Database, "owner_u", "owner-pass-123", "a")).await.unwrap();
    assert!(!owner.read_only && !root.read_only);
    owner.connection().query("DEFINE USER other ON DATABASE PASSWORD 'x-pass-1234' ROLES VIEWER;").await.unwrap().check().unwrap();
    viewer.refresh_projects().await.unwrap();
    assert_eq!(names(&viewer).len(), 2, "{:?}", names(&viewer));
    assert_eq!(viewer.budget("Casa").await.unwrap().load().await.unwrap().items.len(), 1);

    // The server stops: a call fails within seconds instead of hanging.
    server.stop().unwrap();
    let after = tokio::time::timeout(Duration::from_secs(20), budget.load()).await.expect("fails, does not hang");
    let lost = after.err().unwrap();
    assert!(lost.said() == Some(metra_core::comun::error::Said::ConnectionLost), "{lost:?}");

    // Restarted on the same storage: a new session finds everything.
    let mut restart = options(false);
    restart.password = server.connection_key().unwrap();
    let restarted = HostedServer::start(restart).await.unwrap();
    // The open session reconnects by itself (the driver signs in again).
    let again = tokio::time::timeout(Duration::from_secs(20), budget.load()).await.expect("no hang");
    assert_eq!(again.unwrap().items.len(), 1, "the open budget works again");
    let editor = ServerSession::remote(login(AuthMode::Database, "editor_u", "editor-pass-123", "a")).await.unwrap();
    assert_eq!(editor.budget("Casa").await.unwrap().load().await.unwrap().items.len(), 1, "the data survived");
    restarted.stop().unwrap();
}

/// RECORD users (an application's own users, `DEFINE ACCESS … TYPE RECORD`) have no roles Metra
/// can read: they may do what the tables' `PERMISSIONS` allow, and SurrealDB skips a refused
/// write without an error. Metra tries a write it never keeps and opens read-only when refused.
#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn record_users_get_what_the_table_permissions_allow() {
    use crate::conexion::hosting::{HostOptions, HostedServer};
    use metra_core::presupuesto::{BudgetChange, ItemKind};
    use std::net::{Ipv4Addr, TcpListener};

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let server = HostedServer::start(HostOptions {
        path: crate::comun::test_path("record.server"),
        create: true,
        port,
        username: "root_admin".into(),
        password: "remote-test-password-123".into(),
        network: false,
    })
    .await
    .unwrap();
    let url = format!("ws://127.0.0.1:{port}");
    let mut root = ServerSession::remote(RemoteLogin {
        url: url.clone(),
        mode: AuthMode::Root,
        namespace: String::new(),
        database: String::new(),
        username: "root_admin".into(),
        secret: "remote-test-password-123".into(),
        access: String::new(),
        params: "{}".into(),
    })
    .await
    .unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    root.create_database("a".into()).await.unwrap();
    root.initialize().await.unwrap();
    root.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 1. };
    root.budget("Casa").await.unwrap().apply(partida("Muro")).await.unwrap();
    // The application's users and how they sign in.
    root.connection()
        .query(
            "DEFINE TABLE member SCHEMAFULL PERMISSIONS NONE;
             DEFINE FIELD email ON member TYPE string;
             DEFINE FIELD pass ON member TYPE string;
             CREATE member SET email = 'ana@obra.pe', pass = crypto::argon2::generate('ana-pass-123');
             DEFINE ACCESS staff ON DATABASE TYPE RECORD
                SIGNIN (SELECT * FROM member WHERE email = $email AND crypto::argon2::compare(pass, $pass))
                DURATION FOR SESSION 1h;",
        )
        .await
        .unwrap()
        .check()
        .unwrap();
    let ana = |pass: &str| RemoteLogin {
        url: url.clone(),
        mode: AuthMode::Record,
        namespace: "obra".into(),
        database: "a".into(),
        username: String::new(),
        secret: String::new(),
        access: "staff".into(),
        params: format!(r#"{{"email":"ana@obra.pe","pass":"{pass}"}}"#),
    };
    let grant = async |permissions: &str| {
        let tables = ["unit", "input_type", "item", "input", "projects", "project_input", "project_item", "project_acu", "project_sub", "ai_message"];
        let query: String = tables.iter().map(|table| format!("ALTER TABLE {table} PERMISSIONS {permissions};\n")).collect();
        root.connection().query(query).await.unwrap().check().unwrap();
    };
    let names = |session: &ServerSession| session.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let wrong = ServerSession::remote(ana("wrong")).await.err().unwrap();
    assert_eq!(wrong, t!("db.bad_access_data"), "a wrong password is refused");
    let mut unknown = ana("ana-pass-123");
    unknown.access = "nadie".into();
    let unknown = ServerSession::remote(unknown).await.err().unwrap();
    assert_eq!(unknown, t!("db.no_such_access"));

    // Metra's tables grant nothing: an empty list and a read-only session, not saves that do nothing.
    let mut session = ServerSession::remote(ana("ana-pass-123")).await.unwrap();
    assert!(session.read_only && session.notice.is_some() && !session.can_initialize);
    assert!(session.projects.is_empty());
    assert_eq!(session.save_project(None, Project::new("Nuevo").unwrap()).await.err().unwrap(), t!("session.read_only"));

    // Reading only: the budget is shown, changes are refused clearly.
    grant("FOR select WHERE $auth.id != NONE").await;
    let session = ServerSession::remote(ana("ana-pass-123")).await.unwrap();
    assert!(session.read_only);
    assert_eq!(names(&session), ["Casa"]);
    let budget = session.budget("Casa").await.unwrap();
    assert!(budget.is_read_only());
    assert_eq!(budget.load().await.unwrap().items.len(), 1);
    let refused = budget.apply(partida("Viga")).await.err().unwrap();
    assert!(matches!(refused, metra_core::comun::DbError::Rule(metra_core::comun::Rule::ReadOnly)), "{refused:?}");

    // Reading and writing: everything works and is really saved.
    grant("FOR select, create, update, delete WHERE $auth.id != NONE").await;
    let mut session = ServerSession::remote(ana("ana-pass-123")).await.unwrap();
    assert!(!session.read_only && !session.can_initialize, "preparing stays with system users");
    let budget = session.budget("Casa").await.unwrap();
    assert_eq!(budget.apply(partida("Viga")).await.unwrap().items.len(), 2);
    session.save_project(None, Project::new("Oficina").unwrap()).await.unwrap();
    root.refresh_projects().await.unwrap();
    assert_eq!(names(&root), ["Casa", "Oficina"], "saved, and the write checks left nothing behind");
    assert_eq!(root.budget("Casa").await.unwrap().load().await.unwrap().items.len(), 2);

    // Preparing the database again keeps the permissions its administrator gave.
    root.initialize().await.unwrap();
    let mut response = root.connection().query("RETURN (INFO FOR DB).tables.project_item;").await.unwrap();
    let table: Option<String> = response.take(0).unwrap();
    assert!(table.as_deref().is_some_and(|table| table.contains("$auth.id")), "{table:?}");
    let session = ServerSession::remote(ana("ana-pass-123")).await.unwrap();
    assert!(!session.read_only);
    server.stop().unwrap();
}

/// A server may end sessions after a while (`DURATION FOR SESSION`): every call then fails.
/// Metra keeps what the user typed in memory and signs in again, so the same call goes through,
/// in the session and in an open budget (each has its own session on the server).
#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn an_expired_session_signs_in_again() {
    use super::super::renewing;
    use crate::conexion::hosting::{HostOptions, HostedServer};
    use metra_core::conexion::Expiry;
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::Duration;

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let server = HostedServer::start(HostOptions {
        path: crate::comun::test_path("renewal.server"),
        create: true,
        port,
        username: "root_admin".into(),
        password: "remote-test-password-123".into(),
        network: false,
    })
    .await
    .unwrap();
    let login = |mode: AuthMode, username: &str, secret: &str, namespace: &str, database: &str| RemoteLogin {
        url: format!("ws://127.0.0.1:{port}"),
        mode,
        namespace: namespace.into(),
        database: database.into(),
        username: username.into(),
        secret: secret.into(),
        access: String::new(),
        params: "{}".into(),
    };
    let mut root = ServerSession::remote(login(AuthMode::Root, "root_admin", "remote-test-password-123", "", "")).await.unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    root.create_database("a".into()).await.unwrap();
    root.save_project(None, Project::new("Casa").unwrap()).await.unwrap();
    root.connection().query("DEFINE USER brief ON DATABASE PASSWORD 'brief-pass-123' ROLES EDITOR DURATION FOR SESSION 2s;").await.unwrap().check().unwrap();

    let mut session = ServerSession::remote(login(AuthMode::Database, "brief", "brief-pass-123", "obra", "a")).await.unwrap();
    let budget = session.budget("Casa").await.unwrap();
    tokio::time::sleep(Duration::from_millis(3_100)).await;

    // Both sessions ended on the server.
    let ended = session.refresh_projects().await.err().unwrap();
    assert!(ended.expired(), "the user is told the session expired: {ended}");
    let ended = budget.load().await.err().unwrap();
    assert!(ended.expired(), "{ended}");

    // Each signs in again and the same call goes through.
    assert!(session.renew().await);
    session.refresh_projects().await.unwrap();
    assert_eq!(session.projects.len(), 1);
    let credentials = session.credentials();
    let loaded = renewing(credentials.as_ref(), budget.connection(), || budget.load()).await;
    assert!(loaded.is_ok(), "the open budget works again: {:?}", loaded.err().map(|e| e.to_string()));

    // Without what the user typed (a local space) nothing is retried: the error stands.
    tokio::time::sleep(Duration::from_millis(3_100)).await;
    let alone = renewing(None, budget.connection(), || budget.load()).await;
    assert!(alone.as_ref().is_err_and(|error| error.expired()), "{:?}", alone.err().map(|e| e.to_string()));
    server.stop().unwrap();
}

/// An Owner manages users from Metra: database users with a role (they see every project) and
/// project users, who see or edit only the projects listed for them, enforced by the server's
/// table permissions (`members.surql`), not by Metra hiding things.
#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn owners_manage_users_and_project_users_reach_only_their_projects() {
    use super::super::Role;
    use crate::conexion::hosting::{HostOptions, HostedServer};
    use metra_core::comun::RecordId;
    use metra_core::presupuesto::{BudgetChange, ItemKind};
    use std::net::{Ipv4Addr, TcpListener};

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let server = HostedServer::start(HostOptions {
        path: crate::comun::test_path("users.server"),
        create: true,
        port,
        username: "root_admin".into(),
        password: "remote-test-password-123".into(),
        network: false,
    })
    .await
    .unwrap();
    let login = |mode: AuthMode, username: &str, secret: &str| RemoteLogin {
        url: format!("ws://127.0.0.1:{port}"),
        mode,
        namespace: if mode == AuthMode::Root { String::new() } else { "obra".into() },
        database: if mode == AuthMode::Root { String::new() } else { "a".into() },
        username: username.into(),
        secret: secret.into(),
        access: String::new(),
        params: "{}".into(),
    };
    let mut root = ServerSession::remote(login(AuthMode::Root, "root_admin", "remote-test-password-123")).await.unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    root.create_database("a".into()).await.unwrap();
    for name in ["Casa", "Colegio", "Oficina"] {
        root.save_project(None, Project::new(name).unwrap()).await.unwrap();
    }
    let partida = |name: &str| BudgetChange::SaveItem { id: None, parent: None, kind: ItemKind::Item, code: None, name: name.into(), unit: "m2".into(), productivity: 1. };
    root.budget("Casa").await.unwrap().apply(partida("Muro")).await.unwrap();
    root.budget("Oficina").await.unwrap().apply(partida("Piso")).await.unwrap();
    assert!(root.can_manage_users, "the root user of the server is an Owner");

    // Database users: created, listed, their role changed keeping the password.
    assert_eq!(SessionError::from(root.save_database_user("ana perez", "ana-pass-123", Role::Editor, true).await.err().unwrap()), t!("users.bad_name"));
    assert_eq!(SessionError::from(root.save_database_user("ana", "corta", Role::Editor, true).await.err().unwrap()), t!("users.short_password"));
    root.save_database_user("ana", "ana-pass-123", Role::Editor, true).await.unwrap();
    root.save_database_user("jefe", "jefe-pass-123", Role::Owner, true).await.unwrap();
    assert_eq!(SessionError::from(root.save_database_user("ana", "otra-pass-123", Role::Viewer, true).await.err().unwrap()), t!("users.exists"));
    let users = root.database_users().await.unwrap();
    let roles: Vec<(&str, Role)> = users.iter().map(|user| (user.name.as_str(), user.role)).collect();
    assert_eq!(roles, [("ana", Role::Editor), ("jefe", Role::Owner)]);
    let editor = ServerSession::remote(login(AuthMode::Database, "ana", "ana-pass-123")).await.unwrap();
    assert!(!editor.read_only && !editor.can_manage_users);
    assert_eq!(SessionError::from(editor.database_users().await.err().unwrap()), t!("users.not_owner"));
    root.save_database_user("ana", "", Role::Viewer, false).await.unwrap();
    let viewer = ServerSession::remote(login(AuthMode::Database, "ana", "ana-pass-123")).await.unwrap();
    assert!(viewer.read_only, "the new role, the same password");
    let jefe = ServerSession::remote(login(AuthMode::Database, "jefe", "jefe-pass-123")).await.unwrap();
    assert!(jefe.can_manage_users, "a database Owner manages its users");
    assert_eq!(SessionError::from(jefe.remove_database_user("jefe").await.err().unwrap()), t!("users.not_yourself"));
    jefe.remove_database_user("ana").await.unwrap();
    assert!(ServerSession::remote(login(AuthMode::Database, "ana", "ana-pass-123")).await.is_err(), "removed: cannot enter");

    // Project users: Luis edits Casa and only sees Colegio; Oficina does not exist for him.
    assert!(root.project_members().await.unwrap().is_empty());
    assert_eq!(root.project_names().await.unwrap(), ["Casa", "Colegio", "Oficina"]);
    jefe.save_project_member("luis", "luis-pass-123", &["Colegio".into()], &["Casa".into()], true).await.unwrap();
    let members = root.project_members().await.unwrap();
    assert_eq!(members.len(), 1);
    let (mut sees, edits) = (members[0].sees.clone(), members[0].edits.clone());
    sees.sort();
    assert_eq!((sees, edits), (vec!["Casa".to_string(), "Colegio".into()], vec!["Casa".to_string()]));

    let mut luis = ServerSession::remote(login(AuthMode::Member, "luis", "luis-pass-123")).await.unwrap();
    let mut seen: Vec<String> = luis.projects.iter().map(|p| p.name.clone()).collect();
    seen.sort();
    assert_eq!(seen, ["Casa", "Colegio"], "the server lists only his projects");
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
    // The fórmula polinómica: the shared indices, the input's IU, Casa's settings and grouping.
    let indices = metra_core::presupuesto::formula::indices::parse_indices("Mes,Código,Descripción,1\n2025-03,47,Mano de obra,500\n").unwrap();
    casa.import_indices(indices.import).await.unwrap();
    let operario = snapshot.inputs[0].id.clone();
    let indexed = casa.apply(BudgetChange::SetInputIndices(vec![metra_core::presupuesto::formula::InputIndex { input: operario, index: Some("47".into()) }])).await.unwrap();
    assert_eq!(indexed.inputs[0].index.as_deref(), Some("47"));
    casa.save_formula_settings(Some(1), Some("2025-03".into())).await.unwrap();
    let grouping = vec![metra_core::presupuesto::formula::MonomialRow { symbol: "J".into(), codes: vec!["47".into()] }];
    let formula = casa.save_formula(grouping.clone()).await.unwrap();
    assert_eq!((formula.base_value("47"), formula.monomials), (Some(500.), grouping));
    casa.apply(BudgetChange::DeleteItem(viga)).await.unwrap();
    let left = casa.apply(BudgetChange::DeleteItem(muro)).await.unwrap();
    assert!(left.items.is_empty() && left.acus.is_empty());
    let casa_as_root = root.budget("Casa").await.unwrap().load().await.unwrap();
    assert!(casa_as_root.items.is_empty() && casa_as_root.acus.is_empty(), "really deleted, ACU rows too");

    // Colegio: seen, not changed. Oficina: not there. Projects: neither created nor deleted.
    let colegio = luis.budget("Colegio").await.unwrap();
    assert!(colegio.is_read_only());
    assert!(matches!(colegio.apply(partida("Muro")).await.err(), Some(metra_core::comun::DbError::Rule(metra_core::comun::Rule::ReadOnly))));
    assert_eq!(colegio.formula().await.unwrap().indices.len(), 1, "the indices are read from any project");
    assert!(colegio.save_formula(Vec::new()).await.is_err());
    assert!(luis.budget("Oficina").await.is_err(), "another project is out of reach");
    assert_eq!(luis.save_project(None, Project::new("Nuevo").unwrap()).await.err().unwrap(), t!("session.member_cannot_create"));
    assert_eq!(luis.remove_project("Casa").await.err().unwrap(), t!("session.member_cannot_delete"));
    assert_eq!(luis.save_project(Some("Colegio".into()), Project::new("Colegio 2").unwrap()).await.err().unwrap(), t!("session.read_only_project"));
    // Around Metra, straight to the server: nothing beyond his projects.
    let mut response = luis.connection().query("SELECT VALUE name FROM project_item; SELECT VALUE name FROM projects WHERE name = 'Oficina';").await.unwrap();
    assert!(response.take::<Vec<String>>(0).unwrap().is_empty() && response.take::<Vec<String>>(1).unwrap().is_empty());
    luis.connection().query("DELETE projects; DELETE project_item;").await.unwrap();
    root.refresh_projects().await.unwrap();
    assert_eq!(root.projects.len(), 3, "his deletes are skipped by the server");
    assert_eq!(root.budget("Oficina").await.unwrap().load().await.unwrap().items.len(), 1);

    // A new password replaces the old one; «Preparar» keeps the permissions; removed, he is out.
    root.save_project_member("luis", "luis-nueva-123", &[], &["Casa".into()], false).await.unwrap();
    assert!(ServerSession::remote(login(AuthMode::Member, "luis", "luis-pass-123")).await.is_err());
    root.initialize().await.unwrap();
    let luis = ServerSession::remote(login(AuthMode::Member, "luis", "luis-nueva-123")).await.unwrap();
    assert_eq!(luis.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Casa"], "now only Casa");
    assert_eq!(SessionError::from(root.save_project_member("nadie", "nadie-pass-123", &[], &[], false).await.err().unwrap()), t!("users.gone"));
    root.remove_project_member("luis").await.unwrap();
    assert!(ServerSession::remote(login(AuthMode::Member, "luis", "luis-nueva-123")).await.is_err());
    server.stop().unwrap();
}

/// What the table permissions cost a project user: each row read checks `$auth.sees`. A
/// thousand partidas loaded and one changed, as root (no checks) and as a project user.
#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn project_users_load_a_thousand_rows() {
    use super::super::Role;
    use crate::conexion::hosting::{HostOptions, HostedServer};
    use metra_core::presupuesto::{BudgetChange, ImportMode, reportes::sheet};
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::{Duration, Instant};

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let server = HostedServer::start(HostOptions {
        path: crate::comun::test_path("members_scale.server"),
        create: true,
        port,
        username: "root_admin".into(),
        password: "remote-test-password-123".into(),
        network: false,
    })
    .await
    .unwrap();
    let login = |mode: AuthMode, username: &str, secret: &str| RemoteLogin {
        url: format!("ws://127.0.0.1:{port}"),
        mode,
        namespace: if mode == AuthMode::Root { String::new() } else { "obra".into() },
        database: if mode == AuthMode::Root { String::new() } else { "a".into() },
        username: username.into(),
        secret: secret.into(),
        access: String::new(),
        params: "{}".into(),
    };
    let mut root = ServerSession::remote(login(AuthMode::Root, "root_admin", "remote-test-password-123")).await.unwrap();
    root.create_namespace("obra".into()).await.unwrap();
    root.create_database("a".into()).await.unwrap();
    root.save_project(None, Project::new("Grande").unwrap()).await.unwrap();
    root.save_project(None, Project::new("Otra").unwrap()).await.unwrap();
    let mut csv = String::from("Item,Partida,Unidad,Metrado\n");
    for title in 1..=20 {
        csv.push_str(&format!("{title},Título {title},,\n"));
        for item in 1..=50 {
            csv.push_str(&format!("{title}.{item},Partida {title}.{item},m2,{item}.5\n"));
        }
    }
    let rows = sheet::parse_csv(&csv).unwrap();
    for project in ["Grande", "Otra"] {
        root.budget(project).await.unwrap().apply(BudgetChange::Import { rows: rows.clone(), mode: ImportMode::Update }).await.unwrap();
    }
    root.save_database_user("unused", "unused-pass-123", Role::Viewer, true).await.unwrap();
    root.save_project_member("luis", "luis-pass-123", &[], &["Grande".into()], true).await.unwrap();
    let luis = ServerSession::remote(login(AuthMode::Member, "luis", "luis-pass-123")).await.unwrap();

    let median = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() / 2]
    };
    for (who, session) in [("root", &root), ("project user", &luis)] {
        let repo = session.budget("Grande").await.unwrap();
        let mut loads = Vec::new();
        let mut items = 0;
        for _ in 0..5 {
            let started = Instant::now();
            items = repo.load().await.unwrap().items.len();
            loads.push(started.elapsed());
        }
        let snapshot = repo.load().await.unwrap();
        let row = snapshot.items.iter().find(|item| item.code == "10.25").unwrap();
        let mut saves = Vec::new();
        for round in 0..5 {
            let started = Instant::now();
            repo.apply_to(
                &snapshot,
                BudgetChange::SaveItem {
                    id: Some(row.id.clone()),
                    parent: row.parent.clone(),
                    kind: metra_core::presupuesto::ItemKind::Item,
                    code: None,
                    name: format!("Partida cambiada {round}"),
                    unit: "m2".into(),
                    productivity: 1.,
                },
            )
            .await
            .unwrap();
            saves.push(started.elapsed());
        }
        eprintln!("{who}: load {items} rows {:?}, save one {:?}", median(loads), median(saves));
    }
    server.stop().unwrap();
}
