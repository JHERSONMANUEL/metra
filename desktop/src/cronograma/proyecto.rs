//! Quick dialog «Datos del proyecto» opened from the cronograma's top bar: edits the project's
//! start date, plazo (in calendar days, working days of the schedule's own calendar, or months)
//! and end date directly, with a button to open the full project form.

use bix_core::cronograma::{Calendar, Date};
use bix_core::menu_proyecto::{MAX_TERM_DAYS, TermUnit, term_days};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        date_picker::{DatePicker, DatePickerEvent, DatePickerState},
        input::{Input, InputEvent, InputState},
    },
    *,
};
use rust_i18n::t;

use super::{Schedule, ScheduleEvent};
use crate::comun::fecha::{date_state, picked, show};

const TERM_UNITS: [(TermUnit, &str); 3] = [
    (TermUnit::CalendarDays, "project_form.calendar_days"),
    (TermUnit::WorkDays, "project_form.work_days"),
    (TermUnit::Months, "project_form.months"),
];

/// Computes the end date for `term` units from `start`, using the schedule's own `calendar`
/// when `unit == TermUnit::WorkDays`.
fn unit_end(unit: TermUnit, calendar: &Calendar, start: Date, term: u32) -> Option<Date> {
    if term == 0 || term > MAX_TERM_DAYS {
        return None;
    }
    let end = match unit {
        TermUnit::WorkDays => calendar.nth_workday(start, term - 1),
        other => other.end(start, term)?,
    };
    (term_days(start, end)? <= MAX_TERM_DAYS).then_some(end)
}

struct ProjectDatesDialog {
    schedule: WeakEntity<Schedule>,
    calendar: Calendar,
    read_only: bool,
    start: Entity<DatePickerState>,
    end: Entity<DatePickerState>,
    term: Entity<InputState>,
    unit: TermUnit,
    error: SharedString,
    _changes: [Subscription; 3],
}

impl ProjectDatesDialog {
    fn new(
        schedule: WeakEntity<Schedule>,
        calendar: Calendar,
        start_val: Option<Date>,
        end_val: Option<Date>,
        term_val: Option<u32>,
        read_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let end_initial = end_val.or_else(|| start_val.zip(term_val).and_then(|(s, t)| TermUnit::CalendarDays.end(s, t)));
        let start = date_state(start_val, window, cx);
        let end = date_state(end_initial, window, cx);
        let term = cx.new(|cx| InputState::new(window, cx).default_value(term_val.map(|d| d.to_string()).unwrap_or_default()).placeholder(t!("project_form.term_placeholder")));
        let changes = [
            cx.subscribe_in(&term, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.fill_end(window, cx),
                InputEvent::PressEnter { .. } => this.save(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&start, window, |this, _, _: &DatePickerEvent, window, cx| this.fill_end(window, cx)),
            cx.subscribe_in(&end, window, |this, _, _: &DatePickerEvent, window, cx| this.fill_term(window, cx)),
        ];
        Self { schedule, calendar, read_only, start, end, term, unit: TermUnit::CalendarDays, error: SharedString::default(), _changes: changes }
    }

    fn set_unit(&mut self, unit: TermUnit, window: &mut Window, cx: &mut Context<Self>) {
        self.unit = unit;
        self.fill_end(window, cx);
        cx.notify();
    }

    fn fill_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = picked(self.start.read(cx)) else { return };
        let Some(term) = self.term.read(cx).value().trim().parse::<u32>().ok() else { return };
        let Some(end) = unit_end(self.unit, &self.calendar, start, term) else { return };
        self.end.update(cx, |state, cx| show(state, Some(end), window, cx));
        self.error = SharedString::default();
    }

