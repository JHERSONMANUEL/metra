use super::registry::{self, ServerEntry, ServerProfile};
use super::*;
use metra_core::proyecto::Project;

fn options() -> HostOptions {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    HostOptions { path: crate::comun::test_path("host.server"), create: true, port, username: "test_admin".into(), password: "local-test-password-123".into(), network: false }
}

#[tokio::test]
async fn occupied_port_is_reported_without_starting_another_process() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut options = options();
    options.port = listener.local_addr().unwrap().port();
    let port = options.port;
    let error = HostedServer::start(options).await.err().unwrap();
    assert_eq!(error, t!("host.port_busy", port = port));
}

#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn refreshing_registry_keeps_stop_on_exit_server_running() {
    let options = options();
    let registry_path = options.path.with_extension("registry.json");
    let profile = ServerProfile::new("Refresh test".into(), &options, false);
    let entry = ServerEntry::start(profile, options).await.unwrap();
    let original_host = entry.host.as_ref().unwrap().clone();
    let mut entries = vec![entry];
    registry::save_to(&registry_path, &entries).unwrap();

    for _ in 0..2 {
        entries = registry::load_from_reusing(&registry_path, &entries).unwrap();
        let host = entries[0].host.as_ref().unwrap();
        assert!(Arc::ptr_eq(&original_host, host));
        assert!(host.is_running().unwrap());
        assert!(host.connect().await.is_ok());
    }

    drop(entries);
    let identity = original_host.identity.clone();
    drop(original_host);
    assert!(!identity.is_running().unwrap());
    let _ = std::fs::remove_file(registry_path);
}

#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn managed_server_preserves_data_across_stop_and_restart() {
    let mut initial = options();
    initial.password.clear();
    let mut restart = HostOptions { path: initial.path.clone(), create: false, port: initial.port, username: initial.username.clone(), password: initial.password.clone(), network: false };
    let server = HostedServer::start(initial).await.unwrap();
    let mut session = server.connect().await.unwrap();
    session.create_namespace("workspace".into()).await.unwrap();
    session.create_database("projects".into()).await.unwrap();
    assert!(server.owns_session(&session));
    let key = metra_core::conexion::access_key::ConnectionKey::decode(&server.connection_key().unwrap()).unwrap();
    restart.password = server.connection_key().unwrap();
    assert!(server.is_running().unwrap());
    assert_eq!(session.database.as_deref(), Some("projects"));
    session.save_project(None, Project::new("Persistent project").unwrap()).await.unwrap();
    drop(session);
    // Disconnecting the app must not terminate the independent server process.
    assert!(server.is_running().unwrap());
    let remote = ServerSession::remote(RemoteLogin {
        url: key.url,
        mode: AuthMode::Key,
        username: String::new(),
        secret: key.key,
        namespace: String::new(),
        database: String::new(),
        access: String::new(),
        params: "{}".into(),
    })
    .await
    .unwrap();
    assert!(server.owns_session(&remote));
    assert!(remote.namespaces.contains(&"workspace".to_string()));
    drop(remote);
    let local_options = options();
    let mut independent = ServerSession::local(local_options.path, true).await.unwrap();
    independent.create_namespace("independent".into()).await.unwrap();
    independent.create_database("local".into()).await.unwrap();
    assert!(!server.owns_session(&independent));
    server.stop().unwrap();
    assert!(!server.is_running().unwrap());
    independent.save_project(None, Project::new("Independent local project").unwrap()).await.unwrap();
    let restarted = HostedServer::start(restart).await.unwrap();
    let mut session = restarted.connect().await.unwrap();
    assert!(restarted.owns_session(&session));
    session.select_namespace("workspace".into()).await.unwrap();
    session.select_database("projects".into()).await.unwrap();
    assert_eq!(session.read_project("Persistent project").await.unwrap().name, "Persistent project");
    drop(session);
    restarted.stop().unwrap();
    assert!(!restarted.is_running().unwrap());
}

#[tokio::test]
#[ignore = "requires the SurrealDB CLI installed locally"]
async fn two_managed_servers_survive_app_state_reload_and_stop_independently() {
    let first_options = options();
    let second_options = options();
    let first_profile = ServerProfile::new("Primero".into(), &first_options, true);
    let second_profile = ServerProfile::new("Segundo".into(), &second_options, true);
    let first = ServerEntry::start(first_profile, first_options).await.unwrap();
    let second = ServerEntry::start(second_profile, second_options).await.unwrap();
    let mut first_session = first.host.as_ref().unwrap().connect().await.unwrap();
    let mut second_session = second.host.as_ref().unwrap().connect().await.unwrap();
    first_session.create_namespace("first_space".into()).await.unwrap();
    first_session.create_database("projects".into()).await.unwrap();
    second_session.create_namespace("second_space".into()).await.unwrap();
    second_session.create_database("projects".into()).await.unwrap();
    first_session.save_project(None, Project::new("Datos del primero").unwrap()).await.unwrap();
    second_session.save_project(None, Project::new("Datos del segundo").unwrap()).await.unwrap();

    let registry_path = crate::comun::test_path("servers.json");
    registry::save_to(&registry_path, &[first.clone(), second.clone()]).unwrap();
    first.host.as_ref().unwrap().keep_running_on_exit(true);
    second.host.as_ref().unwrap().keep_running_on_exit(true);
    drop(first_session);
    drop(second_session);
    drop(first);
    drop(second);

    // This models closing Metra: fresh entries must recover their process identities and keys.
    let mut recovered = registry::load_from(&registry_path).unwrap();
    assert_eq!(recovered.len(), 2);
    assert!(recovered.iter().all(ServerEntry::is_running));
    let first_index = recovered.iter().position(|entry| entry.profile.name == "Primero").unwrap();
    let second_index = recovered.iter().position(|entry| entry.profile.name == "Segundo").unwrap();
    let mut first_session = recovered[first_index].host.as_ref().unwrap().connect().await.unwrap();
    first_session.select_namespace("first_space".into()).await.unwrap();
    first_session.select_database("projects".into()).await.unwrap();
    let mut second_session = recovered[second_index].host.as_ref().unwrap().connect().await.unwrap();
    second_session.select_namespace("second_space".into()).await.unwrap();
    second_session.select_database("projects".into()).await.unwrap();
    assert_eq!(first_session.read_project("Datos del primero").await.unwrap().name, "Datos del primero");
    assert_eq!(second_session.read_project("Datos del segundo").await.unwrap().name, "Datos del segundo");

    recovered[first_index].host.as_ref().unwrap().stop().unwrap();
    recovered[first_index].stopped();
    assert!(!recovered[first_index].is_running());
    assert!(recovered[second_index].is_running());
    second_session.save_project(None, Project::new("Segundo sigue activo").unwrap()).await.unwrap();
    recovered[second_index].host.as_ref().unwrap().stop().unwrap();
    recovered[second_index].stopped();
    drop(first_session);
    drop(second_session);
    let _ = std::fs::remove_file(registry_path);
}
