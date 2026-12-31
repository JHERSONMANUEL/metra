//! Talking to the database: every change goes through `run_all`, which saves it and patches
//! the budget on screen with what it read back; `confirm` asks first.

use gpui_kit::{component::WindowExt, *};
use metra_app::errores::explain;
use metra_presupuesto::{BudgetChange, BudgetStore, IndexedSnapshot};
use rust_i18n::t;

use super::Budget;
use metra_app::on_tokio;

impl Budget {
    pub(super) fn delete(&mut self, change: BudgetChange, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(change, "budget.delete_title", "budget.delete_warning", window, cx);
    }

    /// Runs `change` once the user accepts a dialog with these texts.
    pub(super) fn confirm(&mut self, change: BudgetChange, title: &'static str, warning: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(change, title, warning, |_| {}, window, cx);
    }

    /// Deletes several things at once, behind one dialog.
    pub(super) fn delete_all(&mut self, changes: Vec<BudgetChange>, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_all(changes, "budget.delete_title", rust_i18n::t!("budget.delete_warning").to_string(), |_| {}, window, cx);
    }

    /// As `confirm`, and once the user accepts `then` prepares the view for what the change
    /// leaves (the steel sheet after clearing a partida's rows) before it is saved.
    pub(super) fn confirm_then(&mut self, change: BudgetChange, title: &'static str, warning: &'static str, then: impl FnOnce(&mut Self) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_all_boxed(vec![change], title, rust_i18n::t!(warning).to_string(), Box::new(then), window, cx);
    }

    /// As `confirm_then`, for changes saved one after another and a warning already worded
    /// (it counts what leaves).
    pub(super) fn confirm_all(&mut self, changes: Vec<BudgetChange>, title: &'static str, warning: String, then: impl FnOnce(&mut Self) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_all_boxed(changes, title, warning, Box::new(then), window, cx);
    }

