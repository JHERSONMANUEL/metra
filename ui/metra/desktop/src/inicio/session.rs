//! Connecting: the local space, the saved and remote servers, signing in (and remembering the
//! login) and out. Each ends in `accept_session` or in an error said in words.

use super::*;

impl Home {
    pub(crate) fn accept_session(&mut self, result: Result<Option<ServerSession>, SessionError>, cx: &mut Context<Self>) {
        self.status.busy = false;
        match result {
            Ok(Some(session)) => {
                self.session_gen = self.session_gen.wrapping_add(1);
                let _ = self.drain_all_tabs(cx);
                self.project_editor = None;
                self.budget = None;
                self.budget_sub = None;
                self.close_schedule(cx);
                self.close_plugin(cx);
                self.selected_namespaces.clear();
                self.selected_databases.clear();
                self.selected_projects.clear();
                self.list_drag = None;
                self.drag_anchor = None;
                self.back = None;
                self.status.message = session.notice.clone().unwrap_or_else(|| if session.database.is_some() { t!("home.ready").to_string() } else { t!("home.connected_pick").to_string() }).into();
                self.saved = Some(session.profile.clone());
                // Proyectos, its side bar on the choice still to make.
                self.side = if session.database.is_some() { super::Side::Projects } else { super::Side::Namespaces };
                self.page = Page::Overview;
                self.session = Some(session);
                self.status.error = false;
            }
            Ok(None) => self.status.message = t!("home.cancelled").into(),
            Err(error) => {
                tracing::warn!("connection failed: {error}");
                self.status.say_error(error);
            }
        }
        cx.notify();
    }

