//! What the server form does: open it (new or to configure a saved server), pick its storage,
//! read and check its fields, and save (start a new server or update a saved one).

use rust_i18n::t;

use super::{Home, HostFields};
use crate::comun::on_tokio;
use crate::conexion::{
    config::Config,
    hosting::{
        HostOptions,
        registry::{self, ServerEntry, ServerProfile},
    },
};
use gpui_kit::{Context, Window};

impl Home {
    /// Opens the form for a new server (`create`, in a folder BIX makes) or for one whose folder
    /// already exists (its data and users come back; it asks for its Root password or BIX key).
    pub(crate) fn new_host(&mut self, create: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.servers_ready {
            return;
        }
        // The first port no saved server uses: several servers can run side by side.
        let port = (8000..u16::MAX).find(|port| self.servers.iter().all(|entry| entry.profile.port != *port)).unwrap_or(8000);
        let profile = crate::conexion::config::Config { url: Some(format!("ws://127.0.0.1:{port}")), username: Some("bix_admin".into()), ..Default::default() };
        self.new_host_fields(&profile, window, cx);
        // A ready password, so a new server for this PC takes no typing; the form says to change
        // it before sharing on the network. An existing folder has its own.
        if create {
            self.host_fields.password.update(cx, |field, cx| field.set_value(DEFAULT_ROOT_PASSWORD, window, cx));
        }
        self.host_path = None;
        self.host_create = create;
        self.host_network = false;
        self.host_keep_running = true;
        self.host_advanced = false;
        self.host_edit = None;
        self.host_form = true;
        self.message = if create { t!("hosting.new_hint") } else { t!("hosting.open_hint") }.into();
        self.error = false;
        cx.notify();
    }

    pub(crate) fn edit_host(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.servers.iter().find(|entry| entry.profile.id == id).cloned() else {
            return;
        };
        if entry.is_running() {
            return;
        }
        let profile =
            crate::conexion::config::Config { url: Some(format!("ws://127.0.0.1:{}", entry.profile.port)), username: Some(entry.profile.username.clone()), hosted: true, ..Default::default() };
        self.new_host_fields(&profile, window, cx);
        self.host_fields.name.update(cx, |field, cx| field.set_value(entry.profile.name.clone(), window, cx));
        self.host_path = Some(entry.profile.path.clone());
        self.host_create = false;
        self.host_network = entry.profile.network;
        self.host_keep_running = entry.profile.keep_running;
        self.host_advanced = true;
        self.host_edit = Some(id);
        self.host_form = true;
        cx.notify();
    }

