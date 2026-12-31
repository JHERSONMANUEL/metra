//! The calendar to pick a date from, dd/mm/yyyy as everywhere in Metra, holding `metra_core`'s
//! `Date` (the calendar's own type is passed through its stored form, 2026-03-15).

use gpui_kit::{
    component::{calendar, date_picker::DatePickerState},
    *,
};
use metra_calc::calendario::Date;

/// A calendar showing `date` (none: empty).
pub fn date_state(date: Option<Date>, window: &mut Window, cx: &mut App) -> Entity<DatePickerState> {
    cx.new(|cx| {
        let mut state = DatePickerState::new(window, cx).date_format("%d/%m/%Y");
        show(&mut state, date, window, cx);
        state
    })
}

/// Puts `date` in a calendar (none: empties it), without telling its subscribers.
pub fn show(state: &mut DatePickerState, date: Option<Date>, window: &mut Window, cx: &mut Context<DatePickerState>) {
    state.set_date(calendar::Date::Single(date.and_then(|date| date.to_string().parse().ok())), window, cx);
}

/// The date a calendar shows, if any.
pub fn picked(state: &DatePickerState) -> Option<Date> {
    state.date().start().and_then(|date| Date::parse(&date.to_string()))
}
