//! Connecting: the local space, the saved and remote servers, signing in (and remembering the
//! login) and out. Each ends in `accept_session` or in an error said in words.

use super::*;

impl Home {
    pub(crate) fn accept_session(&mut self, result: Result<Option<ServerSession>, SessionError>, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(Some(session)) => {
                self.project_editor = None;
                self.budget = None;
                self.message = session.notice.clone().unwrap_or_else(|| if session.database.is_some() { t!("home.ready").to_string() } else { t!("home.connected_pick").to_string() }).into();
                self.saved = Some(session.profile.clone());
                // Proyectos, its side bar on the choice still to make.
                self.side = if session.database.is_some() { super::Side::Projects } else { super::Side::Namespaces };
                self.page = Page::Overview;
                self.session = Some(session);
                self.error = false;
            }
            Ok(None) => self.message = t!("home.cancelled").into(),
            Err(error) => {
                tracing::warn!("connection failed: {error}");
                self.message = error.into();
                self.error = true;
            }
        }
        cx.notify();
    }

    pub(crate) fn local_server(&mut self, create: bool, cx: &mut Context<Self>) {
        if self.busy || self.session.is_some() {
            return;
        }
        self.begin(if create { t!("home.pick_create_local").to_string() } else { t!("home.pick_open_local").to_string() }, cx);
        let runtime = self.runtime.clone();
        let path = crate::comun::ask_path(create.then_some("bix.server"), t!("home.open_local_dialog").to_string(), cx);
        cx.spawn(async move |this, cx| {
            // Opening the database afterwards is I/O and runs on tokio.
            let path = path.await.map(|mut path| {
                if create && path.extension().is_none() {
                    path.set_extension("server");
                }
                path
            });
            let result = match path {
                None => Ok(None),
                Some(path) => {
                    on_tokio(&runtime, async move {
                        let session = ServerSession::local(path, create).await?;
                        session.persist().await?;
                        Ok(Some(session))
                    })
                    .await
                }
            };
            let _ = this.update(cx, |state, cx| state.accept_session(result, cx));
        })
        .detach();
    }

    pub(crate) fn connect_saved(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.session.is_some() {
            return;
        }
        if self.saved.as_ref().is_some_and(|c| c.hosted) {
            self.navigate(Page::Hosting, cx);
            self.message = t!("home.pick_saved").into();
            return;
        }
        if self.saved.as_ref().is_some_and(|c| c.mode.as_deref() == Some("remote")) {
            // The sign-in the user chose to remember, for this same server: in directly.
            let saved_url = self.saved.as_ref().and_then(|c| c.url.clone());
            if let Some(login) = remembered::load().filter(|login| saved_url.as_deref() == Some(login.url.trim())) {
                self.auth = login.mode;
                self.sign_in_remote(login, true, cx);
                return;
            }
            self.page = Page::Remote;
            self.message = t!("home.confirm_remote").into();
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

    pub(crate) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) {
            return;
        }
        if self.busy {
            return;
        }
        // Closed, not just dropped: a local space writes its last changes to disk first.
        self.close_session();
        self.form = None;
        self.project_editor = None;
        self.page = Page::Welcome;
        self.error = false;
        self.message = if self.servers.iter().any(|entry| entry.is_running()) { t!("home.disconnected_running").to_string() } else { t!("home.disconnected").to_string() }.into();
        for entry in &self.servers {
            if let Some(host) = &entry.host {
                host.keep_running_on_exit(entry.profile.keep_running);
            }
        }
        cx.notify();
    }

    pub(crate) fn remote_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.session.is_some() {
            return;
        }
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let mut login = RemoteLogin {
            url: value(&self.fields.url),
            mode: self.auth,
            username: value(&self.fields.username),
            secret: self.fields.secret.read(cx).value().to_string(),
            namespace: value(&self.fields.namespace),
            database: value(&self.fields.database),
            access: value(&self.fields.access),
            params: self.fields.params.read(cx).value().to_string(),
        };
        if self.auth == AuthMode::Key {
            let key = match bix_core::conexion::access_key::ConnectionKey::decode(&self.fields.connection_key.read(cx).value()) {
                Ok(key) => key,
                Err(error) => {
                    self.error = true;
                    self.message = SessionError::from(error).into();
                    cx.notify();
                    return;
                }
            };
            login.url = key.url;
            login.secret = key.key;
            login.namespace.clear();
            login.database.clear();
            login.username.clear();
            self.fields.connection_key.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.fields.secret.update(cx, |field, cx| field.set_value("", window, cx));
        self.fields.params.update(cx, |field, cx| field.set_value("{}", window, cx));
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
                let kept = remember.then(|| login.clone());
                let mut session = ServerSession::remote(login).await?;
                session.persist().await?;
                let stored = match &kept {
                    Some(login) => remembered::save(login),
                    None => remembered::forget(),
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
                    state.remembered = remembered::exists();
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
                self.remember = false;
                self.error = false;
                self.message = t!("settings.login_forgotten").into();
            }
            Err(error) => {
                tracing::warn!("remembered sign-in not deleted: {error}");
                self.error = true;
                self.message = error.into();
            }
        }
        cx.notify();
    }
}