    fn fill_term(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(start), Some(end)) = (picked(self.start.read(cx)), picked(self.end.read(cx))) else { return };
        let Some(days) = term_days(start, end) else {
            self.error = t!("project_form.bad_dates").into();
            cx.notify();
            return;
        };
        self.unit = TermUnit::CalendarDays;
        self.term.update(cx, |state, cx| state.set_value(days.to_string(), window, cx));
        self.error = SharedString::default();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let start = picked(self.start.read(cx));
        let mut end = picked(self.end.read(cx));
        let raw_term = self.term.read(cx).value().trim().to_owned();
        let term = if raw_term.is_empty() {
            start.zip(end).and_then(|(s, e)| term_days(s, e))
        } else {
            let Ok(parsed) = raw_term.parse::<u32>() else {
                self.error = t!("project_form.bad_term", max = MAX_TERM_DAYS).into();
                cx.notify();
                return;
            };
            if !(1..=MAX_TERM_DAYS).contains(&parsed) {
                self.error = t!("project_form.bad_term", max = MAX_TERM_DAYS).into();
                cx.notify();
                return;
            }
            match (self.unit, start) {
                (TermUnit::CalendarDays, s) => {
                    if let Some(s) = s
                        && end.is_none()
                    {
                        end = TermUnit::CalendarDays.end(s, parsed);
                    }
                    Some(parsed)
                }
                (unit, Some(s)) => {
                    let Some(computed_end) = unit_end(unit, &self.calendar, s, parsed) else {
                        self.error = t!("project_form.bad_term", max = MAX_TERM_DAYS).into();
                        cx.notify();
                        return;
                    };
                    end = Some(computed_end);
                    term_days(s, computed_end)
                }
                (_, None) => {
                    self.error = t!("project_form.term_needs_start").into();
                    cx.notify();
                    return;
                }
            }
        };
        if let (Some(s), Some(e)) = (start, end)
            && e < s
        {
            self.error = t!("project_form.bad_dates").into();
            cx.notify();
            return;
        }
        let _ = self.schedule.update(cx, |this, cx| this.save_project_dates(start, end, term, cx));
        window.close_dialog(cx);
    }

    fn open_full_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.schedule.update(cx, |_, cx| cx.emit(ScheduleEvent::EditProject));
        window.close_dialog(cx);
    }
}

impl Render for ProjectDatesDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border, danger) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().danger);
        let disabled = self.read_only;
        let unit = self.unit;
        let units = TERM_UNITS.into_iter().fold(div().flex().flex_wrap().items_center().gap_2(), |row, (each, key)| {
            row.child(Button::new(key).outline().small().label(t!(key)).selected(unit == each).disabled(disabled).on_click(cx.listener(move |this, _, window, cx| this.set_unit(each, window, cx))))
        });
        let date_field = |label: String, state: &Entity<DatePickerState>| {
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .flex_1()
                .min_w_0()
                .child(div().text_xs().text_color(muted).child(label))
                .child(DatePicker::new(state).cleanable(true).placeholder(t!("project_form.date_placeholder")).disabled(disabled))
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_4()
            .py_2()
            .child(div().text_xs().text_color(muted).child(t!("schedule.project_data_hint")))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(date_field(t!("project_form.start").to_string(), &self.start))
                    .child(date_field(t!("project_form.end").to_string(), &self.end)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xs().text_color(muted).child(t!("project_form.term")))
                    .child(Input::new(&self.term).disabled(disabled))
                    .child(units),
            );
        if !self.error.is_empty() {
            body = body.child(div().text_xs().text_color(danger).child(self.error.clone()));
        }
        body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .pt_3()
                .border_t_1()
                .border_color(border)
                .child(
                    Button::new("schedule-project-full")
                        .outline()
                        .small()
                        .label(t!("schedule.project_data_full"))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, window, cx| this.open_full_form(window, cx))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Button::new("schedule-project-cancel").outline().small().label(t!("common.cancel")).on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(
                            Button::new("schedule-project-save")
                                .primary()
                                .small()
                                .label(t!("project_form.save"))
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        ),
                ),
        )
    }
}

impl Schedule {
    /// Opens the quick «Datos del proyecto» dialog from the schedule's top bar.
    pub(super) fn open_project_dates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let (calendar, start, end, term, read_only) = (data.calendar.clone(), data.start, data.end, data.term, self.read_only());
        let schedule = cx.entity().downgrade();
        let dialog = cx.new(|cx| ProjectDatesDialog::new(schedule, calendar, start, end, term, read_only, window, cx));
        window.open_dialog(cx, move |modal, _, _| modal.title(t!("schedule.project_data_title")).w(px(520.)).child(dialog.clone()));
    }
}