    pub(crate) fn choose_host_path(&mut self, create: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.host_create = create;
        self.begin(t!("hosting.picking_storage"), cx);
        let path = crate::comun::ask_path(create.then_some("servidor.server"), t!("hosting.pick_existing_storage").to_string(), cx);
        cx.spawn(async move |this, cx| {
            let path = path.await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match path {
                    Some(path) if create && path.exists() => {
                        state.error = true;
                        state.message = t!("hosting.location_exists").into();
                    }
                    Some(path) => {
                        state.host_path = Some(path);
                        state.error = false;
                        state.message = t!("hosting.location_picked").into();
                    }
                    None => state.message = t!("hosting.pick_cancelled").into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn save_host(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (config, password) = match self.host_profile_from_form(cx) {
            Ok(value) => value,
            Err(error) => {
                self.error = true;
                self.message = error.into();
                cx.notify();
                return;
            }
        };
        let Some(path) = self.host_path.clone() else {
            self.error = true;
            self.message = t!("hosting.pick_storage").into();
            cx.notify();
            return;
        };
        if self.servers.iter().any(|entry| self.host_edit.as_deref() != Some(&entry.profile.id) && registry::same_storage(&path, &entry.profile.path)) {
            self.error = true;
            self.message = t!("hosting.storage_taken").into();
            cx.notify();
            return;
        }
        let name = self.host_fields.name.read(cx).value().trim().to_string();
        let port = self.host_fields.port.read(cx).value().trim().parse::<u16>().unwrap_or(0);
        if self.servers.iter().any(|entry| entry.profile.port == port && self.host_edit.as_deref() != Some(&entry.profile.id)) {
            self.error = true;
            self.message = t!("hosting.port_taken").into();
            cx.notify();
            return;
        }
        let editing = self.host_edit.clone();
        let create = self.host_create;
        let network = self.host_network;
        let keep_running = self.host_keep_running;
        if create && (password.len() < 8 || config.username.as_deref().is_none_or(str::is_empty)) {
            self.error = true;
            self.message = t!("hosting.root_required").into();
            cx.notify();
            return;
        }
        // The ready password is for this PC only: a server the network reaches needs its own.
        if network && password.trim() == DEFAULT_ROOT_PASSWORD {
            self.error = true;
            self.message = t!("hosting.default_password_shared").into();
            cx.notify();
            return;
        }
        if self.host_edit.is_none() && !self.host_create && password.is_empty() {
            self.error = true;
            self.message = t!("hosting.existing_needs_secret").into();
            cx.notify();
            return;
        }
        if let Some(id) = editing {
            let Some(index) = self.servers.iter().position(|entry| entry.profile.id == id) else {
                return;
            };
            let mut updated = edited_entry(&self.servers[index], name, port, keep_running, network);
            updated.profile.username = config.username.unwrap_or_default();
            if !password.is_empty()
                && let Err(error) = updated.profile.save_credential(&password)
            {
                tracing::warn!("server credential not saved: {error}");
                self.error = true;
                self.message = error.into();
                cx.notify();
                return;
            }
            self.servers[index] = updated;
            self.finish_registry_save(cx, t!("hosting.saved"));
            return;
        }
        let options = HostOptions { path, create, port, username: config.username.unwrap_or_default(), password, network };
        let profile = ServerProfile::new(name, &options, keep_running);
        let runtime = self.runtime.clone();
        self.begin(t!("hosting.starting"), cx);
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, ServerEntry::start(profile, options)).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match result {
                    Ok(entry) => {
                        state.servers.push(entry);
                        state.host_form = false;
                        state.host_edit = None;
                        state.error = false;
                        state.finish_registry_save(cx, t!("hosting.started"));
                    }
                    Err(error) => {
                        tracing::warn!("new server not started: {error}");
                        state.error = true;
                        state.message = error.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn host_profile_from_form(&self, cx: &mut Context<Self>) -> Result<(Config, String), String> {
        let name = self.host_fields.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return Err(t!("hosting.name_needed").to_string());
        }
        let port = self.host_fields.port.read(cx).value().trim().parse::<u16>().map_err(|_| t!("hosting.port_number").to_string())?;
        if port == 0 {
            return Err(t!("hosting.port_range").to_string());
        }
        let old = self.host_edit.as_ref().and_then(|id| self.servers.iter().find(|entry| &entry.profile.id == id));
        let username = self.host_fields.username.read(cx).value().trim().to_string();
        if username.is_empty() {
            return Err(t!("hosting.root_user_needed").to_string());
        }
        let mut config = Config {
            mode: Some("remote".into()),
            url: Some(format!("ws://127.0.0.1:{port}")),
            namespace: String::new(),
            database: String::new(),
            username: Some(username),
            hosted: true,
            host_network: self.host_network,
            ..Config::default()
        };
        if let Some(entry) = old {
            config.path = Some(entry.profile.path.to_string_lossy().into_owned());
        }
        Ok((config, self.host_fields.password.read(cx).value().to_string()))
    }

    pub(crate) fn new_host_fields(&mut self, profile: &Config, window: &mut Window, cx: &mut Context<Self>) {
        self.host_fields = HostFields::new(profile, window, cx);
    }
}

/// The Root password a new server starts with (eight characters, SurrealDB's minimum here).
pub(crate) const DEFAULT_ROOT_PASSWORD: &str = "12345678";

/// A saved server with the form's new name, port and options; its process and data stay.
fn edited_entry(entry: &ServerEntry, name: String, port: u16, keep_running: bool, network: bool) -> ServerEntry {
    let mut profile = entry.profile.clone();
    profile.name = name;
    profile.port = port;
    profile.keep_running = keep_running;
    profile.network = network;
    profile.set_network_endpoint(if network { Some(format!("ws://127.0.0.1:{port}")) } else { None });
    ServerEntry::new(profile, entry.host.clone())
}
