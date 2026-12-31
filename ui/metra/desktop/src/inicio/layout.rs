//! The window's frame, full width. The window's own title bar (`metra_ui::estilo::title_bar`) carries the way here (Inicio ›
//! Proyectos › Menú › Presupuesto › its page…, each step a link and each chevron a menu
//! of where to go from it, as a file explorer's address bar), the search, the connection, the
//! theme and Configuración, on every page, the budget too. Under it the page's heading, the
//! page and a status line; the budget fills the rest alone.

use rust_i18n::t;

use super::{Home, Jump, Page};
use crate::comun::{estilo::title_bar, tip};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        kbd::Kbd,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};

/// The widest the pages grow: wider windows center them, narrower ones fill.
const CONTENT: f32 = 1320.;

/// The column every page and its heading sit in.
fn column() -> Div {
    div().w_full().max_w(px(CONTENT)).mx_auto()
}

/// A step of the trail: its name, where it goes and, behind its chevron, where one can go from
/// it.
struct Crumb {
    label: String,
    icon: Option<IconName>,
    /// What the label shortens, shown on hover (the project's full name).
    hint: Option<String>,
    to: Option<Page>,
    /// Where one can go from it, read only when its menu opens.
    next: Option<Menu>,
    /// The step is a page of the budget, the cronograma or Catálogos: the › before it lists
    /// the others of that place (its espina).
    pages: bool,
}

/// The entries of a step's menu: label, icon and where each goes.
type Menu = fn(&Home) -> Vec<(String, IconName, Jump)>;

impl Crumb {
    fn new(label: String, to: Option<Page>) -> Self {
        Self { label, icon: None, hint: None, to, next: None, pages: false }
    }
}

impl Home {
    /// Where the connection's pages start: «Configurar base de datos».
    pub(crate) fn connection_page(&self) -> Page {
        Page::Database
    }

    /// The way here, starting right after the clickable Metra logo (which leads to Inicio).
    /// Inside an open project: `Menú ▾ › Presupuesto ▾ › General` (or `Cronograma ▾ › Gantt`).
    /// Outside a project: `Proyectos ▾ › Catálogos ▾ › ...` (or `Inicio`, `Ajustes`, `Conexión`).
    fn trail(&self) -> Vec<Crumb> {
        let mut trail = Vec::new();
        // A visit (Ajustes, Conexión) keeps the way to the page it was opened from, then itself.
        let base = self.back.filter(|_| self.page.is_visit()).unwrap_or(self.page);
        match base {
            Page::Welcome => {
                let mut home = Crumb::new(t!("nav.welcome").to_string(), Some(Page::Welcome));
                home.icon = Some(IconName::House);
                home.next = Some(|home| {
                    vec![
                        (t!("nav.projects").to_string(), IconName::FolderClosed, Jump::Page(Page::Overview)),
                        (t!("nav.server").to_string(), IconName::Database, Jump::Page(home.connection_page())),
                        (t!("nav.settings").to_string(), IconName::Settings, Jump::Page(Page::Settings)),
                    ]
                });
                trail.push(home);
            }
            Page::Budget => {
                trail.extend(self.project_crumb());
                let mut budget_crumb = Crumb::new(t!("nav.budget").to_string(), Some(Page::Budget));
                budget_crumb.icon = Some(IconName::Calculator);
                budget_crumb.pages = true;
                trail.push(budget_crumb);
            }
            Page::Schedule => {
                trail.extend(self.project_crumb());
                let mut sched_crumb = Crumb::new(t!("project_browser.schedule").to_string(), Some(Page::Schedule));
                sched_crumb.icon = Some(IconName::ChartGantt);
                sched_crumb.pages = true;
                trail.push(sched_crumb);
            }
            Page::ProjectHome => {
                trail.extend(self.project_crumb());
            }
            Page::Project if self.form_from_menu() => {
                trail.extend(self.project_crumb());
                trail.push(Crumb::new(t!("project_browser.edit_data").to_string(), None));
            }
            Page::Overview | Page::Catalogs | Page::Project => {
                trail.push(self.projects_crumb());
                match base {
                    Page::Catalogs => {
                        let mut cat = Crumb::new(t!("catalogs.title").to_string(), Some(Page::Catalogs));
                        cat.icon = Some(IconName::BookOpen);
                        cat.pages = true;
                        trail.push(cat);
                    }
                    Page::Project => trail.push(Crumb::new(t!("project_form.new_title").to_string(), None)),
                    _ => {}
                }
            }
            _ => {}
        }
        if matches!(base, Page::Budget | Page::Schedule) && self.page != base {
            // The open page, as a step back to it.
            if let Some(page) = trail.last_mut() {
                page.to = Some(base);
            }
        }
        if self.page.is_visit() {
            self.visit_crumbs(&mut trail);
        }
        trail
    }

