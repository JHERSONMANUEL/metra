//! The Calendario tab: the days of the week the works go on and the holidays, saved for the
//! project; the start of the works is the project's (edited in «Editar datos»). Peru's national
//! holidays of the years the works span can be added with one button.

use gpui_kit::{
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputState},
    },
    *,
};
use metra_cronograma::{Calendar, Date, peru_holidays};
use rust_i18n::t;

use super::Schedule;
use metra_app::errores::rule_in_words;
use metra_app::estilo::table::record_id;

#[derive(Default)]
pub(super) struct CalendarState {
    /// The working days checked (bit 0 Monday … bit 6 Sunday), saved with the button.
    week: u8,
    holidays: Option<Entity<InputState>>,
    /// What the field shows next: the stored holidays, after a read.
    refill: Option<String>,
}

impl CalendarState {
    /// The stored calendar arrived: the tab shows it.
    pub(super) fn forget(&mut self, calendar: &Calendar) {
        self.week = calendar.week();
        self.refill = Some(written(calendar.holidays()));
    }

    pub(super) fn reset_window_inputs(&mut self, calendar: Option<&Calendar>) {
        self.holidays = None;
        if let Some(cal) = calendar {
            self.refill = Some(written(cal.holidays()));
        }
    }
}

fn written(holidays: &[Date]) -> String {
    holidays.iter().map(|date| date.display()).collect::<Vec<_>>().join(", ")
}

impl Schedule {
    pub(super) fn ensure_calendar_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.calendar.refill.take();
        match &self.calendar.holidays {
            None => {
                let text = text.unwrap_or_default();
                let placeholder = t!("schedule.holidays_hint").to_string();
                self.calendar.holidays = Some(cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(text)));
            }
            Some(input) => {
                if let Some(text) = text {
                    input.update(cx, |field, cx| field.set_value(text, window, cx));
                }
            }
        }
    }

    pub(super) fn calendar_tab(&self, cx: &mut Context<Self>) -> Div {
        let locked = self.locked();
        let names: Vec<String> = t!("schedule.weekdays").split_whitespace().map(str::to_owned).collect();
        let mut week = div().flex().flex_wrap().gap_4();
        for (day, name) in names.into_iter().enumerate().take(7) {
            let bit = 1u8 << day;
            week = week.child(Checkbox::new(record_id("schedule-weekday", &day)).label(name).checked(self.calendar.week & bit != 0).disabled(locked).on_click(cx.listener(
                move |this, checked: &bool, _, cx| {
                    this.calendar.week = if *checked { this.calendar.week | bit } else { this.calendar.week & !bit };
                    cx.notify();
                },
            )));
        }
        let start = match self.data.as_ref().and_then(|data| data.start) {
            Some(start) => t!("schedule.start_is", date = start.display()).to_string(),
            None => t!("schedule.start_missing").to_string(),
        };
        let section = |title: String, body: Div| div().flex().flex_col().gap_2().child(div().text_sm().font_semibold().child(title)).child(body);
        let holidays = self.calendar.holidays.as_ref().map(|input| {
            div().flex().flex_col().gap_2().child(Input::new(input).disabled(locked)).child(
                div().flex().gap_2().child(
                    Button::new("schedule-peru-holidays")
                        .outline()
                        .small()
                        .label(t!("schedule.add_peru_holidays"))
                        .disabled(locked)
                        .on_click(cx.listener(|this, _, window, cx| this.add_peru_holidays(window, cx))),
                ),
            )
        });
        // The page scrolls inside a plain box, as the other tabs are.
        let page = div()
            .id("schedule-calendar")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_6()
            .p_6()
            .max_w(px(760.))
            .child(section(t!("schedule.start_title").to_string(), div().text_sm().text_color(cx.theme().muted_foreground).child(start)))
            .child(section(t!("schedule.workdays_title").to_string(), week))
            .child(section(t!("schedule.holidays_title").to_string(), holidays.unwrap_or_else(div)))
            .child(
                div()
                    .flex()
                    .child(Button::new("schedule-save-calendar").primary().label(t!("schedule.save_calendar")).disabled(locked).on_click(cx.listener(|this, _, _, cx| this.save_calendar_typed(cx)))),
            );
        div().size_full().child(page)
    }

    /// The holidays typed: dates parted by commas, semicolons or spaces.
    fn typed_holidays(&self, cx: &App) -> Result<Vec<Date>, metra_comun::Rule> {
        let Some(input) = &self.calendar.holidays else { return Ok(Vec::new()) };
        let text = input.read(cx).value().to_string();
        text.split([',', ';', ' ', '\n'])
            .filter(|part| !part.trim().is_empty())
            .map(|part| Date::parse(part.trim()).ok_or_else(|| metra_comun::Rule::ScheduleDate(part.trim().to_owned())))
            .collect()
    }

    fn save_calendar_typed(&mut self, cx: &mut Context<Self>) {
        match self.typed_holidays(cx).and_then(|holidays| Calendar::new(self.calendar.week, holidays).map_err(metra_comun::Rule::from)) {
            Ok(calendar) => self.save_calendar(calendar, cx),
            Err(rule) => self.say_error(rule_in_words(&rule), cx),
        }
    }

    /// Adds Peru's holidays of every year the works span (as planned) to what is typed.
    fn add_peru_holidays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan else { return };
        let (first, last) = (plan.start.ymd().0, plan.finish.ymd().0);
        let mut holidays = match self.typed_holidays(cx) {
            Ok(holidays) => holidays,
            Err(rule) => return self.say_error(rule_in_words(&rule), cx),
        };
        holidays.extend((first..=last).flat_map(peru_holidays));
        holidays.sort_unstable();
        holidays.dedup();
        let text = written(&holidays);
        if let Some(input) = &self.calendar.holidays {
            input.update(cx, |field, cx| field.set_value(text, window, cx));
        }
        self.status.say(t!("schedule.holidays_added"));
        cx.notify();
    }
}
