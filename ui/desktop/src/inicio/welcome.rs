//! «Inicio»: where the app starts and its logo leads. At a glance: the way back to the work
//! (the projects of the database, the project left open, or the last place to reconnect), the
//! connection, the version and what is new in it.

use metra_ui::form::{badge, card, titled};
use rust_i18n::t;

use super::{Home, Page, update, updates::UpdateState};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        popover::Popover,
    },
    prelude::FluentBuilder,
    *,
};

impl Home {
    /// The way back to the work and the connection; the version and what is new are by the
    /// logo (`version_chip`).
    pub(crate) fn welcome(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_6().max_w(px(860.)).children(self.way_back(cx)).child(self.connection_card(cx))
    }

    /// The way back to the work: the projects (and the one open), the database to choose, or
    /// the last place to reconnect.
    fn way_back(&self, cx: &mut Context<Self>) -> Option<Div> {
        let Some(session) = &self.session else {
            return self.saved_place().map(|place| self.resume_card(place, cx));
        };
        let Some(database) = &session.database else {
            let pick = Button::new("welcome-pick").label(t!("welcome.pick")).on_click(cx.listener(|this, _, _, cx| this.show_side(super::Side::Namespaces, cx)));
            return Some(self.action_card(t!("welcome.pick_title").to_string(), t!("welcome.pick_hint").to_string(), pick, cx));
        };
        let open = self.current_project().map(|project| project.name.clone());
        Some(
            card(cx)
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_5()
                .border_color(cx.theme().primary)
                .child(badge(IconName::FolderClosed, cx))
                .child(titled(t!("welcome.projects_title"), t!("welcome.projects_hint", database = database), cx))
                .children(open.map(|name| {
                    // A line of its own, as wide as the card: a long name is cut with «…» and
                    // read whole on hover, never past the card's edge.
                    div()
                        .id("welcome-open-project")
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .text_sm()
                        .cursor_pointer()
                        .hover(|row| row.bg(cx.theme().accent))
                        .child(Icon::new(IconName::Building2).small().flex_none())
                        .child(div().flex_none().text_color(cx.theme().muted_foreground).child(t!("welcome.continue_project")))
                        .child(div().flex_1().min_w_0().truncate().font_semibold().child(name.clone()))
                        .tooltip(crate::comun::tip(name))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.status.busy {
                                this.navigate(Page::ProjectHome, cx);
                            }
                        }))
                }))
                .child(
                    Button::new("welcome-projects")
                        .primary()
                        .label(t!("welcome.go_projects"))
                        .icon(IconName::ArrowRight)
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Overview, cx))),
                ),
        )
    }

    /// Not connected, with a place to go back to: one click.
    fn resume_card(&self, place: String, cx: &mut Context<Self>) -> Div {
        let reconnect = Button::new("reconnect").large().label(t!("actions.reconnect")).on_click(cx.listener(|this, _, _, cx| this.connect_saved(cx)));
        self.action_card(t!("launcher.resume_title").to_string(), place, reconnect, cx).border_color(cx.theme().primary)
    }

    /// A database to reach: what it is, and the one button that does it.
    fn action_card(&self, title: String, hint: String, action: Button, cx: &App) -> Div {
        card(cx).flex_row().items_center().gap_5().child(badge(IconName::Database, cx)).child(titled(title, hint, cx)).child(action.primary().icon(IconName::ArrowRight).disabled(self.status.busy))
    }

    /// The three ways to work: this app alone, a server (several projects open at once), a
    /// remote server (its key pasted).
    fn places(&self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_wrap().gap_4().children(
            [
                ("go-local", t!("launcher.local_title"), t!("launcher.local_hint"), IconName::Laptop, Page::Local),
                ("go-hosting", t!("launcher.hosting_title"), t!("launcher.hosting_hint"), IconName::Server, Page::Hosting),
                ("go-remote", t!("launcher.remote_title"), t!("launcher.remote_hint"), IconName::Globe, Page::Remote),
            ]
            .map(|(id, title, hint, icon, page)| self.tile(id, icon, title.to_string(), hint.to_string(), page, cx)),
        )
    }

    /// The connection: where it is, the servers running here, and the way to change it.
    fn connection_card(&self, cx: &mut Context<Self>) -> Div {
        let hint = match &self.session {
            Some(session) => t!("welcome.connected", place = session.location().to_string()).to_string(),
            None => t!("welcome.connection_hint").to_string(),
        };
        card(cx)
            .gap_5()
            .child(
                div().flex().flex_wrap().items_center().gap_4().child(badge(IconName::Database, cx)).child(titled(t!("nav.server"), hint, cx)).child(
                    Button::new("welcome-database")
                        .outline()
                        .icon(IconName::Settings)
                        .label(t!("header.database_title"))
                        .disabled(self.status.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Database, cx))),
                ),
            )
            .children(self.running_hosts(cx))
    }

    /// «Configurar base de datos»: the connection in use (or the last one, to go back to), the
    /// three ways to work and, aside, the servers' administration.
    pub(crate) fn database_hub(&self, cx: &mut Context<Self>) -> Div {
        let current = match &self.session {
            Some(session) => {
                let see = Button::new("hub-connection").label(t!("welcome.see_connection")).on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Overview, cx)));
                Some(self.action_card(t!("header.server_title").to_string(), t!("welcome.connected", place = session.location().to_string()).to_string(), see, cx))
            }
            None => self.saved_place().map(|place| self.resume_card(place, cx)),
        };
        let manage = Button::new("hub-servers").ghost().icon(IconName::Server).label(t!("launcher.manage_servers")).disabled(self.status.busy).on_click(cx.listener(|this, _, _, cx| {
            this.settings_section = super::settings::Section::Servers;
            this.navigate(Page::Settings, cx);
        }));
        div()
            .flex()
            .flex_col()
            .gap_6()
            .children(current)
            .children(self.running_hosts(cx))
            .child(div().text_sm().font_semibold().child(t!("launcher.ways")))
            .child(self.places(cx))
            .child(div().flex().items_center().gap_3().child(manage).child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("launcher.manage_servers_hint"))))
    }

    /// By the logo: the version running and how the update check went; a click shows what is
    /// new in it and the button that checks again (or opens the update found).
    pub(crate) fn version_chip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let short = match &self.updates.state {
            UpdateState::Idle => None,
            UpdateState::Checking => Some(t!("version.checking")),
            UpdateState::UpToDate => Some(t!("version.up_to_date")),
            UpdateState::Available(_) | UpdateState::Installing(_) | UpdateState::Installed(_) => Some(t!("version.new")),
            UpdateState::Failed(_) => Some(t!("version.unchecked")),
        };
        let label = match short {
            Some(short) => format!("v{} · {short}", update::CURRENT),
            None => format!("v{}", update::CURRENT),
        };
        let found = matches!(self.updates.state, UpdateState::Available(_) | UpdateState::Installing(_) | UpdateState::Installed(_));
        let home = cx.entity();
        Popover::new("top-version").trigger(Button::new("top-version-chip").ghost().small().icon(if found { IconName::ArrowUp } else { IconName::Info }).label(label)).content(move |_, _, cx| {
            let app: &App = cx;
            let this = home.read(app);
            let status = match &this.updates.state {
                UpdateState::Idle => t!("welcome.version_idle").to_string(),
                UpdateState::Checking => t!("settings.checking_updates").to_string(),
                UpdateState::UpToDate => t!("settings.up_to_date", version = update::CURRENT).to_string(),
                UpdateState::Available(release) => t!("launcher.update_available", version = release.version.clone()).to_string(),
                UpdateState::Installing(_) => t!("settings.installing_update").to_string(),
                UpdateState::Installed(version) => t!("settings.update_installed", version = version).to_string(),
                UpdateState::Failed(error) => error.clone(),
            };
            let failed = matches!(this.updates.state, UpdateState::Failed(_));
            let found = matches!(this.updates.state, UpdateState::Available(_) | UpdateState::Installing(_) | UpdateState::Installed(_));
            let (on_check, on_see) = (home.clone(), home.clone());
            let action = if found {
                Button::new("version-see-update").primary().small().label(t!("launcher.see_update")).on_click(move |_, _, cx| on_see.update(cx, |home, cx| home.navigate(Page::Settings, cx)))
            } else {
                Button::new("version-check")
                    .outline()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(t!("settings.check_updates"))
                    .disabled(this.updates.working())
                    .on_click(move |_, _, cx| on_check.update(cx, |home, cx| home.check_updates(false, cx)))
            };
            div()
                .w(px(340.))
                .flex()
                .flex_col()
                .gap_3()
                .child(div().font_semibold().child(t!("settings.news_title", version = update::CURRENT)))
                .child(this.news(app))
                .child(div().text_xs().text_color(if failed { app.theme().danger } else { app.theme().muted_foreground }).child(status))
                .child(action.w_full())
        })
    }

    /// A way in as one big target: its icon, its name and what it holds.
    fn tile(&self, id: &'static str, icon: IconName, title: String, hint: String, page: Page, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .flex_1()
            .min_w(px(220.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .rounded_xl()
            .when(!self.status.busy, |tile| tile.cursor_pointer().hover(|tile| tile.border_color(cx.theme().primary)).on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx))))
            .child(badge(icon, cx))
            .child(div().font_semibold().truncate().child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint))
    }

    /// Where the last connection was, in words, when there is one to go back to.
    pub(super) fn saved_place(&self) -> Option<String> {
        let saved = self.saved.as_ref()?;
        let place = if saved.hosted {
            t!("launcher.place_hosted").to_string()
        } else {
            match saved.mode.as_deref()? {
                "remote" => saved.url.clone()?,
                _ => {
                    let path = std::path::Path::new(saved.path.as_deref()?);
                    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
                }
            }
        };
        Some(if saved.database.is_empty() { place } else { format!("{place} · {}", saved.database) })
    }

    /// Proyectos, not connected: the same choices as «Configurar base de datos».
    pub(crate) fn launcher(&self, cx: &mut Context<Self>) -> Div {
        self.database_hub(cx)
    }
}
