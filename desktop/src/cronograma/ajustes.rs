//! The cronograma's menus of the top bar and of its amounts: the period (mes, semana, día),
//! Configurar (the daily limits, the durations they give, the works fitted to the project's
//! plazo and the plazo to the works) and Verificar (days over the limits, days with little
//! work, the works past the plazo). What they work out comes from `bix_core::cronograma`; what
//! changes many partidas is asked first.

use bix_core::comun::RecordId;
use bix_core::cronograma::{Date, Limits, Period, ResourceLimit, TaskSettings, durations, fit_to_term, matches_term, span};
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use rust_i18n::t;

use super::{Schedule, ScheduleEvent};
use crate::comun::estilo::toolbar::tool;
use crate::conexion::server::renewing;

/// How the schedule's calendar duration compares to the project's plazo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TermStatus {
    Matched { days: i32, term: i32 },
    Over { days: i32, term: i32, extra: i32 },
    Under { days: i32, term: i32, short: i32 },
}

fn period_label(period: Period) -> String {
    match period {
        Period::Month => t!("schedule.by_month"),
        Period::Week => t!("schedule.by_week"),
        Period::Day => t!("schedule.by_day"),
    }
    .to_string()
}

impl Schedule {
    /// The period of the amounts, as a menu (mes, semana, día).
    pub(super) fn period_tool(&self, id: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let open = self.period;
        tool(Button::new(id)).ghost().small().icon(IconName::ChevronDown).label(period_label(open)).tooltip(t!("schedule.period_tip")).dropdown_menu(move |mut menu, _, _| {
            for period in [Period::Month, Period::Week, Period::Day] {
                let entity = entity.clone();
                menu = menu.item(PopupMenuItem::new(period_label(period)).checked(period == open).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| this.set_period(period, cx));
                }));
            }
            menu
        })
    }

    fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.period == period {
            return;
        }
        self.period = period;
        self.forget_results();
        self.valued_page.offset = 0.;
        self.supplies_page.offset = 0.;
        cx.notify();
    }

    /// The `Configurar` button of the top bar, with its menu: the limits' panel, the partidas'
    /// days, and the plazo either way (both are off when the plazo already matches).
    pub(super) fn configure_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let locked = self.locked();
        let (has_term, has_start) = self.data.as_ref().map_or((false, false), |data| (data.term.is_some(), data.start.is_some()));
        let matches = matches!(self.term_status(), Some(TermStatus::Matched { .. }));
        tool(Button::new("schedule-configure"))
            .ghost()
            .small()
            .icon(IconName::ChevronDown)
            .label(t!("schedule.configure"))
            .tooltip(t!("schedule.configure_tip"))
            .disabled(self.plan.is_none())
            .dropdown_menu(move |menu, _, _| {
                let (limits, days, fit, term) = (entity.clone(), entity.clone(), entity.clone(), entity.clone());
                menu.item(PopupMenuItem::new(t!("schedule.limits")).icon(IconName::Users).on_click(move |_, window, cx| {
                    let _ = limits.update(cx, |this, cx| this.open_limits(window, cx));
                }))
                .item(PopupMenuItem::new(t!("schedule.compute_durations")).icon(IconName::Calculator).disabled(locked).on_click(move |_, window, cx| {
                    let _ = days.update(cx, |this, cx| this.ask_durations(window, cx));
                }))
                .separator()
                .label(t!("schedule.term_group"))
                .item(PopupMenuItem::new(t!("schedule.fit_to_term")).icon(IconName::CalendarDays).disabled(locked || !has_term || matches).on_click(move |_, window, cx| {
                    let _ = fit.update(cx, |this, cx| this.ask_fit(window, cx));
                }))
                .item(PopupMenuItem::new(t!("schedule.term_from_schedule")).icon(IconName::RefreshCw).disabled(locked || !has_start || matches).on_click(move |_, window, cx| {
                    let _ = term.update(cx, |this, cx| this.ask_term(window, cx));
                }))
            })
    }

    /// The `Verificar` button of the top bar: every rule at once, in a dialog.
    pub(super) fn check_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        tool(Button::new("schedule-check"))
            .ghost()
            .small()
            .icon(IconName::CircleCheck)
            .label(t!("schedule.check"))
            .tooltip(t!("schedule.check_tip"))
            .disabled(self.plan.is_none() || self.data.is_none())
            .on_click(cx.listener(|this, _, window, cx| this.open_verify(window, cx)))
    }

    /// The project's daily limits (none until the schedule is read).
    pub(super) fn limits(&self) -> Limits {
        self.data.as_ref().map(|data| data.limits).unwrap_or_default()
    }

    /// Takes the limits of the whole works and of single inputs at once and saves them with the
    /// project (a reader keeps them for the session). Nothing changed: nothing is written.
    pub(super) fn set_all_limits(&mut self, limits: Limits, inputs: Vec<ResourceLimit>, cx: &mut Context<Self>) {
        let Some(data) = self.data.as_mut() else { return };
        let inputs: Vec<ResourceLimit> = inputs.into_iter().filter_map(|limit| limit.checked()).collect();
        if data.limits == limits && data.resource_limits == inputs {
            return cx.notify();
        }
        let (works, single) = (data.limits != limits, data.resource_limits != inputs);
        data.limits = limits;
        data.resource_limits = inputs.clone();
        self.error = false;
        self.message = SharedString::default();
        if self.locked() {
            return cx.notify();
        }
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write_saying(t!("schedule.limits_saved").into(), cx, async move {
            let repository = &repository;
            let mut saved = None;
            if works {
                saved = Some(renewing(credentials.as_ref(), repository.connection(), move || repository.save_limits(limits)).await?);
            }
            if single || saved.is_none() {
                let inputs = &inputs;
                saved = Some(renewing(credentials.as_ref(), repository.connection(), move || repository.save_resource_limits(inputs)).await?);
            }
            Ok(saved.expect("one of both is saved"))
        });
    }

    fn ask_durations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let limits = self.limits();
        let tasks = durations(&self.snapshot, &data.tasks, limits);
        if tasks.is_empty() {
            return self.say(t!("schedule.durations_same"), cx);
        }
        let count = tasks.len();
        let description = t!("schedule.durations_warning", count = count, crews = limits.crews()).to_string();
        self.confirm_tasks(t!("schedule.compute_durations").to_string(), description, t!("schedule.durations_done", count = count).to_string(), tasks, window, cx);
    }

    /// Works out the adjusted partidas off the UI thread, then asks before saving them.
    fn ask_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let Some(term) = data.term else { return };
        let start = data.start.unwrap_or(self.today);
        let before_days = self.plan.as_ref().map_or(0, |plan| span(plan, start));
        let (snapshot, tasks, calendar) = (self.snapshot.clone(), data.tasks.clone(), data.calendar.clone());
        self.say(t!("schedule.fit_working"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let fit = cx.background_spawn(async move { fit_to_term(&snapshot.items, &tasks, &calendar, start, term) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.offer_fit(fit, before_days, term, window, cx));
        })
        .detach();
    }

    fn offer_fit(&mut self, fit: bix_core::cronograma::Fit, before_days: i32, term: u32, window: &mut Window, cx: &mut Context<Self>) {
        if fit.tasks.is_empty() {
            return self.say(t!("schedule.fit_nothing", term = term), cx);
        }
        let count = fit.tasks.len();
        let extended = fit.days > before_days;
        let mut description = if extended {
            t!("schedule.fit_warning_extend", count = count, days = fit.days, term = term).to_string()
        } else {
            t!("schedule.fit_warning", count = count, days = fit.days, term = term).to_string()
        };
        if !fit.reached {
            let suffix = if extended { t!("schedule.fit_short_extend") } else { t!("schedule.fit_short") };
            description = format!("{description} {suffix}");
        }
        let done = if extended {
            t!("schedule.fit_done_extend", count = count, days = fit.days).to_string()
        } else {
            t!("schedule.fit_done", count = count, days = fit.days).to_string()
        };
        self.confirm_tasks(t!("schedule.fit_to_term").to_string(), description, done, fit.tasks, window, cx);
    }

    /// Asks before saving what changes many partidas, then saves them in one transaction.
    fn confirm_tasks(&mut self, title: String, description: String, done: String, tasks: Vec<(RecordId, TaskSettings)>, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (weak, tasks, done) = (weak.clone(), tasks.clone(), done.clone());
            dialog.title(title.clone()).description(description.clone()).confirm().ok_text(t!("schedule.apply")).on_ok(move |_, _, cx| {
                let (tasks, done) = (tasks.clone(), done.clone());
                let _ = weak.update(cx, |this, cx| this.save_tasks(tasks, done, cx));
                true
            })
        });
    }

    fn save_tasks(&mut self, tasks: Vec<(RecordId, TaskSettings)>, done: String, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write_saying(done.into(), cx, async move {
            let (repository, tasks) = (&repository, &tasks);
            renewing(credentials.as_ref(), repository.connection(), move || repository.save_tasks(tasks)).await
        });
    }

    /// Makes the project's plazo end where the works end, asked first.
    fn ask_term(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(data), Some(plan)) = (&self.data, &self.plan) else { return };
        let Some(start) = data.start else { return };
        let (finish, days) = (plan.finish, span(plan, start));
        let before = data.term.map_or_else(|| t!("schedule.term_none").to_string(), |term| term.to_string());
        let description = t!("schedule.term_warning", before = before, days = days, finish = finish.display()).to_string();
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            dialog.title(t!("schedule.term_from_schedule")).description(description.clone()).confirm().ok_text(t!("schedule.apply")).on_ok(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| this.save_term(start, finish, days, cx));
                true
            })
        });
    }

    fn save_term(&mut self, start: Date, finish: Date, days: i32, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write_project_dates(t!("schedule.term_done", days = days).into(), cx, async move {
            let repository = &repository;
            renewing(credentials.as_ref(), repository.connection(), move || repository.save_term(start, finish)).await
        });
    }

    /// Saves the project's dates and plazo edited directly from the «Datos del proyecto» dialog
    /// and notifies `Budget` and `Home` immediately.
    pub(super) fn save_project_dates(&mut self, start: Option<Date>, end: Option<Date>, term: Option<u32>, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write_project_dates(t!("schedule.project_data_saved").into(), cx, async move {
            let repository = &repository;
            renewing(credentials.as_ref(), repository.connection(), move || repository.save_project_dates(start, end, term)).await
        });
    }

    /// Like `write_saying`, and notifies `Budget` and `Home` of the updated project dates/term.
    fn write_project_dates(&mut self, done: SharedString, cx: &mut Context<Self>, work: impl Future<Output = Result<bix_core::cronograma::ScheduleData, bix_core::comun::DbError>> + Send + 'static) {
        self.busy = true;
        self.error = false;
        self.message = t!("schedule.saving").into();
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = crate::comun::on_tokio(&runtime, work).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(data) => {
                        let event = ScheduleEvent::ProjectDatesChanged { start: data.start, end: data.end, term: data.term };
                        this.message = done;
                        this.table.editor = None;
                        this.set_data(data);
                        cx.emit(event);
                    }
                    Err(error) => this.fail(&error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// How the schedule's calendar duration compares to the project's plazo, when it has one.
    pub(super) fn term_status(&self) -> Option<TermStatus> {
        let (data, plan) = (self.data.as_ref()?, self.plan.as_ref()?);
        let term_u32 = data.term?;
        let term = i32::try_from(term_u32).ok()?;
        let start = data.start.unwrap_or(self.today);
        let days = span(plan, start);
        if matches_term(&data.calendar, start, term_u32, plan) {
            Some(TermStatus::Matched { days, term })
        } else if days > term {
            Some(TermStatus::Over { days, term, extra: days - term })
        } else {
            Some(TermStatus::Under { days, term, short: (term - days).max(1) })
        }
    }

    fn say(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = false;
        self.message = message.into();
        cx.notify();
    }
}
