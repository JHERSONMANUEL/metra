use gpui_kit::{
    component::{
        ActiveTheme, WindowExt,
        button::{Button, ButtonVariants},
        date_picker::{DatePickerEvent, DatePickerState},
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState, TextareaState},
    },
    *,
};
use metra_calc::calendario::Date;
use metra_conexion::proyecto::{MAX_PROJECT_NAME_CHARS, MAX_TERM_DAYS, Project, TermUnit, term_days};
use rust_i18n::t;

use crate::inicio::{Command, Home, Page};

/// Where a project is: its district, province and department that are set, joined by `separator`.
pub(crate) fn location(project: &Project, separator: &str) -> String {
    [&project.district, &project.province, &project.department].into_iter().filter_map(|part| part.as_deref()).collect::<Vec<_>>().join(separator)
}
use crate::comun::errores::SessionError;
use crate::comun::fecha::{date_state, picked, show};
use crate::comun::on_tokio;

/// A project being created, or the open one: its menu shows `saved`, its form edits the fields.
pub(crate) struct ProjectEditor {
    /// The project as last read or saved: what its menu shows and what «Cancelar» puts back.
    pub(crate) saved: Option<Project>,
    /// Where saving or cancelling returns when the form was opened from an open project
    /// (`Some(Page::ProjectHome)` from its menu, `Some(Page::Schedule)` from the cronograma).
    pub(crate) return_to: Option<Page>,
    pub(crate) name: Entity<InputState>,
    pub(crate) project_name: Entity<TextareaState>,
    pub(crate) client: Entity<TextareaState>,
    pub(crate) district: Entity<InputState>,
    pub(crate) province: Entity<InputState>,
    pub(crate) department: Entity<InputState>,
    pub(crate) address: Entity<InputState>,
    /// Date the budget was elaborated (printed on PDF report headers).
    pub(crate) elaboration_date: Entity<DatePickerState>,
    pub(crate) start_date: Entity<DatePickerState>,
    /// Optional: the start and the plazo give it, and picking it gives the plazo in days.
    pub(crate) end_date: Entity<DatePickerState>,
    /// Plazo de ejecución, counted in `term_unit` (saved in calendar days).
    pub(crate) term: Entity<InputState>,
    pub(crate) term_unit: TermUnit,
    pub(crate) status: Entity<InputState>,
    _changes: [Subscription; 3],
}

impl ProjectEditor {
    pub(crate) fn new(project: Option<&Project>, window: &mut Window, cx: &mut Context<Home>) -> Self {
        let input = |value: Option<String>, placeholder: String, window: &mut Window, cx: &mut Context<Home>| {
            cx.new(|cx| InputState::new(window, cx).default_value(value.unwrap_or_default()).placeholder(placeholder))
        };
        let textarea = |value: Option<String>, placeholder: String, min_rows: usize, max_rows: usize, window: &mut Window, cx: &mut Context<Home>| {
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(min_rows, max_rows).default_value(value.unwrap_or_default()).placeholder(placeholder))
        };
        let date = |text: Option<&String>| text.and_then(|text| Date::parse(text));
        let elaboration_date = date_state(date(project.and_then(|p| p.elaboration_date.as_ref())), window, cx);
        let start_date = date_state(date(project.and_then(|p| p.start_date.as_ref())), window, cx);
        let end_date = date_state(date(project.and_then(|p| p.end_date.as_ref())), window, cx);
        let term = input(project.and_then(|p| p.term_days).map(|days| days.to_string()), t!("project_form.term_placeholder").to_string(), window, cx);
        // The plazo or the start changed: a new end. The end picked: the plazo in calendar days.
        let changes = [
            cx.subscribe_in(&term, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.fill_end(window, cx);
                }
            }),
            cx.subscribe_in(&start_date, window, |this, _, _: &DatePickerEvent, window, cx| this.fill_end(window, cx)),
            cx.subscribe_in(&end_date, window, |this, _, _: &DatePickerEvent, window, cx| this.fill_term(window, cx)),
        ];
        Self {
            saved: project.cloned(),
            return_to: None,
            name: input(project.as_ref().map(|p| p.name.clone()), t!("project_form.name_placeholder").to_string(), window, cx),
            project_name: textarea(project.as_ref().and_then(|p| p.project_name.clone()), t!("project_form.project_name_placeholder").to_string(), 2, 5, window, cx),
            client: textarea(project.as_ref().and_then(|p| p.client.clone()), t!("project_form.client_placeholder").to_string(), 1, 3, window, cx),
            district: input(project.as_ref().and_then(|p| p.district.clone()), t!("project_form.district").to_string(), window, cx),
            province: input(project.as_ref().and_then(|p| p.province.clone()), t!("project_form.province").to_string(), window, cx),
            department: input(project.as_ref().and_then(|p| p.department.clone()), t!("project_form.department").to_string(), window, cx),
            address: input(project.as_ref().and_then(|p| p.address.clone()), t!("project_form.address_placeholder").to_string(), window, cx),
            status: input(project.as_ref().and_then(|p| p.status.clone()).or_else(|| project.is_none().then(|| "Planificado".into())), t!("project_form.status_placeholder").to_string(), window, cx),
            elaboration_date,
            start_date,
            end_date,
            term,
            term_unit: TermUnit::CalendarDays,
            _changes: changes,
        }
    }
}

