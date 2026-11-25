//! What a saved server does from its card: refresh the list, connect, start, stop, copy its
//! Metra key, remove it from the list. The form that adds or configures one: `form.rs`.

use super::Home;
use crate::comun::errores::SessionError;
use crate::comun::on_tokio;
use crate::conexion::hosting::registry::{self, ServerEntry};
use gpui_kit::{AppContext, ClipboardItem, Context, SharedString, Window};
use rust_i18n::t;

impl Home {
    pub(crate) fn refresh_hosts(&mut self, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        self.begin(t!("hosting.refreshing"), cx);
        // Read off the window's thread: the file, each process and the open ports.
        let existing = self.servers.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { registry::load_reusing(&existing) }).await;
            let _ = this.update(cx, |this, cx| this.servers_loaded(loaded, true, cx));
        })
        .detach();
    }

    /// The saved servers, read (at start or on «Actualizar»): an unreadable list keeps the
    /// one on screen and says why.
    pub(crate) fn servers_loaded(&mut self, loaded: Result<Vec<ServerEntry>, SessionError>, refreshed: bool, cx: &mut Context<Self>) {
        match loaded {
            Ok(servers) => {
                self.servers = servers;
                self.servers_ready = true;
                if refreshed {
                    self.status.say(t!("hosting.refreshed"));
                }
            }
            Err(error) => {
                tracing::warn!("server list not read: {error}");
                self.status.say_error(error);
            }
        }
        if refreshed {
            self.status.busy = false;
        }
        cx.notify();
    }

    pub(crate) fn finish_registry_save(&mut self, cx: &mut Context<Self>, success: impl Into<SharedString>) {
        self.status.busy = false;
        let success: SharedString = success.into();
        // What happens on exit follows the list on screen, even if the file is not saved.
        for entry in &self.servers {
            if let Some(host) = &entry.host {
                host.keep_running_on_exit(entry.profile.keep_running);
            }
        }
        match registry::save(&self.servers) {
            Ok(()) => {
                self.servers_ready = true;
                self.status.say(success);
            }
            Err(error) => {
                tracing::warn!("server list not saved: {error}");
                self.status.say_error(t!("hosting.list_not_saved", success = success, error = error));
            }
        }
        cx.notify();
    }

    pub(crate) fn connect_host(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(entry) = self.servers.iter().find(|entry| entry.profile.id == id).cloned() else {
            return;
        };
        let Some(host) = entry.host.clone() else {
            self.status.say_error(t!("hosting.start_first"));
            cx.notify();
            return;
        };
        let key_or_password = match entry.profile.options(String::new(), false) {
            Ok(options) => options.password,
            Err(error) => {
                tracing::warn!("server credential not read: {error}");
                self.status.say_error(error);
                cx.notify();
                return;
            }
        };
        let runtime = self.runtime.clone();
        self.begin(t!("hosting.connecting"), cx);
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { host.connect().await.map(|session| (session, key_or_password)) }).await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok((session, _)) => {
                        state.saved = Some(session.profile.clone());
                        state.side = if session.database.is_some() { crate::inicio::Side::Projects } else { crate::inicio::Side::Namespaces };
                        state.page = crate::inicio::Page::Overview;
                        state.session = Some(session);
                        state.status.say(t!("hosting.connected"));
                    }
                    Err(error) => {
                        tracing::warn!("own server not connected: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn start_saved_host(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(entry) = self.servers.iter().find(|entry| entry.profile.id == id).cloned() else {
            return;
        };
        if entry.is_running() {
            return;
        }
        let options = match entry.profile.options(String::new(), entry.profile.create) {
            Ok(options) => options,
            Err(error) => {
                tracing::warn!("server credential not read: {error}");
                self.status.say_error(error);
                cx.notify();
                return;
            }
        };
        if options.password.is_empty() {
            self.edit_host(id, window, cx);
            self.status.say_error(t!("hosting.needs_secret"));
            cx.notify();
            return;
        }
        let runtime = self.runtime.clone();
        self.begin(t!("hosting.starting_saved"), cx);
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, ServerEntry::start(entry.profile, options)).await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok(entry) => {
                        if let Some(index) = state.servers.iter().position(|saved| saved.profile.id == entry.profile.id) {
                            state.servers[index] = entry;
                        }
                        state.status.error = false;
                        state.finish_registry_save(cx, t!("hosting.started"));
                    }
                    Err(error) => {
                        tracing::warn!("saved server not started: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn stop_host(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(index) = self.servers.iter().position(|entry| entry.profile.id == id) else {
            return;
        };
        let connected = self.servers[index].host.as_ref().is_some_and(|host| self.session.as_ref().is_some_and(|session| host.owns_session(session)));
        let entry = &self.servers[index];
        let (server, identity, id) = (entry.host.clone(), entry.profile.process.clone(), entry.profile.id.clone());
        if server.is_none() && identity.is_none() {
            return;
        }
        self.begin(t!("hosting.stopping"), cx);
        // Off the window's thread: a stop waits for the process to end (up to seconds).
        cx.spawn(async move |this, cx| {
            let stopped = cx
                .background_spawn(async move {
                    // A handle started here, or else the process recorded for this profile.
                    match (server, identity) {
                        (Some(host), _) => host.stop().map(|()| host.keep_running_on_exit(true)),
                        (None, Some(identity)) => identity.stop(),
                        (None, None) => Err(t!("hosting.no_process").into()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| match stopped {
                Ok(()) => {
                    if connected {
                        this.session = None;
                        this.saved = None;
                    }
                    if let Some(entry) = this.servers.iter_mut().find(|entry| entry.profile.id == id) {
                        entry.stopped();
                    }
                    this.finish_registry_save(cx, t!("hosting.stopped"));
                }
                Err(error) => {
                    tracing::warn!("server not stopped: {error}");
                    this.status.fail(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn copy_host_key(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.servers.iter().find(|entry| entry.profile.id == id) else {
            return;
        };
        let Some(host) = &entry.host else {
            self.status.say_error(t!("hosting.key_needs_start"));
            cx.notify();
            return;
        };
        match host.connection_key() {
            Some(key) => {
                cx.write_to_clipboard(ClipboardItem::new_string(key));
                self.status.say(t!("hosting.key_copied"));
            }
            None => {
                self.status.say_error(t!("hosting.key_unavailable"));
            }
        }
        cx.notify();
    }

    pub(crate) fn forget_host(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(index) = self.servers.iter().position(|entry| entry.profile.id == id) else {
            return;
        };
        if self.servers[index].is_running() {
            self.status.say_error(t!("hosting.stop_before_remove"));
            cx.notify();
            return;
        }
        self.servers.remove(index);
        self.finish_registry_save(cx, t!("hosting.removed"));
    }
}
