//! How Home opens the budget of the open project. The budget view itself is `crate::presupuesto`.

use crate::conexion::error::explain;
use bix_core::comun::DbError;
use gpui_kit::*;
use rust_i18n::t;

use crate::comun::on_tokio;
use crate::presupuesto::{Budget, BudgetEvent};

impl crate::inicio::Home {
    /// Opens the budget of the open project, or shows it again if it is already loaded;
    /// `schedule`: its cronograma instead (a page of its own, made from the same budget).
    pub(crate) fn open_budget(&mut self, schedule: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(name) = self.open_project_name().map(str::to_owned) else {
            return;
        };
        if let Some(budget) = self.budget.as_ref().filter(|budget| budget.read(cx).project_name() == name) {
            if schedule {
                budget.update(cx, |budget, cx| budget.schedule(cx));
            }
            self.page = page(schedule);
            cx.notify();
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let runtime = self.runtime.clone();
        let worker = runtime.clone();
        let title = name.clone();
        self.begin(t!("home.opening_budget"), cx);
        // Where the user was: a slow answer does not pull them back from where they went since.
        let from = self.page;
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&worker, async move {
                let opened = session
                    .renewing(|| async {
                        let repository = session.budget(&name).await?;
                        // This project alone: other projects' names are read when a name is typed.
                        let snapshot = repository.load().await?;
                        Ok::<_, DbError>((repository, snapshot))
                    })
                    .await?;
                Ok::<_, DbError>((opened, session.credentials()))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                match result {
                    Ok(((repository, snapshot), credentials)) => {
                        let budget = cx.new(|cx| {
                            let mut budget = Budget::new(repository, credentials, snapshot, runtime, title, cx);
                            if schedule {
                                budget.schedule(cx);
                            }
                            budget
                        });
                        state.budget_sub = Some(cx.subscribe(&budget, |this, _, event: &BudgetEvent, cx| match event {
                            BudgetEvent::ProjectDatesChanged { start, end, term } => {
                                this.sync_project_dates(*start, *end, *term, cx);
                            }
                            BudgetEvent::EditProject => {
                                this.edit_open_project_from(crate::inicio::Page::Schedule, cx);
                            }
                        }));
                        state.budget = Some(budget);
                        if state.page == from {
                            state.page = page(schedule);
                        }
                        state.error = false;
                        state.message = t!("home.budget_opened").into();
                    }
                    Err(error) => {
                        tracing::warn!("budget not opened: {error}");
                        state.error = true;
                        state.message = explain(&error).into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The saved project currently open, if any.
    pub(crate) fn current_project(&self) -> Option<&bix_core::menu_proyecto::Project> {
        self.project_editor.as_ref()?.saved.as_ref()
    }

    /// Name of the saved project currently open, if any.
    pub(crate) fn open_project_name(&self) -> Option<&str> {
        self.current_project().map(|project| project.name.as_str())
    }
}

/// The page the budget opens on: itself, or its cronograma.
fn page(schedule: bool) -> crate::inicio::Page {
    if schedule { crate::inicio::Page::Schedule } else { crate::inicio::Page::Budget }
}