    /// Non-generic core for confirmation dialogs (avoids monomorphizing the alert dialog builder
    /// at every call site).
    fn confirm_all_boxed(&mut self, changes: Vec<BudgetChange>, title: &'static str, warning: String, then: Box<dyn FnOnce(&mut Self)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || changes.is_empty() {
            return;
        }
        let weak = cx.entity().downgrade();
        // Taken once, on the UI thread: the dialog builds its buttons more than once.
        let change = std::rc::Rc::new(std::cell::RefCell::new(Some((changes, then))));
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            let change = change.clone();
            dialog
                .title(rust_i18n::t!(title))
                .description(warning.clone())
                .confirm()
                // The result, not «Aceptar»: what the button does (every confirmation here deletes).
                .ok_text(rust_i18n::t!("budget.delete"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    if let Some((changes, then)) = change.take() {
                        let _ = weak.update(cx, |state, cx| {
                            then(state);
                            state.run_all(changes, cx);
                        });
                    }
                    true
                })
        });
    }

    pub(super) fn run(&mut self, change: Option<BudgetChange>, cx: &mut Context<Self>) {
        self.run_all(change.into_iter().collect(), cx);
    }

    /// Saves `changes` in order and shows the budget afterwards; none just reloads it.
    pub(super) fn run_all(&mut self, changes: Vec<BudgetChange>, cx: &mut Context<Self>) {
        if self.status.busy && !changes.is_empty() && !self.read_only() {
            // Queued, not refused: typing fast must not lose an edit. Saved once this save ends.
            self.queued.extend(changes);
            return;
        }
        if self.status.busy {
            // Said, not dropped: the dialog that sent them is already closed.
            self.status.say_error(t!("budget.still_saving"));
            cx.notify();
            return;
        }
        if self.read_only() && !changes.is_empty() {
            self.status.say_error(metra_app::errores::explain(&metra_comun::Rule::ReadOnly.into()));
            cx.notify();
            return;
        }
        let clears_row = changes.iter().any(|change| matches!(change, BudgetChange::AddAcu { .. } | BudgetChange::AddSub { .. }));
        let clears_editor = changes.iter().any(|change| {
            !matches!(
                change,
                BudgetChange::SaveSpecs { .. }
                    | BudgetChange::SaveYield { .. }
                    | BudgetChange::AddAcu { .. }
                    | BudgetChange::AddSub { .. }
            )
        });
        // A new subpartida is selected once made (its ACU at the right): known by its name and
        // unit, which no other subpartida of the project shares.
        let made_sub = changes.iter().find_map(|change| match change {
            BudgetChange::CreateSub { name, unit, .. } => Some((name.trim().to_lowercase(), unit.trim().to_owned())),
            _ => None,
        });
        // Several changes are saved one by one: a failure halfway leaves the first ones saved.
        let count = changes.len();
        let several = count > 1;
        let ctx = self.ctx.clone();
        // Several changes are not sent again: the ones before the failure may be saved. The
        // next single change or the reload signs in again.
        let retry_allowed = !several && ctx.credentials.is_some();
        let runtime = self.ctx.runtime.clone();
        // The budget on screen: a change reads back only what it alters and patches this.
        let base = self.snapshot.clone();
        self.status.begin(rust_i18n::t!("budget.loading"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            // A change and the reload travel together: a failure means the change was rejected
            // and the data stays as loaded, so only a failed plain reload makes the view stale.
            let mutation = !changes.is_empty();
            let result = on_tokio(&runtime, async move {
                // The lookups are built here, off the UI thread: it only swaps the Arc. A change
                // that spared the sheet (gastos generales, pie) keeps the ones on screen.
                let (repository, base) = (&ctx.repository, &base);
                let out = if retry_allowed {
                    let retry = changes.clone();
                    let mut changes = Some(changes);
                    ctx.renewing(move || {
                        let changes = changes.take().unwrap_or_else(|| retry.clone());
                        async move {
                            match mutation {
                                true => repository.apply_all_to(base, changes).await.map(|snapshot| IndexedSnapshot::after(base, snapshot)),
                                false => repository.load_lite().await.map(IndexedSnapshot::new),
                            }
                        }
                    })
                    .await
                } else {
                    match mutation {
                        true => repository.apply_all_to(base, changes).await.map(|snapshot| IndexedSnapshot::after(base, snapshot)),
                        false => repository.load_lite().await.map(IndexedSnapshot::new),
                    }
                };
                out.map_err(|e| explain(&e))
            })
            .await;
            let committed = mutation && result.is_ok();
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                if committed {
                    if clears_editor {
                        state.sheet.refocus |= state.editor.take().is_some();
                    }
                    // A fresh row is built on the next render; the add row stays open for the next one.
                    if clears_row {
                        state.acu.form = None;
                    }
                }
                match result {
                    Ok(snapshot) => {
                        // A refresh also reads other projects' names and analyses again, when asked.
                        if !mutation {
                            state.forget_lookups();
                        }
                        state.set_snapshot(snapshot, cx);
                        state.stale = false;
                        if state.sheet.selected.as_ref().is_some_and(|id| state.snapshot.item(id).is_none()) {
                            state.sheet.selected = None;
                        }
                        if let Some((name, unit)) = made_sub.as_ref().filter(|_| committed) {
                            let made = state.snapshot.subitems.iter().find(|sub| sub.unit.trim() == unit && sub.item.trim().chars().flat_map(char::to_lowercase).eq(name.chars()));
                            if let Some(made) = made {
                                state.sheet.selected = Some(made.id.clone());
                                state.detail.tab = crate::Tab::Acu;
                            }
                        }
                        let snapshot = state.snapshot.clone();
                        state.sheet.marked.retain(|id| snapshot.item(id).is_some());
                        // What is picked in each list, as far as it is still there.
                        state.overheads.marks.retain(|id| snapshot.overhead.row(id).is_some());
                        state.footer.marks.retain(|id| snapshot.footer.iter().any(|row| row.id == *id));
                        state.inputs_page.marks.retain(|id| snapshot.input(id).is_some());
                        state.acu.marks.retain(|id| snapshot.acu(id).is_some());
                        // The rows of a metrado are known by their place, which a change moves.
                        state.metrados.marks.clear();
                        state.status.say(state.saved_message.take().unwrap_or_else(|| rust_i18n::t!("budget.saved").into()));
                    }
                    Err(error) => {
                        match mutation {
                            true => tracing::warn!("budget change not saved ({count} changes): {error}"),
                            false => tracing::warn!("budget not reloaded: {error}"),
                        }
                        state.stale = !mutation || several;
                        state.saved_message = None;
                        // What was typed after a rejected change may depend on it: not sent.
                        state.queued.clear();
                        state.status.say_error(error);
                    }
                }
                cx.notify();
                if !state.queued.is_empty() {
                    // The reload and the import asked meanwhile wait for this next save to end.
                    let next = std::mem::take(&mut state.queued);
                    state.run_all(next, cx);
                    return;
                }
                if std::mem::take(&mut state.reload_after) {
                    state.reload(cx);
                }
                if let Some(file) = state.formula.queued.take() {
                    state.import_index_file(file, cx);
                }
            });
        })
        .detach();
    }
}