impl Home {
    /// A project can be made (or imported) now: not busy, and the user may in a database with
    /// Metra's tables.
    pub(crate) fn may_create_project(&self) -> bool {
        !self.status.busy && self.session.as_ref().is_some_and(|s| s.may_manage_projects() && s.has_metra_tables())
    }

    /// The open project's form came from its menu or schedule: saving or cancelling goes back there.
    pub(crate) fn form_from_menu(&self) -> bool {
        self.project_editor.as_ref().is_some_and(|editor| editor.return_to.is_some())
    }

    pub(crate) fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_create_project() {
            return;
        }
        self.project_editor = Some(ProjectEditor::new(None, window, cx));
        self.status.say(t!("project_form.new_hint"));
        self.open_project_form_dialog(window, cx);
        cx.notify();
    }

    /// The database the session is on, as `LastProject::place` keeps it: where, namespace and
    /// database.
    pub(crate) fn database_place(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        Some(format!("{} · {} · {}", session.location(), session.namespace.as_deref()?, session.database.as_deref()?))
    }

    /// Promotes `name` to position 1 (MRU) in `recent_projects`. Written off the UI thread,
    /// with zero database queries or indexes.
    fn remember_last_project(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(place) = self.database_place() else {
            return;
        };
        let last = crate::comun::config::LastProject { place, name: name.to_owned() };
        if self.recent_projects.first() == Some(&last) && self.last_project.as_ref() == Some(&last) {
            return;
        }
        crate::comun::config::push_recent(&mut self.recent_projects, last.clone());
        self.last_project = Some(last.clone());
        cx.background_spawn(async move {
            if let Err(error) = crate::comun::config::save_last_project(last) {
                tracing::warn!("last project not saved: {error}");
            }
        })
        .detach();
    }

    pub(crate) fn open_project(&mut self, name: String, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Not while the open budget or schedule is saving: replacing it would lose what its save says.
        if self.status.busy || self.budget.as_ref().is_some_and(|budget| budget.read(cx).is_busy()) || self.schedule_is_busy(cx) {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(scope) = session.current_scope() else {
            return;
        };
        // Fast path: if this (scope, name) is already open in a detached budget window or tab and
        // we aren't jumping straight to the edit form, focus it in O(1) without hitting the database.
        if !edit && self.focus_detached_budget(&scope, &name, cx) {
            self.remember_last_project(&name, cx);
            return;
        }
        if !edit
            && let Some(existing) = self.tabs.iter().position(|tab| tab.scope == scope && tab.name == name)
        {
            self.remember_last_project(&name, cx);
            self.activate_tab(existing, cx);
            return;
        }
        let runtime = self.runtime.clone();
        self.begin(t!("project_form.opening"), cx);
        let from = self.page;
        let open_scope = scope.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.read_project_in_scope(&open_scope, &name).await.map_err(SessionError::from) }).await;
            let _ = this.update_in(cx, |state, window, cx| {
                state.status.busy = false;
                match result {
                    Ok(project) => {
                        state.remember_last_project(&project.name, cx);
                        let editor = ProjectEditor::new(Some(&project), window, cx);
                        state.status.error = false;
                        // Only from where it was asked: a slow answer does not move the user.
                        let here = state.page == from;
                        if here {
                            if edit {
                                state.project_editor = Some(editor);
                                state.open_project_form_dialog(window, cx);
                            } else {
                                state.open_or_activate_project_tab(scope, project.name, editor, Page::ProjectHome, cx);
                            }
                        }
                        state.status.message = if edit { t!("project_form.edit_hint").into() } else { t!("project_form.opened").into() };
                    }
                    Err(error) => {
                        tracing::warn!("project not read: {error}");
                        state.status.say_error(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn save_project_form(&mut self, cx: &mut Context<Self>) -> bool {
        if self.status.busy {
            return false;
        }
        let Some(editor) = &self.project_editor else {
            return false;
        };
        let value = |input: &Entity<InputState>| {
            let value = input.read(cx).value().trim().to_string();
            (!value.is_empty()).then_some(value)
        };
        let text_value = |input: &Entity<TextareaState>| {
            let value = input.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
            (!value.is_empty()).then_some(value)
        };
        let result = (|| {
            let name = editor.name.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
            let mut project = Project::new(&name).map_err(|_| t!("project_form.name_too_long", max = MAX_PROJECT_NAME_CHARS).to_string())?;
            project.project_name = text_value(&editor.project_name);
            project.client = text_value(&editor.client);
            project.district = value(&editor.district);
            project.province = value(&editor.province);
            project.department = value(&editor.department);
            project.address = value(&editor.address);
            project.elaboration_date = picked(editor.elaboration_date.read(cx)).map(|date| date.to_string());
            let start = picked(editor.start_date.read(cx));
            project.start_date = start.map(|date| date.to_string());
            project.end_date = picked(editor.end_date.read(cx)).map(|date| date.to_string());
            project.status = value(&editor.status);
            project.term_days = match value(&editor.term) {
                None => None,
                Some(text) => {
                    let term = text.parse::<u32>().ok().filter(|term| (1..=MAX_TERM_DAYS).contains(term)).ok_or_else(|| t!("project_form.bad_term", max = MAX_TERM_DAYS).to_string())?;
                    match (editor.term_unit, start) {
                        (TermUnit::CalendarDays, _) => Some(term),
                        // Saved in calendar days: from the start to where the plazo ends.
                        (unit, Some(start)) => Some(unit.end(start, term).and_then(|end| term_days(start, end)).ok_or_else(|| t!("project_form.bad_term", max = MAX_TERM_DAYS).to_string())?),
                        (_, None) => return Err(t!("project_form.term_needs_start").to_string()),
                    }
                }
            };
            // Not a field of the form: the project keeps the budget's mirror it already had.
            project.budget_total = editor.saved.as_ref().and_then(|saved| saved.budget_total);
            project.validate().map_err(|_| t!("project_form.bad_dates").to_string())?;
            Ok::<_, String>((editor.saved.as_ref().map(|saved| saved.name.clone()), project))
        })();
        match result {
            Ok((original, project)) => {
                self.execute(Command::SaveProject(original, Box::new(project)), cx);
                true
            }
            Err(error) => {
                self.status.say_error(error);
                cx.notify();
                false
            }
        }
    }

    /// How the plazo is counted: the end follows.
    pub(crate) fn set_term_unit(&mut self, unit: TermUnit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.project_editor else { return };
        editor.term_unit = unit;
        self.fill_end(window, cx);
        cx.notify();
    }

    /// The start or the plazo changed: the end is where the plazo, from the start, ends.
    fn fill_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.project_editor else { return };
        let Some(start) = picked(editor.start_date.read(cx)) else { return };
        let Some(term) = editor.term.read(cx).value().trim().parse::<u32>().ok() else { return };
        let Some(end) = editor.term_unit.end(start, term) else { return };
        editor.end_date.update(cx, |state, cx| show(state, Some(end), window, cx));
    }

    /// An end was picked: the plazo becomes the calendar days from the start.
    fn fill_term(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.project_editor else { return };
        let (Some(start), Some(end)) = (picked(editor.start_date.read(cx)), picked(editor.end_date.read(cx))) else { return };
        let Some(days) = term_days(start, end) else { return };
        editor.term_unit = TermUnit::CalendarDays;
        editor.term.update(cx, |state, cx| state.set_value(days.to_string(), window, cx));
        cx.notify();
    }

    /// «Editar datos» in the open project's menu: opens the project data dialog.
    pub(crate) fn edit_open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.open_project_name() else {
            return;
        };
        if self.status.busy || self.session.as_ref().is_none_or(|session| !session.may_edit(name)) {
            return;
        }
        if let Some(editor) = self.project_editor.as_mut() {
            editor.return_to = Some(self.page);
        }
        self.status.say(t!("project_form.edit_hint"));
        self.open_project_form_dialog(window, cx);
        cx.notify();
    }

    /// Requests the project data dialog from an event callback without direct `&mut Window` access.
    pub(crate) fn edit_open_project_from(&mut self, return_to: Page, cx: &mut Context<Self>) {
        let Some(name) = self.open_project_name() else {
            return;
        };
        if self.status.busy || self.session.as_ref().is_none_or(|session| !session.may_edit(name)) {
            return;
        }
        if let Some(editor) = self.project_editor.as_mut() {
            editor.return_to = Some(return_to);
        }
        self.pending_project_dialog = true;
        self.status.say(t!("project_form.edit_hint"));
        cx.notify();
    }

    /// Leaves the form without saving: restores the saved fields if editing an open project.
    pub(crate) fn cancel_project_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.error {
            self.status.say(t!("project_form.cancelled"));
        }
        if let Some(editor) = self.project_editor.take()
            && let Some(saved) = editor.saved
        {
            let mut rebuilt = ProjectEditor::new(Some(&saved), window, cx);
            rebuilt.return_to = editor.return_to;
            self.project_editor = Some(rebuilt);
        }
        cx.notify();
    }

    /// Syncs project dates and plazo edited inside the cronograma back into `Home`
    /// (`project_editor.saved` and `session.projects`) immediately.
    pub(crate) fn sync_project_dates(&mut self, start: Option<Date>, end: Option<Date>, term: Option<u32>, cx: &mut Context<Self>) {
        let start_str = start.map(|d| d.to_string());
        let end_str = end.map(|d| d.to_string());
        let mut open_name = None;
        if let Some(editor) = self.project_editor.as_mut()
            && let Some(saved) = editor.saved.as_mut()
        {
            saved.start_date = start_str.clone();
            saved.end_date = end_str.clone();
            saved.term_days = term;
            open_name = Some(saved.name.clone());
            self.project_editor_dirty = true;
        }
        if let (Some(name), Some(session)) = (open_name, self.session.as_mut())
            && let Some(row) = session.listed_project_mut(&name)
        {
            row.start_date = start_str;
            row.end_date = end_str;
            row.term_days = term;
        }
        cx.notify();
    }

    /// After `project` was saved: always syncs any open warm `Budget` / `Schedule` / tab name
    /// (and detached windows on rename), and returns the page to go back to when opened from a project menu.
    pub(crate) fn saved_to_menu(&mut self, project: Project, cx: &mut Context<Self>) -> Option<Page> {
        let editor = self.project_editor.as_mut()?;
        let return_to = editor.return_to.take();
        let old_name = editor.saved.as_ref().map(|b| b.name.clone());
        let (renamed, dates_changed) = match &editor.saved {
            Some(before) => (
                before.name != project.name,
                before.elaboration_date != project.elaboration_date
                    || before.start_date != project.start_date
                    || before.end_date != project.end_date
                    || before.term_days != project.term_days,
            ),
            None => (true, true),
        };
        let new_name = project.name.clone();
        editor.saved = Some(project);
        if renamed {
            if let Some(idx) = self.active_tab
                && let Some(tab) = self.tabs.get_mut(idx)
            {
                tab.name = new_name;
            }
            if let Some(old) = old_name.as_deref() {
                let scope = self.active_scope.clone().or_else(|| self.session.as_ref().and_then(|s| s.current_scope()));
                self.close_detached_budgets_matching(
                    scope.as_ref().map(|s| s.namespace()),
                    scope.as_ref().map(|s| s.database()),
                    Some(old),
                    cx,
                );
            }
            self.budget = None;
            self.budget_sub = None;
            self.close_schedule(cx);
        } else if dates_changed {
            if let Some(budget) = self.budget.as_ref() {
                budget.update(cx, |budget, cx| budget.reload(cx));
            }
            if let Some(schedule) = self.schedule_tab.as_ref() {
                schedule.update(cx, |schedule, cx| schedule.load(cx));
            }
            if let Some(win) = self.schedule_window.as_ref() {
                let _ = win.schedule.update(cx, |schedule, cx| schedule.load(cx));
            }
        }
        return_to
    }

    pub(crate) fn ask_duplicate_project(&mut self, source: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let default_name = t!("project_browser.copy_default_name", name = source).to_string();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(default_name).placeholder(t!("project_browser.duplicate_placeholder")));
        field.update(cx, |state, cx| state.focus(window, cx));
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let weak_btn = weak.clone();
            let field_btn = field.clone();
            let src_btn = source.clone();
            let muted = cx.theme().muted_foreground;
            dialog
                .title(t!("project_browser.duplicate_title", name = source).to_string())
                .w(px(440.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .py_2()
                        .child(div().text_xs().text_color(muted).child(t!("project_browser.duplicate_hint").to_string()))
                        .child(Input::new(&field)),
                )
                .footer(
                    DialogFooter::new().child(Button::new("duplicate-project-ok").primary().label(t!("project_browser.duplicate").to_string()).on_click(move |_, window, cx| {
                        let new_name = field_btn.read(cx).value().trim().to_string();
                        if new_name.is_empty() {
                            return;
                        }
                        let _ = weak_btn.update(cx, |state, cx| state.execute(Command::DuplicateProject(src_btn.clone(), new_name), cx));
                        window.close_dialog(cx);
                    })),
                )
        });
    }

    pub(crate) fn confirm_delete_project(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            let name = name.clone();
            dialog
                .title(t!("project_form.delete_title", name = name))
                .description(t!("project_form.delete_warning", name = name).to_string())
                .confirm()
                .ok_text(t!("project_browser.delete"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let _ = weak.update(cx, |state, cx| state.execute(Command::DeleteProject(name.clone()), cx));
                    true
                })
        });
    }
}
