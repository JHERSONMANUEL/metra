//! The first window (`Home`): its frame and navigation, settings and updates. Its other screens
//! live with their module: connections, servers and users in `conexion::vista`, the projects
//! and the project's menu in `proyecto`. All are `impl Home` blocks.
//!
//! Here: the pages and navigation; `session`: connecting and signing in; `commands`: what is
//! asked of the server; `layout`: the frame; `palette`: Ctrl+K; `settings`, `appearance`,
//! `update`/`updates` and `welcome`: their screens.

mod ai_settings;
mod appearance;
mod commands;
mod demo;
pub(crate) mod layout;
mod palette;
mod session;
pub(crate) mod settings;
#[cfg(test)]
pub(crate) mod tests;
pub mod update;
pub(crate) mod updates;
mod welcome;

use metra_ui::status::Status;
use rust_i18n::t;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;

use crate::comun::config::{self, Config};
use crate::comun::errores::SessionError;
use crate::comun::on_tokio;
use crate::conexion::vista::users;
use crate::conexion::{remembered, server::ServerSession};
use crate::proyecto::projects;
use metra_conexion::conexion::{AuthMode, Expiry, RemoteLogin};

pub(crate) use commands::{Command, CreateForm};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    /// «Inicio», the page Metra opens on and its logo opens: Metra in a few words and the way in.
    Welcome,
    /// «Configurar base de datos»: embedded local space on this PC or remote/cloud server.
    Database,
    /// The projects of the database (not connected: how to connect).
    Overview,
    Local,
    Remote,
    Project,
    ProjectHome,
    Settings,
    Budget,
    Schedule,
    Users,
    /// What every project of the database shares, opened from Proyectos.
    Catalogs,
}

impl Page {
    /// One of Conexión's pages, which share its tabs.
    pub(crate) fn is_connection(self) -> bool {
        matches!(self, Page::Database | Page::Local | Page::Remote)
    }

    /// The page fills the window and its long list scrolls on its own.
    pub(crate) fn fills(self) -> bool {
        self == Page::Catalogs
    }

