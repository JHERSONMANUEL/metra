//! Inicio (Home) in a headless window (GPUI's test platform: nothing reaches the screen), with
//! its settings in a temporary folder (`METRA_CONFIG_PATH`) instead of the user's: the settings
//! page with the error log and updates, a remembered sign-in, and that leaving closes the database.

use std::{sync::Arc, time::Duration};

use gpui_kit::{AnyWindowHandle, AppContext, Context, Entity, Window, base::Root};
use gpui_kit::{TestAppContext, WindowHandle};
use metra_conexion::proyecto::Project;

use super::{Home, Page, updates::UpdateState};
use crate::{comun::wait_on_exit, conexion::server::ServerSession, inicio::update};
use metra_conexion::conexion::{AuthMode, RemoteLogin};

/// Every test of this file uses the same temporary settings folder: the variable is the
/// process's, so they must not point it at different places.
fn temporary_settings() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        let folder = crate::comun::test_path("home_settings");
        std::fs::create_dir_all(&folder).unwrap();
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::set_var("METRA_CONFIG_PATH", folder.join("config.json")) };
    });
}

#[derive(Clone, Copy)]
pub(crate) struct View(WindowHandle<Root>);

impl View {
    pub(crate) fn any(self) -> AnyWindowHandle {
        self.0.into()
    }

    pub(crate) fn home(self, cx: &mut TestAppContext) -> Entity<Home> {
        self.0.read_with(cx, |root, _| root.view().clone().downcast::<Home>().unwrap()).unwrap()
    }

    pub(crate) fn update<R>(self, cx: &mut TestAppContext, f: impl FnOnce(&mut Home, &mut Window, &mut Context<Home>) -> R) -> R {
        let home = self.home(cx);
        cx.update_window(self.any(), |_, window, cx| home.update(cx, |home, cx| f(home, window, cx))).unwrap()
    }

