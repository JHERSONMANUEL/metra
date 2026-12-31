//! Left navigation sidebar for Proyectos & Catálogos using GPUI Kit's native `Sidebar`
//! (`SidebarHeader`, `SidebarGroup`, `SidebarMenu`, `SidebarMenuItem`, `SidebarToggleButton`),
//! plus the right-hand Grupos and Bases de datos management panels.

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Collapsible, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        sidebar::{Sidebar, SidebarCollapsible, SidebarGroup, SidebarHeader, SidebarMenu, SidebarMenuItem, SidebarToggleButton},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::scoped_db::SyncPhase;
use metra_ui::form::{Tone, badge, card, empty_state_hint, field, heading, pill, pill_toned};
use rust_i18n::t;

use crate::{
    inicio::{Command, CreateForm, Home, Page, Side},
    proyecto::plugin::BackupScope,
};

/// Expanded width of the left navigation sidebar.
const WIDTH: f32 = 256.;

impl Home {
    /// Whether the page shows the left sidebar (Proyectos and Catálogos once connected).
    pub(crate) fn has_side_bar(&self) -> bool {
        self.session.is_some() && matches!(self.page, Page::Overview | Page::Catalogs)
    }

    pub(crate) fn side_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.session else {
            return div().into_any_element();
        };
        let on_projects = self.page == Page::Overview;
        let collapsed = self.sidebar_collapsed;

        let ns_suffix = session.namespace.clone().unwrap_or_default();
        let db_suffix = session.database.clone().unwrap_or_default();
        let proj_suffix = if session.database.is_some() { session.total_projects.to_string() } else { String::new() };

        let workspace_group_label = if session.is_cloud_org() {
            t!("side.organization")
        } else if session.is_remote() {
            t!("side.remote_db")
        } else {
            t!("side.local_space")
        };

