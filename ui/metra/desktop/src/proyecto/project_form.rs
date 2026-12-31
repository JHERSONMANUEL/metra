//! The form of a project, shown in a modal dialog: a new one from the list, or editing an existing
//! project's data (from its row in the list, its menu «Editar datos», budget or schedule). Its
//! dates are picked on a calendar; the plazo, in calendar days, working days or months, gives the
//! end from the start.

use metra_conexion::proyecto::TermUnit;
use metra_ui::form::{card, field, heading, textarea_field};

use crate::inicio::Home;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        date_picker::{DatePicker, DatePickerState},
        dialog::DialogFooter,
        scroll::ScrollableElement,
    },
    prelude::FluentBuilder,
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

/// Modal body rendering the active `Home::project_editor` inside a `gpui-kit` `Dialog`.
struct ProjectFormDialog {
    home: Entity<Home>,
}

impl Render for ProjectFormDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.home.read(cx);
        let Some(editor) = &state.project_editor else {
            return div().into_any_element();
        };
        let disabled = state.status.busy;
        let error_msg = state.status.error.then(|| state.status.message.clone());
        let status = editor.status.read(cx).value();
        let unit = editor.term_unit;
        let danger = cx.theme().danger;
        let quiet = cx.theme().muted_foreground;

        let statuses = STATUSES.into_iter().fold(div().flex().flex_wrap().items_center().gap_2(), |row, (label, key)| {
            let home = self.home.clone();
            row.child(Button::new(label).outline().small().label(t!(key)).selected(status.trim() == label).disabled(disabled).on_click(move |_, window, cx| {
                home.update(cx, |this, cx| {
                    if let Some(editor) = &this.project_editor {
                        editor.status.update(cx, |state, cx| state.set_value(label, window, cx));
                        cx.notify();
                    }
                });
            }))
        });

        let units = TERM_UNITS.into_iter().fold(div().flex().flex_wrap().items_center().gap_2(), |row, (each, key)| {
            let home = self.home.clone();
            row.child(Button::new(key).outline().small().label(t!(key)).selected(unit == each).disabled(disabled).on_click(move |_, window, cx| {
                home.update(cx, |this, cx| this.set_term_unit(each, window, cx));
            }))
        });

        div()
            .w_full()
            .max_h(px(540.))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap_3()
            .pr_4()
            .child(div().text_xs().text_color(quiet).child(t!("project_form.hint").to_string()))
            .child(field(t!("project_form.name"), &editor.name, disabled, cx))
            .child(textarea_field(t!("project_form.project_name"), &editor.project_name, disabled, cx))
            .child(textarea_field(t!("project_form.client"), &editor.client, disabled, cx))
            .child(div().flex().flex_col().gap_2().child(field(t!("project_form.status"), &editor.status, disabled, cx)).child(statuses))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(field(t!("project_form.department"), &editor.department, disabled, cx))
                    .child(field(t!("project_form.province"), &editor.province, disabled, cx))
                    .child(field(t!("project_form.district"), &editor.district, disabled, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(field(t!("project_form.address"), &editor.address, disabled, cx))
                    .child(date_field("Fecha de elaboración (PDF)".into(), &editor.elaboration_date, disabled, cx)),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(date_field(t!("project_form.start").to_string(), &editor.start_date, disabled, cx))
                    .child(div().flex().flex_col().gap_2().flex_1().min_w_0().child(field(t!("project_form.term"), &editor.term, disabled, cx)).child(units))
                    .child(date_field(t!("project_form.end").to_string(), &editor.end_date, disabled, cx)),
            )
            .child(div().text_xs().text_color(quiet).child(format!("{} · La fecha de elaboración aparece en el encabezado de los reportes PDF.", t!("project_form.dates_hint"))))
            .when_some(error_msg, |body, error| {
                body.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(danger.opacity(0.5))
                        .text_xs()
                        .text_color(danger)
                        .child(Icon::new(IconName::TriangleAlert).size_4().flex_none())
                        .child(div().flex_1().min_w_0().child(error)),
                )
            })
            .into_any_element()
    }
}

impl Home {
    /// Opens the project create/edit form inside an in-window `Dialog` overlay.
    pub(crate) fn open_project_form_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_editor_dirty {
            self.project_editor_dirty = false;
            if let Some(editor) = &self.project_editor {
                let return_to = editor.return_to;
                if let Some(saved) = editor.saved.clone() {
                    let mut rebuilt = super::projects::ProjectEditor::new(Some(&saved), window, cx);
                    rebuilt.return_to = return_to;
                    self.project_editor = Some(rebuilt);
                }
            }
        }
        if self.project_editor.is_none() {
            return;
        }
        let home = cx.entity();
        let body = cx.new(|_| ProjectFormDialog { home: home.clone() });
        window.open_dialog(cx, move |dialog, _, cx| {
            let state = home.read(cx);
            let disabled = state.status.busy;
            let title = if state.project_editor.as_ref().is_some_and(|e| e.saved.is_some()) {
                t!("project_form.edit_title").to_string()
            } else {
                t!("project_form.new_title").to_string()
            };
            let cancel_home = home.clone();
            let save_home = home.clone();
            let footer = DialogFooter::new()
                .child(Button::new("close-project").outline().label(t!("common.cancel")).disabled(disabled).on_click(move |_, window, cx| {
                    cancel_home.update(cx, |this, cx| this.cancel_project_form(window, cx));
                    window.close_dialog(cx);
                }))
                .child(Button::new("save-project").primary().label(t!("project_form.save")).disabled(disabled).on_click(move |_, window, cx| {
                    let ok = save_home.update(cx, |this, cx| this.save_project_form(cx));
                    if ok {
                        window.close_dialog(cx);
                    }
                }));
            dialog.title(title).w(px(760.)).child(body.clone()).footer(footer)
        });
    }

    pub(crate) fn project_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.project_editor else {
            return card(cx);
        };
        let title = if editor.saved.is_some() { t!("project_form.edit_title").to_string() } else { t!("project_form.new_title").to_string() };
        card(cx).max_w(px(960.)).child(heading(title, t!("project_form.hint"), cx))
    }
}