    /// The steps of Conexión (and its tab) or of Ajustes.
    fn visit_crumbs(&self, trail: &mut Vec<Crumb>) {
        if self.page == Page::Settings {
            trail.push(Crumb::new(t!("nav.settings").to_string(), None));
            return;
        }
        // Usuarios is part of a server's administration: Ajustes › Servidores › Usuarios.
        if self.page == Page::Users {
            trail.push(Crumb::new(t!("nav.settings").to_string(), Some(Page::Settings)));
            trail.push(Crumb::new(t!("settings.group_servers").to_string(), Some(Page::Settings)));
            trail.push(Crumb::new(t!("users.title").to_string(), None));
            return;
        }
        let mut connection = Crumb::new(t!("nav.server").to_string(), Some(self.connection_page()));
        connection.next = Some(|home| home.connection_tabs_list().into_iter().map(|(page, label, icon)| (label, icon, Jump::Page(page))).collect());
        trail.push(connection);
    }

    /// Proyectos, and from it the catalogs, the open project and the projects of the list.
    fn projects_crumb(&self) -> Crumb {
        let mut crumb = Crumb::new(t!("nav.projects").to_string(), Some(Page::Overview));
        if self.session.as_ref().is_some_and(|session| session.has_metra_tables()) {
            crumb.next = Some(Self::projects_menu);
        }
        crumb
    }

    pub(super) fn projects_menu(&self) -> Vec<(String, IconName, Jump)> {
        let Some(session) = &self.session else { return Vec::new() };
        let mut menu = Vec::with_capacity(session.projects.len() + 2);
        menu.push((t!("catalogs.title").to_string(), IconName::BookOpen, Jump::Page(Page::Catalogs)));
        if let Some(open) = self.current_project().filter(|open| !session.projects.iter().any(|project| project.name == open.name)) {
            menu.push((open.name.clone(), IconName::Building2, Jump::Page(Page::ProjectHome)));
        }
        let place = self.database_place();
        let mut ordered: Vec<&metra_conexion::proyecto::Project> = Vec::with_capacity(session.projects.len());
        if let Some(place) = place.as_deref() {
            for entry in &self.recent_projects {
                if entry.place == place
                    && let Some(project) = session.projects.iter().find(|p| p.name == entry.name)
                {
                    ordered.push(project);
                }
            }
        }
        for project in session.projects.iter() {
            if !ordered.iter().any(|r| std::ptr::eq(*r, project)) {
                ordered.push(project);
            }
        }
        menu.extend(ordered.into_iter().map(|project| (project.name.clone(), IconName::FolderOpen, Jump::Project(project.name.clone()))));
        menu
    }

    /// The open project's menu («Menú»; the project's name on hover), and from it its modules.
    fn project_crumb(&self) -> Option<Crumb> {
        let name = self.open_project_name()?;
        let mut crumb = Crumb::new(t!("nav.menu").to_string(), Some(Page::ProjectHome));
        crumb.icon = Some(IconName::Building2);
        crumb.hint = Some(name.to_owned());
        crumb.next = Some(Self::works_menu);
        Some(crumb)
    }

    /// The paths of the open project's works: budget, cronograma, and a quick jump back to Proyectos.
    fn works_menu(&self) -> Vec<(String, IconName, Jump)> {
        vec![
            (t!("nav.budget").to_string(), IconName::Calculator, Jump::Page(Page::Budget)),
            (t!("project_browser.schedule").to_string(), IconName::ChartGantt, Jump::Page(Page::Schedule)),
            (t!("nav.projects").to_string(), IconName::FolderClosed, Jump::Page(Page::Overview)),
        ]
    }

