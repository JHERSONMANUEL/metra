//! The side bar of Proyectos: the server on top, its namespaces and databases, the projects,
//! «Copias y proyectos» (BIX Conversiones, a plugin of its own: `plugin`) and the catalogs.
//! Plain entries, nothing folds: each one shows its list on the right, where the projects are.
//! Namespaces and databases: find, use, create and remove, each from its own list.

use bix_backup::plugin::Task;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::Input,
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::inicio::{
    Command, CreateForm, Home, Page, Side,
    layout::{card, field, heading, pill},
};

/// The bar's width: room for «Exportar proyectos» and a short value beside each entry.
const WIDTH: f32 = 248.;

impl Home {
    /// Whether the page shows the side bar: Proyectos and Catálogos, once connected.
    pub(crate) fn has_side_bar(&self) -> bool {
        self.session.is_some() && matches!(self.page, Page::Overview | Page::Catalogs)
    }

    pub(crate) fn side_bar(&self, cx: &mut Context<Self>) -> Div {
        let menu = self.server_menu(cx);
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let Some(session) = &self.session else {
            return div();
        };
        let on_projects = self.page == Page::Overview;
        let namespace = session.namespace.clone().unwrap_or_default();
        let database = session.database.clone().unwrap_or_default();
        let projects = if session.database.is_some() { session.projects.len().to_string() } else { String::new() };
        let server = div()
            .flex()
            .items_center()
            .gap_2p5()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(theme.secondary)
            .child(
                div()
                    .relative()
                    .size_8()
                    .flex_none()
                    .rounded_lg()
                    .bg(theme.success.opacity(0.15))
                    .text_color(theme.success)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(IconName::Server).small())
                    .child(div().absolute().bottom_0().right_0().size_2().rounded_full().bg(theme.success).border_1().border_color(theme.secondary)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().text_sm().font_semibold().truncate().child(self.server_title()))
                    .child(div().text_xs().text_color(muted).truncate().child(session.location().to_string())),
            )
            .child(div().flex_1())
            .child(menu);
        let plugin = super::plugin::converter().is_some();
        let plugin_ready = plugin && !self.plugin_open && !self.busy && session.database.is_some();
        // Bringing projects in writes them: only who may manage projects.
        let import_ready = plugin_ready && session.may_manage_projects();
        div()
            .w(px(WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_0p5()
            .px_2()
            .py_3()
            .bg(theme.background)
            .border_r_1()
            .border_color(border)
            .child(server)
            .child(label(t!("side.database"), cx))
            .child(
                self.entry("side-namespaces", IconName::Layers, t!("side.namespaces"), namespace, on_projects && self.side == Side::Namespaces, true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Namespaces, cx))),
            )
            .child(
                self.entry("side-databases", IconName::Database, t!("side.databases"), database, on_projects && self.side == Side::Databases, session.namespace.is_some(), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Databases, cx))),
            )
            .child(
                self.entry("side-projects", IconName::FolderClosed, t!("side.projects"), projects, on_projects && self.side == Side::Projects, session.database.is_some(), cx)
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Projects, cx))),
            )
            // BIX Conversiones: its own program, opened for one task and closed after it.
            .child(label(t!("side.backups"), cx))
            .child(
                self.entry("side-import", IconName::ArrowDown, t!("side.import"), String::new(), false, import_ready, cx)
                    .pl_5()
                    .on_click(cx.listener(|this, _, _, cx| this.open_plugin(Task::Import, cx))),
            )
            .child(
                self.entry("side-export", IconName::ArrowUp, t!("side.export"), String::new(), false, plugin_ready, cx)
                    .pl_5()
                    .on_click(cx.listener(|this, _, _, cx| this.open_plugin(Task::Export, cx))),
            )
            .child(soon("side-backup", IconName::RefreshCw, t!("side.backup"), cx))
            .child(soon("side-migrate", IconName::ArrowRight, t!("side.migrate"), cx))
            .when(!plugin, |bar| bar.child(div().px_2().pl_5().pt_1().text_xs().text_color(muted).child(t!("side.plugin_missing"))))
            .when(self.plugin_open, |bar| bar.child(div().px_2().pl_5().pt_1().text_xs().text_color(muted).child(t!("plugin.open"))))
            .child(label(t!("side.shared"), cx))
            .child(self.entry("side-catalogs", IconName::BookOpen, t!("catalogs.title"), String::new(), self.page == Page::Catalogs, session.has_bix_tables(), cx).on_click(cx.listener(
                |this, _, _, cx| {
                    if !this.busy && this.session.as_ref().is_some_and(|session| session.has_bix_tables()) {
                        this.navigate(Page::Catalogs, cx);
                    }
                },
            )))
    }

    /// What is done to the connection, from its header: read the server again, its users, the
    /// servers, stop the one this BIX started, disconnect.
    fn server_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let home = cx.entity().downgrade();
        let users = self.session.as_ref().is_some_and(|session| session.can_manage_users && session.database.is_some());
        let own_host = self.active_host_id().is_some();
        Button::new("side-server-menu")
            .ghost()
            .small()
            .icon(IconName::ChevronDown)
            .tooltip(t!("side.server_menu"))
            .disabled(self.busy)
            .dropdown_menu(move |menu, _, _| {
                let (refresh, people, servers, stop, leave) = (home.clone(), home.clone(), home.clone(), home.clone(), home.clone());
                menu.item(PopupMenuItem::new(t!("connections.refresh_server")).icon(IconName::RefreshCw).on_click(move |_, _, cx| {
                    let _ = refresh.update(cx, |this, cx| this.execute(Command::RefreshServer, cx));
                }))
                .when(users, |menu| {
                    menu.item(PopupMenuItem::new(t!("admin.manage_users")).icon(IconName::Users).on_click(move |_, _, cx| {
                        let _ = people.update(cx, |this, cx| this.navigate(Page::Users, cx));
                    }))
                })
                .item(PopupMenuItem::new(t!("launcher.manage_servers")).icon(IconName::Server).on_click(move |_, _, cx| {
                    let _ = servers.update(cx, |this, cx| {
                        this.settings_section = crate::inicio::settings::Section::Servers;
                        this.navigate(Page::Settings, cx);
                    });
                }))
                .separator()
                .when(own_host, |menu| {
                    menu.item(PopupMenuItem::new(t!("actions.stop_server")).on_click(move |_, _, cx| {
                        let _ = stop.update(cx, |this, cx| {
                            if let Some(id) = this.active_host_id() {
                                this.stop_host(&id, cx);
                            }
                        });
                    }))
                })
                .item(PopupMenuItem::new(t!("actions.disconnect")).icon(IconName::Unplug).on_click(move |_, _, cx| {
                    let _ = leave.update(cx, |this, cx| this.disconnect(cx));
                }))
            })
            .into_any_element()
    }

    /// What the server header calls the connection: this computer, the local space or a server.
    fn server_title(&self) -> String {
        let Some(session) = &self.session else { return String::new() };
        if session.profile.hosted {
            t!("connections.this_laptop_server").to_string()
        } else if session.profile.mode.as_deref() != Some("remote") {
            t!("connections.local_space").to_string()
        } else {
            t!("connections.remote_server").to_string()
        }
    }

    /// An entry: its icon, its name and, at the right, what is chosen in it.
    #[allow(clippy::too_many_arguments)]
    fn entry(&self, id: &'static str, icon: IconName, text: impl Into<SharedString>, value: String, chosen: bool, enabled: bool, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        let (accent, primary, muted) = (theme.accent, theme.primary, theme.muted_foreground);
        let hover = theme.muted;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2p5()
            .px_2()
            .py_1p5()
            .rounded_md()
            .text_sm()
            .child(Icon::new(icon).small().text_color(if chosen { primary } else { muted }))
            .child(div().flex_1().min_w_0().truncate().child(text.into()))
            .when(!value.is_empty(), |row| row.child(div().max_w(px(92.)).px_1p5().rounded_sm().bg(hover).truncate().text_xs().text_color(muted).child(value)))
            .border_l_2()
            .border_color(if chosen { primary } else { gpui::transparent_black() })
            .when(chosen, |row| row.bg(accent).text_color(primary).font_semibold())
            .when(enabled && !self.busy && !chosen, |row| row.cursor_pointer().hover(move |row| row.bg(hover)))
            .when(!enabled, |row| row.opacity(0.5))
    }

    /// Shows `side` on the right of Proyectos, with nothing filtered.
    pub(crate) fn show_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let session = self.session.as_ref();
        let enabled = match side {
            Side::Namespaces => true,
            Side::Databases => session.is_some_and(|session| session.namespace.is_some()),
            Side::Projects => session.is_some_and(|session| session.database.is_some()),
        };
        if self.busy || !enabled {
            return;
        }
        self.side = side;
        // From Catálogos, by the way out that lets its lists go.
        if self.page == Page::Overview {
            self.form = None;
            cx.notify();
        } else {
            self.navigate(Page::Overview, cx);
        }
    }

    /// The right of Proyectos for the side bar's choice.
    pub(crate) fn side_panel(&self, cx: &mut Context<Self>) -> Div {
        match self.side {
            Side::Projects => self.project_panel(cx),
            Side::Namespaces => self.namespace_list(cx),
            Side::Databases => self.database_list(cx),
        }
    }

    /// The namespaces of the server: find, use, create, remove.
    fn namespace_list(&self, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else { return div() };
        let names = session.namespaces.iter().map(String::as_str);
        self.resource_list(Resource::Namespace, names, session.namespace.as_deref(), session.can_create_namespace, t!("connections.no_namespaces").to_string(), cx)
    }

    /// The databases of the namespace in use: find, use, create, remove.
    fn database_list(&self, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else { return div() };
        let names = session.databases.iter().map(String::as_str);
        let empty = if session.namespace.is_none() { t!("connections.pick_namespace_first") } else { t!("connections.no_databases") }.to_string();
        let manage = session.namespace.is_some() && session.can_create_database;
        self.resource_list(Resource::Database, names, session.database.as_deref(), manage, empty, cx)
    }

    /// One card: its head (what it is, how many, search, create), the create form when open,
    /// and a row per name (in use, or use; remove from its menu). `manage`: may create and remove.
    fn resource_list<'a>(&self, kind: Resource, names: impl Iterator<Item = &'a str>, current: Option<&str>, manage: bool, empty: String, cx: &mut Context<Self>) -> Div {
        let (title, hint, icon) = match kind {
            Resource::Namespace => (t!("connections.namespaces"), t!("connections.namespaces_hint"), IconName::Layers),
            Resource::Database => (t!("connections.databases"), t!("connections.databases_hint"), IconName::Database),
        };
        let query = self.side_query.read(cx).value().trim().to_lowercase();
        let theme = cx.theme();
        let (muted, border, success, primary, hover) = (theme.muted_foreground, theme.border, theme.success, theme.primary, theme.muted);
        let home = cx.entity().downgrade();
        let busy = self.busy;
        let mut total = 0;
        let mut rows = Vec::new();
        for name in names {
            total += 1;
            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                continue;
            }
            let in_use = current == Some(name);
            let value = name.to_owned();
            let id = SharedString::from(format!("{}:{name}", kind.id()));
            let (use_it, remove_it) = (home.clone(), home.clone());
            let (to_use, to_remove) = (value.clone(), value.clone());
            let menu = Button::new(SharedString::from(format!("{id}:menu"))).ghost().xsmall().icon(IconName::Ellipsis).disabled(busy).dropdown_menu(move |menu, _, _| {
                let (use_it, remove_it, to_use, to_remove) = (use_it.clone(), remove_it.clone(), to_use.clone(), to_remove.clone());
                menu.when(!in_use, |menu| {
                    menu.item(PopupMenuItem::new(t!("side.use")).icon(IconName::Check).on_click(move |_, _, cx| {
                        let _ = use_it.update(cx, |this, cx| this.use_resource(kind, to_use.clone(), cx));
                    }))
                })
                .when(manage, |menu| {
                    menu.when(!in_use, |menu| menu.separator()).item(PopupMenuItem::new(t!("side.remove")).icon(IconName::Delete).on_click(move |_, window, cx| {
                        let _ = remove_it.update(cx, |this, cx| this.confirm_remove(kind, to_remove.clone(), window, cx));
                    }))
                })
            });
            let row = div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_2p5()
                .border_t_1()
                .border_color(border)
                .hover(move |row| row.bg(hover))
                .child(
                    div()
                        .size_8()
                        .flex_none()
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(in_use, |tile| tile.bg(success.opacity(0.15)).text_color(success))
                        .when(!in_use, |tile| tile.bg(hover).text_color(muted))
                        .child(Icon::new(icon).small()),
                )
                .child(div().flex_1().min_w_0().truncate().text_sm().font_semibold().child(value.clone()))
                .when(in_use, |row| row.child(pill(t!("side.in_use").to_string(), cx)))
                .when(!in_use, |row| {
                    row.child(Button::new(id.clone()).outline().small().label(t!("side.use")).disabled(busy).on_click(cx.listener(move |this, _, _, cx| this.use_resource(kind, value.clone(), cx))))
                })
                .child(menu);
            rows.push(row);
        }
        let count = div().px_2().rounded_full().bg(hover).text_xs().text_color(muted).child(total.to_string());
        let new = Button::new(SharedString::from(format!("new-{}", kind.id())))
            .primary()
            .small()
            .icon(IconName::Plus)
            .label(t!("common.create"))
            .disabled(busy || !manage)
            .on_click(cx.listener(move |this, _, window, cx| this.open_form(kind.form(), window, cx)));
        let head = div()
            .flex()
            .items_center()
            .gap_3()
            .p_4()
            .child(div().size_10().flex_none().rounded_lg().bg(primary.opacity(0.12)).text_color(primary).flex().items_center().justify_center().child(Icon::new(icon)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().flex().items_center().gap_2().child(div().text_base().font_semibold().child(title)).child(count))
                    .child(div().text_sm().text_color(muted).truncate().child(hint)),
            )
            .child(div().w(px(220.)).child(Input::new(&self.side_query).small().prefix(Icon::new(IconName::Search).small()).cleanable(true)))
            .child(new);
        let form = self.form.filter(|form| *form == kind.form()).map(|form| div().px_4().py_4().border_t_1().border_color(border).bg(hover.opacity(0.5)).child(self.create_form(form, cx)));
        let list = card(cx).p_0().gap_0().overflow_hidden().child(head).children(form);
        if rows.is_empty() {
            let said = if query.is_empty() { empty } else { t!("side.nothing_found").to_string() };
            return list.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py_10()
                    .border_t_1()
                    .border_color(border)
                    .child(div().size_10().rounded_full().bg(hover).text_color(muted).flex().items_center().justify_center().child(Icon::new(if query.is_empty() { icon } else { IconName::Search })))
                    .child(div().text_sm().text_color(muted).child(said)),
            );
        }
        list.children(rows)
    }

    /// Works in `name`: a namespace shows its databases next; a database, its projects.
    fn use_resource(&mut self, kind: Resource, name: String, cx: &mut Context<Self>) {
        let command = match kind {
            Resource::Namespace => {
                self.side = Side::Databases;
                Command::Namespace(name)
            }
            Resource::Database => {
                self.side = Side::Projects;
                Command::Database(name)
            }
        };
        self.execute(command, cx);
    }

    /// Asks before removing a namespace or a database: everything in it goes, with no way back.
    fn confirm_remove(&mut self, kind: Resource, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let home = cx.entity().downgrade();
        let (title, warning) = match kind {
            Resource::Namespace => (t!("side.remove_namespace", name = name), t!("side.remove_namespace_warning", name = name)),
            Resource::Database => (t!("side.remove_database", name = name), t!("side.remove_database_warning", name = name)),
        };
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (home, name) = (home.clone(), name.clone());
            dialog.title(title.clone()).description(warning.to_string()).confirm().ok_text(t!("side.remove")).ok_variant(gpui_kit::component::button::ButtonVariant::Danger).on_ok(move |_, _, cx| {
                let command = match kind {
                    Resource::Namespace => Command::RemoveNamespace(name.clone()),
                    Resource::Database => Command::RemoveDatabase(name.clone()),
                };
                let _ = home.update(cx, |this, cx| this.execute(command, cx));
                true
            })
        });
    }

    /// Creating a namespace or a database: its name, and create or cancel.
    fn create_form(&self, form: CreateForm, cx: &mut Context<Self>) -> Div {
        let title = if form == CreateForm::Namespace { t!("connections.create_namespace").to_string() } else { t!("connections.create_database").to_string() };
        let description = if form == CreateForm::Namespace { t!("connections.namespace_hint").to_string() } else { t!("connections.database_hint").to_string() };
        div().flex().flex_col().gap_3().child(heading(title.clone(), description, cx)).child(field(t!("connections.resource_name"), &self.fields.resource, self.busy, cx)).child(
            div().flex().gap_2().child(Button::new("submit-resource").primary().label(title).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.create_resource(cx)))).child(
                Button::new("cancel-resource").ghost().label(t!("common.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| {
                    this.form = None;
                    cx.notify();
                })),
            ),
        )
    }
}

#[derive(Clone, Copy)]
enum Resource {
    Namespace,
    Database,
}

impl Resource {
    fn id(self) -> &'static str {
        match self {
            Self::Namespace => "namespace",
            Self::Database => "database",
        }
    }

    fn form(self) -> CreateForm {
        match self {
            Self::Namespace => CreateForm::Namespace,
            Self::Database => CreateForm::Database,
        }
    }
}

/// A group's name over its entries.
fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    let text: SharedString = text.into();
    div().px_2().pt_5().pb_1p5().text_xs().font_semibold().text_color(cx.theme().muted_foreground).child(text.to_uppercase())
}

/// An entry still to come: shown, not chosen.
fn soon(id: &'static str, icon: IconName, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let muted = cx.theme().muted_foreground;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2p5()
        .px_2()
        .pl_5()
        .py_1p5()
        .text_sm()
        .opacity(0.5)
        .child(Icon::new(icon).small().text_color(muted))
        .child(div().flex_1().child(text.into()))
        .child(div().px_1p5().rounded_full().border_1().border_color(cx.theme().border).text_xs().text_color(muted).child(t!("side.soon")))
}
