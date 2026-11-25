//! Ajustes → Actualizaciones: the channel, looking for a newer Metra, installing it and restarting.
//! Metra also looks once when it starts, if a channel is set (`Home::new`).

use metra_ui::form::{card, field, heading};
use rust_i18n::t;

use super::{Home, Page};
use crate::{
    comun::on_tokio,
    inicio::update::{self, Release},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon,
        button::{Button, ButtonVariants},
        input::InputState,
        scroll::ScrollableElement,
    },
    *,
};

pub(crate) enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(Release),
    /// Installed: the version that starts with the next run.
    Installed(String),
    Failed(String),
}

pub(crate) struct Updates {
    pub(crate) channel: Entity<InputState>,
    pub(crate) state: UpdateState,
}

impl Updates {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Home>) -> Self {
        let saved = update::channel().unwrap_or_default();
        let channel = cx.new(|cx| InputState::new(window, cx).default_value(saved).placeholder(t!("settings.update_channel_placeholder")));
        Self { channel, state: UpdateState::Idle }
    }

    pub(crate) fn working(&self) -> bool {
        matches!(self.state, UpdateState::Checking | UpdateState::Installing(_))
    }
}

impl Home {
    /// Looks for a newer version: `quiet` (at start) says nothing unless there is one.
    pub(crate) fn check_updates(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if self.updates.working() {
            return;
        }
        let channel = self.updates.channel.read(cx).value().trim().to_string();
        if channel.is_empty() {
            if !quiet {
                self.updates.state = UpdateState::Failed(t!("settings.no_channel").to_string());
                cx.notify();
            }
            return;
        }
        if !quiet
            && update::channel().as_deref() != Some(channel.as_str())
            && let Err(error) = update::save_channel(&channel)
        {
            tracing::warn!("update channel not saved: {error}");
            self.updates.state = UpdateState::Failed(error);
            cx.notify();
            return;
        }
        self.updates.state = UpdateState::Checking;
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { update::check(&channel).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.updates.state = match result {
                    Ok(Some(release)) => {
                        tracing::info!("version {} available", release.version);
                        if quiet && !state.status.error && !state.status.busy {
                            state.status.message = t!("settings.update_notice", version = release.version).into();
                        }
                        UpdateState::Available(release)
                    }
                    Ok(None) if quiet => UpdateState::Idle,
                    Ok(None) => UpdateState::UpToDate,
                    Err(error) => {
                        tracing::warn!("update check failed: {error}");
                        match quiet {
                            true => UpdateState::Idle,
                            false => UpdateState::Failed(error),
                        }
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(release) = &self.updates.state else {
            return;
        };
        let release = release.clone();
        self.updates.state = UpdateState::Installing(release.clone());
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let version = release.version.clone();
            let result = on_tokio(&runtime, async move { update::install(&release).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.updates.state = match result {
                    Ok(()) => {
                        tracing::info!("version {version} installed");
                        UpdateState::Installed(version)
                    }
                    Err(error) => {
                        tracing::warn!("update not installed: {error}");
                        UpdateState::Failed(error)
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the new version and closes this one, as closing the window would (servers that
    /// should keep running are told so first).
    pub(crate) fn restart_updated(&mut self, cx: &mut Context<Self>) {
        for entry in &self.servers {
            if let Some(host) = &entry.host {
                host.keep_running_on_exit(entry.profile.keep_running);
            }
        }
        // The database is closed before the new version starts: it finds a local space written
        // to disk and free, not still held by this one.
        self.close_session();
        if let Err(error) = update::restart() {
            tracing::warn!("restart failed: {error}");
            self.updates.state = UpdateState::Failed(error);
            self.navigate(Page::Welcome, cx);
            return;
        }
        cx.quit();
    }

    pub(crate) fn updates_card(&self, cx: &mut Context<Self>) -> Div {
        let working = self.updates.working();
        let theme = cx.theme();
        let (status, failed): (Option<String>, bool) = match &self.updates.state {
            UpdateState::Idle => (None, false),
            UpdateState::Checking => (Some(t!("settings.checking_updates").to_string()), false),
            UpdateState::UpToDate => (Some(t!("settings.up_to_date", version = update::CURRENT).to_string()), false),
            UpdateState::Available(release) | UpdateState::Installing(release) => {
                let mut text = t!("settings.update_available", version = release.version).to_string();
                if !release.notes.trim().is_empty() {
                    text = format!("{text}\n{}", release.notes.trim());
                }
                (Some(text), false)
            }
            UpdateState::Installed(version) => (Some(t!("settings.update_installed", version = version).to_string()), false),
            UpdateState::Failed(error) => (Some(error.clone()), true),
        };
        let color = if failed { theme.danger } else { theme.foreground };
        let mut actions = div().flex().flex_wrap().gap_3().child(
            Button::new("check-updates")
                .outline()
                .icon(IconName::RefreshCw)
                .label(t!("settings.check_updates"))
                .disabled(working)
                .on_click(cx.listener(|this, _, _, cx| this.check_updates(false, cx))),
        );
        match &self.updates.state {
            UpdateState::Available(_) | UpdateState::Installing(_) => {
                let label = match working {
                    true => t!("settings.installing_update"),
                    false => t!("settings.install_update"),
                };
                actions = actions.child(
                    Button::new("install-update").primary().icon(IconName::ArrowDown).label(label.to_string()).disabled(working).on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
                );
            }
            UpdateState::Installed(_) => {
                actions =
                    actions.child(Button::new("restart-updated").primary().icon(IconName::ArrowRight).label(t!("settings.restart")).on_click(cx.listener(|this, _, _, cx| this.restart_updated(cx))));
            }
            _ => {}
        }
        card(cx)
            .gap_4()
            .child(heading(t!("settings.updates_section"), t!("settings.updates_desc"), cx))
            .child(field(t!("settings.update_channel"), &self.updates.channel, working, cx))
            .children(status.map(|text| div().text_sm().text_color(color).child(text)))
            .child(actions)
    }

    /// What changed in this version, for Inicio: texts of the interface (`settings.news`, a
    /// line each). A box of fixed height: a long list scrolls inside it, the card stays short.
    pub(super) fn news(&self, cx: &App) -> impl IntoElement + use<> {
        let text = t!("settings.news").to_string();
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .fold(div().id("news").max_h(px(320.)).pr_3().flex().flex_col().gap_2(), |list, line| {
                list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .text_sm()
                        .child(Icon::new(IconName::Check).text_color(cx.theme().primary).mt_0p5())
                        .child(div().flex_1().min_w_0().child(line.trim().to_owned())),
                )
            })
            .overflow_y_scrollbar()
    }
}