    /// A frame: panics if the page cannot be drawn.
    pub(crate) fn draw(self, cx: &mut TestAppContext) {
        cx.update_window(self.any(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
}

pub(crate) fn open(cx: &mut TestAppContext, runtime: Arc<tokio::runtime::Runtime>) -> View {
    temporary_settings();
    // The page's work runs on tokio and comes back to GPUI: let its executor wait for it.
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let window = cx.add_window(move |window, cx| {
        let view = cx.new(|cx| Home::new(runtime, window, cx));
        Root::new(view, window, cx)
    });
    View(window)
}

/// Waits for the page's work on tokio (a check of the channel) to come back. Windows takes about
/// 2 s to refuse a connection to a closed port, more while the other tests run: allow 10 s.
pub(crate) fn settle(cx: &mut TestAppContext, view: View, done: impl Fn(&Home) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        cx.run_until_parked();
        let home = view.home(cx);
        if home.read_with(cx, |home, _| done(home)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the page did not finish its work");
}

#[gpui_kit::test]
fn settings_show_the_error_log_and_the_updates(cx: &mut TestAppContext) {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let view = open(cx, runtime);
    view.update(cx, |home, _, cx| {
        home.page = Page::Settings;
        cx.notify();
    });
    view.draw(cx);

    // The default channel points to GitHub Releases.
    assert_eq!(update::channel().as_deref(), Some(update::DEFAULT_CHANNEL));

    // Without a channel it asks for one.
    view.update(cx, |home, window, cx| {
        home.updates.channel.update(cx, |field, cx| field.set_value("", window, cx));
        home.check_updates(false, cx);
    });
    let asked = view.home(cx).read_with(cx, |home, _| match &home.updates.state {
        UpdateState::Failed(message) => message.clone(),
        _ => String::new(),
    });
    assert_eq!(asked, rust_i18n::t!("settings.no_channel"));
    view.draw(cx);

    // A plain-http channel on another machine is saved but refused.
    view.update(cx, |home, window, cx| {
        home.updates.channel.update(cx, |field, cx| field.set_value("http://metra.example/latest.json", window, cx));
        home.check_updates(false, cx);
    });
    settle(cx, view, |home| !matches!(home.updates.state, UpdateState::Checking));
    let refused = view.home(cx).read_with(cx, |home, _| matches!(&home.updates.state, UpdateState::Failed(message) if message.contains("https")));
    assert!(refused, "only https is accepted");
    assert_eq!(update::channel().as_deref(), Some("http://metra.example/latest.json"), "the channel is remembered");
    view.draw(cx);

    // A newer version shows how to install it, and the restart once installed.
    view.update(cx, |home, _, cx| {
        home.updates.state =
            UpdateState::Available(update::Release { version: "9.0.0".into(), url: "https://metra.example/metra.exe".into(), sha256: "0".repeat(64), notes: "Copiar y pegar partidas".into() });
        cx.notify();
    });
    view.draw(cx);
    view.update(cx, |home, _, cx| {
        home.updates.state = UpdateState::Installed("9.0.0".into());
        cx.notify();
    });
    view.draw(cx);
}

#[gpui_kit::test]
fn closing_the_window_closes_the_database(cx: &mut TestAppContext) {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let path = crate::comun::test_path("home_close.server");
    let session = runtime.block_on(async {
        let mut session = ServerSession::local(path.clone(), true).await.unwrap();
        session.create_namespace("test".into()).await.unwrap();
        session.create_database("test".into()).await.unwrap();
        session.save_project(None, Project::new("Obra abierta").unwrap()).await.unwrap();
        session
    });
    let view = open(cx, runtime.clone());
    view.update(cx, |home, _, cx| {
        home.session = Some(session);
        home.page = Page::Overview;
        cx.notify();
    });
    view.draw(cx);

    // As the X does it; then what `main` does once the windows are gone.
    cx.update_window(view.any(), |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    wait_on_exit(&runtime, Duration::from_secs(10));

    // Closed properly: the folder opens again at once, with the project in it.
    runtime.block_on(async {
        let mut reopened = ServerSession::local(path, false).await.unwrap();
        reopened.select_namespace("test".into()).await.unwrap();
        reopened.select_database("test".into()).await.unwrap();
        assert!(reopened.read_project("Obra abierta").await.is_ok());
    });
}

/// A sign-in the user chose to remember: the box starts ticked, Settings offers to forget it,
/// and forgetting deletes the encrypted file.
#[cfg(windows)]
#[gpui_kit::test]
fn a_remembered_sign_in_can_be_forgotten_from_settings(cx: &mut TestAppContext) {
    use crate::conexion::remembered;

    temporary_settings();
    // A port nothing listens on: connecting fails at once.
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{port}");
    remembered::save(&RemoteLogin {
        url: url.clone(),
        mode: AuthMode::Token,
        namespace: String::new(),
        database: String::new(),
        username: String::new(),
        secret: "metra-private-test-token".into(),
        access: String::new(),
        params: "{}".into(),
        replica_dir: None,
    })
    .unwrap();
    let view = open(cx, Arc::new(tokio::runtime::Runtime::new().unwrap()));
    let (remember, remembered) = view.home(cx).read_with(cx, |home, _| (home.remember, home.remembered));
    assert!(remember && remembered, "the box starts as the user left it");
    for page in [Page::Remote, Page::Settings] {
        view.update(cx, |home, _, cx| {
            home.settings_section = super::settings::Section::Servers;
            home.page = page;
            home.auth = AuthMode::Token;
            cx.notify();
        });
        view.draw(cx);
    }

    // «Continuar» on that server signs in with it instead of showing the form.
    view.update(cx, |home, _, cx| {
        home.page = Page::Overview;
        home.saved = Some(crate::comun::config::Config { mode: Some("remote".into()), url: Some(url.clone()), ..Default::default() });
        home.connect_saved(cx);
    });
    let (page, busy) = view.home(cx).read_with(cx, |home, _| (home.page, home.status.busy));
    assert!(page != Page::Remote && busy, "it connects by itself");
    settle(cx, view, |home| !home.status.busy);
    assert!(view.home(cx).read_with(cx, |home, _| home.status.error), "nothing listens there: told, not hung");

    view.update(cx, |home, _, cx| home.forget_login(cx));
    assert!(!remembered::exists() && remembered::load().is_none(), "the file is gone");
    let (remember, remembered) = view.home(cx).read_with(cx, |home, _| (home.remember, home.remembered));
    assert!(!remember && !remembered);
    view.draw(cx);
}

/// The way in, page by page: the connection choices (with «Continuar» once there is a last
/// place), the list where one click opens a project, its summary, «Editar datos» back to the
/// summary on save and on cancel, and the catalogs next to Proyectos.
#[gpui_kit::test]
fn the_way_in_from_the_list_to_the_project_and_the_catalogs(cx: &mut TestAppContext) {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let path = crate::comun::test_path("home_way_in.server");
    let session = runtime.block_on(async {
        let mut session = ServerSession::local(path.clone(), true).await.unwrap();
        session.create_namespace("test".into()).await.unwrap();
        session.create_database("obras".into()).await.unwrap();
        let mut project = Project::new("Colegio").unwrap();
        project.client = Some("Municipalidad".into());
        project.term_days = Some(120);
        session.save_project(None, project).await.unwrap();
        session
    });
    let view = open(cx, runtime);
    view.update(cx, |home, _, cx| {
        home.saved = Some(crate::comun::config::Config { mode: Some("local".into()), path: Some(path.display().to_string()), database: "obras".into(), ..Default::default() });
        cx.notify();
    });
    assert!(view.home(cx).read_with(cx, |home, _| home.page == Page::Welcome && home.saved_place().is_some_and(|place| place.ends_with("· obras"))));
    view.draw(cx);

    view.update(cx, |home, _, cx| {
        home.session = Some(session);
        cx.notify();
    });
    view.draw(cx);
    view.update(cx, |home, window, cx| home.open_project("Colegio".into(), false, window, cx));
    settle(cx, view, |home| !home.status.busy);
    let (page, client) = view.home(cx).read_with(cx, |home, _| (home.page, home.project_editor.as_ref().and_then(|editor| editor.saved.as_ref()).and_then(|p| p.client.clone())));
    assert!(page == Page::ProjectHome && client.as_deref() == Some("Municipalidad"), "one click opens its summary");
    view.draw(cx);

    // Cancel puts back what was saved, in the summary.
    view.update(cx, |home, window, cx| {
        home.edit_open_project(window, cx);
        let editor = home.project_editor.as_ref().unwrap();
        editor.client.update(cx, |field, cx| field.set_value("Otro", window, cx));
    });
    view.draw(cx);
    view.update(cx, |home, window, cx| home.cancel_project_form(window, cx));
    let (page, typed) = view.home(cx).read_with(cx, |home, cx| (home.page, home.project_editor.as_ref().unwrap().client.read(cx).value().to_string()));
    assert!(page == Page::ProjectHome && typed == "Municipalidad");

    // Saving goes back to the summary, which shows what was saved.
    view.update(cx, |home, window, cx| {
        home.edit_open_project(window, cx);
        let editor = home.project_editor.as_ref().unwrap();
        editor.client.update(cx, |field, cx| field.set_value("Gobierno regional", window, cx));
        home.save_project_form(cx);
    });
    settle(cx, view, |home| !home.status.busy);
    let (page, client, error) =
        view.home(cx).read_with(cx, |home, _| (home.page, home.project_editor.as_ref().and_then(|editor| editor.saved.as_ref()).and_then(|p| p.client.clone()), home.status.error));
    assert!(!error && page == Page::ProjectHome && client.as_deref() == Some("Gobierno regional"));
    view.draw(cx);

    view.update(cx, |home, _, cx| home.navigate(Page::Catalogs, cx));
    settle(cx, view, |home| !home.status.busy);
    assert!(view.home(cx).read_with(cx, |home, _| !home.status.error && home.page == Page::Catalogs && home.open_project_name().is_some()), "the project stays open");
    view.draw(cx);

    // The trail's Proyectos menu leads to the catalogs and to each project of the list.
    view.home(cx).read_with(cx, |home, _| {
        let menu = home.projects_menu();
        assert!(matches!(menu.first(), Some((_, _, super::Jump::Page(Page::Catalogs)))));
        assert!(menu.iter().any(|(_, _, jump)| matches!(jump, super::Jump::Project(name) if name == "Colegio")));
    });

    // The logo opens Inicio: connected, its tiles go back to the open project.
    view.update(cx, |home, _, cx| home.navigate(Page::Welcome, cx));
    assert!(view.home(cx).read_with(cx, |home, _| home.page == Page::Welcome && home.open_project_name() == Some("Colegio")));
    view.draw(cx);

    // The quick search finds a project by its name, whatever the case (the same in either
    // language).
    view.update(cx, |home, window, cx| {
        home.toggle_palette(window, cx);
        let query = home.palette.as_ref().unwrap().0.read(cx).query.clone();
        query.update(cx, |field, cx| field.set_value("COLEGIO", window, cx));
    });
    view.draw(cx);
    view.update(cx, |home, window, cx| home.run_selected(window, cx));
    settle(cx, view, |home| !home.status.busy);
    assert!(view.home(cx).read_with(cx, |home, _| home.palette.is_none() && home.page == Page::ProjectHome));
    view.draw(cx);

    // The connection's pages, under their tabs.
    for page in [Page::Database, Page::Local, Page::Remote] {
        view.update(cx, |home, _, cx| home.navigate(page, cx));
        view.draw(cx);
    }
    // The server's administration, in Ajustes › Servidores.
    view.update(cx, |home, _, cx| {
        home.settings_section = super::settings::Section::Servers;
        home.navigate(Page::Settings, cx);
    });
    view.draw(cx);
}

#[gpui_kit::test]
fn sidebar_renders_expanded_and_collapsed_across_sections(cx: &mut TestAppContext) {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    let path = crate::comun::test_path("home_sidebar.turso");
    let session = runtime.block_on(async {
        let mut session = ServerSession::local(path, true).await.unwrap();
        session.create_namespace("grupo_norte".into()).await.unwrap();
        session.create_database("obras_2026".into()).await.unwrap();
        session.save_project(None, Project::new("Puente Sur").unwrap()).await.unwrap();
        session
    });
    let view = open(cx, runtime);
    view.update(cx, |home, _, cx| {
        home.session = Some(session);
        home.page = Page::Overview;
        cx.notify();
    });

    for collapsed in [false, true] {
        for side in [super::Side::Namespaces, super::Side::Databases, super::Side::Projects] {
            view.update(cx, |home, _, cx| {
                home.sidebar_collapsed = collapsed;
                home.show_side(side, cx);
            });
            view.draw(cx);
        }
    }
}