    /// The way here, one rule for every step: a step with places under it (Inicio, Proyectos,
    /// Menú, Presupuesto, Cronograma, Catálogos) opens them as a menu when pressed, the one
    /// on the way checked and the step's own page first; a step with none goes back to its
    /// page. The last step is where one is; the › between steps only separates them.
    fn trail_bar(&self, cx: &mut Context<Self>) -> Div {
        let crumbs = self.trail();
        let mut bar = div().flex().items_center().gap_0p5().min_w_0().overflow_hidden().text_sm();
        if crumbs.is_empty() {
            return bar;
        }
        let last = crumbs.len() - 1;
        let (muted, foreground, hover) = (cx.theme().muted_foreground, cx.theme().foreground, cx.theme().muted);
        let home = cx.entity();
        let base = self.back.filter(|_| self.page.is_visit()).unwrap_or(self.page);
        let mut iter = crumbs.into_iter().enumerate().peekable();
        while let Some((at, crumb)) = iter.next() {
            let current = at == last;
            if at > 0 {
                bar = bar.child(Icon::new(IconName::ChevronRight).size_3p5().flex_none().text_color(muted));
            }
            let next_label = iter.peek().map(|(_, next)| next.label.clone());
            // Every step with sub-pages (Presupuesto, Cronograma, Catálogos) or a dropdown menu
            // (Inicio, Proyectos, Menú, Conexión) is directly clickable, even when it is the last crumb.
            let has_menu = crumb.pages || crumb.next.is_some();
            if !has_menu {
                let step = div()
                    .id(("crumb", at))
                    .flex()
                    .flex_shrink(1.)
                    .items_center()
                    .gap_1p5()
                    .h_7()
                    .px_2()
                    .rounded_md()
                    .min_w_0()
                    .children(crumb.icon.map(title_bar::icon))
                    .child(div().truncate().max_w(px(220.)).child(crumb.label))
                    .when_some(crumb.hint, |step, hint| step.tooltip(tip(hint)))
                    .map(|step| if current { step.font_semibold().text_color(foreground) } else { step.text_color(muted) })
                    .when_some(crumb.to.filter(|_| !current && !self.status.busy), |step, page| {
                        step.cursor_pointer().hover(move |step| step.bg(hover).text_color(foreground)).on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
                    });
                bar = bar.child(step);
                continue;
            }
            let mut button = Button::new(("crumb", at))
                .ghost()
                .small()
                .label(crumb.label.clone())
                .disabled(self.status.busy)
                .text_color(if current { foreground } else { muted })
                .when(current, |b| b.font_semibold().dropdown_caret(true));
            if let Some(icon) = crumb.icon {
                button = button.icon(icon);
            }
            if let Some(hint) = crumb.hint.clone() {
                button = button.tooltip(hint);
            }
            // A module crumb with its own pages (Presupuesto, Cronograma, Catálogos): open its page menu.
            if crumb.pages {
                if base == Page::Budget
                    && let Some(budget) = self.budget.clone()
                {
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| crate::presupuesto::Budget::page_menu(&budget, menu, cx)));
                    continue;
                }
                if base == Page::Schedule
                    && let Some(schedule) = self.schedule_tab.clone()
                {
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| ui_cronograma::Schedule::page_menu(&schedule, menu, cx)));
                    continue;
                }
                if base == Page::Catalogs {
                    let home = home.clone();
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| crate::proyecto::catalogs::pages_menu(&home, menu, cx)));
                    continue;
                }
            }
            let Some(next) = crumb.next else {
                bar = bar.child(button);
                continue;
            };
            // Its own page first, then where one can go from it, read as it opens.
            let (own, label, icon) = (crumb.to, crumb.label, crumb.icon.unwrap_or(IconName::ArrowRight));
            let home = home.downgrade();
            bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, cx| {
                if let Some(page) = own {
                    let home = home.clone();
                    menu = menu
                        .item(PopupMenuItem::new(label.clone()).icon(icon).on_click(move |_, _, cx| {
                            let _ = home.update(cx, |this, cx| this.navigate(page, cx));
                        }))
                        .separator();
                }
                let entries = home.upgrade().map(|home| next(home.read(cx))).unwrap_or_default();
                for (entry, icon, jump) in entries {
                    let home = home.clone();
                    let checked = next_label.as_deref() == Some(entry.as_str());
                    menu = menu.item(PopupMenuItem::new(entry).icon(icon).checked(checked).on_click(move |_, window, cx| {
                        let _ = home.update(cx, |this, cx| this.jump(jump.clone(), window, cx));
                    }));
                }
                menu.min_w(px(220.))
            }));
        }
        bar
    }

    /// The window's title bar: the logo and the way here at the left, then the search, the
    /// connection, the theme and Configuración; the window's own buttons follow. The rest of
    /// the bar moves the window.
    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (muted, border, band) = (theme.muted_foreground, theme.border, theme.muted);
        let connected = self.session.is_some();
        let place = self.session.as_ref().and_then(|session| session.database.clone());
        let dot = if place.is_some() {
            theme.success
        } else if connected {
            theme.warning
        } else {
            muted
        };
        let state = match place {
            Some(database) => database,
            None if connected => t!("status.available").to_string(),
            None => t!("status.disconnected").to_string(),
        };
        let on_connection = self.page.is_connection();
        let logo = div()
            .id("top-logo")
            .size(title_bar::CONTROL)
            .flex_none()
            .rounded_lg()
            .flex()
            .items_center()
            .justify_center()
            .child(img(crate::comun::app_assets::BRAND_ICON_PATH).size(title_bar::CONTROL))
            .tooltip(crate::comun::tip(t!("nav.welcome")))
            .when(!self.status.busy, |logo| logo.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Welcome, cx))));
        let search = div()
            .id("top-search")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .w(title_bar::SEARCH)
            .h_7()
            .px_2p5()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(band)
            .text_sm()
            .text_color(muted)
            .cursor_pointer()
            .hover(move |search| search.border_color(muted))
            .child(title_bar::icon(IconName::Search))
            .child(div().flex_1().child(t!("palette.open")))
            // The palette's keys as the platform writes them (Ctrl+K, ⌘K on a Mac), parsed once.
            .children({
                static PALETTE_KEY: std::sync::OnceLock<Option<Keystroke>> = std::sync::OnceLock::new();
                PALETTE_KEY.get_or_init(|| Keystroke::parse("secondary-k").ok()).clone().map(|keys| Kbd::new(keys).outline())
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)));
        let connection = div()
            .id("top-connection")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h_7()
            .px_2p5()
            .rounded_lg()
            .border_1()
            .border_color(if on_connection { theme.primary.opacity(0.35) } else { border })
            .text_sm()
            .max_w(px(200.))
            .when(on_connection, |chip| chip.bg(theme.accent).text_color(theme.accent_foreground).font_medium())
            .when(!on_connection, |chip| chip.bg(theme.background).hover(move |chip| chip.bg(band)))
            // Status dot + database label.
            .child(div().size_2().flex_none().rounded_full().bg(dot))
            .child(div().truncate().child(state))
            .tooltip(crate::comun::tip(t!("nav.server")))
            .when(!self.status.busy, |chip| chip.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.visit(this.connection_page(), cx))));
        let sync_pill = self.session.as_ref().filter(|s| s.is_remote() && s.database.is_some()).map(|session| {
            let snap = session.sync_status();
            let (label, color) = match snap.phase {
                metra_comun::scoped_db::SyncPhase::Synced => (t!("connections.sync_synced").to_string(), theme.success),
                metra_comun::scoped_db::SyncPhase::Pending => (t!("connections.sync_pending").to_string(), theme.warning),
                metra_comun::scoped_db::SyncPhase::Syncing => (t!("connections.sync_syncing").to_string(), theme.primary),
                metra_comun::scoped_db::SyncPhase::Offline => (t!("connections.sync_offline").to_string(), theme.danger),
                metra_comun::scoped_db::SyncPhase::Local => (String::new(), muted),
            };
            div()
                .id("top-turso-sync")
                .flex()
                .flex_none()
                .items_center()
                .gap_1p5()
                .h_7()
                .px_2p5()
                .rounded_lg()
                .border_1()
                .border_color(color.opacity(0.35))
                .bg(color.opacity(0.08))
                .text_xs()
                .font_medium()
                .text_color(color)
                .child(div().size_2().flex_none().rounded_full().bg(color))
                .child(label)
                .tooltip(crate::comun::tip(t!("connections.sync_now")))
                .when(!self.status.busy, |pill| pill.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.execute(super::Command::SyncNow, cx))))
        });
        let primary = theme.primary;
        let (other, icon, tip) = crate::comun::theme_switch(cx);
        // What is clicked covers the bar: on Windows the bar is the window's caption, and a press
        // that reaches it moves the window instead of clicking. The empty room still moves it.
        let way = div().flex().items_center().gap_2().flex_1().min_w_0().child(logo.occlude()).child(self.trail_bar(cx).occlude());
        let tools = div()
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .when_some(self.plugin_progress.clone(), |row, progress| {
                row.child(
                    div()
                        .id("top-plugin-progress")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1p5()
                        .h_7()
                        .pl_2p5()
                        .pr_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(primary.opacity(0.35))
                        .bg(primary.opacity(0.08))
                        .text_xs()
                        .font_medium()
                        .text_color(primary)
                        .child(gpui_kit::component::spinner::Spinner::new().xsmall().color(primary))
                        .child(progress)
                        .child(
                            Button::new("top-plugin-cancel")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .tooltip(t!("common.cancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.cancel_plugin_job(cx))),
                        )
                        .tooltip(crate::comun::tip("Trabajando en segundo plano; puedes seguir usando Metra.")),
                )
            })
            .child(search)
            .children(sync_pill)
            .child(connection)
            .child(Button::new("top-theme").ghost().icon(icon).tooltip(tip).on_click(move |_, _, cx| crate::comun::estilo::theme::apply(other, cx)))
            .child(
                Button::new("top-settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .tooltip(t!("nav.settings"))
                    .selected(self.page == Page::Settings)
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.visit(Page::Settings, cx))),
            );
        title_bar::bar(div().size_full().flex().items_center().child(way).child(tools), window, cx)
    }

    /// The page's title and the line under it.
    fn title(&self) -> (String, String) {
        let (title, subtitle) = match self.page {
            Page::Welcome => (t!("nav.welcome"), t!("welcome.subtitle")),
            Page::Overview if self.session.is_none() => (t!("header.connect_title"), t!("header.connect_subtitle")),
            Page::Overview => match self.side {
                super::Side::Projects => (t!("header.projects_title"), t!("header.projects_subtitle")),
                super::Side::Namespaces => (t!("side.namespaces"), t!("side.namespaces_hint")),
                super::Side::Databases => (t!("side.databases"), t!("side.databases_hint")),
            },
            Page::Database | Page::Local | Page::Remote => (t!("header.database_title"), "Elige una carpeta local o conecta a Turso Cloud.".into()),
            Page::Project if self.open_project_name().is_some() => (t!("project_form.edit_title"), t!("header.project_subtitle")),
            Page::Project => (t!("project_form.new_title"), t!("header.project_subtitle")),
            // The open project by its name, its data in one line.
            Page::ProjectHome => {
                let Some(project) = self.current_project() else { return Default::default() };
                return (project.name.clone(), String::new());
            }
            Page::Settings => (t!("header.settings_title"), t!("header.settings_subtitle")),
            Page::Budget => (t!("budget.title"), t!("budget.subtitle")),
            Page::Schedule => (t!("project_browser.schedule"), t!("project_browser.schedule_hint")),
            Page::Users => (t!("users.title"), t!("users.hint")),
            Page::Catalogs => (t!("catalogs.title"), t!("catalogs.subtitle")),
        };
        (title.to_string(), subtitle.to_string())
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let (title, subtitle) = self.title();
        let projects = self.page == Page::Overview && self.side == super::Side::Projects && self.session.as_ref().is_some_and(|session| session.has_metra_tables());
        let band = div().flex().flex_col().px_8().pt_6().pb_4().bg(cx.theme().background).border_b_1().border_color(cx.theme().border);
        // The open project: one clean, un-nested header band with full project name, iconed
        // metadata tags, and project-level actions.
        if self.page == Page::ProjectHome {
            let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
            let facts = self.project_facts().into_iter().map(|(icon, fact)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .py_0p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(cx.theme().muted)
                    .text_xs()
                    .text_color(muted)
                    .child(Icon::new(icon).size_3p5().flex_none())
                    .child(fact)
            });
            return band.child(
                column()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(div().w_full().text_center().text_xl().font_bold().child(title))
                    .child(div().flex().flex_wrap().justify_center().gap_2().children(facts))
                    .children(self.project_header_tools(cx)),
            );
        }
        band.child(
            column()
                .child(
                    div().flex().items_center().gap_4().child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_2xl().font_bold().truncate().child(title))
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).truncate().child(subtitle)),
                    ),
                )
                .when(projects, |header| header.child(self.project_toolbar(cx))),
        )
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_project_dialog {
            self.pending_project_dialog = false;
            let entity = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = entity.update(cx, |this, cx| this.open_project_form_dialog(window, cx));
            });
        }
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::app_key))
            .flex()
            .flex_col()
            .child(self.title_bar(window, cx))
            .children(self.project_tabs_bar(cx))
            .child(div().flex_1().min_h_0().child(self.frame(cx)))
            .children(self.palette.as_ref().map(|(palette, _)| palette.clone()))
    }
}

