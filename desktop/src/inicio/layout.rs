//! The window's frame, full width. The window's own title bar (`comun/estilo/title_bar.rs`) carries the way here (Inicio ›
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
        input::Input,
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

pub(crate) fn card(cx: &App) -> Div {
    div().flex().flex_col().gap_4().p_6().bg(cx.theme().background).border_1().border_color(crate::comun::estilo::theme::edge(cx)).rounded_xl().min_w_0()
}

pub(crate) fn heading(title: impl Into<SharedString>, subtitle: impl Into<SharedString>, cx: &App) -> Div {
    let title: SharedString = title.into();
    let subtitle: SharedString = subtitle.into();
    div().flex().flex_col().gap_2().child(div().font_semibold().text_lg().child(title)).child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))
}

pub(crate) fn field(label: impl Into<SharedString>, input: &Entity<gpui_kit::component::input::InputState>, disabled: bool, cx: &App) -> Div {
    div().flex().flex_col().gap_2().flex_1().min_w_0().child(div().text_sm().text_color(cx.theme().muted_foreground).child(label.into())).child(Input::new(input).disabled(disabled))
}

/// An icon on its tinted square, as the cards and tiles that lead somewhere start.
pub(crate) fn badge(icon: IconName, cx: &App) -> Div {
    div().size_12().flex_none().rounded_xl().bg(cx.theme().accent).flex().items_center().justify_center().child(Icon::new(icon).size_6().text_color(cx.theme().primary))
}

/// A card's title and the line under it, next to its badge.
pub(crate) fn titled(title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .min_w_0()
        .child(div().text_lg().font_semibold().truncate().child(title.into()))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint.into()))
}

/// A search box: the icon, then what is typed (Enter searches: `comun::on_enter`).
pub(crate) fn search_box(input: &Entity<gpui_kit::component::input::InputState>, disabled: bool) -> Div {
    div().flex_1().min_w_0().max_w(px(420.)).child(Input::new(input).prefix(Icon::new(IconName::Search).small()).disabled(disabled))
}

