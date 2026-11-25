//! The calendar to pick a date from, dd/mm/yyyy as everywhere in BIX, holding `bix_core`'s
//! `Date` (the calendar's own type is passed through its stored form, 2026-03-15).

use bix_core::cronograma::Date;
use gpui_kit::{
    component::{calendar, date_picker::DatePickerState},
    *,
};

/// A calendar showing `date` (none: empty).
pub(crate) fn date_state(date: Option<Date>, window: &mut Window, cx: &mut App) -> Entity<DatePickerState> {
    cx.new(|cx| {
        let mut state = DatePickerState::new(window, cx).date_format("%d/%m/%Y");
        show(&mut state, date, window, cx);
        state
    })
}

/// Puts `date` in a calendar (none: empties it), without telling its subscribers.
pub(crate) fn show(state: &mut DatePickerState, date: Option<Date>, window: &mut Window, cx: &mut Context<DatePickerState>) {
    state.set_date(calendar::Date::Single(date.and_then(|date| date.to_string().parse().ok())), window, cx);
}

/// The date a calendar shows, if any.
pub(crate) fn picked(state: &DatePickerState) -> Option<Date> {
    state.date().start().and_then(|date| Date::parse(&date.to_string()))
}
