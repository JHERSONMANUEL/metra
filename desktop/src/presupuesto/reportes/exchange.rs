//! The budget and its files: import (Excel or CSV) of the sheet, of the inputs and of the
//! unified indices (whose list is also exported, from the fórmula's page), and the reports
//! (`Report`: budget, ACU, inputs, gastos generales, fórmula polinómica), printed or saved as
//! PDF or Excel through the shared print dialog (`crate::comun::impresion`). A new kind of file
//! is one more `Exchange` or `Report` here.

use std::{rc::Rc, sync::Arc};

use crate::conexion::{
    error::{explain, rule_in_words},
    server::renewing,
};
use bix_core::comun::Rule;
use bix_core::presupuesto::formula::indices::{indices_table, parse_indices};

use crate::comun::i18n::words;
use bix_core::presupuesto::formula::{FormulaData, Polynomial};
use bix_core::presupuesto::reportes::table::import_text;
use bix_core::presupuesto::reportes::{Document, ReportHeader, sheet};
use bix_core::presupuesto::{BudgetChange, ImportMode, IndexedSnapshot, reportes};
use bix_reports::{
    Levels, PrintSettings,
    excel::{Sheet, to_csv, to_xlsx},
};
use gpui_kit::*;
use rust_i18n::t;

use crate::comun::impresion::{Builder, Output, PrintDialog, PrintJob, deliver, open_print, saved};
use crate::comun::on_tokio;
use crate::presupuesto::Budget;
/// What goes to or comes from a spreadsheet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::presupuesto) enum Exchange {
    /// Titles and partidas with their quantities.
    Sheet,
    /// The project's inputs and prices.
    Inputs,
    /// The database's unified indices: their list out, the INEI values in.
    Indices,
}

impl Exchange {
    pub(in crate::presupuesto) fn file_name(self) -> String {
        match self {
            Exchange::Sheet => t!("sheet.file_budget").to_string(),
            Exchange::Inputs => t!("sheet.file_inputs").to_string(),
            Exchange::Indices => t!("sheet.file_indices").to_string(),
        }
    }
}

/// What can be printed, in the order the menu offers it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::presupuesto) enum Report {
    /// The budget with its pie de presupuesto at the end.
    Budget,
    Acus,
    Inputs,
    Overheads,
    /// Read apart (`BudgetRepository::formula`) and computed when printed.
    Formula,
    /// The metrados in three parts: summary, supporting sheet, steel sheet (one tab each in Excel).
    Takeoff,
}

impl Report {
    pub(in crate::presupuesto) const ALL: [Self; 6] = [Self::Budget, Self::Acus, Self::Inputs, Self::Overheads, Self::Formula, Self::Takeoff];

    /// Its name in the menu.
    pub(in crate::presupuesto) fn label(self) -> String {
        match self {
            Report::Budget => t!("budget.print_budget"),
            Report::Acus => t!("budget.print_acus"),
            Report::Inputs => t!("budget.print_inputs"),
            Report::Overheads => t!("budget.print_overheads"),
            Report::Formula => t!("budget.print_formula"),
            Report::Takeoff => t!("budget.print_takeoff"),
        }
        .to_string()
    }

    pub(in crate::presupuesto) fn file_name(self) -> String {
        match self {
            Report::Budget => t!("sheet.file_budget"),
            Report::Acus => t!("sheet.file_acus"),
            Report::Inputs => t!("sheet.file_inputs"),
            Report::Overheads => t!("sheet.file_overheads"),
            Report::Formula => t!("sheet.file_formula"),
            Report::Takeoff => t!("sheet.file_takeoff"),
        }
        .to_string()
    }

    /// Its document; the formula's comes from `formula`, read only for it.
    /// Its document, with titles and partidas looking as `levels` say (the sheet's look).
    pub(in crate::presupuesto) fn document(self, header: &ReportHeader, settings: &PrintSettings, snapshot: &IndexedSnapshot, formula: Option<&FormulaData>, levels: Levels) -> Document {
        let setup = &settings.page;
        let mut document = match self {
            Report::Budget => reportes::budget(header, setup, words, snapshot),
            Report::Acus => reportes::acus(header, setup, words, snapshot),
            Report::Inputs => reportes::inputs(header, setup, words, snapshot),
            Report::Overheads => reportes::overheads(header, setup, words, snapshot),
            Report::Takeoff => reportes::takeoff(header, setup, words, snapshot),
            Report::Formula => {
                let data = formula.cloned().unwrap_or_default();
                reportes::formula(header, setup, words, &Polynomial::of(snapshot, &data), &data)
            }
        };
        document.levels = levels;
        document
    }
}