/// A short state in a rounded tag («En ejecución»): the same in the list and in the project.
pub(crate) fn pill(text: String, cx: &App) -> Div {
    div().flex_none().px_2().py_0p5().rounded_full().bg(cx.theme().accent).text_color(cx.theme().accent_foreground).text_xs().font_medium().child(text)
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

    /// The way here, from Inicio. The page itself is the last step (in the budget, its page).
    fn trail(&self, cx: &App) -> Vec<Crumb> {
        let mut home = Crumb::new(t!("nav.welcome").to_string(), Some(Page::Welcome));
        home.icon = Some(IconName::House);
        home.next = Some(|home| {
            vec![
                (t!("nav.projects").to_string(), IconName::FolderClosed, Jump::Page(Page::Overview)),
                (t!("nav.server").to_string(), IconName::Database, Jump::Page(home.connection_page())),
                (t!("nav.settings").to_string(), IconName::Settings, Jump::Page(Page::Settings)),
            ]
        });
        let mut trail = vec![home];
        // A visit (Ajustes, Conexión) keeps the way to the page it was opened from, then itself.
        let base = self.back.filter(|_| self.page.is_visit()).unwrap_or(self.page);
        match base {
            Page::Welcome => {}
            Page::Budget | Page::Schedule => {
                trail.push(self.projects_crumb());
                trail.extend(self.project_crumb());
                // Presupuesto or Cronograma, and from it the other path.
                // Its › lists its pages (the step after it); Menú's › the other path.
                let label = if base == Page::Schedule { t!("nav.schedule") } else { t!("nav.budget") };
                trail.push(Crumb::new(label.to_string(), Some(base)));
                let page = self.budget.as_ref().and_then(|budget| match base {
                    Page::Schedule => budget.read(cx).opened_schedule().map(|schedule| schedule.read(cx).page()),
                    _ => Some(budget.read(cx).page()),
                });
                trail.extend(page.map(|(label, icon)| {
                    let mut page = Crumb::new(label, None);
                    page.icon = Some(icon);
                    page.pages = true;
                    page
                }));
            }
            Page::Overview | Page::Catalogs | Page::ProjectHome | Page::Project => {
                trail.push(self.projects_crumb());
                match base {
                    Page::Catalogs => {
                        trail.push(Crumb::new(t!("catalogs.title").to_string(), Some(Page::Catalogs)));
                        let list = self.catalogs.list;
                        let mut page = Crumb::new(t!(format!("catalogs.{}", list.key())).to_string(), None);
                        page.icon = Some(crate::menu_proyecto::catalogs::icon(list));
                        page.pages = true;
                        trail.push(page);
                    }
                    Page::ProjectHome => trail.extend(self.project_crumb()),
                    Page::Project if self.form_from_menu() => {
                        trail.extend(self.project_crumb());
                        trail.push(Crumb::new(t!("project_browser.edit_data").to_string(), None));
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
        let tab = self.connection_tabs_list().into_iter().find(|(page, ..)| *page == self.page);
        trail.extend(tab.map(|(_, label, _)| Crumb::new(label, None)));
    }

    /// Proyectos, and from it the catalogs, the open project and the projects of the list.
    fn projects_crumb(&self) -> Crumb {
        let mut crumb = Crumb::new(t!("nav.projects").to_string(), Some(Page::Overview));
        if self.session.as_ref().is_some_and(|session| session.has_bix_tables()) {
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
        menu.extend(session.projects.iter().map(|project| (project.name.clone(), IconName::FolderOpen, Jump::Project(project.name.clone()))));
        menu
    }

    /// The open project's menu («Menú»; the project's name on hover), and from it its modules.
    fn project_crumb(&self) -> Option<Crumb> {
        let project = self.current_project()?;
        let mut crumb = Crumb::new(t!("nav.menu").to_string(), Some(Page::ProjectHome));
        crumb.icon = Some(IconName::Building2);
        crumb.hint = Some(project.name.clone());
        crumb.next = Some(Self::works_menu);
        Some(crumb)
    }

    /// The paths of the open project's works: the budget and its cronograma.
    fn works_menu(&self) -> Vec<(String, IconName, Jump)> {
        vec![(t!("nav.budget").to_string(), IconName::Calculator, Jump::Page(Page::Budget)), (t!("nav.schedule").to_string(), IconName::ChartGantt, Jump::Page(Page::Schedule))]
    }

    /// The way here, one rule for every step: a step with places under it (Inicio, Proyectos,
    /// Menú, Presupuesto, Cronograma, Catálogos) opens them as a menu when pressed, the one
    /// on the way checked and the step's own page first; a step with none goes back to its
    /// page. The last step is where one is; the › between steps only separates them.
    fn trail_bar(&self, cx: &mut Context<Self>) -> Div {
        let crumbs = self.trail(cx);
        let last = crumbs.len() - 1;
        let (muted, foreground, hover) = (cx.theme().muted_foreground, cx.theme().foreground, cx.theme().muted);
        let home = cx.entity();
        let base = self.back.filter(|_| self.page.is_visit()).unwrap_or(self.page);
        let following: Vec<(Option<String>, bool)> = (0..crumbs.len()).map(|at| crumbs.get(at + 1).map_or((None, false), |next| (Some(next.label.clone()), next.pages))).collect();
        let mut bar = div().flex().items_center().gap_0p5().min_w_0().overflow_hidden().text_base();
        for (at, crumb) in crumbs.into_iter().enumerate() {
            let current = at == last;
            if at > 0 {
                bar = bar.child(Icon::new(IconName::ChevronRight).size_4().flex_none().text_color(muted));
            }
            let (next_label, next_is_page) = following[at].clone();
            let has_menu = !current && (next_is_page || crumb.next.is_some());
            if !has_menu {
                let step = div()
                    .id(("crumb", at))
                    .flex()
                    .flex_shrink(1.)
                    .items_center()
                    .gap_1p5()
                    .h(title_bar::CONTROL)
                    .px_2()
                    .rounded_md()
                    .min_w_0()
                    .children(crumb.icon.map(title_bar::icon))
                    .child(div().truncate().max_w(px(220.)).child(crumb.label))
                    .when_some(crumb.hint, |step, hint| step.tooltip(tip(hint)))
                    .map(|step| if current { step.font_semibold().text_color(foreground) } else { step.text_color(muted) })
                    .when_some(crumb.to.filter(|_| !current && !self.busy), |step, page| {
                        step.cursor_pointer().hover(move |step| step.bg(hover).text_color(foreground)).on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
                    });
                bar = bar.child(step);
                continue;
            }
            let mut button = Button::new(("crumb", at)).ghost().small().label(crumb.label.clone()).disabled(self.busy).text_color(muted);
            if let Some(icon) = crumb.icon {
                button = button.icon(icon);
            }
            if let Some(hint) = crumb.hint.clone() {
                button = button.tooltip(hint);
            }
            // The step before a page of the budget, the cronograma or Catálogos: that place's pages.
            if next_is_page {
                if base == Page::Budget
                    && let Some(budget) = self.budget.clone()
                {
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| crate::presupuesto::Budget::page_menu(&budget, menu, cx)));
                    continue;
                }
                if base == Page::Schedule
                    && let Some(schedule) = self.budget.as_ref().and_then(|budget| budget.read(cx).opened_schedule())
                {
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| crate::cronograma::Schedule::page_menu(&schedule, menu, cx)));
                    continue;
                }
                if base == Page::Catalogs {
                    let home = home.clone();
                    bar = bar.child(button.dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, cx| crate::menu_proyecto::catalogs::pages_menu(&home, menu, cx)));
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
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .flex()
            .items_center()
            .justify_center()
            .text_base()
            .font_bold()
            .child("B")
            .tooltip(crate::comun::tip(t!("nav.welcome")))
            .when(!self.busy, |logo| logo.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Welcome, cx))));
        let search = div()
            .id("top-search")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .w(title_bar::SEARCH)
            .h(title_bar::CONTROL)
            .px_3()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(band)
            .text_base()
            .text_color(muted)
            .cursor_pointer()
            .hover(move |search| search.border_color(muted))
            .child(title_bar::icon(IconName::Search))
            .child(div().flex_1().child(t!("palette.open")))
            // The palette's keys as the platform writes them (Ctrl+K, ⌘K on a Mac).
            .children(Keystroke::parse("secondary-k").ok().map(|keys| Kbd::new(keys).outline()))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)));
        let connection = div()
            .id("top-connection")
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .h(title_bar::CONTROL)
            .px_3()
            .rounded_md()
            .text_base()
            .max_w(px(200.))
            .when(on_connection, |chip| chip.bg(theme.accent).text_color(theme.accent_foreground))
            .when(!on_connection, |chip| chip.hover(move |chip| chip.bg(band)))
            // The database's icon, colored by how it is connected.
            .child(title_bar::icon(IconName::Database).text_color(dot))
            .child(div().truncate().child(state))
            .tooltip(crate::comun::tip(t!("nav.server")))
            .when(!self.busy, |chip| chip.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.visit(this.connection_page(), cx))));
        let (other, icon, tip) = crate::comun::estilo::theme::other(cx);
        // What is clicked covers the bar: on Windows the bar is the window's caption, and a press
        // that reaches it moves the window instead of clicking. The empty room still moves it.
        let way = div().flex().items_center().gap_2().flex_1().min_w_0().child(logo.occlude()).child(div().occlude().child(self.version_chip(cx))).child(self.trail_bar(cx).occlude());
        let tools = div()
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .child(search)
            .child(connection)
            .child(Button::new("top-theme").ghost().icon(icon).tooltip(tip).on_click(move |_, _, cx| crate::comun::estilo::theme::apply(other, cx)))
            .child(
                Button::new("top-settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .tooltip(t!("nav.settings"))
                    .selected(self.page == Page::Settings)
                    .disabled(self.busy)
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
            Page::Database => (t!("header.database_title"), t!("header.database_subtitle")),
            Page::Local => (t!("header.local_title"), t!("header.local_subtitle")),
            Page::Remote => (t!("header.remote_title"), t!("header.remote_subtitle")),
            Page::Hosting => (t!("header.hosting_title"), t!("header.hosting_subtitle")),
            Page::Project if self.open_project_name().is_some() => (t!("project_form.edit_title"), t!("header.project_subtitle")),
            Page::Project => (t!("project_form.new_title"), t!("header.project_subtitle")),
            // The open project by its name, its data in one line.
            Page::ProjectHome => {
                let Some(project) = self.current_project() else { return Default::default() };
                return (project.name.clone(), String::new());
            }
            Page::Settings => (t!("header.settings_title"), t!("header.settings_subtitle")),
            Page::Budget => (t!("budget.title"), t!("budget.subtitle")),
            Page::Schedule => (t!("schedule.title"), t!("schedule.subtitle")),
            Page::Users => (t!("users.title"), t!("users.hint")),
            Page::Catalogs => (t!("catalogs.title"), t!("catalogs.subtitle")),
        };
        (title.to_string(), subtitle.to_string())
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let (title, subtitle) = self.title();
        let projects = self.page == Page::Overview && self.side == super::Side::Projects && self.session.as_ref().is_some_and(|session| session.has_bix_tables());
        let band = div().flex().flex_col().px_8().pt_6().pb_4().bg(cx.theme().background).border_b_1().border_color(cx.theme().border);
        // The open project: one framed block, centred, with its name whole (it can be a long
        // sentence), its data as tags and what is done to the whole project under them.
        if self.page == Page::ProjectHome {
            let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
            let facts =
                self.project_facts().into_iter().map(|fact| div().px_2p5().py_0p5().rounded_full().border_1().border_color(border).bg(cx.theme().background).text_xs().text_color(muted).child(fact));
            return band.child(
                column()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .p_5()
                    .rounded_xl()
                    .border_1()
                    .border_color(border)
                    .bg(cx.theme().muted)
                    .child(div().w_full().text_center().text_lg().font_bold().child(title))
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
        if self.project_editor_dirty {
            self.project_editor_dirty = false;
            if let Some(editor) = &self.project_editor {
                let return_to = editor.return_to;
                if let Some(saved) = editor.saved.clone() {
                    let mut rebuilt = crate::menu_proyecto::projects::ProjectEditor::new(Some(&saved), window, cx);
                    rebuilt.return_to = return_to;
                    self.project_editor = Some(rebuilt);
                }
            }
        }
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::app_key))
            .flex()
            .flex_col()
            .child(self.title_bar(window, cx))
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
            Page::Database => self.database_hub(cx).into_any_element(),
            Page::Local => self.local_panel(cx).into_any_element(),
            Page::Remote => self.remote_panel(cx).into_any_element(),
            Page::Hosting => self.hosting_panel(cx).into_any_element(),
            Page::Project => self.project_form(cx).into_any_element(),
            Page::ProjectHome => self.project_menu(cx).into_any_element(),
            Page::Settings => self.settings_panel(cx).into_any_element(),
            Page::Users => self.users_panel(cx).into_any_element(),
            Page::Catalogs => self.catalogs_panel(cx).into_any_element(),
            // The rest of the window: the way back is the title bar's trail.
            Page::Budget => div().size_full().children(self.budget.clone()).into_any_element(),
            Page::Schedule => div().size_full().children(self.budget.as_ref().and_then(|budget| budget.read(cx).opened_schedule())).into_any_element(),
        };
        // What went wrong, and what the session must say (only reads…), above the page; the
        // rest of the messages go on the status bar.
        let notice = self.session.as_ref().and_then(|s| s.notice.clone()).filter(|notice| notice.as_str() != &*self.message);
        let alert = (self.error || notice.is_some()).then(|| {
            let color = if self.error { cx.theme().danger } else { cx.theme().warning };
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
                .child(div().flex().flex_col().gap_1().flex_1().min_w_0().when(self.error, |text| text.child(div().text_color(cx.theme().danger).child(self.message.clone()))).children(notice))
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
                    .when(self.busy || self.error, |content| content.child(alert.unwrap_or_else(|| div().px_4().py_2().text_sm().child(self.message.clone()))))
                    .child(div().flex_1().min_h_0().child(body)),
            );
        }
        // The connection's pages share their tabs; the page that lists them needs none.
        let body = if self.page.is_connection() && self.page != Page::Database { div().flex().flex_col().gap_5().child(self.connection_tabs(cx)).child(body).into_any_element() } else { body };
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
            .child(div().flex_1().min_w_0().truncate().when(!self.error, |text| text.child(self.message.clone())))
            .children(self.session.as_ref().map(|session| div().flex_none().truncate().child(session.location().to_string())));
        let page = column().flex().flex_col().gap_5().children(alert).child(body);
        // A page with a long list fills the window and its list scrolls (a list inside a page
        // that scrolls whole has no height of its own, so it would never scroll); the rest
        // scroll whole.
        let workspace = match self.page.fills() {
            true => div().flex_1().min_h_0().flex().flex_col().p_8().child(page.flex_1().min_h_0()),
            false => div().flex_1().min_h_0().child(div().id("workspace-scroll").size_full().overflow_y_scroll().child(div().p_8().child(page))),
        };
        // Proyectos and Catálogos, connected: the side bar on the left, the page beside it.
        if self.has_side_bar() {
            let main = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(self.header(cx)).child(workspace);
            return shell.child(div().flex_1().min_h_0().flex().child(self.side_bar(cx)).child(main)).child(status);
        }
        shell.child(self.header(cx)).child(workspace).child(status)
    }
}