impl Home {
    /// The page's heading, the page and its status line (the budget alone, the whole room).
    fn frame(&mut self, cx: &mut Context<Self>) -> Div {
        let body = match self.page {
            Page::Welcome => self.welcome(cx).into_any_element(),
            Page::Overview => self.overview(cx).into_any_element(),
            Page::Database | Page::Local | Page::Remote => self.connection_screen(cx).into_any_element(),
            Page::Project => self.project_form(cx).into_any_element(),
            Page::ProjectHome => self.project_menu(cx).into_any_element(),
            Page::Settings => self.settings_panel(cx).into_any_element(),
            Page::Users => self.users_panel(cx).into_any_element(),
            Page::Catalogs => self.catalogs_panel(cx).into_any_element(),
            // The rest of the window: the way back is the title bar's trail.
            Page::Budget => match &self.budget {
                Some(budget) => div().size_full().child(budget.clone()).into_any_element(),
                None if self.status.busy => metra_ui::form::loading_state(self.status.message.clone(), cx).into_any_element(),
                None => metra_ui::form::empty_state(IconName::Calculator, t!("project_browser.budget"), self.status.message.clone(), cx)
                    .py_12()
                    .into_any_element(),
            },
            Page::Schedule => match &self.schedule_tab {
                Some(schedule) => div().size_full().child(schedule.clone()).into_any_element(),
                None if self.status.busy => metra_ui::form::loading_state(self.status.message.clone(), cx).into_any_element(),
                None => metra_ui::form::empty_state(IconName::ChartGantt, t!("project_browser.schedule"), self.status.message.clone(), cx)
                    .py_12()
                    .into_any_element(),
            },
        };
        // What went wrong, and what the session must say (only reads…), above the page; the
        // rest of the messages go on the status bar.
        let notice = self.session.as_ref().and_then(|s| s.notice.clone()).filter(|notice| notice.as_str() != &*self.status.message);
        let alert = (self.status.error || notice.is_some()).then(|| {
            let color = if self.status.error { cx.theme().danger } else { cx.theme().warning };
            div()
                .flex()
                .items_start()
                .gap_3()
                .px_4()
                .py_3()
                .rounded_lg()
                .bg(cx.theme().background)
                .border_1()
                .border_color(color)
                .text_sm()
                .child(Icon::new(IconName::TriangleAlert).text_color(color).flex_none())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .min_w_0()
                        .when(self.status.error, |text| text.child(div().text_color(cx.theme().danger).child(self.status.message.clone())))
                        .children(notice),
                )
        });
        let shell = div().size_full().flex().flex_col().bg(cx.theme().muted).text_color(cx.theme().foreground);
        if matches!(self.page, Page::Budget | Page::Schedule) {
            // The budget and the cronograma fill the window: each of their panes scrolls on its own.
            return shell.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .when(self.status.busy || self.status.error, |content| content.child(alert.unwrap_or_else(|| div().px_4().py_2().text_sm().child(self.status.message.clone()))))
                    .child(div().flex_1().min_h_0().child(body)),
            );
        }
        let status = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_8()
            .py_1p5()
            .bg(cx.theme().background)
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(if self.status.busy && !self.status.error {
                metra_ui::form::loading_inline(self.status.message.clone(), cx).flex_1().min_w_0()
            } else {
                div().flex_1().min_w_0().truncate().when(!self.status.error, |text| text.child(self.status.message.clone()))
            })
            .children(self.session.as_ref().map(|session| div().flex_none().truncate().child(session.location().to_string())));
        let page = column().flex().flex_col().gap_5().children(alert).child(body);
        // A page with a long list fills the window and its list scrolls (a list inside a page
        // that scrolls whole has no height of its own, so it would never scroll); the rest
        // scroll whole.
        let workspace = match self.page.fills() {
            true => div().flex_1().min_h_0().flex().flex_col().p_8().child(page.flex_1().min_h_0()),
            false if self.page == Page::Welcome => div()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("workspace-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .child(div().min_h_full().w_full().flex().flex_col().justify_center().items_center().px_10().py_8().child(page)),
                ),
            false => div().flex_1().min_h_0().child(div().id("workspace-scroll").size_full().overflow_y_scroll().child(div().p_8().child(page))),
        };
        // Proyectos and Catálogos, connected: the side bar on the left, the page beside it.
        if self.has_side_bar() {
            let main = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(self.header(cx)).child(workspace);
            return shell.child(div().flex_1().min_h_0().flex().child(self.side_bar(cx)).child(main)).child(status);
        }
        // Inicio is full-bleed over its isometric wallpaper (no redundant header bar above it).
        if self.page == Page::Welcome {
            return shell.child(workspace).child(status);
        }
        shell.child(self.header(cx)).child(workspace).child(status)
    }
}
