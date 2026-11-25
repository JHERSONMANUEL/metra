//! The first window (`Home`): its frame and navigation, settings and updates. Its other screens
//! live with their module: connections, servers and users in `conexion::vista`, the projects
//! and the project's menu in `menu_proyecto`. All are `impl Home` blocks.
//!
//! Here: the pages and navigation; `session`: connecting and signing in; `commands`: what is
//! asked of the server; `layout`: the frame; `palette`: Ctrl+K; `settings`, `appearance`,
//! `update`/`updates` and `welcome`: their screens.

mod ai_settings;
mod appearance;
mod commands;
pub(crate) mod layout;
mod palette;
mod session;
pub(crate) mod settings;
#[cfg(test)]
pub(crate) mod tests;
pub mod update;
pub(crate) mod updates;
mod welcome;

use rust_i18n::t;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;

use crate::comun::on_tokio;
use crate::conexion::vista::{hosting, users};
use crate::conexion::{
    config::{self, Config},
    error::SessionError,
    hosting::registry::{self, ServerEntry},
    remembered,
    server::ServerSession,
};
use crate::menu_proyecto::projects;
use bix_core::conexion::{AuthMode, Expiry, RemoteLogin};

pub(crate) use commands::{Command, CreateForm};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    /// «Inicio», the page BIX opens on and its logo opens: BIX in a few words and the way in.
    Welcome,
    /// «Configurar base de datos»: the three ways to work and, aside, the servers' administration.
    Database,
    /// The projects of the database (not connected: how to connect).
    Overview,
    Local,
    Remote,
    Hosting,
    Project,
    ProjectHome,
    Settings,
    Budget,
    /// The cronograma of the open project's budget: a path of its own beside the budget.
    Schedule,
    Users,
    /// What every project of the database shares, opened from Proyectos.
    Catalogs,
}

impl Page {
    /// One of Conexión's pages, which share its tabs.
    pub(crate) fn is_connection(self) -> bool {
        matches!(self, Page::Database | Page::Local | Page::Remote | Page::Hosting)
    }

    /// The page fills the window and its long list scrolls on its own.
    pub(crate) fn fills(self) -> bool {
        self == Page::Catalogs
    }

    /// The budget stays loaded here: working inside the open project, or a look at Inicio.
    /// The budget stays open (one at most, the open project's): coming back to it is instant,
    /// with nothing read again. It goes when another project or connection is opened.
    fn keeps_budget(self) -> bool {
        matches!(self, Page::Welcome | Page::Overview | Page::Budget | Page::Schedule | Page::ProjectHome | Page::Project | Page::Catalogs) || self.is_visit()
    }

    /// A page looked at on the way (Ajustes, Conexión): the page it was opened from is kept,
    /// and its button, pressed again, goes back there.
    pub(crate) fn is_visit(self) -> bool {
        matches!(self, Page::Settings | Page::Users) || self.is_connection()
    }
}

/// Where a menu entry goes: a page, or a project by its name.
#[derive(Clone)]
pub(crate) enum Jump {
    Page(Page),
    Project(String),
}

pub(crate) struct Fields {
    pub(crate) url: Entity<InputState>,
    pub(crate) username: Entity<InputState>,
    pub(crate) secret: Entity<InputState>,
    pub(crate) namespace: Entity<InputState>,
    pub(crate) database: Entity<InputState>,
    pub(crate) access: Entity<InputState>,
    pub(crate) params: Entity<InputState>,
    pub(crate) resource: Entity<InputState>,
    pub(crate) connection_key: Entity<InputState>,
}

