//! The form of a project: a new one from the list, or the data of one (from its row in the list
//! or from its menu, «Editar datos»). Its dates are picked on a calendar; the plazo, in calendar
//! days, working days or months, gives the end from the start.

use bix_ui::form::{card, field, heading};
use bix_core::menu_proyecto::TermUnit;

use crate::inicio::{
    Home,
};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonVariants},
        date_picker::{DatePicker, DatePickerState},
    },
    *,
};
use rust_i18n::t;

/// The states offered with one click, as saved (the same in every language); any other can be
/// typed. With the key of their name in the interface's language.
const STATUSES: [(&str, &str); 4] =
    [("Planificado", "project_status.planned"), ("En ejecución", "project_status.running"), ("Suspendido", "project_status.suspended"), ("Finalizado", "project_status.finished")];

/// How a plazo can be counted, with the key of its name.
const TERM_UNITS: [(TermUnit, &str); 3] = [(TermUnit::CalendarDays, "project_form.calendar_days"), (TermUnit::WorkDays, "project_form.work_days"), (TermUnit::Months, "project_form.months")];

/// A date of the project: its label over the calendar it is picked from.
fn date_field(label: String, state: &Entity<DatePickerState>, disabled: bool, cx: &App) -> Div {
    let picker = DatePicker::new(state).cleanable(true).placeholder(t!("project_form.date_placeholder")).disabled(disabled);
    div().flex().flex_col().gap_2().flex_1().min_w_0().child(div().text_sm().text_color(cx.theme().muted_foreground).child(label)).child(picker)
}

/// A saved state as the interface shows it: one of the offered, in its language; any other as
/// it was typed.
pub(crate) fn status_label(saved: &str) -> String {
    match STATUSES.iter().find(|(value, _)| *value == saved.trim()) {
        Some((_, key)) => t!(*key).to_string(),
        None => saved.to_owned(),
    }
}

impl Home {
    pub(crate) fn project_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.project_editor else {
            return card(cx);
        };
        let disabled = self.busy;
        let title = if editor.saved.is_some() { t!("project_form.edit_title").to_string() } else { t!("project_form.new_title").to_string() };
        let status = editor.status.read(cx).value();
        let statuses = STATUSES.into_iter().fold(div().flex().flex_wrap().items_center().gap_2(), |row, (label, key)| {
            row.child(Button::new(label).outline().small().label(t!(key)).selected(status.trim() == label).disabled(disabled).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(editor) = &this.project_editor {
                    editor.status.update(cx, |state, cx| state.set_value(label, window, cx));
                }
            })))
        });
        let unit = editor.term_unit;
        let units = TERM_UNITS.into_iter().fold(div().flex().flex_wrap().items_center().gap_2(), |row, (each, key)| {
            row.child(
                Button::new(key).outline().small().label(t!(key)).selected(unit == each).disabled(disabled).on_click(cx.listener(move |this, _, window, cx| this.set_term_unit(each, window, cx))),
            )
        });
        card(cx)
            .max_w(px(880.))
            .child(heading(title, t!("project_form.hint"), cx))
            .child(field(t!("project_form.name"), &editor.name, disabled, cx))
            .child(field(t!("project_form.client"), &editor.client, disabled, cx))
            .child(div().flex().flex_col().gap_2().child(field(t!("project_form.status"), &editor.status, disabled, cx)).child(statuses))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(field(t!("project_form.department"), &editor.department, disabled, cx))
                    .child(field(t!("project_form.province"), &editor.province, disabled, cx))
                    .child(field(t!("project_form.district"), &editor.district, disabled, cx)),
            )
            .child(field(t!("project_form.address"), &editor.address, disabled, cx))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(date_field(t!("project_form.start").to_string(), &editor.start_date, disabled, cx))
                    .child(div().flex().flex_col().gap_2().flex_1().min_w_0().child(field(t!("project_form.term"), &editor.term, disabled, cx)).child(units))
                    .child(date_field(t!("project_form.end").to_string(), &editor.end_date, disabled, cx)),
            )
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(t!("project_form.dates_hint")))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .pt_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(Button::new("save-project").primary().label(t!("project_form.save")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.save_project_form(cx))))
                    .child(Button::new("close-project").outline().label(t!("common.cancel")).disabled(disabled).on_click(cx.listener(|this, _, window, cx| this.cancel_project_form(window, cx)))),
            )
    }
}
