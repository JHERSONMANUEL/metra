//! Delphin → Metra: 1. the Delphin base (opened read-only), 2. its presupuesto, 3. «Convertir a
//! .metra» into the folder the user picks (Documents first). The file written is read back and
//! checked; the window shows what did not convert and the costs or finishes that differ.

use std::path::{Path, PathBuf};

use gpui_kit::{
    base::StyledExt,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder,
    *,
};

use super::{Conversiones, Outcome, documents, file_label, heading, outcome, safe_name, step, texts};
use crate::delphin::read::{BudgetRow, Delphin};
use crate::delphin::{to_metra, verify};

#[derive(Default)]
pub(super) struct State {
    base: Option<PathBuf>,
    budgets: Vec<BudgetRow>,
    selected: Option<usize>,
    outcome: Option<Outcome>,
}

impl Conversiones {
    pub(super) fn to_metra_panel(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.to_metra;
        let choose = Button::new("choose-delphin").outline().label(texts::CHOOSE_BASE).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.choose_delphin(cx)));
        let base = step(1, texts::STEP_BASE, state.base.is_some(), cx).child(div().flex().items_center().gap_3().child(choose).child(file_label(state.base.as_deref(), cx)));
        let budgets = state.base.is_some().then(|| self.budget_list(cx));
        let convert = state.selected.map(|_| {
            let button = Button::new("convert-to-metra").primary().label(texts::CONVERT).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.convert_to_metra(cx)));
            step(3, texts::STEP_CONVERT, state.outcome.is_some(), cx).child(div().flex().child(button)).children(state.outcome.as_ref().map(|o| outcome("show-metra", o, cx)))
        });
        div().flex().flex_col().gap_4().child(heading(texts::DELPHIN_TO_METRA, texts::TO_METRA_HINT, cx)).child(base).children(budgets).children(convert)
    }

    fn budget_list(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (quiet, line, active, active_line, hover, brand) = (theme.muted_foreground, theme.border, theme.list_active, theme.list_active_border, theme.list_hover, theme.primary);
        let state = &self.to_metra;
        let mut list = div().id("budgets").flex().flex_col().gap_1p5().max_h(px(300.)).overflow_y_scroll();
        if state.budgets.is_empty() {
            list = list.child(div().text_color(quiet).child(texts::NO_BUDGETS));
        }
        for (at, row) in state.budgets.iter().enumerate() {
            let chosen = state.selected == Some(at);
            // A radio: a ring, with a dot inside on the chosen row.
            let radio = div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(if chosen { brand } else { line })
                .when(chosen, |r| r.child(div().size(px(8.)).rounded_full().bg(brand)));
            list = list.child(
                div()
                    .id(("budget", at))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2p5()
                    .rounded_lg()
                    .border_1()
                    .when(chosen, |row| row.bg(active).border_color(active_line))
                    .when(!chosen, |row| row.border_color(line).hover(move |row| row.bg(hover)))
                    .child(radio)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .min_w_0()
                            .child(div().font_semibold().truncate().child(row.name.clone()))
                            .child(div().text_xs().text_color(quiet).truncate().child(texts::budget_summary(row))),
                    )
                    .when(!self.busy, |row| row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.select_budget(at, cx)))),
            );
        }
        step(2, texts::STEP_BUDGET, state.selected.is_some(), cx).child(list)
    }

    fn choose_delphin(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(texts::PICK_BASE.into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |state, cx| state.open_delphin(path, cx));
        })
        .detach();
    }

    /// Opens `path` and lists its presupuestos; a single one is chosen at once.
    fn open_delphin(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.begin(cx);
        self.to_metra = State::default();
        cx.spawn(async move |this, cx| {
            let reading = path.clone();
            let listed = cx.background_spawn(async move { Delphin::open(&reading).and_then(|base| base.budgets()).map_err(|e| texts::not_read(&reading, &e)) }).await;
            let _ = this.update(cx, |state, cx| match listed {
                Ok(budgets) => {
                    state.to_metra.selected = (budgets.len() == 1).then_some(0);
                    state.to_metra.budgets = budgets;
                    state.to_metra.base = Some(path);
                    state.finish(cx);
                }
                Err(error) => state.fail(error, cx),
            });
        })
        .detach();
    }

    fn select_budget(&mut self, at: usize, cx: &mut Context<Self>) {
        self.to_metra.selected = Some(at);
        self.to_metra.outcome = None;
        self.error = None;
        cx.notify();
    }

    /// Asks where to save, then converts, writes and checks off the UI thread.
    fn convert_to_metra(&mut self, cx: &mut Context<Self>) {
        let state = &self.to_metra;
        let (Some(base), Some(row)) = (state.base.clone(), state.selected.and_then(|at| state.budgets.get(at)).cloned()) else { return };
        if self.busy {
            return;
        }
        let receiver = cx.prompt_for_new_path(&documents(), Some(&format!("{}.metra", safe_name(&row.name))));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else { return };
            if path.extension().is_none() {
                path.set_extension("metra");
            }
            let _ = this.update(cx, |state, cx| {
                state.to_metra.outcome = None;
                state.begin(cx);
            });
            let done = cx.background_spawn(async move { convert(&base, &row, path) }).await;
            let _ = this.update(cx, |state, cx| match done {
                Ok(outcome) => {
                    state.to_metra.outcome = Some(outcome);
                    state.finish(cx);
                }
                Err(error) => state.fail(error, cx),
            });
        })
        .detach();
    }
}

/// Reads the presupuesto `row` of `base`, converts it, writes it to `path` and checks the bytes
/// written.
fn convert(base: &Path, row: &BudgetRow, path: PathBuf) -> Result<Outcome, String> {
    let source = Delphin::open(base).and_then(|delphin| delphin.read(row)).map_err(|e| texts::not_read(base, &e))?;
    let (file, report) = to_metra::convert(&source);
    let bytes = file.encode().map_err(|e| texts::file_error(&path, &e))?;
    std::fs::write(&path, &bytes).map_err(|e| texts::file_error(&path, &e))?;
    let read = std::fs::read(&path).map_err(|e| texts::not_read(&path, &e))?;
    let differences = verify::verify(&read, &file, &report).map_err(|e| texts::not_verified(&e))?;
    let notes = differences
        .iter()
        .map(|(code, name, delphin, metra)| texts::cost_differs(code, name, *delphin, *metra))
        .chain(report.finishes.iter().map(|(code, name, delphin, metra)| texts::finish_differs(code, name, delphin, metra)))
        .chain(report.skipped.iter().map(|line| texts::not_converted(line)))
        .collect();
    Ok(Outcome { path, summary: texts::counts(&report.file), notes })
}