        let is_remote = session.is_remote();
        let root_path = if is_remote { session.replica_root() } else { std::path::Path::new(session.location()) };
        let root_folder_name = root_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_path.display().to_string());
        let workspace_menu = SidebarMenu::new()
            .child(
                SidebarMenuItem::new(if is_remote { "Carpeta réplicas" } else { "Carpeta principal" })
                    .id("side-main-folder")
                    .icon(IconName::FolderOpen)
                    .disable(self.status.busy)
                    .when(!root_folder_name.is_empty(), |item| item.suffix(move |_, cx| sidebar_chip(root_folder_name.clone(), cx)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_remote {
                            this.show_side(Side::Namespaces, cx);
                        } else {
                            this.pick_main_local_folder(cx);
                        }
                    })),
            )
            .child(
                SidebarMenuItem::new(t!("side.namespaces"))
                    .id("side-namespaces")
                    .icon(IconName::Layers)
                    .active(on_projects && self.side == Side::Namespaces)
                    .disable(self.status.busy)
                    .when(!ns_suffix.is_empty(), |item| item.suffix(move |_, cx| sidebar_chip(ns_suffix.clone(), cx)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Namespaces, cx))),
            )
            .child(
                SidebarMenuItem::new(t!("side.databases"))
                    .id("side-databases")
                    .icon(IconName::Database)
                    .active(on_projects && self.side == Side::Databases)
                    .disable(self.status.busy || session.namespace.is_none())
                    .when(!db_suffix.is_empty(), |item| item.suffix(move |_, cx| sidebar_chip(db_suffix.clone(), cx)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Databases, cx))),
            )
            .child(
                SidebarMenuItem::new(t!("side.projects"))
                    .id("side-projects")
                    .icon(IconName::FolderClosed)
                    .active(on_projects && self.side == Side::Projects)
                    .disable(self.status.busy || session.database.is_none())
                    .when(!proj_suffix.is_empty(), |item| item.suffix(move |_, cx| sidebar_count_chip(proj_suffix.clone(), cx)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_side(Side::Projects, cx))),
            );

        let ext_path = self.saved.as_ref().and_then(|c| c.external_catalog.as_deref()).filter(|s| !s.trim().is_empty());
        let ext_active = self.external_catalog_active && ext_path.is_some();
        let ext_label: SharedString = ext_path
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Catálogo externo".to_owned())
            .into();
        let ext_has_path = ext_path.is_some();
        let ext_dot_color = if ext_active { cx.theme().success } else { cx.theme().danger };
        let home_clear = cx.entity().downgrade();

        let shared_menu = SidebarMenu::new()
            .child(
                SidebarMenuItem::new(t!("catalogs.title"))
                    .id("side-catalogs")
                    .icon(IconName::BookOpen)
                    .active(self.page == Page::Catalogs)
                    .disable(self.status.busy || !session.has_metra_tables())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.status.busy && this.session.as_ref().is_some_and(|session| session.has_metra_tables()) {
                            this.navigate(Page::Catalogs, cx);
                        }
                    })),
            )
            .child(
                SidebarMenuItem::new(ext_label)
                    .id("side-external-catalog")
                    .icon(IconName::Database)
                    .suffix(move |_, _| {
                        let home_clear = home_clear.clone();
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().size_2().rounded_full().bg(ext_dot_color))
                            .when(ext_has_path, |row| {
                                row.child(
                                    Button::new("clear-external-catalog")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip("Quitar catálogo externo")
                                        .on_click(move |_, _, cx| {
                                            let _ = home_clear.update(cx, |this, cx| this.clear_external_catalog(cx));
                                        }),
                                )
                            })
                    })
                    .disable(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_external_catalog(cx))),
            );

        let header = self.sidebar_header(cx);
        let footer = self.sidebar_footer(cx);

        Sidebar::<SidebarGroup<SidebarMenu>>::new("metra-sidebar")
            .w(px(WIDTH))
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(collapsed)
            .header(header)
            .child(SidebarGroup::new(workspace_group_label).child(workspace_menu))
            .child(SidebarGroup::new(t!("side.shared")).child(shared_menu))
            .footer(footer)
            .into_any_element()
    }

    /// Workspace switcher header at the top of the sidebar (`SidebarHeader` + `DropdownMenu`).
    fn sidebar_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = &self.session else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let home = cx.entity().downgrade();
        let collapsed = self.sidebar_collapsed;

        let (ws_icon, dot_color) = if session.is_remote() {
            let icon = if session.is_cloud_org() { IconName::Cloud } else { IconName::Globe };
            let dot = match session.sync_status().phase {
                SyncPhase::Synced | SyncPhase::Local => theme.success,
                SyncPhase::Pending => theme.warning,
                SyncPhase::Syncing => theme.primary,
                SyncPhase::Offline => theme.danger,
            };
            (icon, dot)
        } else {
            (IconName::HardDrive, theme.success)
        };

        let title = self.workspace_display_title();
        let subtitle = self.workspace_display_subtitle();
        let can_users = session.can_manage_users && session.database.is_some();
        let can_sync = session.is_remote() && session.database.is_some();

        let icon_tile = div()
            .relative()
            .size_8()
            .flex_none()
            .rounded_lg()
            .bg(dot_color.opacity(0.14))
            .text_color(dot_color)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(ws_icon).small())
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .size_2()
                    .rounded_full()
                    .bg(dot_color)
                    .border_1()
                    .border_color(theme.tokens.sidebar),
            );

        SidebarHeader::new()
            .collapsed(collapsed)
            .when(collapsed, |hdr| hdr.justify_center().p_1())
            .cursor_pointer()
            .child(icon_tile)
            .when(!collapsed, |hdr| {
                hdr.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().font_semibold().truncate().child(title))
                        .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(subtitle)),
                )
                .child(Icon::new(IconName::ChevronDown).xsmall().text_color(theme.muted_foreground))
            })
            .dropdown_menu(move |menu, _, _| {
                let (local_pick, remote_cfg, refresh, sync, people, leave) =
                    (home.clone(), home.clone(), home.clone(), home.clone(), home.clone(), home.clone());
                menu.item(PopupMenuItem::new("Carpeta local…").icon(IconName::HardDrive).on_click(move |_, _, cx| {
                    let _ = local_pick.update(cx, |this, cx| this.visit(Page::Local, cx));
                }))
                .item(PopupMenuItem::new("Configurar remoto…").icon(IconName::Globe).on_click(move |_, _, cx| {
                    let _ = remote_cfg.update(cx, |this, cx| this.visit(Page::Remote, cx));
                }))
                .separator()
                .item(PopupMenuItem::new(t!("connections.refresh_server")).icon(IconName::RefreshCw).on_click(move |_, _, cx| {
                    let _ = refresh.update(cx, |this, cx| this.execute(Command::RefreshServer, cx));
                }))
                .when(can_sync, |menu| {
                    menu.item(PopupMenuItem::new(t!("connections.sync_now")).icon(IconName::CloudSync).on_click(move |_, _, cx| {
                        let _ = sync.update(cx, |this, cx| this.execute(Command::SyncNow, cx));
                    }))
                })
                .when(can_users, |menu| {
                    menu.item(PopupMenuItem::new(t!("admin.manage_users")).icon(IconName::Users).on_click(move |_, _, cx| {
                        let _ = people.update(cx, |this, cx| this.navigate(Page::Users, cx));
                    }))
                })
                .separator()
                .item(PopupMenuItem::new(t!("actions.disconnect")).icon(IconName::Unplug).on_click(move |_, _, cx| {
                    let _ = leave.update(cx, |this, cx| this.disconnect(cx));
                }))
            })
            .into_any_element()
    }

    /// Quiet sidebar footer with full location tooltip and collapse/expand toggle button.
    fn sidebar_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let collapsed = self.sidebar_collapsed;
        let location = self.session.as_ref().map(|s| s.location().to_owned()).unwrap_or_default();
        let toggle_label = if collapsed { t!("side.expand") } else { t!("side.collapse") };
        let toggle = SidebarToggleButton::new()
            .collapsed(collapsed)
            .accessibility_label(toggle_label.clone())
            .on_click(cx.listener(|this, _, _, cx| {
                this.sidebar_collapsed = !this.sidebar_collapsed;
                cx.notify();
            }));

        div()
            .w_full()
            .flex()
            .items_center()
            .when(collapsed, |row| row.justify_center())
            .when(!collapsed, |row| {
                row.justify_between()
                    .gap_2()
                    .px_1()
                    .child(
                        div()
                            .id("side-footer-location")
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(muted)
                            .truncate()
                            .tooltip(crate::comun::tip(location.clone()))
                            .child(location),
                    )
            })
            .child(toggle)
            .into_any_element()
    }

    /// Friendly primary name shown in the sidebar header (Org slug, folder name, or DB name).
    fn workspace_display_title(&self) -> String {
        let Some(session) = &self.session else {
            return String::new();
        };
        if let Some(org) = session.cloud_org() {
            return org.to_owned();
        }
        if !session.is_remote() {
            let path = std::path::Path::new(session.location());
            return path
                .file_name()
                .map_or_else(|| session.location().to_owned(), |name| name.to_string_lossy().into_owned());
        }
        session
            .database
            .clone()
            .unwrap_or_else(|| t!("connections.remote_server").to_string())
    }

    /// Concise mode + sync status subtitle in the sidebar header.
    fn workspace_display_subtitle(&self) -> String {
        let Some(session) = &self.session else {
            return String::new();
        };
        if !session.is_remote() {
            return t!("connections.local_space").to_string();
        }
        let phase = match session.sync_status().phase {
            SyncPhase::Synced | SyncPhase::Local => t!("connections.sync_synced"),
            SyncPhase::Pending => t!("connections.sync_pending"),
            SyncPhase::Syncing => t!("connections.sync_syncing"),
            SyncPhase::Offline => t!("connections.sync_offline"),
        };
        format!("{} · {phase}", t!("connections.remote_server"))
    }

    /// Lets the user select a local Metra `.db` file as the read-only External Master Catalog.
    pub(crate) fn pick_external_catalog(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Selecciona una base de datos de catálogo Metra (.db)".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            let check = crate::comun::on_tokio(&runtime, async move {
                metra_datos::BudgetRepository::open_external_catalog(&path).await.map(|_| path)
            })
            .await;
            let _ = this.update(cx, |home, cx| match check {
                Ok(path) => {
                    let path_str = path.to_string_lossy().into_owned();
                    let name = path.file_name().map_or_else(|| path_str.clone(), |n| n.to_string_lossy().into_owned());
                    if let Err(err) = crate::comun::config::save_external_catalog(Some(path_str.clone())) {
                        home.status.say_error(err);
                    } else {
                        home.saved.get_or_insert_with(Default::default).external_catalog = Some(path_str);
                        home.external_catalog_active = true;
                        home.status.say(format!("Catálogo externo activado: {name}"));
                    }
                    cx.notify();
                }
                Err(err) => {
                    home.status.say_error(err.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Clears the configured external catalog path from `config.turso.json`.
    pub(crate) fn clear_external_catalog(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if let Err(err) = crate::comun::config::save_external_catalog(None) {
            self.status.say_error(err);
        } else {
            if let Some(cfg) = self.saved.as_mut() {
                cfg.external_catalog = None;
            }
            self.external_catalog_active = false;
            self.status.say("Catálogo externo desconectado.");
        }
        cx.notify();
    }

    /// Shows `side` on the right of Proyectos, with nothing filtered.
    pub(crate) fn show_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let session = self.session.as_ref();
        let enabled = match side {
            Side::Namespaces => true,
            Side::Databases => session.is_some_and(|session| session.namespace.is_some()),
            Side::Projects => session.is_some_and(|session| session.database.is_some()),
        };
        if self.status.busy || !enabled {
            return;
        }
        self.side = side;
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

    /// The namespaces of the server: main folder/space summary above, then find, use, create, export, remove.
    fn namespace_list(&self, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else { return div() };
        let names = session.namespaces.iter().map(String::as_str);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.main_folder_card(session, cx))
            .child(self.resource_list(Resource::Namespace, names, session.namespace.as_deref(), session.can_create_namespace, t!("connections.no_namespaces").to_string(), cx))
    }

    /// Top card above Grupos showing the root workspace folder (or Turso Cloud org + local replica
    /// folder), total discovered groups/DBs, and one-click folder switching / Explorer access.
    fn main_folder_card(&self, session: &crate::conexion::server::ServerSession, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let busy = self.status.busy;
        let is_remote = session.is_remote();
        let total_groups = session.namespaces.len();
        let (total_dbs, total_bytes) = session.namespaces.iter().fold((0usize, 0u64), |(dbs, bytes), ns| {
            let (c, b) = session.namespace_stats(ns);
            (dbs + c, bytes + b)
        });
        let summary_pill = if is_remote {
            let mut text = format!("{total_groups} grupo(s)");
            if total_bytes > 0 {
                text.push_str(&format!(" · {} en disco", format_bytes(total_bytes)));
            }
            text
        } else {
            format!("{total_groups} grupo(s) · {total_dbs} bd · {}", format_bytes(total_bytes))
        };
        let open_dir = if is_remote { session.replica_root().to_path_buf() } else { std::path::PathBuf::from(session.location()) };
        let (icon, title, subtitle) = if is_remote {
            let org = session.cloud_org().map(|o| format!("Turso Cloud · {o}")).unwrap_or_else(|| session.location().to_owned());
            (
                IconName::Cloud,
                format!("Espacio remoto ({org})"),
                format!("Réplicas locales: {}", open_dir.display()),
            )
        } else {
            (
                IconName::FolderOpen,
                "Carpeta principal".to_owned(),
                session.location().to_owned(),
            )
        };
        card(cx)
            .flex_row()
            .items_center()
            .gap_3()
            .p_4()
            .child(badge(icon, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_sm().font_semibold().truncate().child(title))
                            .child(pill_toned(summary_pill, Tone::Muted, cx)),
                    )
                    .child(div().text_xs().text_color(muted).truncate().child(subtitle)),
            )
            .child(
                Button::new("main-folder-explore")
                    .outline()
                    .small()
                    .icon(IconName::FolderOpen)
                    .label(if is_remote { "Abrir réplicas" } else { "Abrir" })
                    .on_click(move |_, _, _| {
                        #[cfg(windows)]
                        {
                            let _ = std::process::Command::new("explorer").arg(&open_dir).spawn();
                        }
                    }),
            )
            .when(!is_remote, |row| {
                row.child(
                    Button::new("main-folder-switch")
                        .outline()
                        .small()
                        .icon(IconName::RefreshCw)
                        .label("Cambiar carpeta")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.pick_main_local_folder(cx))),
                )
            })
            .when(is_remote, |row| {
                row.child(
                    Button::new("main-folder-connection")
                        .outline()
                        .small()
                        .icon(IconName::Settings)
                        .label("Conexión")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.visit(Page::Database, cx))),
                )
            })
    }

    /// The databases of the namespace in use: find, use, create, remove.
    fn database_list(&self, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else { return div() };
        let names = session.databases.iter().map(String::as_str);
        let empty = if session.namespace.is_none() { t!("connections.pick_namespace_first") } else { t!("connections.no_databases") }.to_string();
        let manage = session.namespace.is_some() && session.can_create_database;
        self.resource_list(Resource::Database, names, session.database.as_deref(), manage, empty, cx)
    }

    /// One card: its head (what it is, how many, search, create/import), selection toolbar,
    /// the create form when open, and numbered selectable rows with full CRUD actions.
    fn resource_list<'a>(&self, kind: Resource, names: impl Iterator<Item = &'a str>, current: Option<&str>, manage: bool, empty: String, cx: &mut Context<Self>) -> Div {
        let (title, hint, icon) = match kind {
            Resource::Namespace => (t!("connections.namespaces"), t!("connections.namespaces_hint"), IconName::Layers),
            Resource::Database => (t!("connections.databases"), t!("connections.databases_hint"), IconName::Database),
        };
        let query = self.side_query.read(cx).value().trim().to_lowercase();
        let theme = cx.theme();
        let (muted, border, success, hover, primary) = (theme.muted_foreground, theme.border, theme.success, theme.muted, theme.primary);
        let home = cx.entity().downgrade();
        let busy = self.status.busy;
        let plugin_open = self.plugin_progress.is_some();
        let session_ref = self.session.as_ref();
        let is_cloud_org = session_ref.is_some_and(|s| s.is_cloud_org());
        let is_remote = session_ref.is_some_and(|s| s.is_remote());
        let can_branch = matches!(kind, Resource::Database) && manage && is_cloud_org;
        let can_dup_local = matches!(kind, Resource::Database) && manage && !is_remote && !is_cloud_org;
        let can_rename = manage && !is_remote;
        let can_import_group = matches!(kind, Resource::Namespace) && manage && !is_remote && !plugin_open && session_ref.is_some_and(|s| s.may_manage_projects());
        let can_import_db = matches!(kind, Resource::Database) && manage && !plugin_open && session_ref.is_some_and(|s| s.may_manage_projects());

        let all_names: Vec<String> = names.map(str::to_owned).collect();
        let total = all_names.len();
        let visible: Vec<String> = all_names
            .iter()
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let all_set: rustc_hash::FxHashSet<&str> = all_names.iter().map(String::as_str).collect();
        let order: std::rc::Rc<[String]> = visible.clone().into();
        let list_kind = match kind {
            Resource::Namespace => ListKind::Namespaces,
            Resource::Database => ListKind::Databases,
        };
        let selected_set = match kind {
            Resource::Namespace => &self.selected_namespaces,
            Resource::Database => &self.selected_databases,
        };
        let selected_count = selected_set.iter().filter(|n| all_set.contains(n.as_str())).count();
        let all_visible_selected = !visible.is_empty() && visible.iter().all(|n| selected_set.contains(n));

        let mut rows = Vec::with_capacity(visible.len());
        for (idx, value) in visible.iter().enumerate() {
            let row_num = idx + 1;
            let in_use = current == Some(value.as_str());
            let checked = manage && selected_set.contains(value);
            let id = SharedString::from(format!("{}:{value}", kind.id()));
            let badge_text = match kind {
                Resource::Namespace => {
                    if is_remote {
                        let (_, bytes) = session_ref.map(|s| s.namespace_stats(value)).unwrap_or((0, 0));
                        if bytes > 0 {
                            Some(format!("{} · {}", t!("side.cloud_badge"), format_bytes(bytes)))
                        } else {
                            Some(t!("side.cloud_badge").to_string())
                        }
                    } else {
                        session_ref.map(|s| {
                            let (dbs, bytes) = s.namespace_stats(value);
                            format!("{dbs} bd · {}", format_bytes(bytes))
                        })
                    }
                }
                Resource::Database => {
                    let size = session_ref.and_then(|s| s.database_size(value)).map(format_bytes);
                    if is_remote {
                        match size {
                            Some(sz) => Some(format!("{} · {sz}", t!("side.cloud_badge"))),
                            None => Some(t!("side.cloud_badge").to_string()),
                        }
                    } else {
                        size
                    }
                }
            };
            let is_db = matches!(kind, Resource::Database);
            let (use_it, ren_it, branch_it, dup_it, export_it, remove_it) =
                (home.clone(), home.clone(), home.clone(), home.clone(), home.clone(), home.clone());
            let (to_use, to_ren, to_branch, to_dup, to_export, to_remove) =
                (value.clone(), value.clone(), value.clone(), value.clone(), value.clone(), value.clone());
            let menu = div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                Button::new(SharedString::from(format!("{id}:menu"))).ghost().xsmall().icon(IconName::Ellipsis).disabled(busy).dropdown_menu(move |menu, _, _| {
                let (use_it, ren_it, branch_it, dup_it, export_it, remove_it) =
                    (use_it.clone(), ren_it.clone(), branch_it.clone(), dup_it.clone(), export_it.clone(), remove_it.clone());
                let (to_use, to_ren, to_branch, to_dup, to_export, to_remove) =
                    (to_use.clone(), to_ren.clone(), to_branch.clone(), to_dup.clone(), to_export.clone(), to_remove.clone());
                menu.when(!in_use, |menu| {
                    menu.item(PopupMenuItem::new(t!("side.use")).icon(IconName::Check).on_click(move |_, _, cx| {
                        let _ = use_it.update(cx, |this, cx| this.use_resource(kind, to_use.clone(), cx));
                    }))
                })
                .when(can_rename, |menu| {
                    menu.item(PopupMenuItem::new(t!("side.rename")).icon(IconName::Pencil).on_click(move |_, window, cx| {
                        let _ = ren_it.update(cx, |this, cx| this.ask_rename_resource(kind, to_ren.clone(), window, cx));
                    }))
                })
                .when(can_branch, |menu| {
                    menu.item(PopupMenuItem::new(t!("side.branch_database")).icon(IconName::GitBranch).on_click(move |_, window, cx| {
                        let _ = branch_it.update(cx, |this, cx| this.open_form(CreateForm::Branch(to_branch.clone()), window, cx));
                    }))
                })
                .when(can_dup_local, |menu| {
                    menu.item(PopupMenuItem::new(t!("side.duplicate_database")).icon(IconName::Copy).on_click(move |_, window, cx| {
                        let _ = dup_it.update(cx, |this, cx| this.ask_duplicate_database(to_dup.clone(), window, cx));
                    }))
                })
                .item(
                    PopupMenuItem::new(if is_db { t!("side.export_database") } else { t!("side.export_group") })
                        .icon(if is_db { IconName::DatabaseBackup } else { IconName::FolderOpen })
                        .on_click(move |_, _, cx| {
                            let _ = export_it.update(cx, |this, cx| {
                                if is_db {
                                    this.export_database_file(to_export.clone(), cx);
                                } else {
                                    this.export_group_folder(to_export.clone(), cx);
                                }
                            });
                        }),
                )
                .when(manage, |menu| {
                    menu.separator().item(PopupMenuItem::new(t!("side.remove")).icon(IconName::Delete).on_click(move |_, window, cx| {
                        let _ = remove_it.update(cx, |this, cx| this.confirm_remove(kind, to_remove.clone(), window, cx));
                    }))
                })
            }),
            );
            let gutter = row_select_gutter(row_num, manage, checked, busy, cx);
            let value_for_row = value.clone();
            let down_name = value.clone();
            let move_name = value.clone();
            let order_row = order.clone();
            let row_id = crate::comun::estilo::table::record_id(if is_db { "db-row" } else { "ns-row" }, value);
            let row = div()
                .id(row_id)
                .flex()
                .items_stretch()
                .border_t_1()
                .border_color(border)
                .when(checked, |row| row.bg(primary.opacity(0.06)))
                .hover(move |row| row.bg(hover))
                .when(manage && !busy, |row| {
                    row.cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.begin_row_drag(list_kind, &down_name, order_row.clone(), event.modifiers.shift, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                            this.move_row_drag(list_kind, &move_name, event.pressed_button == Some(MouseButton::Left), cx);
                        }))
                        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_row_drag()))
                })
                .child(gutter)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_3()
                        .pl_2()
                        .pr_4()
                        .py_2p5()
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
                        .child(div().flex_1().min_w_0().truncate().text_sm().font_semibold().child(value_for_row))
                        .when_some(badge_text, |row, meta| row.child(pill_toned(meta, Tone::Muted, cx)))
                        .when(in_use, |row| row.child(pill(t!("side.in_use").to_string(), cx)))
                        .when(!in_use, |row| {
                            let use_name = value.clone();
                            row.child(
                                div()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .child(Button::new(id.clone()).outline().small().label(t!("side.use")).disabled(busy).on_click(cx.listener(move |this, _, _, cx| this.use_resource(kind, use_name.clone(), cx)))),
                            )
                        })
                        .child(menu),
                );
            rows.push(row);
        }
        let count = pill_toned(total.to_string(), Tone::Muted, cx);
        let can_export_list = !busy && !plugin_open && !all_names.is_empty();
        let export_label = if selected_count > 0 {
            format!("{} ({selected_count})", t!("side.export"))
        } else {
            t!("side.export").to_string()
        };
        let (import_btn, export_btn) = match kind {
            Resource::Namespace => (
                can_import_group.then(|| {
                    Button::new("import-group-btn")
                        .outline()
                        .small()
                        .icon(metra_ui::estilo::icons::IMPORT)
                        .label(t!("side.import"))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| this.open_import(BackupScope::Groups, window, cx)))
                }),
                Some(
                    Button::new("export-group-btn")
                        .outline()
                        .small()
                        .icon(metra_ui::estilo::icons::EXPORT)
                        .label(export_label)
                        .disabled(!can_export_list)
                        .on_click(cx.listener(|this, _, window, cx| this.open_export(BackupScope::Groups, window, cx))),
                ),
            ),
            Resource::Database => (
                Some(
                    Button::new("import-database-btn")
                        .outline()
                        .small()
                        .icon(metra_ui::estilo::icons::IMPORT)
                        .label(t!("side.import"))
                        .disabled(busy || !can_import_db)
                        .on_click(cx.listener(|this, _, window, cx| this.open_import(BackupScope::Databases, window, cx))),
                ),
                Some(
                    Button::new("export-database-btn")
                        .outline()
                        .small()
                        .icon(metra_ui::estilo::icons::EXPORT)
                        .label(export_label)
                        .disabled(!can_export_list || session_ref.is_none_or(|s| s.namespace.is_none()))
                        .on_click(cx.listener(|this, _, window, cx| this.open_export(BackupScope::Databases, window, cx))),
                ),
            ),
        };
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
            .gap_2()
            .p_4()
            .child(badge(icon, cx))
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
            .child(div().w(px(180.)).child(Input::new(&self.side_query).small().prefix(Icon::new(IconName::Search).small()).cleanable(true)))
            .children(import_btn)
            .children(export_btn)
            .child(new);
        let form = self
            .form
            .as_ref()
            .filter(|form| matches!((kind, form), (Resource::Namespace, CreateForm::Namespace) | (Resource::Database, CreateForm::Database | CreateForm::Branch(_))))
            .map(|form| div().px_4().py_4().border_t_1().border_color(border).bg(hover.opacity(0.5)).child(self.create_form(form, cx)));

        let selection_bar = (manage && !visible.is_empty()).then(|| {
            let visible_arc: std::sync::Arc<[String]> = visible.into();
            let visible_for_master = std::sync::Arc::clone(&visible_arc);
            let visible_for_all = std::sync::Arc::clone(&visible_arc);
            let visible_for_invert = visible_arc;
            let all_for_del_sel: std::sync::Arc<[String]> = all_names.clone().into();
            let single_selected: Option<String> = if selected_count == 1 {
                selected_set.iter().find(|n| all_set.contains(n.as_str())).cloned()
            } else {
                None
            };
            let is_remote = session_ref.is_some_and(|s| s.is_remote());
            let on_rename: Option<HomeWindowAction> = single_selected.as_ref().filter(|_| !is_remote).map(|target| {
                let target = target.clone();
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.ask_rename_resource(kind, target.clone(), window, cx);
                }) as HomeWindowAction
            });
            let on_duplicate: Option<HomeWindowAction> = single_selected.as_ref().filter(|_| !is_remote && matches!(kind, Resource::Database)).map(|target| {
                let target = target.clone();
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.ask_duplicate_database(target.clone(), window, cx);
                }) as HomeWindowAction
            });
            let export_scope = match kind {
                Resource::Namespace => BackupScope::Groups,
                Resource::Database => BackupScope::Databases,
            };
            let on_export: Option<HomeWindowAction> = (!plugin_open).then(|| {
                std::sync::Arc::new(move |this: &mut Home, window: &mut Window, cx: &mut Context<Home>| {
                    this.open_export(export_scope, window, cx);
                }) as HomeWindowAction
            });
            bulk_selection_bar(
                BulkSelectionBar {
                    id_prefix: kind.id(),
                    top_border: true,
                    all_selected: all_visible_selected,
                    selected_count,
                    disabled: busy,
                    on_toggle_all: std::sync::Arc::new(move |this, cx| {
                        this.select_all_visible(kind, &visible_for_master, !all_visible_selected, cx);
                    }),
                    on_select_all: std::sync::Arc::new(move |this, cx| {
                        this.select_all_visible(kind, &visible_for_all, true, cx);
                    }),
                    on_invert: std::sync::Arc::new(move |this, cx| {
                        this.invert_selection(kind, &visible_for_invert, cx);
                    }),
                    on_clear: std::sync::Arc::new(move |this, cx| {
                        this.clear_selection(kind, cx);
                    }),
                    on_edit: None,
                    on_rename,
                    on_duplicate,
                    on_export,
                    on_delete_selected: std::sync::Arc::new(move |this, window, cx| {
                        let targets: Vec<String> = match kind {
                            Resource::Namespace => this.selected_namespaces.iter().filter(|n| all_for_del_sel.contains(n)).cloned().collect(),
                            Resource::Database => this.selected_databases.iter().filter(|n| all_for_del_sel.contains(n)).cloned().collect(),
                        };
                        this.confirm_remove_many(kind, targets, window, cx);
                    }),
                },
                cx,
            )
        });

        let list = card(cx)
            .p_0()
            .gap_0()
            .overflow_hidden()
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_row_drag()))
            .child(head)
            .children(form)
            .children(selection_bar);
        if rows.is_empty() {
            let said = if query.is_empty() { empty } else { t!("side.nothing_found").to_string() };
            return list.child(empty_state_hint(if query.is_empty() { icon } else { IconName::Search }, said, cx).py_10().border_t_1().border_color(border));
        }
        list.children(rows)
    }

    pub(crate) fn selection_set(&self, kind: ListKind) -> &std::collections::BTreeSet<String> {
        match kind {
            ListKind::Namespaces => &self.selected_namespaces,
            ListKind::Databases => &self.selected_databases,
            ListKind::Projects => &self.selected_projects,
        }
    }

    pub(crate) fn selection_set_mut(&mut self, kind: ListKind) -> &mut std::collections::BTreeSet<String> {
        match kind {
            ListKind::Namespaces => &mut self.selected_namespaces,
            ListKind::Databases => &mut self.selected_databases,
            ListKind::Projects => &mut self.selected_projects,
        }
    }

    pub(crate) fn begin_row_drag(&mut self, kind: ListKind, name: &str, order: std::rc::Rc<[String]>, shift: bool, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if shift
            && let Some((anchor_kind, anchor)) = &self.drag_anchor
            && *anchor_kind == kind
            && let (Some(a), Some(b)) = (order.iter().position(|n| n == anchor), order.iter().position(|n| n == name))
        {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            let keys: Vec<String> = order[lo..=hi].to_vec();
            let set = self.selection_set_mut(kind);
            for key in keys {
                set.insert(key);
            }
            self.drag_anchor = Some((kind, name.to_owned()));
            cx.notify();
            return;
        }
        let base = self.selection_set(kind).clone();
        let select = !base.contains(name);
        let set = self.selection_set_mut(kind);
        if select {
            set.insert(name.to_owned());
        } else {
            set.remove(name);
        }
        self.drag_anchor = Some((kind, name.to_owned()));
        self.list_drag = Some(ListDrag { kind, start: name.to_owned(), last: name.to_owned(), select, base, order });
        cx.notify();
    }

    pub(crate) fn move_row_drag(&mut self, kind: ListKind, name: &str, pressed_left: bool, cx: &mut Context<Self>) {
        if !pressed_left {
            self.list_drag = None;
            return;
        }
        let Some(drag) = &mut self.list_drag else {
            return;
        };
        if drag.kind != kind || drag.last == name {
            return;
        }
        drag.last = name.to_owned();
        let mut next = drag.base.clone();
        if let (Some(a), Some(b)) = (drag.order.iter().position(|n| n == &drag.start), drag.order.iter().position(|n| n == name)) {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            for key in &drag.order[lo..=hi] {
                if drag.select {
                    next.insert(key.clone());
                } else {
                    next.remove(key);
                }
            }
        }
        *self.selection_set_mut(kind) = next;
        self.drag_anchor = Some((kind, name.to_owned()));
        cx.notify();
    }

    pub(crate) fn end_row_drag(&mut self) {
        self.list_drag = None;
    }

    fn select_all_visible(&mut self, kind: Resource, visible: &[String], check: bool, cx: &mut Context<Self>) {
        let set = match kind {
            Resource::Namespace => &mut self.selected_namespaces,
            Resource::Database => &mut self.selected_databases,
        };
        if check {
            for name in visible {
                set.insert(name.clone());
            }
        } else {
            for name in visible {
                set.remove(name);
            }
        }
        cx.notify();
    }

    fn invert_selection(&mut self, kind: Resource, visible: &[String], cx: &mut Context<Self>) {
        let set = match kind {
            Resource::Namespace => &mut self.selected_namespaces,
            Resource::Database => &mut self.selected_databases,
        };
        for name in visible {
            if !set.remove(name) {
                set.insert(name.clone());
            }
        }
        cx.notify();
    }

    fn clear_selection(&mut self, kind: Resource, cx: &mut Context<Self>) {
        match kind {
            Resource::Namespace => self.selected_namespaces.clear(),
            Resource::Database => self.selected_databases.clear(),
        }
        cx.notify();
    }

    /// Works in `name`: a namespace shows its databases next; a database, its projects.
    fn use_resource(&mut self, kind: Resource, name: String, cx: &mut Context<Self>) {
        let command = match kind {
            Resource::Namespace => Command::Namespace(name),
            Resource::Database => Command::Database(name),
        };
        self.execute(command, cx);
    }

    /// Opens a modal rename prompt for a local Group or Database.
    fn ask_rename_resource(&mut self, kind: Resource, old_name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let title = match kind {
            Resource::Namespace => t!("side.rename_group_title", name = old_name).to_string(),
            Resource::Database => t!("side.rename_database_title", name = old_name).to_string(),
        };
        ask_name_dialog(
            NamePrompt {
                title,
                hint: t!("side.rename_hint").to_string(),
                initial: old_name.clone(),
                placeholder: t!("connections.resource_name").to_string(),
                ok_label: t!("common.save").to_string(),
            },
            window,
            cx,
            move |this, new_name, cx| {
                let command = match kind {
                    Resource::Namespace => Command::RenameNamespace(old_name.clone(), new_name),
                    Resource::Database => Command::RenameDatabase(old_name.clone(), new_name),
                };
                this.execute(command, cx);
            },
        );
    }

    /// Opens a modal prompt to create a physical `.db` copy of `source` inside the active group.
    fn ask_duplicate_database(&mut self, source: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        ask_name_dialog(
            NamePrompt {
                title: t!("side.duplicate_database_title", name = source).to_string(),
                hint: t!("side.duplicate_database_hint").to_string(),
                initial: format!("{source}-copia"),
                placeholder: t!("connections.resource_name").to_string(),
                ok_label: t!("project_browser.duplicate").to_string(),
            },
            window,
            cx,
            move |this, new_name, cx| {
                this.execute(Command::DuplicateDatabase(source.clone(), new_name), cx);
            },
        );
    }

    /// Asks before removing a namespace or a database: everything in it goes, with no way back.
    fn confirm_remove(&mut self, kind: Resource, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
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

    /// Asks before deleting one or more selected Groups or Databases.
    fn confirm_remove_many(&mut self, kind: Resource, targets: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy || targets.is_empty() {
            return;
        }
        let count = targets.len();
        let (title, warning) = match kind {
            Resource::Namespace => (
                t!("side.delete_selected_title", count = count).to_string(),
                t!("side.delete_selected_groups_warning", count = count).to_string(),
            ),
            Resource::Database => (
                t!("side.delete_selected_title", count = count).to_string(),
                t!("side.delete_selected_databases_warning", count = count).to_string(),
            ),
        };
        let home = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let home = home.clone();
            let targets = targets.clone();
            dialog
                .title(title.clone())
                .description(warning.clone())
                .confirm()
                .ok_text(t!("side.remove"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let command = match kind {
                        Resource::Namespace => Command::RemoveNamespaces(targets.clone()),
                        Resource::Database => Command::RemoveDatabases(targets.clone()),
                    };
                    let _ = home.update(cx, |this, cx| this.execute(command, cx));
                    true
                })
        });
    }

    /// Creating a group, a database, or a Turso Cloud branch: its name, and submit or cancel.
    fn create_form(&self, form: &CreateForm, cx: &mut Context<Self>) -> Div {
        let (title, description) = match form {
            CreateForm::Namespace => (t!("connections.create_namespace").to_string(), t!("connections.namespace_hint").to_string()),
            CreateForm::Database => (t!("connections.create_database").to_string(), t!("connections.database_hint").to_string()),
            CreateForm::Branch(source) => (
                t!("connections.branch_database").to_string(),
                t!("connections.branch_database_hint", source = source).to_string(),
            ),
        };
        div().flex().flex_col().gap_3().child(heading(title.clone(), description, cx)).child(field(t!("connections.resource_name"), &self.fields.resource, self.status.busy, cx)).child(
            div().flex().gap_2().child(Button::new("submit-resource").primary().label(title).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| this.create_resource(cx)))).child(
                Button::new("cancel-resource").ghost().label(t!("common.cancel")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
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

/// Compact pill suffix inside expanded `SidebarMenuItem`s (selected group or database name).
fn sidebar_chip(text: String, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .max_w(px(88.))
        .px_1p5()
        .py_px()
        .rounded_sm()
        .bg(theme.muted)
        .text_xs()
        .text_color(theme.muted_foreground)
        .truncate()
        .child(text)
}

/// Compact numeric badge suffix inside expanded `SidebarMenuItem`s (project count).
fn sidebar_count_chip(text: String, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .px_1p5()
        .py_px()
        .rounded_full()
        .bg(theme.muted)
        .text_xs()
        .font_medium()
        .text_color(theme.muted_foreground)
        .child(text)
}

/// Formats a byte count into human-readable KB/MB/GB text for database rows.
pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    Namespaces,
    Databases,
    Projects,
}

pub(crate) struct ListDrag {
    pub(crate) kind: ListKind,
    pub(crate) start: String,
    pub(crate) last: String,
    pub(crate) select: bool,
    pub(crate) base: std::collections::BTreeSet<String>,
    pub(crate) order: std::rc::Rc<[String]>,
}

/// Numbered left index gutter: flush full-height index strip on the far left edge.
pub(crate) fn row_select_gutter(row_num: usize, selectable: bool, selected: bool, disabled: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (primary, muted, border, surface) = (theme.primary, theme.muted_foreground, theme.border, metra_ui::estilo::theme::surface_subtle(cx));
    div()
        .relative()
        .min_w(px(34.))
        .px_2()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_r_1()
        .border_color(border)
        .when(selected, |num| num.bg(primary.opacity(0.14)).text_color(primary).font_semibold())
        .when(!selected, |num| num.bg(surface.opacity(0.65)).text_color(muted).font_medium())
        .text_xs()
        .when(selectable && !disabled, |num| {
            num.cursor_grab().hover(move |s| s.bg(primary.opacity(0.12)).text_color(primary))
        })
        .when(selected, |num| num.child(div().absolute().top_0().bottom_0().left_0().w(px(2.5)).bg(primary)))
        .child(row_num.to_string())
}

pub(crate) type HomeAction = std::sync::Arc<dyn Fn(&mut Home, &mut Context<Home>)>;
pub(crate) type HomeWindowAction = std::sync::Arc<dyn Fn(&mut Home, &mut Window, &mut Context<Home>)>;

pub(crate) struct BulkSelectionBar {
    pub(crate) id_prefix: &'static str,
    pub(crate) top_border: bool,
    pub(crate) all_selected: bool,
    pub(crate) selected_count: usize,
    pub(crate) disabled: bool,
    pub(crate) on_toggle_all: HomeAction,
    pub(crate) on_select_all: HomeAction,
    pub(crate) on_invert: HomeAction,
    pub(crate) on_clear: HomeAction,
    pub(crate) on_edit: Option<HomeWindowAction>,
    pub(crate) on_rename: Option<HomeWindowAction>,
    pub(crate) on_duplicate: Option<HomeWindowAction>,
    pub(crate) on_export: Option<HomeWindowAction>,
    pub(crate) on_delete_selected: HomeWindowAction,
}

/// Compact unified multi-select & contextual action toolbar shared by Groups, Databases, and Projects lists.
pub(crate) fn bulk_selection_bar(props: BulkSelectionBar, cx: &mut Context<Home>) -> Div {
    let theme = cx.theme();
    let (border, bg) = (theme.border, theme.muted);
    let home = cx.entity().downgrade();
    let on_toggle_all = props.on_toggle_all;
    let on_select_all = props.on_select_all;
    let on_invert = props.on_invert;
    let on_clear = props.on_clear;
    let on_edit = props.on_edit;
    let on_rename = props.on_rename;
    let on_duplicate = props.on_duplicate;
    let on_export = props.on_export;
    let on_delete_selected = props.on_delete_selected;
    let selected_count = props.selected_count;
    let disabled = props.disabled;
    let delete_label = if selected_count == 1 {
        t!("project_browser.delete").to_string()
    } else {
        format!("{} ({selected_count})", t!("project_browser.delete"))
    };
    let export_label = if selected_count == 1 {
        t!("side.export").to_string()
    } else {
        format!("{} ({selected_count})", t!("side.export"))
    };

    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .when(props.top_border, |bar| bar.border_t_1())
        .when(!props.top_border, |bar| bar.border_b_1())
        .border_color(border)
        .bg(bg.opacity(0.35))
        .child(
            Checkbox::new(SharedString::from(format!("{}-bulk-all", props.id_prefix)))
                .checked(props.all_selected)
                .disabled(disabled)
                .label(t!("side.select_all").to_string())
                .on_click(cx.listener(move |this, _, _, cx| (on_toggle_all)(this, cx))),
        )
        .child(
            Button::new(SharedString::from(format!("{}-bulk-menu", props.id_prefix)))
                .ghost()
                .xsmall()
                .icon(IconName::ChevronDown)
                .disabled(disabled)
                .dropdown_menu(move |menu, _, _| {
                    let (h1, h2, h3) = (home.clone(), home.clone(), home.clone());
                    let (sa, inv, clr) = (on_select_all.clone(), on_invert.clone(), on_clear.clone());
                    menu.item(PopupMenuItem::new(t!("side.select_all")).icon(IconName::Check).on_click(move |_, _, cx| {
                        let _ = h1.update(cx, |this, cx| (sa)(this, cx));
                    }))
                    .item(PopupMenuItem::new(t!("side.invert_selection")).icon(IconName::RefreshCw).on_click(move |_, _, cx| {
                        let _ = h2.update(cx, |this, cx| (inv)(this, cx));
                    }))
                    .when(selected_count > 0, |menu| {
                        menu.separator().item(PopupMenuItem::new(t!("side.clear_selection")).icon(IconName::Close).on_click(move |_, _, cx| {
                            let _ = h3.update(cx, |this, cx| (clr)(this, cx));
                        }))
                    })
                }),
        )
        .when(selected_count > 0, |bar| {
            bar.child(pill_toned(t!("side.selected_count", count = selected_count).to_string(), Tone::Accent, cx))
        })
        .child(div().flex_1())
        .when(selected_count > 0, |bar| {
            bar.when_some(on_edit.filter(|_| selected_count == 1), |bar, action| {
                bar.child(
                    Button::new(SharedString::from(format!("{}-sel-edit", props.id_prefix)))
                        .outline()
                        .xsmall()
                        .icon(IconName::Pencil)
                        .label(t!("project_browser.edit"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| (action)(this, window, cx))),
                )
            })
            .when_some(on_rename.filter(|_| selected_count == 1), |bar, action| {
                bar.child(
                    Button::new(SharedString::from(format!("{}-sel-rename", props.id_prefix)))
                        .outline()
                        .xsmall()
                        .icon(IconName::FileText)
                        .label(t!("project_browser.rename").trim_end_matches('…').trim_end_matches("...").to_owned())
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| (action)(this, window, cx))),
                )
            })
            .when_some(on_duplicate.filter(|_| selected_count == 1), |bar, action| {
                bar.child(
                    Button::new(SharedString::from(format!("{}-sel-dup", props.id_prefix)))
                        .outline()
                        .xsmall()
                        .icon(IconName::Copy)
                        .label(t!("project_browser.duplicate"))
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| (action)(this, window, cx))),
                )
            })
            .when_some(on_export, |bar, action| {
                bar.child(
                    Button::new(SharedString::from(format!("{}-sel-export", props.id_prefix)))
                        .outline()
                        .xsmall()
                        .icon(metra_ui::estilo::icons::EXPORT)
                        .label(export_label)
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, window, cx| (action)(this, window, cx))),
                )
            })
            .child(
                Button::new(SharedString::from(format!("{}-del-sel", props.id_prefix)))
                    .danger()
                    .xsmall()
                    .icon(IconName::Delete)
                    .label(delete_label)
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| (on_delete_selected)(this, window, cx))),
            )
        })
}

