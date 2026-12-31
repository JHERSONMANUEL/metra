//! What Home asks of the server it is connected to: pick or create a namespace or a database,
//! refresh, page and search the projects, save, delete or import one. Each `Command` runs on
//! the session, off the UI thread, and is named in the error log by its `label`.

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum CreateForm {
    Namespace,
    Database,
    /// Turso Cloud instant database branching from `source`.
    Branch(String),
}

#[derive(Clone)]
pub(crate) enum Command {
    Namespace(String),
    Database(String),
    CreateNamespace(String),
    CreateDatabase(String),
    BranchDatabase(String, String),
    DuplicateDatabase(String, String),
    RenameNamespace(String, String),
    RenameDatabase(String, String),
    RemoveNamespace(String),
    RemoveNamespaces(Vec<String>),
    RemoveDatabase(String),
    RemoveDatabases(Vec<String>),
    RefreshServer,
    SyncNow,
    Initialize,
    SearchProjects(String),
    NextProjects,
    PreviousProjects,
    SaveProject(Option<String>, Box<metra_conexion::proyecto::Project>),
    RenameProject(String, String),
    DuplicateProject(String, String),
    DeleteProject(String),
    DeleteProjects(Vec<String>),
    /// Backup/conversion window imported projects into the active database.
    Imported(usize, Option<String>),
    /// Backup/conversion window imported or created a database and populated it.
    DatabaseImported {
        name: String,
        message: String,
        warning: Option<String>,
    },
    /// Backup/conversion window changed namespaces or databases (e.g. imported/exported groups or moved DBs).
    CatalogChanged {
        message: String,
        warning: Option<String>,
        select_namespace: Option<String>,
        select_database: Option<String>,
        show_side: Option<Side>,
    },
}

impl Command {
    /// What the error log calls it.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Namespace(_) => "select namespace",
            Self::Database(_) => "select database",
            Self::CreateNamespace(_) => "create group",
            Self::CreateDatabase(_) => "create database",
            Self::BranchDatabase(..) => "branch database",
            Self::DuplicateDatabase(..) => "duplicate database",
            Self::RenameNamespace(..) => "rename group",
            Self::RenameDatabase(..) => "rename database",
            Self::RemoveNamespace(_) => "remove group",
            Self::RemoveNamespaces(_) => "remove groups",
            Self::RemoveDatabase(_) => "remove database",
            Self::RemoveDatabases(_) => "remove databases",
            Self::RefreshServer => "refresh server",
            Self::SyncNow => "sync turso cloud",
            Self::Initialize => "prepare database",
            Self::SearchProjects(_) => "search projects",
            Self::NextProjects | Self::PreviousProjects => "page projects",
            Self::SaveProject(..) => "save project",
            Self::RenameProject(..) => "rename project",
            Self::DuplicateProject(..) => "duplicate project",
            Self::DeleteProject(_) => "delete project",
            Self::DeleteProjects(_) => "delete projects",
            Self::Imported(..) => "import projects",
            Self::DatabaseImported { .. } => "import database",
            Self::CatalogChanged { .. } => "update catalog",
        }
    }

    pub(crate) async fn run(self, session: &mut ServerSession) -> Result<(), SessionError> {
        match self {
            Self::Namespace(name) => session.select_namespace(name).await,
            Self::Database(name) => session.select_database(name).await,
            Self::CreateNamespace(name) => session.create_namespace(name).await,
            Self::CreateDatabase(name) => session.create_database(name).await,
            Self::BranchDatabase(source, new_name) => session.branch_database(&source, new_name).await,
            Self::DuplicateDatabase(source, new_name) => session.duplicate_database(&source, new_name).await,
            Self::RenameNamespace(old, new_name) => session.rename_namespace(&old, new_name).await,
            Self::RenameDatabase(old, new_name) => session.rename_database(&old, new_name).await,
            Self::RemoveNamespace(name) => session.remove_namespace(&name).await,
            Self::RemoveNamespaces(names) => session.remove_namespaces(&names).await.map(|_| ()),
            Self::RemoveDatabase(name) => session.remove_database(&name).await,
            Self::RemoveDatabases(names) => session.remove_databases(&names).await.map(|_| ()),
            Self::RefreshServer => session.refresh_catalog().await,
            Self::SyncNow => session.sync_now().await.map(|_| ()),
            Self::Initialize => session.initialize().await,
            Self::SearchProjects(query) => session.search_projects(query).await,
            Self::NextProjects => session.next_projects().await,
            Self::PreviousProjects => session.previous_projects().await,
            Self::SaveProject(original, project) => session.save_project(original, *project).await,
            Self::RenameProject(old, new_name) => session.rename_project(&old, new_name).await,
            Self::DuplicateProject(source, new_name) => session.duplicate_project(&source, &new_name).await,
            Self::DeleteProject(name) => session.remove_project(&name).await,
            Self::DeleteProjects(names) => session.remove_projects(&names).await.map(|_| ()),
            Self::Imported(..) => Ok(()),
            Self::DatabaseImported { name, .. } => {
                session.refresh_catalog().await?;
                session.select_database(name).await
            }
            Self::CatalogChanged { select_namespace, select_database, .. } => {
                session.refresh_catalog().await?;
                if let Some(ns) = select_namespace {
                    session.select_namespace(ns).await?;
                }
                if let Some(db) = select_database {
                    session.select_database(db).await?;
                }
                Ok(())
            }
        }
    }
}