pub struct Home {
    pub(crate) runtime: Arc<tokio::runtime::Runtime>,
    pub(crate) session: Option<ServerSession>,
    pub(crate) saved: Option<Config>,
    pub(crate) page: Page,
    /// The page Ajustes or Conexión was opened from (`Page::is_visit`): where they go back to.
    pub(crate) back: Option<Page>,
    pub(crate) form: Option<CreateForm>,
    pub(crate) auth: AuthMode,
    pub(crate) fields: Fields,
    pub(crate) busy: bool,
    pub(crate) message: SharedString,
    pub(crate) error: bool,
    pub(crate) project_editor: Option<projects::ProjectEditor>,
    /// True when the project's dates/term were updated from the cronograma and the full form's
    /// input states should be rebuilt before showing it.
    pub(crate) project_editor_dirty: bool,
    pub(crate) project_query: Entity<InputState>,
    pub(crate) host_fields: hosting::HostFields,
    pub(crate) servers: Vec<ServerEntry>,
    pub(crate) servers_ready: bool,
    pub(crate) host_form: bool,
    pub(crate) host_edit: Option<String>,
    pub(crate) host_keep_running: bool,
    /// The server form shows «Opciones avanzadas» (existing folder, port, Root user).
    pub(crate) host_advanced: bool,
    pub(crate) host_path: Option<std::path::PathBuf>,
    pub(crate) host_create: bool,
    pub(crate) host_network: bool,
    pub(crate) budget: Option<Entity<crate::presupuesto::Budget>>,
    pub(crate) budget_sub: Option<Subscription>,
    pub(crate) updates: updates::Updates,
    /// Settings → IA.
    pub(crate) ai: ai_settings::AiSetup,
    pub(crate) users: users::Users,
    pub(crate) catalogs: crate::menu_proyecto::catalogs::Catalogs,
    pub(crate) optimize: crate::menu_proyecto::optimize::Optimize,
    /// The part of the settings on screen.
    pub(crate) settings_section: settings::Section,
    /// How the budget's sheet looks (Settings); given to each budget opened.
    pub(crate) sheet_style: crate::comun::estilo::sheet_style::SheetStyle,
    /// The «Recordar» box of the remote sign-in.
    pub(crate) remember: bool,
    /// A sign-in is remembered on this computer (`remembered.bin`).
    pub(crate) remembered: bool,
    /// The project opened last and its database (`config.json`): first in Proyectos.
    pub(crate) last_project: Option<config::LastProject>,
    /// The whole window's keys (Ctrl+K) arrive here when nothing inside has the focus.
    pub(crate) focus: FocusHandle,
    /// The quick search, while open.
    /// The quick search, while open, and what it asks of Home.
    pub(crate) palette: Option<(Entity<palette::Palette>, Subscription)>,
    /// What the right of Proyectos shows, chosen in its side bar.
    pub(crate) side: Side,
    /// What the namespace and database lists of the side bar are filtered by.
    pub(crate) side_query: Entity<InputState>,
    /// BIX Conversiones is open as a plugin (`menu_proyecto::plugin`): one at a time.
    pub(crate) plugin_open: bool,
}

/// What the right of Proyectos shows: the side bar chooses it.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Side {
    #[default]
    Projects,
    Namespaces,
    Databases,
}

