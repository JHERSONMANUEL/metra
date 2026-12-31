//! «Inicio»: where the app starts and its logo leads. At a glance: the way back to the work
//! (the projects of the database, the project left open, or the last place to reconnect), what
//! Metra can do, links to GitHub, and live update status.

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
    /// The way back to the work, a concise overview of Metra's capabilities, and direct links
    /// to GitHub and updates.
    pub(crate) fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let (fg, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
        let version = self.version_chip(cx);
        let brand = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_6()
            .pb_2()
            .child(
                div()
                    .size(px(116.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(crate::comun::app_assets::BRAND_HERO_ICON_PATH).size(px(116.))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3p5()
                            .child(div().text_size(px(52.)).line_height(px(54.)).font_bold().text_color(fg).child("metra"))
                            .child(version),
                    )
                    .child(div().text_xl().font_medium().text_color(fg.opacity(0.88)).child(t!("welcome.tagline")))
                    .child(div().text_sm().text_color(muted).max_w(px(520.)).child(t!("welcome.subtitle"))),
            );

        let quick_actions = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xs().font_semibold().text_color(muted).child(t!("welcome.quick_actions")))
            .child(self.quick_way_back(cx));

        div()
            .flex()
            .flex_col()
            .gap_8()
            .w_full()
            .max_w(px(1080.))
            .mx_auto()
            .child(brand)
            .child(quick_actions)
            .child(self.overview_section(cx))
    }

    /// Primary quick-action card: resume last server/project, jump straight to Proyectos,
    /// or open the unified connection setup when starting fresh.
    fn quick_way_back(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let accent_bg = linear_gradient(135., linear_color_stop(theme.primary, 0.0), linear_color_stop(theme.primary_active, 1.0));
        let white = gpui_kit::white();
        let soft_white = white.opacity(0.88);

        let card_shell = |title: String, subtitle: String, btn: Stateful<Div>, extra: Option<Stateful<Div>>| {
            div()
                .flex()
                .flex_1()
                .min_w(px(420.))
                .flex_col()
                .justify_center()
                .gap_3()
                .px_6()
                .py_5()
                .rounded_2xl()
                .bg(accent_bg)
                .shadow_md()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .size_11()
                                .flex_none()
                                .rounded_xl()
                                .bg(white.opacity(0.18))
                                .text_color(white)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::ArrowRight).size_5()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(div().text_base().font_semibold().text_color(white).truncate().child(title))
                                .child(div().text_sm().text_color(soft_white).truncate().child(subtitle)),
                        )
                        .child(btn),
                )
                .children(extra)
        };

        let white_btn = |id: &'static str, label: String, on_click: fn(&mut Home, &mut Context<Home>)| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h_10()
                .px_4()
                .rounded_xl()
                .bg(white)
                .text_color(theme.primary)
                .text_sm()
                .font_semibold()
                .shadow_xs()
                .when(!self.status.busy, |b| b.hover(|b| b.bg(white.opacity(0.92))).on_click(cx.listener(move |this, _, _, cx| on_click(this, cx))))
                .child(label)
                .child(Icon::new(IconName::ArrowRight).size_4())
        };

        let Some(session) = &self.session else {
            if let Some(place) = self.saved_place() {
                let btn = white_btn("welcome-quick-reconnect", t!("actions.reconnect").to_string(), |this, cx| this.connect_saved(cx));
                return card_shell(t!("launcher.resume_title").to_string(), place, btn, None);
            }
            let btn = white_btn("welcome-quick-connect", t!("welcome.connect_btn").to_string(), |this, cx| this.navigate(Page::Database, cx));
            return card_shell(t!("welcome.connect_title").to_string(), t!("welcome.connect_hint").to_string(), btn, None);
        };
        let Some(database) = &session.database else {
            let btn = white_btn("welcome-quick-pick", t!("welcome.pick").to_string(), |this, cx| this.show_side(super::Side::Namespaces, cx));
            return card_shell(t!("welcome.pick_title").to_string(), t!("welcome.pick_hint").to_string(), btn, None);
        };
        let open = self.current_project().map(|project| {
            let name = project.name.clone();
            div()
                .id("welcome-open-project")
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(white.opacity(0.14))
                .text_sm()
                .text_color(white)
                .hover(|row| row.bg(white.opacity(0.22)))
                .child(Icon::new(IconName::Building2).size_4().flex_none())
                .child(div().flex_none().text_color(soft_white).child(t!("welcome.continue_project")))
                .child(div().flex_1().min_w_0().truncate().font_semibold().child(name.clone()))
                .tooltip(crate::comun::tip(name))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.status.busy {
                        this.navigate(Page::ProjectHome, cx);
                    }
                }))
        });
        let btn = white_btn("welcome-quick-projects", t!("welcome.go_projects").to_string(), |this, cx| this.navigate(Page::Overview, cx));
        card_shell(t!("welcome.projects_title").to_string(), t!("welcome.projects_hint", database = database).to_string(), btn, open)
    }

    /// Two-column editorial overview: what Metra can do (left) and open-source / GitHub links
    /// + update controls (right), using semantic theme tokens and calm hierarchy.
    fn overview_section(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_stretch()
            .gap_5()
            .child(self.about_panel(cx))
            .child(self.community_panel(cx))
    }

    fn about_panel(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let (fg, muted, border, primary) = (theme.foreground, theme.muted_foreground, theme.border, theme.primary);
        let items = [
            (t!("welcome.cap_budget_title"), t!("welcome.cap_budget_desc")),
            (t!("welcome.cap_schedule_title"), t!("welcome.cap_schedule_desc")),
            (t!("welcome.cap_turso_title"), t!("welcome.cap_turso_desc")),
            (t!("welcome.cap_reports_title"), t!("welcome.cap_reports_desc")),
        ];

        let mut list = div().flex().flex_col();
        for (index, (title, desc)) in items.into_iter().enumerate() {
            let row = div()
                .flex()
                .items_start()
                .gap_3()
                .py_3()
                .when(index > 0, |row| row.border_t_1().border_color(border.opacity(0.6)))
                .child(Icon::new(IconName::Check).size_4().text_color(primary).mt_0p5().flex_none())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().font_semibold().text_color(fg).child(title))
                        .child(div().text_sm().text_color(muted).child(desc)),
                );
            list = list.child(row);
        }

        div()
            .flex()
            .flex_1()
            .min_w(px(360.))
            .flex_col()
            .gap_2()
            .p_6()
            .rounded_2xl()
            .border_1()
            .border_color(border)
            .bg(theme.background)
            .child(div().text_xs().font_semibold().text_color(muted).child(t!("welcome.about_title")))
            .child(list)
    }

    fn community_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (fg, muted, border, secondary) = (theme.foreground, theme.muted_foreground, theme.border, theme.secondary);

        let ext_link = |id: &'static str, icon: IconName, title: String, hint: String, url: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2p5()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .hover(move |row| row.bg(secondary))
                .on_click(move |_, _, cx| cx.open_url(url))
                .child(Icon::new(icon).size_4().text_color(muted).flex_none())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().font_medium().text_color(fg).truncate().child(title))
                        .child(div().text_xs().text_color(muted).truncate().child(hint)),
                )
                .child(Icon::new(IconName::ExternalLink).size_3p5().text_color(muted).flex_none())
        };

        let found = matches!(self.updates.state, UpdateState::Available(_) | UpdateState::Installing(_) | UpdateState::Installed(_));
        let update_btn = if found {
            Button::new("welcome-see-update")
                .primary()
                .small()
                .icon(IconName::ArrowUp)
                .label(t!("launcher.see_update"))
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Settings, cx)))
        } else {
            Button::new("welcome-check-updates")
                .outline()
                .small()
                .icon(IconName::RefreshCw)
                .label(t!("settings.check_updates"))
                .disabled(self.updates.working())
                .on_click(cx.listener(|this, _, _, cx| this.check_updates(false, cx)))
        };

        let update_note = match &self.updates.state {
            UpdateState::Checking => Some((t!("settings.checking_updates").to_string(), false)),
            UpdateState::UpToDate => Some((t!("settings.up_to_date", version = update::CURRENT).to_string(), false)),
            UpdateState::Available(release) => Some((t!("launcher.update_available", version = release.version.clone()).to_string(), false)),
            UpdateState::Installing(_) => Some((t!("settings.installing_update").to_string(), false)),
            UpdateState::Installed(version) => Some((t!("settings.update_installed", version = version).to_string(), false)),
            UpdateState::Failed(error) => Some((error.clone(), true)),
            UpdateState::Idle => None,
        };

        div()
            .flex()
            .flex_1()
            .min_w(px(320.))
            .max_w(px(420.))
            .flex_col()
            .justify_between()
            .gap_4()
            .p_6()
            .rounded_2xl()
            .border_1()
            .border_color(border)
            .bg(theme.background)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xs().font_semibold().text_color(muted).child(t!("welcome.community_title")))
                    .child(div().text_sm().text_color(muted).child(t!("welcome.community_desc")))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(ext_link(
                                "welcome-link-github",
                                IconName::GitBranch,
                                t!("welcome.link_github").to_string(),
                                t!("welcome.link_github_hint").to_string(),
                                update::REPOSITORY_URL,
                            ))
                            .child(ext_link(
                                "welcome-link-releases",
                                IconName::Download,
                                t!("welcome.link_releases").to_string(),
                                t!("welcome.link_releases_hint").to_string(),
                                update::RELEASES_URL,
                            ))
                            .child(ext_link(
                                "welcome-link-issues",
                                IconName::Globe,
                                t!("welcome.link_issues").to_string(),
                                t!("welcome.link_issues_hint").to_string(),
                                update::ISSUES_URL,
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(border.opacity(0.6))
                    .children(update_note.map(|(text, failed)| {
                        div().text_xs().text_color(if failed { theme.danger } else { muted }).child(text)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(div().text_xs().text_color(muted).child(t!("welcome.license_note")))
                            .child(update_btn),
                    ),
            )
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
        let trigger = if found {
            Button::new("top-version-chip").primary().xsmall().icon(IconName::ArrowUp).label(label)
        } else {
            Button::new("top-version-chip").outline().xsmall().label(label)
        };
        Popover::new("top-version")
            .trigger(trigger)
            .content(move |_, _, cx| {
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

    /// Where the last connection was, in words, when there is one to go back to.
    pub(crate) fn saved_place(&self) -> Option<String> {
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

    /// Proyectos, not connected: the unified connection screen.
    pub(crate) fn launcher(&self, cx: &mut Context<Self>) -> Div {
        self.connection_screen(cx)
    }
}