/// What a report says beyond the budget on screen: the project's header and, for the fórmula
/// polinómica, its data.
pub(in crate::presupuesto) type ReportSource = (ReportHeader, Option<FormulaData>);

/// Writes each part of a report as its own tab of one Excel file, named as the parts are.
fn deliver_tabs(tabs: &[(std::borrow::Cow<'static, str>, Document)], path: &std::path::Path) -> Result<String, String> {
    let sheets: Vec<(&str, &Document)> = tabs.iter().map(|(tab, document)| (tab.as_ref(), document)).collect();
    let bytes = bix_reports::excel::documents_xlsx(&sheets).map_err(|error| rule_in_words(&Rule::from(error)))?;
    saved(path, bytes)
}

impl Budget {
    /// Saves a table of the budget as the file its import reads (the import guide's template):
    /// what the budget has, or an example to start from when it has nothing. Excel by default,
    /// CSV if the file is named `.csv`.
    pub(in crate::presupuesto) fn export(&mut self, what: Exchange, cx: &mut Context<Self>) {
        let table = match what {
            Exchange::Sheet if self.snapshot.items.is_empty() => super::examples::sheet_example(),
            Exchange::Sheet => sheet::sheet_table(&self.snapshot, words),
            Exchange::Inputs if self.snapshot.inputs.is_empty() => super::examples::inputs_example(),
            Exchange::Inputs => sheet::inputs_table(&self.snapshot, words),
            Exchange::Indices => return self.export_indices(cx),
        };
        self.save_table(table, what, cx);
    }

    /// The list of indices is not part of the budget: read for the file alone.
    fn export_indices(&mut self, cx: &mut Context<Self>) {
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { renewing(credentials.as_ref(), repository.connection(), || repository.formula()).await.map_err(|e| explain(&e)) }).await;
            let _ = this.update(cx, |state, cx| match result {
                Ok(data) => state.save_table(indices_table(&data.indices, words), Exchange::Indices, cx),
                Err(error) => {
                    tracing::warn!("indices not read: {error}");
                    state.submit(Err(error), cx)
                }
            });
        })
        .detach();
    }

    /// Asks where and writes `table` there.
    fn save_table(&mut self, table: Sheet, what: Exchange, cx: &mut Context<Self>) {
        let folder = crate::comun::documents_folder();
        let file = format!("{}.xlsx", what.file_name());
        let receiver = cx.prompt_for_new_path(&folder, Some(&file));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = receiver.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("xlsx");
            }
            let csv = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
            // Building the file and writing it, off the window's thread: thousands of rows do not
            // freeze it.
            let (result, path) = cx
                .background_spawn(async move {
                    let bytes = if csv { Ok(to_csv(&table).into_bytes()) } else { to_xlsx(&table).map_err(|error| rule_in_words(&Rule::from(error))) };
                    (bytes.and_then(|bytes| crate::comun::write_whole(&path, bytes).map_err(|e| e.to_string())), path)
                })
                .await;
            if let Err(error) = &result {
                tracing::warn!("export to {} failed: {error}", path.display());
            }
            let _ = this.update(cx, |state, cx| {
                state.error = result.is_err();
                state.message = match result {
                    Ok(()) => t!("sheet.exported", path = path.display()).to_string(),
                    Err(error) => t!("sheet.not_saved", path = path.display(), error = error).to_string(),
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the print dialog for `what`, with the budget as it is now; returns it for the tests.
    pub(in crate::presupuesto) fn open_print(&mut self, what: Report, window: &mut Window, cx: &mut Context<Self>) -> Entity<PrintDialog> {
        let read = self.read_report_source(what, cx);
        let snapshot = self.snapshot.clone();
        let levels = crate::comun::printed_levels(&crate::comun::estilo::sheet_style::current(cx));
        let build = cx.background_spawn(async move {
            let (header, formula) = read.await?;
            let builder: Builder = Arc::new(move |settings: &PrintSettings| what.document(&header, settings, &snapshot, formula.as_ref(), levels));
            Ok(builder)
        });
        let budget = cx.entity().downgrade();
        let deliver = Rc::new(move |settings: PrintSettings, output: Output, cx: &mut App| {
            let _ = budget.update(cx, |budget, cx| budget.print_report(what, settings, output, cx));
        });
        let file = what.file_name();
        open_print(PrintJob { name: what.label(), file, wide: false, build, deliver }, window, cx)
    }

    /// Reads what `what` needs beyond the budget on screen (`ReportSource`), in the database.
    pub(in crate::presupuesto) fn read_report_source(&self, what: Report, cx: &App) -> Task<Result<ReportSource, String>> {
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let read = on_tokio(&self.runtime, async move {
            renewing(credentials.as_ref(), repository.connection(), || async {
                let header = repository.report_header().await?;
                let formula = match what {
                    Report::Formula => Some(repository.formula().await?),
                    _ => None,
                };
                Ok::<_, bix_core::comun::DbError>((header, formula))
            })
            .await
        });
        cx.background_spawn(async move { read.await.map_err(|error| explain(&error)) })
    }

    /// Makes `what` into `output` as `settings` say: reads the project's header (and the
    /// formula's data for it), builds the document and lays it out off the UI thread.
    pub(in crate::presupuesto) fn print_report(&mut self, what: Report, settings: PrintSettings, output: Output, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let levels = crate::comun::printed_levels(&crate::comun::estilo::sheet_style::current(cx));
        let name = what.label();
        self.message = t!("print.working", report = name).into();
        self.error = false;
        cx.notify();
        let read = self.read_report_source(what, cx);
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let result = cx
                .background_spawn(async move {
                    let (header, formula) = read?;
                    if let (Report::Takeoff, Output::Excel(path)) = (what, &output) {
                        let mut tabs = reportes::takeoff_sheets(&header, &settings.page, words, &snapshot);
                        for (_, tab) in &mut tabs {
                            tab.levels = levels;
                        }
                        return deliver_tabs(&tabs, path);
                    }
                    let document = what.document(&header, &settings, &snapshot, formula.as_ref(), levels);
                    deliver(&document, &output, &settings, &name)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if let Err(error) = &result {
                    tracing::warn!("report not delivered: {error}");
                }
                state.error = result.is_err();
                state.message = result.unwrap_or_else(|error| error).into();
                cx.notify();
            });
        })
        .detach();
    }
    /// Reads an Excel (.xlsx) or CSV file. The sheet asks where its rows go when the budget
    /// already has some; a price list updates the inputs the project has and adds the rest.
    pub(in crate::presupuesto) fn import(&mut self, what: Exchange, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(rust_i18n::t!("budget.import").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let excel = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
            // Reading the file and unpacking an Excel, off the window's thread.
            let (text, path) = cx
                .background_spawn(async move {
                    let text = crate::comun::read_capped(&path, crate::comun::SHEET_MAX)
                        .map_err(|error| t!("sheet.not_read", path = path.display(), error = error).to_string())
                        .and_then(|bytes| import_text(bytes, excel).map_err(|rule| rule_in_words(&rule)));
                    (text, path)
                })
                .await;
            if let Err(error) = &text {
                tracing::warn!("import from {} failed: {error}", path.display());
            }
            let _ = this.update(cx, |state, cx| {
                let text = match text {
                    Ok(text) => text,
                    Err(error) => return state.submit(Err(error), cx),
                };
                match what {
                    Exchange::Sheet => match sheet::parse_csv(&text) {
                        // An empty budget simply takes the file; otherwise the user says where it goes.
                        Ok(rows) if state.snapshot.items.is_empty() => state.run(Some(BudgetChange::Import { rows, mode: ImportMode::Update }), cx),
                        Ok(rows) => {
                            state.sheet.pending_import = Some(rows);
                            cx.notify();
                        }
                        Err(error) => state.submit(Err(rule_in_words(&error)), cx),
                    },
                    Exchange::Indices => match parse_indices(&text) {
                        Ok(file) => state.import_index_file(file, cx),
                        Err(error) => state.submit(Err(rule_in_words(&error)), cx),
                    },
                    Exchange::Inputs => match sheet::parse_inputs_csv(&text).and_then(|rows| sheet::plan_input_import(rows, &state.snapshot)) {
                        Ok(plan) if plan.changes.is_empty() => {
                            state.error = false;
                            state.message = t!("sheet.prices_unchanged", count = plan.unchanged).into();
                            cx.notify();
                        }
                        Ok(plan) => {
                            // Said when the save ends; refused while another runs, it says so instead.
                            if !state.busy {
                                state.saved_message = Some(t!("sheet.prices_imported", updated = plan.updated, created = plan.created, unchanged = plan.unchanged).into());
                            }
                            state.run_all(plan.changes, cx);
                        }
                        Err(error) => state.submit(Err(rule_in_words(&error)), cx),
                    },
                }
            });
        })
        .detach();
    }
    /// Runs the import waiting for a choice, or drops it with `None`. Replacing asks first.
    pub(in crate::presupuesto) fn finish_import(&mut self, mode: Option<ImportMode>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rows) = self.sheet.pending_import.take() else {
            return;
        };
        match mode {
            Some(ImportMode::Replace) => {
                let change = BudgetChange::Import { rows, mode: ImportMode::Replace };
                self.confirm(change, "budget.import_replace", "budget.import_replace_warning", window, cx)
            }
            Some(mode) => self.run(Some(BudgetChange::Import { rows, mode }), cx),
            None => {}
        }
        cx.notify();
    }
}