impl Home {
    pub fn new(runtime: Arc<tokio::runtime::Runtime>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut saved = config::read_config();
        let sheet_style = saved.as_ref().map(|config| config.sheet_style).unwrap_or_default();
        // Every screen that lists the budget's tree reads it from here.
        cx.set_global(sheet_style);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        if let Some(config) = saved.as_mut() {
            config.password = None;
        }
        let input = |value: String, placeholder: String, masked: bool, cx: &mut Context<Self>, window: &mut Window| {
            cx.new(|cx| InputState::new(window, cx).default_value(value).placeholder(placeholder).masked(masked))
        };
        let profile = saved.clone().unwrap_or_default();
        let last_project = profile.last_project.clone();
        let host_profile = config::read_host_config().unwrap_or_else(|| profile.clone());
        let host_fields = hosting::HostFields::new(&host_profile, window, cx);
        let host_path = host_profile.hosted.then(|| host_profile.path.as_ref().map(std::path::PathBuf::from)).flatten();
        let project_query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("home.search_projects")));
        let side_query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("side.search")));
        // The lists filter while typing: only this entity is drawn again.
        cx.subscribe(&side_query, |_, _, event: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let fields = Fields {
            url: input(profile.url.unwrap_or_else(|| "ws://127.0.0.1:8000".into()), "wss://servidor:8000".into(), false, cx, window),
            username: input(profile.username.unwrap_or_default(), t!("home.username").to_string(), false, cx, window),
            secret: input(String::new(), t!("home.password_or_token").to_string(), true, cx, window),
            namespace: input(profile.namespace, t!("connections.access_namespace").to_string(), false, cx, window),
            database: input(profile.database, t!("connections.access_database").to_string(), false, cx, window),
            access: input(profile.access.unwrap_or_default(), t!("home.access_placeholder").to_string(), false, cx, window),
            params: input("{}".into(), t!("home.params_placeholder").to_string(), true, cx, window),
            connection_key: input(String::new(), t!("home.key_placeholder").to_string(), true, cx, window),
            resource: input(String::new(), t!("home.resource_placeholder").to_string(), false, cx, window),
        };
        let updates = updates::Updates::new(window, cx);
        let ai = ai_settings::AiSetup::new(saved.as_ref().map(|config| config.ai.clone()).unwrap_or_default(), window, cx);
        let users = users::Users::new(window, cx);
        let catalogs = crate::menu_proyecto::catalogs::Catalogs::new(window, cx);
        // Enter searches, in the projects' box and in the catalogs'.
        crate::comun::on_enter(&project_query, cx, Self::search_projects).detach();
        crate::comun::on_enter(&catalogs.query, cx, Self::load_catalog).detach();
        let kept = remembered::exists();
        // Leaving closes the database properly: dropped with the tokio runtime, a local space
        // was left without writing its last changes to disk. Closing the window releases Home
        // before the quit callbacks run; a quit with the window open (restart) needs the other.
        cx.on_release(|this, _| this.close_session()).detach();
        cx.on_app_quit(|this, _| {
            this.close_session();
            async {}
        })
        .detach();
        // The saved servers are read off the window's thread (file, processes, ports): the first
        // frame never waits for them.
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async { registry::load() }).await;
            let _ = this.update(cx, |this, cx| this.servers_loaded(loaded, false, cx));
        })
        .detach();
        // Looked for once, quietly: only a newer version is mentioned.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.check_updates(true, cx));
        })
        .detach();
        Self {
            runtime,
            session: None,
            saved,
            page: Page::Welcome,
            back: None,
            form: None,
            auth: AuthMode::Key,
            fields,
            busy: false,
            message: t!("home.welcome").into(),
            error: false,
            project_editor: None,
            project_editor_dirty: false,
            project_query,
            host_fields,
            servers: Vec::new(),
            servers_ready: false,
            host_form: false,
            host_edit: None,
            host_keep_running: true,
            host_advanced: false,
            host_path,
            host_create: false,
            host_network: host_profile.host_network,
            budget: None,
            budget_sub: None,
            updates,
            ai,
            users,
            catalogs,
            optimize: Default::default(),
            settings_section: Default::default(),
            sheet_style,
            // Checked by default where it can be kept encrypted: the user unticks it.
            remember: kept || remembered::AVAILABLE,
            remembered: kept,
            last_project,
            focus,
            palette: None,
            side: Side::default(),
            side_query,
            plugin_open: false,
        }
    }

    /// Starts closing the connection; `main` waits for it before the program ends.
    pub(crate) fn close_session(&mut self) {
        self.budget = None;
        if let Some(session) = self.session.take() {
            crate::comun::finish_before_exit(&self.runtime, session.close());
        }
    }

    pub(crate) fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) {
            return;
        }
        self.form = None;
        if !page.keeps_budget() {
            self.budget = None;
        }
        // Lists read each time their page opens are let go when it closes (memory back at once).
        if self.page != page {
            match self.page {
                Page::Catalogs => {
                    self.catalogs.let_go();
                    self.optimize.let_go();
                }
                Page::Users => {
                    self.users.database = Vec::new();
                    self.users.members = Vec::new();
                    self.users.projects = Vec::new();
                }
                _ => {}
            }
        }
        // A visit remembers where it started; any other page ends it.
        match (page.is_visit(), self.page.is_visit()) {
            (true, false) => self.back = Some(self.page),
            (true, true) => {}
            (false, _) => self.back = None,
        }
        if matches!(page, Page::Budget | Page::Schedule) {
            self.open_budget(page == Page::Schedule, cx);
            return;
        }
        // No look at the servers' processes here: the list keeps what start-up and each action
        // saw, and «Buscar encendidos» looks again when asked.
        self.page = page;
        match page {
            Page::Users => {
                // Its way back, Ajustes › Servidores, opens on that section.
                self.settings_section = settings::Section::Servers;
                self.users.form = None;
                self.load_users(cx);
            }
            Page::Catalogs => self.load_catalog(cx),
            _ => {}
        }
        cx.notify();
    }

    /// Ajustes or Conexión pressed: opens it, or, when it is already open, goes back to the page
    /// it was opened from (the budget as it was left, on its page).
    pub(crate) fn visit(&mut self, page: Page, cx: &mut Context<Self>) {
        let open = if page == Page::Settings { self.page == Page::Settings } else { self.page.is_connection() };
        match (open, self.back) {
            (true, Some(back)) => self.navigate(back, cx),
            (true, None) => {}
            (false, _) => self.navigate(page, cx),
        }
    }

    /// Goes where a menu or the search says: a page, or a project of the list (opening it).
    pub(crate) fn jump(&mut self, jump: Jump, window: &mut Window, cx: &mut Context<Self>) {
        match jump {
            Jump::Page(page) => self.navigate(page, cx),
            Jump::Project(name) => self.open_project(name, false, window, cx),
        }
    }

    pub(crate) fn begin(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.busy = true;
        self.message = message.into();
        self.error = false;
        cx.notify();
    }
}

/// A connection error on screen: it is already said in the user's language.
impl From<SessionError> for SharedString {
    fn from(error: SessionError) -> Self {
        error.to_string().into()
    }
}