    /// The budget and schedule stay loaded while working inside the open project (or during a
    /// brief visit to Settings/Connection), and are freed immediately when returning to Inicio,
    /// Proyectos or Catálogos so RAM returns to baseline.
    fn keeps_budget(self) -> bool {
        matches!(self, Page::Budget | Page::Schedule | Page::ProjectHome | Page::Project) || self.is_visit()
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
    pub(crate) database: Entity<InputState>,
    pub(crate) access: Entity<InputState>,
    pub(crate) resource: Entity<InputState>,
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
    /// Busy, the last message and whether it is an error (`metra_ui::status`).
    pub(crate) status: Status,
    pub(crate) project_editor: Option<projects::ProjectEditor>,
    /// True when the project's dates/term were updated from the cronograma and the full form's
    /// input states should be rebuilt before showing it.
    pub(crate) project_editor_dirty: bool,
    pub(crate) project_query: Entity<InputState>,
    pub(crate) budget: Option<Entity<crate::presupuesto::Budget>>,
    pub(crate) budget_sub: Option<Subscription>,
    pub(crate) schedule_tab: Option<Entity<ui_cronograma::Schedule>>,
    pub(crate) schedule_tab_sub: Option<Subscription>,
    pub(crate) schedule_window: Option<crate::proyecto::schedule::ScheduleWindow>,
    /// Detached native budget windows (`BudgetShell`), each owning its own strong `Entity<Budget>`.
    pub(crate) budget_windows: Vec<crate::proyecto::budget::DetachedBudget>,
    /// AutoCAD-style open project tabs (each pinned to its own `(namespace, database)` scope).
    pub(crate) tabs: Vec<crate::proyecto::tabs::ProjectTab>,
    pub(crate) active_tab: Option<usize>,
    pub(crate) active_scope: Option<metra_comun::scoped_db::DbScope>,
    pub(crate) next_tab_id: u64,
    pub(crate) updates: updates::Updates,
    /// Settings → IA.
    pub(crate) ai: ai_settings::AiSetup,
    pub(crate) users: users::Users,
    pub(crate) catalogs: crate::proyecto::catalogs::Catalogs,
    /// The part of the settings on screen.
    pub(crate) settings_section: settings::Section,
    /// How the budget's sheet looks (Settings); given to each budget opened.
    pub(crate) sheet_style: crate::comun::estilo::sheet_style::SheetStyle,
    /// The «Recordar» box of the remote sign-in.
    pub(crate) remember: bool,
    /// A sign-in is remembered on this computer (`remembered.turso.bin`).
    pub(crate) remembered: bool,
    /// Non-secret summaries of each remembered remote mode (`Cloud`, `Token`, `Member`).
    pub(crate) remembered_modes: Vec<(AuthMode, String)>,
    /// Optional custom root folder chosen for Turso Cloud local replicas.
    pub(crate) replica_dir: Option<String>,
    /// The project opened last and its database (`config.json`): first in Proyectos.
    pub(crate) last_project: Option<config::LastProject>,
    pub(crate) recent_projects: Vec<config::LastProject>,
    /// The whole window's keys (Ctrl+K) arrive here when nothing inside has the focus.
    pub(crate) focus: FocusHandle,
    /// The quick search, while open.
    /// The quick search, while open, and what it asks of Home.
    pub(crate) palette: Option<(Entity<palette::Palette>, Subscription)>,
    /// What the right of Proyectos shows, chosen in its side bar.
    pub(crate) side: Side,
    /// Whether the left sidebar is collapsed to icon rail mode.
    pub(crate) sidebar_collapsed: bool,
    /// What the namespace and database lists of the side bar are filtered by.
    pub(crate) side_query: Entity<InputState>,
    /// Selection sets for multi-select and bulk operations across Groups, Databases, and Projects.
    pub(crate) selected_namespaces: std::collections::BTreeSet<String>,
    pub(crate) selected_databases: std::collections::BTreeSet<String>,
    pub(crate) selected_projects: std::collections::BTreeSet<String>,
    /// Active left-button drag-selection across list rows, plus last anchor for Shift-range.
    pub(crate) list_drag: Option<crate::proyecto::side::ListDrag>,
    pub(crate) drag_anchor: Option<(crate::proyecto::side::ListKind, String)>,
    /// Active native conversion window (`proyecto::plugin`), if open: one at a time.
    pub(crate) pending_project_dialog: bool,
    /// Live banner while a background conversion import/export is running (`proyecto::plugin`).
    pub(crate) plugin_progress: Option<SharedString>,
    /// Cancellation flag for an active background import/export job.
    pub(crate) plugin_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Guard, generation, cached external-catalog status & handle for adaptive background Turso Cloud pull.
    sync_pull_in_flight: bool,
    last_remote_pull: Option<std::time::Instant>,
    pub(crate) session_gen: u64,
    pub(crate) external_catalog_active: bool,
    _sync_task: Option<Task<()>>,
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
        let mut recent_projects = profile.recent_projects.clone();
        if recent_projects.is_empty()
            && let Some(last) = &last_project
        {
            recent_projects.push(last.clone());
        }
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
            url: input(profile.url.unwrap_or_default(), "mi-org o libsql://mi-base-org.turso.io".into(), false, cx, window),
            username: input(profile.username.unwrap_or_default(), t!("home.username").to_string(), false, cx, window),
            secret: input(String::new(), t!("home.password_or_token").to_string(), true, cx, window),
            database: input(profile.database, t!("connections.access_database").to_string(), false, cx, window),
            access: input(String::new(), t!("connections.jwt").to_string(), true, cx, window),
            resource: input(String::new(), t!("home.resource_placeholder").to_string(), false, cx, window),
        };
        let updates = updates::Updates::new(window, cx);
        let ai = ai_settings::AiSetup::new(saved.as_ref().map(|config| config.ai.clone()).unwrap_or_default(), window, cx);
        let users = users::Users::new(window, cx);
        let catalogs = crate::proyecto::catalogs::Catalogs::new(window, cx);
        // Enter searches, in the projects' box and in the catalogs'.
        crate::comun::on_enter(&project_query, cx, Self::search_projects).detach();
        // Clearing the projects' search box restores the full list immediately without needing Enter.
        cx.subscribe(&project_query, |this, query, event: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change)
                && query.read(cx).value().trim().is_empty()
                && this.session.as_ref().is_some_and(|s| !s.project_search.is_empty())
            {
                this.search_projects(cx);
            }
        })
        .detach();
        crate::comun::on_enter(&catalogs.query, cx, Self::load_catalog).detach();
        let kept = remembered::exists();
        // Leaving closes the database properly: dropped with the tokio runtime, a local space
        // was left without writing its last changes to disk. Closing the window releases Home
        // before the quit callbacks run; a quit with the window open (restart) needs the other.
        cx.on_release(|this, cx| {
            this.close_schedule(cx);
            this.close_plugin(cx);
            this.close_session(cx);
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.close_schedule(cx);
            this.close_plugin(cx);
            this.close_session(cx);
            async {}
        })
        .detach();
        // Looked for once, quietly: only a newer version is mentioned.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.check_updates(true, cx));
        })
        .detach();
        // First run (no saved config yet): connect automatically to the built-in sample workspace
        // so the app opens ready to explore instead of starting disconnected.
        #[cfg(not(test))]
        if saved.is_none() {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.bootstrap_demo_workspace(cx));
            })
            .detach();
        }
        let replica_dir = saved.as_ref().and_then(|c| c.replica_dir.clone()).filter(|s| !s.trim().is_empty());
        let external_catalog_active = saved
            .as_ref()
            .and_then(|c| c.external_catalog.as_deref())
            .filter(|s| !s.trim().is_empty())
            .is_some_and(|p| std::path::Path::new(p).is_file());
        let mut home = Self {
            runtime: runtime.clone(),
            session: None,
            saved,
            page: Page::Welcome,
            back: None,
            form: None,
            auth: AuthMode::Cloud,
            fields,
            status: Status::new(t!("home.welcome")),
            project_editor: None,
            project_editor_dirty: false,
            project_query,
            budget: None,
            budget_sub: None,
            schedule_tab: None,
            schedule_tab_sub: None,
            schedule_window: None,
            budget_windows: Vec::new(),
            tabs: Vec::new(),
            active_tab: None,
            active_scope: None,
            next_tab_id: 1,
            updates,
            ai,
            users,
            catalogs,
            settings_section: Default::default(),
            sheet_style,
            // Checked by default where it can be kept encrypted: the user unticks it.
            remember: kept || remembered::AVAILABLE,
            remembered: kept,
            remembered_modes: if kept { remembered::saved_summaries() } else { Vec::new() },
            replica_dir,
            last_project,
            recent_projects,
            focus,
            palette: None,
            side: Side::default(),
            sidebar_collapsed: false,
            side_query,
            selected_namespaces: std::collections::BTreeSet::new(),
            selected_databases: std::collections::BTreeSet::new(),
            selected_projects: std::collections::BTreeSet::new(),
            list_drag: None,
            drag_anchor: None,
            pending_project_dialog: false,
            plugin_progress: None,
            plugin_cancel: None,
            sync_pull_in_flight: false,
            last_remote_pull: None,
            session_gen: 0,
            external_catalog_active,
            _sync_task: None,
        };
        home._sync_task = Some(Self::start_adaptive_sync(runtime, window, cx));
        home
    }

    /// Starts the zero-blocking, adaptive bilateral sync loop (`15s → 30s → 60s → 120s`) plus
    /// instant pull-on-window-focus (debounced at 5 s). Runs 100 % on Tokio off the UI thread.
    /// Returns the background `Task` so dropping `Home` cancels the loop automatically.
    fn start_adaptive_sync(runtime: Arc<tokio::runtime::Runtime>, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        // Pull on window focus if > 5 s since last pull.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let stale = this.last_remote_pull.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(5));
                if stale {
                    this.trigger_background_pull(cx);
                }
            }
        })
        .detach();

        // Adaptive background timer: 15s when active changes arrive, backing off to 30s -> 60s -> 120s.
        cx.spawn_in(window, async move |this, cx| {
            let mut interval_secs: u64 = 15;
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(interval_secs)).await;
                let maybe_session = match this.update_in(cx, |home, window, _| {
                    if !window.is_window_active() || home.sync_pull_in_flight || home.status.busy || home.plugin_progress.is_some() {
                        return None;
                    }
                    let session = home.session.as_ref()?;
                    if !session.is_remote() || session.database.is_none() {
                        return None;
                    }
                    home.sync_pull_in_flight = true;
                    home.last_remote_pull = Some(std::time::Instant::now());
                    Some((session.clone(), home.session_gen))
                }) {
                    Ok(v) => v,
                    Err(_) => break,
                };

                let Some((mut session, generation)) = maybe_session else {
                    interval_secs = 15;
                    continue;
                };

                let result = crate::comun::on_tokio(&runtime, async move {
                    let pulled = session.pull_remote().await;
                    (session, pulled)
                })
                .await;

                let Ok(pulled_any) = this.update(cx, |home, cx| {
                    home.sync_pull_in_flight = false;
                    home.apply_background_pull(result.0, generation, &result.1, cx)
                }) else {
                    break;
                };

                interval_secs = if pulled_any { 15 } else { (interval_secs * 2).min(120) };
            }
        })
    }

    /// Triggers a single non-blocking background pull against Turso Cloud (e.g. on window focus).
    fn trigger_background_pull(&mut self, cx: &mut Context<Self>) {
        if self.sync_pull_in_flight || self.status.busy || self.plugin_progress.is_some() {
            return;
        }
        let Some(mut session) = self.session.as_ref().filter(|s| s.is_remote() && s.database.is_some()).cloned() else {
            return;
        };
        let generation = self.session_gen;
        self.sync_pull_in_flight = true;
        self.last_remote_pull = Some(std::time::Instant::now());
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let (session, pulled) = crate::comun::on_tokio(&runtime, async move {
                let pulled = session.pull_remote().await;
                (session, pulled)
            })
            .await;
            let _ = this.update(cx, |home, cx| {
                home.sync_pull_in_flight = false;
                home.apply_background_pull(session, generation, &pulled, cx);
            });
        })
        .detach();
    }

    /// Applies the result of a background pull: only refreshes the UI if remote changes arrived
    /// and no foreground session command mutated `self.session` while pulling.
    fn apply_background_pull(
        &mut self,
        updated: crate::conexion::server::ServerSession,
        generation: u64,
        result: &Result<bool, crate::comun::errores::SessionError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Ok(pulled) = *result else {
            return false;
        };
        if !pulled {
            return false;
        }
        // Only swap session if the user didn't disconnect, switch database, or run a command while pulling.
        let same_scope = self.session.as_ref().and_then(|s| s.current_scope()) == updated.current_scope();
        if !same_scope || self.session_gen != generation {
            return false;
        }
        let scope = updated.current_scope();
        self.session = Some(updated);
        if let Some(budget) = &self.budget {
            budget.update(cx, |b, cx| b.reload(cx));
        }
        if let Some(scope) = scope {
            for detached in &self.budget_windows {
                if detached.scope == scope {
                    let _ = detached.budget.update(cx, |b, cx| b.reload(cx));
                }
            }
        }
        cx.notify();
        true
    }

    /// Starts closing the connection; `main` waits for it before the program ends.
    pub(crate) fn close_session(&mut self, cx: &mut App) {
        metra_app::impresion::stop_preview_server();
        // Flush footer totals from the active tab and all parked tabs before closing the database.
        let savers = self.drain_all_tabs(cx);
        if cx.has_global::<crate::presupuesto::BudgetClipboard>() {
            cx.remove_global::<crate::presupuesto::BudgetClipboard>();
        }
        self.catalogs.let_go();
        self.users.database = Vec::new();
        self.users.members = Vec::new();
        self.users.projects = Vec::new();
        if let Some(session) = self.session.take() {
            crate::comun::finish_before_exit(&self.runtime, async move {
                for save in savers {
                    save.await;
                }
                session.close().await;
                // Reclaim database caches right after close finishes.
                metra_ui::files::trim_working_set();
                metra_ui::files::trim_os_working_set();
            });
        }
        self.reclaim_ram_deferred(cx);
    }

    /// Drops heavy per-page caches (`Catalogs`, `Users`) with zero retained capacity and triggers
    /// deferred multi-thread mimalloc decommit whenever leaving that page by any path.
    pub(crate) fn release_page_caches(&mut self, leaving: Page, cx: &mut App) {
        match leaving {
            Page::Catalogs => {
                self.catalogs.let_go();
                self.reclaim_ram_deferred(cx);
            }
            Page::Users => {
                self.users.database = Vec::new();
                self.users.members = Vec::new();
                self.users.projects = Vec::new();
                self.users.form = None;
                self.reclaim_ram_deferred(cx);
            }
            _ => {}
        }
    }

    pub(crate) fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        self.form = None;
        if !page.keeps_budget() && (self.active_tab.is_some() || self.budget.is_some() || self.schedule_tab.is_some()) {
            self.sync_project_total(cx);
            metra_app::impresion::stop_preview_server();
            if self.active_tab.is_some() {
                // Park tab metadata and immediately free its heavy Budget/Schedule RAM.
                self.park_active_tab(cx);
            } else {
                self.budget = None;
                self.budget_sub = None;
                self.close_schedule(cx);
                self.reclaim_ram_deferred(cx);
            }
        }
        // Only keep in RAM what is currently visible on screen:
        // - Returning to ProjectHome/Project drops Budget & Schedule immediately.
        // - Switching from Schedule back to Budget drops the in-tab Schedule immediately.
        if matches!(page, Page::ProjectHome | Page::Project) && (self.budget.is_some() || self.schedule_tab.is_some()) {
            self.sync_project_total(cx);
            metra_app::impresion::stop_preview_server();
            self.budget = None;
            self.budget_sub = None;
            self.schedule_tab = None;
            self.schedule_tab_sub = None;
            self.reclaim_ram_deferred(cx);
        } else if page == Page::Budget && self.schedule_tab.is_some() {
            self.schedule_tab = None;
            self.schedule_tab_sub = None;
            self.reclaim_ram_deferred(cx);
        }
        // Lists read each time their page opens are let go when it closes.
        if self.page != page {
            self.release_page_caches(self.page, cx);
        }
        // A visit remembers where it started; any other page ends it.
        match (page.is_visit(), self.page.is_visit()) {
            (true, false) => self.back = Some(self.page),
            (true, true) => {}
            (false, _) => self.back = None,
        }
        if page == Page::Budget {
            self.open_budget(cx);
            return;
        }
        if page == Page::Schedule {
            self.open_schedule(false, cx);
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
            Page::Catalogs => {
                // Land on the clean Catálogos hub with zero DB queries until the user picks a list.
                self.catalogs.let_go();
            }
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
        self.status.begin(message);
        cx.notify();
    }
}