impl Home {
    pub(crate) fn open_form(&mut self, form: CreateForm, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let initial = match &form {
            CreateForm::Branch(source) => format!("{source}-rama"),
            _ => String::new(),
        };
        self.fields.resource.update(cx, |field, cx| field.set_value(initial, window, cx));
        self.form = Some(form);
        cx.notify();
    }

    pub(crate) fn create_resource(&mut self, cx: &mut Context<Self>) {
        let name = self.fields.resource.read(cx).value().trim().to_string();
        let command = match self.form.clone() {
            Some(CreateForm::Namespace) => Command::CreateNamespace(name),
            Some(CreateForm::Database) => Command::CreateDatabase(name),
            Some(CreateForm::Branch(source)) => Command::BranchDatabase(source, name),
            None => return,
        };
        self.execute(command, cx);
    }

    pub(crate) fn execute(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        self.session_gen = self.session_gen.wrapping_add(1);
        let removed_namespaces: Vec<String> = match &command {
            Command::RemoveNamespace(name) => vec![name.clone()],
            Command::RemoveNamespaces(names) => names.clone(),
            Command::RenameNamespace(old, _) => vec![old.clone()],
            _ => Vec::new(),
        };
        let current_ns = self.session.as_ref().and_then(|s| s.namespace.clone());
        let removed_databases: Vec<String> = match &command {
            Command::RemoveDatabase(name) => vec![name.clone()],
            Command::RemoveDatabases(names) => names.clone(),
            Command::RenameDatabase(old, _) => vec![old.clone()],
            _ => Vec::new(),
        };
        let in_use = self.session.as_ref().is_some_and(|session| {
            session.namespace.as_ref().is_some_and(|ns| removed_namespaces.contains(ns))
                || session.database.as_ref().is_some_and(|db| removed_databases.contains(db))
        });
        if matches!(
            &command,
            Command::Namespace(_)
                | Command::Database(_)
                | Command::CreateNamespace(_)
                | Command::CreateDatabase(_)
                | Command::BranchDatabase(..)
                | Command::DuplicateDatabase(..)
                | Command::RenameNamespace(..)
                | Command::RenameDatabase(..)
                | Command::DatabaseImported { .. }
                | Command::CatalogChanged { .. }
        ) {
            self.park_active_tab(cx);
            self.close_plugin(cx);
        } else if in_use {
            self.close_plugin(cx);
        }
        let current_scope = self.session.as_ref().and_then(|s| s.current_scope());
        let deleted_projects: Option<Vec<String>> = match &command {
            Command::DeleteProject(name) => Some(vec![name.clone()]),
            Command::DeleteProjects(names) => Some(names.clone()),
            Command::RenameProject(old, _) => Some(vec![old.clone()]),
            _ => None,
        };
        let Some(mut session) = self.session.clone() else {
            return;
        };
        let show_projects = matches!(
            &command,
            Command::Database(_)
                | Command::CreateDatabase(_)
                | Command::BranchDatabase(..)
                | Command::SaveProject(..)
                | Command::RenameProject(..)
                | Command::DuplicateProject(..)
                | Command::DeleteProject(_)
                | Command::DeleteProjects(_)
                | Command::Imported(..)
                | Command::DatabaseImported { .. }
        );
        let switch_side = match &command {
            Command::Namespace(_) => Some(Side::Databases),
            Command::Database(_) => Some(Side::Projects),
            _ => None,
        };
        let is_search_reset = matches!(
            &command,
            Command::Namespace(_)
                | Command::Database(_)
                | Command::CreateNamespace(_)
                | Command::CreateDatabase(_)
                | Command::BranchDatabase(..)
                | Command::SearchProjects(_)
                | Command::DatabaseImported { .. }
                | Command::CatalogChanged { .. }
        );
        let is_mutation = matches!(
            &command,
            Command::SaveProject(..)
                | Command::RenameProject(..)
                | Command::DuplicateProject(..)
                | Command::DeleteProject(_)
                | Command::DeleteProjects(_)
                | Command::Imported(..)
        );
        let imported = match &command {
            Command::Imported(count, stopped) => Some((*count, stopped.clone())),
            _ => None,
        };
        let db_imported = match &command {
            Command::DatabaseImported { message, warning, .. } => Some((message.clone(), warning.clone())),
            _ => None,
        };
        let catalog_changed = match &command {
            Command::CatalogChanged { message, warning, show_side, .. } => Some((message.clone(), warning.clone(), *show_side)),
            _ => None,
        };
        let label = command.label();
        // Saved from the open project's menu: back to it, with what was saved.
        let saved_project = match &command {
            Command::SaveProject(_, project) => Some((**project).clone()),
            _ => None,
        };
        let renamed_notice = match &command {
            Command::RenameNamespace(old, new) | Command::RenameDatabase(old, new) | Command::RenameProject(old, new) => {
                Some((old.clone(), new.clone()))
            }
            _ => None,
        };
        let persist_selection = in_use
            || matches!(
                &command,
                Command::Namespace(_)
                    | Command::Database(_)
                    | Command::CreateNamespace(_)
                    | Command::CreateDatabase(_)
                    | Command::BranchDatabase(..)
                    | Command::RenameNamespace(..)
                    | Command::RenameDatabase(..)
                    | Command::Initialize
                    | Command::DatabaseImported { .. }
                    | Command::CatalogChanged { .. }
            );
        let removed_single = match &command {
            Command::RemoveNamespace(name) | Command::RemoveDatabase(name) | Command::DeleteProject(name) => Some(name.clone()),
            _ => None,
        };
        let bulk_removed_count = match &command {
            Command::RemoveNamespaces(names) | Command::RemoveDatabases(names) | Command::DeleteProjects(names) => Some(names.len()),
            _ => None,
        };
        let removed_project_names: Vec<String> = match &command {
            Command::DeleteProject(n) => vec![n.clone()],
            Command::DeleteProjects(names) => names.clone(),
            _ => Vec::new(),
        };
        let rename_project_pair = match &command {
            Command::RenameProject(old, new) => Some((old.clone(), new.clone())),
            _ => None,
        };
        self.begin(t!("home.refreshing"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let (session, result) = on_tokio(&runtime, async move {
                let result = async {
                    // A session the server ended signs in again and the command runs once more.
                    match command.clone().run(&mut session).await {
                        Err(error) if error.expired() && session.renew().await => command.run(&mut session).await?,
                        result => result?,
                    }
                    if is_mutation {
                        match session.search_projects(session.project_search.clone()).await {
                            Ok(()) => session.notice = None,
                            Err(error) => session.notice = Some(t!("home.saved_not_listed", error = error).to_string()),
                        }
                    }
                    if persist_selection { session.persist().await } else { Ok(()) }
                }
                .await;
                (session, result)
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                state.session = Some(session);
                match result {
                    Ok(()) => {
                        state.form = None;
                        let return_page = saved_project.and_then(|project| state.saved_to_menu(project, cx));
                        if is_mutation && return_page.is_none() {
                            state.project_editor = None;
                        }
                        for ns in removed_namespaces {
                            state.close_tabs_matching(Some(&ns), None, None, cx);
                        }
                        for db in removed_databases {
                            state.close_tabs_matching(current_ns.as_deref(), Some(&db), None, cx);
                        }
                        if let Some(names) = deleted_projects {
                            let ns = current_scope.as_ref().map(|s| s.namespace());
                            let db = current_scope.as_ref().map(|s| s.database());
                            for deleted in names {
                                state.close_tabs_matching(ns, db, Some(&deleted), cx);
                            }
                        }
                        if let Some((old, new)) = rename_project_pair
                            && state.selected_projects.remove(&old)
                        {
                            state.selected_projects.insert(new);
                        }
                        if is_search_reset {
                            state.selected_projects.clear();
                        } else {
                            for name in &removed_project_names {
                                state.selected_projects.remove(name);
                            }
                        }
                        if let Some(target_side) = switch_side {
                            if target_side == Side::Databases {
                                state.selected_databases.clear();
                            }
                            state.side = target_side;
                        }
                        if let Some(s) = state.session.as_ref() {
                            state.selected_namespaces.retain(|n| s.namespaces.contains(n));
                            state.selected_databases.retain(|d| s.databases.contains(d));
                        }
                        state.status.error = imported.as_ref().is_some_and(|(_, stopped)| stopped.is_some())
                            || db_imported.as_ref().is_some_and(|(_, warning)| warning.is_some())
                            || catalog_changed.as_ref().is_some_and(|(_, warning, _)| warning.is_some());
                        state.saved = state.session.as_ref().map(|s| s.profile.clone());
                        if persist_selection {
                            state.evict_idle_databases();
                        }
                        if db_imported.is_some() {
                            state.side = Side::Projects;
                        } else if let Some((_, _, Some(target_side))) = catalog_changed {
                            state.side = target_side;
                            state.page = Page::Overview;
                        }
                        state.status.message = match (imported, db_imported, catalog_changed) {
                            (Some((count, Some(stopped))), _, _) => t!("plugin.stopped", count = count, error = stopped).to_string(),
                            (Some((count, None)), _, _) => t!("plugin.imported", count = count).to_string(),
                            (_, Some((message, Some(warning))), _) | (_, _, Some((message, Some(warning), _))) => format!("{message} ({warning})"),
                            (_, Some((message, None)), _) | (_, _, Some((message, None, _))) => message,
                            _ if renamed_notice.is_some() => {
                                let (old, new) = renamed_notice.unwrap_or_default();
                                t!("side.renamed", old = old, new = new).to_string()
                            }
                            _ if bulk_removed_count.is_some() => t!("side.deleted_bulk", count = bulk_removed_count.unwrap_or(0)).to_string(),
                            _ if removed_single.is_some() => t!("side.removed", name = removed_single.unwrap_or_default()).to_string(),
                            _ if is_mutation => t!("home.saved").to_string(),
                            _ => t!("home.refreshed").to_string(),
                        }
                        .into();
                        if let Some(page) = return_page {
                            if page == Page::Budget && state.budget.is_none() {
                                state.open_budget(cx);
                            } else if page == Page::Schedule && state.schedule_tab.is_none() {
                                state.open_schedule(false, cx);
                            } else {
                                state.page = page;
                            }
                        } else if show_projects {
                            if state.active_tab.is_some() {
                                if state.page == Page::Project {
                                    state.page = if state.budget.is_some() { Page::Budget } else { Page::ProjectHome };
                                }
                                state.park_active_tab(cx);
                            }
                            state.page = Page::Overview;
                        }
                    }
                    Err(error) => {
                        tracing::warn!("{label} failed: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
