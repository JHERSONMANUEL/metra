//! What Home asks of the server it is connected to: pick or create a namespace or a database,
//! refresh, page and search the projects, save, delete or import one. Each `Command` runs on
//! the session, off the UI thread, and is named in the error log by its `label`.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CreateForm {
    Namespace,
    Database,
}

#[derive(Clone)]
pub(crate) enum Command {
    Namespace(String),
    Database(String),
    CreateNamespace(String),
    CreateDatabase(String),
    RemoveNamespace(String),
    RemoveDatabase(String),
    Refresh,
    RefreshServer,
    Initialize,
    SearchProjects(String),
    NextProjects,
    PreviousProjects,
    SaveProject(Option<String>, Box<bix_core::menu_proyecto::Project>),
    DeleteProject(String),
    /// BIX Conversiones brought projects in (each imported as it came, `menu_proyecto::plugin`):
    /// how many, and why it stopped early, if it did. Only the list is read again.
    Imported(usize, Option<String>),
}

impl Command {
    /// What the error log calls it.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Namespace(_) => "select namespace",
            Self::Database(_) => "select database",
            Self::CreateNamespace(_) => "create namespace",
            Self::CreateDatabase(_) => "create database",
            Self::RemoveNamespace(_) => "remove namespace",
            Self::RemoveDatabase(_) => "remove database",
            Self::Refresh => "refresh projects",
            Self::RefreshServer => "refresh server",
            Self::Initialize => "prepare database",
            Self::SearchProjects(_) => "search projects",
            Self::NextProjects | Self::PreviousProjects => "page projects",
            Self::SaveProject(..) => "save project",
            Self::DeleteProject(_) => "delete project",
            Self::Imported(..) => "import projects",
        }
    }

    pub(crate) async fn run(self, session: &mut ServerSession) -> Result<(), SessionError> {
        match self {
            Self::Namespace(name) => session.select_namespace(name).await,
            Self::Database(name) => session.select_database(name).await,
            Self::CreateNamespace(name) => session.create_namespace(name).await,
            Self::CreateDatabase(name) => session.create_database(name).await,
            Self::RemoveNamespace(name) => session.remove_namespace(&name).await,
            Self::RemoveDatabase(name) => session.remove_database(&name).await,
            Self::Refresh => session.refresh_projects().await,
            Self::RefreshServer => session.refresh_catalog().await,
            Self::Initialize => session.initialize().await,
            Self::SearchProjects(query) => session.search_projects(query).await,
            Self::NextProjects => session.next_projects().await,
            Self::PreviousProjects => session.previous_projects().await,
            Self::SaveProject(original, project) => session.save_project(original, *project).await,
            Self::DeleteProject(name) => session.remove_project(&name).await,
            Self::Imported(..) => Ok(()),
        }
    }
}

impl Home {
    pub(crate) fn open_form(&mut self, form: CreateForm, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.fields.resource.update(cx, |field, cx| field.set_value("", window, cx));
        self.form = Some(form);
        cx.notify();
    }

    pub(crate) fn create_resource(&mut self, cx: &mut Context<Self>) {
        let name = self.fields.resource.read(cx).value().trim().to_string();
        let command = match self.form {
            Some(CreateForm::Namespace) => Command::CreateNamespace(name),
            Some(CreateForm::Database) => Command::CreateDatabase(name),
            None => return,
        };
        self.execute(command, cx);
    }

    pub(crate) fn execute(&mut self, command: Command, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) {
            return;
        }
        // A choice that changes the database in use lets the open project go (a removal only when
        // it takes the one in use with it).
        let in_use = self.session.as_ref().is_some_and(|session| match &command {
            Command::RemoveNamespace(name) => session.namespace.as_ref() == Some(name),
            Command::RemoveDatabase(name) => session.database.as_ref() == Some(name),
            _ => false,
        });
        if in_use || matches!(&command, Command::Namespace(_) | Command::Database(_) | Command::CreateNamespace(_) | Command::CreateDatabase(_)) {
            self.project_editor = None;
            self.budget = None;
        }
        let Some(mut session) = self.session.clone() else {
            return;
        };
        let show_projects = matches!(&command, Command::Database(_) | Command::CreateDatabase(_) | Command::SaveProject(..) | Command::DeleteProject(_) | Command::Imported(..));
        let is_mutation = matches!(&command, Command::SaveProject(..) | Command::DeleteProject(_) | Command::Imported(..));
        let imported = match &command {
            Command::Imported(count, stopped) => Some((*count, stopped.clone())),
            _ => None,
        };
        let label = command.label();
        // Saved from the open project's menu: back to it, with what was saved.
        let saved_project = match &command {
            Command::SaveProject(_, project) => Some((**project).clone()),
            _ => None,
        };
        let persist_selection = in_use || matches!(&command, Command::Namespace(_) | Command::Database(_) | Command::CreateNamespace(_) | Command::CreateDatabase(_) | Command::Initialize);
        let removed = match &command {
            Command::RemoveNamespace(name) | Command::RemoveDatabase(name) => Some(name.clone()),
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
                    if is_mutation && let Err(error) = session.search_projects(session.project_search.clone()).await {
                        session.notice = Some(t!("home.saved_not_listed", error = error).to_string());
                    }
                    if persist_selection { session.persist().await } else { Ok(()) }
                }
                .await;
                (session, result)
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                state.session = Some(session);
                match result {
                    Ok(()) => {
                        state.form = None;
                        let return_page = saved_project.and_then(|project| state.saved_to_menu(project, cx));
                        if is_mutation && return_page.is_none() {
                            state.project_editor = None;
                        }
                        state.error = imported.as_ref().is_some_and(|(_, stopped)| stopped.is_some());
                        state.saved = state.session.as_ref().map(|s| s.profile.clone());
                        state.message = match imported {
                            Some((count, Some(stopped))) => t!("plugin.stopped", count = count, error = stopped).to_string(),
                            Some((count, None)) => t!("plugin.imported", count = count).to_string(),
                            None if removed.is_some() => t!("side.removed", name = removed.unwrap_or_default()).to_string(),
                            None if is_mutation => t!("home.saved").to_string(),
                            None => t!("home.refreshed").to_string(),
                        }
                        .into();
                        if let Some(page) = return_page {
                            if matches!(page, Page::Budget | Page::Schedule) && state.budget.is_none() {
                                state.open_budget(page == Page::Schedule, cx);
                            } else {
                                state.page = page;
                            }
                        } else if show_projects {
                            state.page = Page::Overview;
                        }
                    }
                    Err(error) => {
                        tracing::warn!("{label} failed: {error}");
                        state.error = true;
                        state.message = error.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