    /// Picks a main local folder (existing Metra space or empty folder to initialize automatically)
    /// and connects to it, auto-detecting all groups and databases inside.
    pub(crate) fn pick_main_local_folder(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Selecciona la carpeta principal de tu espacio Metra".into()),
        });
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            let ok_to_start = this
                .update(cx, |state, cx| {
                    if state.status.busy {
                        return false;
                    }
                    if state.session.is_some() {
                        state.close_schedule(cx);
                        state.close_plugin(cx);
                        state.close_session(cx);
                    }
                    state.begin("Abriendo carpeta principal…", cx);
                    true
                })
                .unwrap_or(false);
            if !ok_to_start {
                return;
            }
            let result = on_tokio(&runtime, async move {
                let session = ServerSession::local_auto(path).await?;
                session.persist().await?;
                Ok(Some(session))
            })
            .await;
            let _ = this.update(cx, |state, cx| state.accept_session(result, cx));
        })
        .detach();
    }

    /// Lets the user pick a custom local folder for Turso Cloud offline-first replicas.
    pub(crate) fn pick_replica_dir(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Elige dónde guardar las carpetas de réplicas locales de Turso".into()),
        });
        cx.spawn(async move |this, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            let path_str = path.to_string_lossy().into_owned();
            let _ = this.update(cx, |home, cx| {
                if let Err(err) = crate::comun::config::save_replica_dir(Some(path_str.clone())) {
                    home.status.say_error(err);
                } else {
                    home.replica_dir = Some(path_str.clone());
                    home.saved.get_or_insert_with(Default::default).replica_dir = Some(path_str);
                    home.status.say("Carpeta de réplicas locales actualizada.");
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Resets the Turso Cloud local replica folder back to the system default.
    pub(crate) fn reset_replica_dir(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if let Err(err) = crate::comun::config::save_replica_dir(None) {
            self.status.say_error(err);
        } else {
            self.replica_dir = None;
            if let Some(cfg) = self.saved.as_mut() {
                cfg.replica_dir = None;
            }
            self.status.say("Carpeta de réplicas locales restablecida a la predeterminada.");
        }
        cx.notify();
    }

    pub(crate) fn connect_saved(&mut self, cx: &mut Context<Self>) {
        if self.status.busy || self.session.is_some() {
            return;
        }
        if self.saved.as_ref().is_some_and(|c| c.mode.as_deref() == Some("remote")) {
            // The sign-in the user chose to remember, for this same server: in directly.
            let saved_url = self.saved.as_ref().and_then(|c| c.url.clone());
            if let Some(mut login) = remembered::load().filter(|login| saved_url.as_deref() == Some(login.url.trim())) {
                if login.replica_dir.is_none() {
                    login.replica_dir = self.replica_dir.as_deref().map(std::path::PathBuf::from);
                }
                self.auth = if AuthMode::ALL.contains(&login.mode) { login.mode } else { AuthMode::Token };
                self.sign_in_remote(login, true, cx);
                return;
            }
            self.page = Page::Remote;
            self.status.message = t!("home.confirm_remote").into();
            cx.notify();
            return;
        }
        self.begin(t!("home.opening_saved"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { ServerSession::saved_local().await.map(Some) }).await;
            let _ = this.update(cx, |state, cx| state.accept_session(result, cx));
        })
        .detach();
    }

    /// Opens the last saved local `.turso` folder directly from the Local connection panel.
    pub(crate) fn connect_saved_local(&mut self, cx: &mut Context<Self>) {
        if self.status.busy || self.session.is_some() {
            return;
        }
        let Some(path) = self.saved.as_ref().and_then(|c| c.path.as_deref()).filter(|s| !s.trim().is_empty()).map(std::path::PathBuf::from) else {
            return;
        };
        self.begin(t!("home.opening_saved"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                let session = ServerSession::local_auto(path).await?;
                session.persist().await?;
                Ok(Some(session))
            })
            .await;
            let _ = this.update(cx, |state, cx| state.accept_session(result, cx));
        })
        .detach();
    }

    /// Reconnects using the DPAPI-remembered remote Turso login for `mode` (`Cloud`, `Token`, or `Member`).
    pub(crate) fn connect_remembered_mode(&mut self, mode: AuthMode, cx: &mut Context<Self>) {
        if self.status.busy || self.session.is_some() {
            return;
        }
        let Some(mut login) = remembered::load_for_mode(mode) else {
            self.remembered_modes = remembered::saved_summaries();
            self.remembered = !self.remembered_modes.is_empty();
            self.status.say_error("No se encontró el acceso remoto guardado para este modo.");
            cx.notify();
            return;
        };
        if let Some(dir) = self.replica_dir.as_deref().filter(|s| !s.trim().is_empty()) {
            login.replica_dir = Some(std::path::PathBuf::from(dir));
        }
        self.auth = mode;
        self.sign_in_remote(login, true, cx);
    }

    /// Pre-fills non-secret fields (`url`, `database`, `username`, `replica_dir`) when switching remote auth mode.
    pub(crate) fn select_remote_mode(&mut self, mode: AuthMode, window: &mut Window, cx: &mut Context<Self>) {
        self.auth = mode;
        if let Some(login) = remembered::load_for_mode(mode) {
            self.fields.url.update(cx, |f, cx| f.set_value(login.url, window, cx));
            self.fields.database.update(cx, |f, cx| f.set_value(login.database, window, cx));
            self.fields.username.update(cx, |f, cx| f.set_value(login.username, window, cx));
            if let Some(dir) = login.replica_dir {
                self.replica_dir = Some(dir.to_string_lossy().into_owned());
            }
        }
        cx.notify();
    }

    pub(crate) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        if self.status.busy {
            return;
        }
        // Closed, not just dropped: a local space writes its last changes to disk first.
        self.close_schedule(cx);
        self.close_plugin(cx);
        self.close_session(cx);
        if cx.has_global::<ui_presupuesto::BudgetClipboard>() {
            cx.remove_global::<ui_presupuesto::BudgetClipboard>();
        }
        self.selected_namespaces.clear();
        self.selected_databases.clear();
        self.selected_projects.clear();
        self.list_drag = None;
        self.drag_anchor = None;
        self.back = None;
        self.form = None;
        self.project_editor = None;
        self.page = Page::Welcome;
        self.status.say(t!("home.disconnected").to_string());
        cx.notify();
    }

    pub(crate) fn remote_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy || self.session.is_some() {
            return;
        }
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let mode = if AuthMode::ALL.contains(&self.auth) { self.auth } else { AuthMode::Token };
        let login = RemoteLogin {
            url: value(&self.fields.url),
            mode,
            username: value(&self.fields.username),
            secret: self.fields.secret.read(cx).value().to_string(),
            namespace: String::new(),
            database: value(&self.fields.database),
            access: value(&self.fields.access),
            params: "{}".into(),
            replica_dir: self.replica_dir.as_deref().filter(|s| !s.trim().is_empty()).map(std::path::PathBuf::from),
        };
        self.fields.secret.update(cx, |field, cx| field.set_value("", window, cx));
        self.fields.access.update(cx, |field, cx| field.set_value("", window, cx));
        let remember = self.remember && remembered::AVAILABLE;
        self.sign_in_remote(login, remember, cx);
    }

    /// Connects with `login`; once in, keeps it encrypted on this computer when `remember`,
    /// else forgets any kept before. Failing to keep it is told, the session stays.
    pub(crate) fn sign_in_remote(&mut self, login: RemoteLogin, remember: bool, cx: &mut Context<Self>) {
        self.begin(t!("home.connecting_remote"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                let mode = login.mode;
                let kept = remember.then(|| login.clone());
                let mut session = ServerSession::remote(login).await?;
                session.persist().await?;
                let stored = match &kept {
                    Some(login) => remembered::save(login),
                    None => remembered::forget_mode(mode),
                };
                if let Err(error) = stored {
                    tracing::warn!("sign-in not remembered: {error}");
                    session.notice = Some(t!("session.login_not_remembered", error = error).to_string());
                }
                Ok(Some(session))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                if result.as_ref().is_ok_and(Option::is_some) {
                    state.remembered_modes = remembered::saved_summaries();
                    state.remembered = !state.remembered_modes.is_empty();
                }
                state.accept_session(result, cx);
            });
        })
        .detach();
    }

    /// Settings: deletes the remembered sign-in.
    pub(crate) fn forget_login(&mut self, cx: &mut Context<Self>) {
        match remembered::forget() {
            Ok(()) => {
                self.remembered = false;
                self.remembered_modes.clear();
                self.remember = false;
                self.status.say(t!("settings.login_forgotten"));
            }
            Err(error) => {
                tracing::warn!("remembered sign-in not deleted: {error}");
                self.status.say_error(error);
            }
        }
        cx.notify();
    }
}