pub(crate) struct NamePrompt {
    pub(crate) title: String,
    pub(crate) hint: String,
    pub(crate) initial: String,
    pub(crate) placeholder: String,
    pub(crate) ok_label: String,
}

/// Modal single-input dialog used for renaming Groups, Databases, Projects, or duplicating DBs.
pub(crate) fn ask_name_dialog(
    prompt: NamePrompt,
    window: &mut Window,
    cx: &mut Context<Home>,
    on_submit: impl Fn(&mut Home, String, &mut Context<Home>) + 'static,
) {
    let field = cx.new(|cx| InputState::new(window, cx).default_value(prompt.initial).placeholder(prompt.placeholder));
    field.update(cx, |state, cx| state.focus(window, cx));
    let weak = cx.entity().downgrade();
    let on_submit = std::sync::Arc::new(on_submit);
    window.open_dialog(cx, move |dialog, _, cx| {
        let weak_btn = weak.clone();
        let field_btn = field.clone();
        let submit_btn = on_submit.clone();
        let ok_label = prompt.ok_label.clone();
        let muted = cx.theme().muted_foreground;
        dialog
            .title(prompt.title.clone())
            .w(px(440.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .py_2()
                    .child(div().text_xs().text_color(muted).child(prompt.hint.clone()))
                    .child(Input::new(&field)),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("name-dialog-cancel")
                            .ghost()
                            .label(t!("common.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("name-dialog-ok")
                            .primary()
                            .label(ok_label)
                            .on_click(move |_, window, cx| {
                                let value = field_btn.read(cx).value().trim().to_string();
                                if value.is_empty() {
                                    return;
                                }
                                let _ = weak_btn.update(cx, |this, cx| (submit_btn)(this, value, cx));
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}
