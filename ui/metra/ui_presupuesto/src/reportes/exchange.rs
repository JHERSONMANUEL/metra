//! The budget and its files: import (Excel or CSV) of the sheet, of the inputs and of the
//! unified indices (whose list is also exported, from the fórmula's page), and the reports
//! (`Report`: budget, ACU, inputs, gastos generales, fórmula polinómica), printed or saved as
//! PDF or Excel through the shared print dialog (`metra_app::impresion`). A new kind of file
//! is one more `Exchange` or `Report` here.

use std::sync::Arc;

use metra_app::errores::{explain, rule_in_words};
use metra_presupuesto::formula::indices::{indices_table, parse_indices};

use gpui_kit::*;
use metra_app::i18n::words;
use metra_presupuesto::formula::{FormulaData, Polynomial};
use metra_presupuesto::reportes::table::import_text;
use metra_presupuesto::reportes::{Document, ReportHeader, sheet};
use metra_presupuesto::{BudgetChange, BudgetStore, ImportMode, IndexedSnapshot, reportes};
use metra_documento::{
    Levels, PrintSettings,
    excel::{Sheet, to_csv},
};
use rust_i18n::t;

use crate::Budget;
use metra_app::impresion::{Builder, BuiltReport, PrintJob, TabsBuilder, export_report_xlsx, open_print};
use metra_app::on_tokio;
/// What goes to or comes from a spreadsheet.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exchange {
    /// Titles and partidas with their quantities.
    Sheet,
    /// The project's inputs and prices.
    Inputs,
    /// The database's unified indices: their list out, the INEI values in.
    Indices,
}

impl Exchange {
    pub(crate) fn file_name(self) -> String {
        match self {
            Exchange::Sheet => t!("sheet.file_budget").to_string(),
            Exchange::Inputs => t!("sheet.file_inputs").to_string(),
            Exchange::Indices => t!("sheet.file_indices").to_string(),
        }
    }
}

/// What can be printed or exported, in the order the menu offers it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Report {
    /// The budget with its pie de presupuesto at the end.
    Budget,
    Acus,
    Inputs,
    Overheads,
    /// Read apart (`BudgetRepository::formula`) and computed when printed.
    Formula,
    /// The metrados in three parts: summary, supporting sheet, steel sheet (one tab each in Excel).
    Takeoff,
    /// Metrados part 1: summary (A4 vertical).
    TakeoffSummary,
    /// Metrados part 2: general supporting sheet (A4 vertical).
    TakeoffGeneral,
    /// Metrados part 3: steel supporting sheet (A4 horizontal).
    TakeoffSteel,
}

impl Report {
    /// Reports exported to Excel (`.xlsx`): Metrados stays unified as a 3-tab workbook.
    pub(crate) const EXCEL: [Self; 6] = [Self::Budget, Self::Acus, Self::Inputs, Self::Overheads, Self::Formula, Self::Takeoff];

    /// Reports opened in live PDF preview: Metrados is split into 3 lean, purpose-oriented reports.
    pub(crate) const PRINT: [Self; 8] = [
        Self::Budget,
        Self::Acus,
        Self::Inputs,
        Self::Overheads,
        Self::Formula,
        Self::TakeoffSummary,
        Self::TakeoffGeneral,
        Self::TakeoffSteel,
    ];

    /// Its name in the menu.
    pub(crate) fn label(self) -> String {
        match self {
            Report::Budget => t!("budget.print_budget").to_string(),
            Report::Acus => t!("budget.print_acus").to_string(),
            Report::Inputs => t!("budget.print_inputs").to_string(),
            Report::Overheads => t!("budget.print_overheads").to_string(),
            Report::Formula => t!("budget.print_formula").to_string(),
            Report::Takeoff => t!("budget.print_takeoff").to_string(),
            Report::TakeoffSummary => "Resumen de metrado".to_owned(),
            Report::TakeoffGeneral => "Metrado desagregado general".to_owned(),
            Report::TakeoffSteel => "Metrado desagregado acero".to_owned(),
        }
    }

    pub(crate) fn file_name(self) -> String {
        match self {
            Report::Budget => t!("sheet.file_budget").to_string(),
            Report::Acus => t!("sheet.file_acus").to_string(),
            Report::Inputs => t!("sheet.file_inputs").to_string(),
            Report::Overheads => t!("sheet.file_overheads").to_string(),
            Report::Formula => t!("sheet.file_formula").to_string(),
            Report::Takeoff => t!("sheet.file_takeoff").to_string(),
            Report::TakeoffSummary => "Resumen_Metrado".to_owned(),
            Report::TakeoffGeneral => "Metrado_Desagregado_General".to_owned(),
            Report::TakeoffSteel => "Metrado_Desagregado_Acero".to_owned(),
        }
    }

    /// Its document; the formula's comes from `formula`, read only for it.
    /// Its document, with titles and partidas looking as `levels` say (the sheet's look).
    pub(crate) fn document(self, header: &ReportHeader, settings: &PrintSettings, snapshot: &IndexedSnapshot, formula: Option<&FormulaData>, levels: Levels) -> Document {
        let setup = &settings.page;
        let mut document = match self {
            Report::Budget => reportes::budget(header, setup, words, snapshot),
            Report::Acus => reportes::acus(header, setup, words, snapshot),
            Report::Inputs => reportes::inputs(header, setup, words, snapshot),
            Report::Overheads => reportes::overheads(header, setup, words, snapshot),
            Report::Takeoff => reportes::takeoff(header, setup, words, snapshot),
            Report::TakeoffSummary => reportes::takeoff_summary(header, setup, words, snapshot),
            Report::TakeoffGeneral => reportes::takeoff_general(header, setup, words, snapshot),
            Report::TakeoffSteel => reportes::takeoff_steel(header, setup, words, snapshot),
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
pub(crate) type ReportSource = (ReportHeader, Option<FormulaData>);

impl Budget {
    /// Saves a table of the budget as the file its import reads (the import guide's template):
    /// what the budget has, or an example to start from when it has nothing. Excel by default,
    /// CSV if the file is named `.csv`.
    pub(crate) fn export(&mut self, what: Exchange, cx: &mut Context<Self>) {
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
        let ctx = self.ctx.clone();
        let runtime = self.ctx.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { ctx.renewing(|| ctx.repository.formula()).await.map_err(|e| explain(&e)) }).await;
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
        let folder = metra_app::documents_folder();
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
                    let res = if csv { metra_app::write_whole(&path, to_csv(&table).into_bytes()).map_err(|e| e.to_string()) } else { metra_app::impresion::export_table_xlsx(&table, &path) };
                    (res, path)
                })
                .await;
            if let Err(error) = &result {
                tracing::warn!("export to {} failed: {error}", path.display());
            }
            let _ = this.update(cx, |state, cx| {
                state.status.error = result.is_err();
                state.status.message = match result {
                    Ok(()) => t!("sheet.exported", path = path.display()).to_string(),
                    Err(error) => t!("sheet.not_saved", path = path.display(), error = error).to_string(),
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }

    /// Builds the shared [`PrintJob`] for `what` (reused by both PDF/Print and direct Excel export).
    fn report_job(&self, what: Report, cx: &App) -> PrintJob {
        let read = self.read_report_source(what, cx);
        let snapshot = self.snapshot.clone();
        let levels = metra_app::printed_levels(&metra_app::estilo::sheet_style::current(cx));
        let build = cx.background_spawn(async move {
            let (header, formula) = read.await?;
            let header = Arc::new(header);
            let doc_header = header.clone();
            let doc_snapshot = snapshot.clone();
            let doc: Builder = Arc::new(move |settings: &PrintSettings| what.document(&doc_header, settings, &doc_snapshot, formula.as_ref(), levels));
            let excel_tabs: Option<TabsBuilder> = (what == Report::Takeoff).then(move || {
                let tabs: TabsBuilder = Arc::new(move |settings: &PrintSettings| {
                    let mut sheets = reportes::takeoff_sheets(&header, &settings.page, words, &snapshot);
                    for (_, tab) in &mut sheets {
                        tab.levels = levels;
                    }
                    sheets.into_iter().map(|(label, doc)| (label.into_owned(), doc)).collect()
                });
                tabs
            });
            Ok(BuiltReport { doc, excel_tabs })
        });
        let file = what.file_name();
        let wide = matches!(what, Report::Overheads | Report::Formula | Report::TakeoffSteel);
        PrintJob { name: what.label(), file, wide, build }
    }

    /// Opens the Print / PDF dialog (`krilla` fast PDF + HTML preview) for `what`.
    pub(crate) fn open_print(&mut self, what: Report, window: &mut Window, cx: &mut Context<Self>) {
        open_print(self.report_job(what, cx), window, cx);
    }

    /// Exports `what` directly to formatted Excel (`.xlsx`), reusing `report_job`.
    pub(crate) fn export_report_excel(&mut self, what: Report, cx: &mut Context<Self>) {
        export_report_xlsx(self.report_job(what, cx), cx);
    }

    /// Reads what `what` needs beyond the budget on screen (`ReportSource`), in the database.
    pub(crate) fn read_report_source(&self, what: Report, cx: &App) -> Task<Result<ReportSource, String>> {
        let ctx = self.ctx.clone();
        let read = on_tokio(&self.ctx.runtime, async move {
            ctx.renewing(|| async {
                let header = ctx.repository.report_header().await?;
                let formula = match what {
                    Report::Formula => Some(ctx.repository.formula().await?),
                    _ => None,
                };
                Ok::<_, metra_comun::DbError>((header, formula))
            })
            .await
        });
        cx.background_spawn(async move { read.await.map_err(|error| explain(&error)) })
    }

    /// Reads an Excel (.xlsx) or CSV file. The sheet asks where its rows go when the budget
    /// already has some; a price list updates the inputs the project has and adds the rest.
    pub(crate) fn import(&mut self, what: Exchange, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let snapshot_for_inputs = (what == Exchange::Inputs).then(|| self.snapshot.clone());
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(rust_i18n::t!("budget.import").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let excel = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
            enum ParsedExchange {
                Sheet(sheet::ParsedSheet),
                Indices(metra_presupuesto::formula::indices::IndexFile),
                Inputs(sheet::InputImport),
            }
            // Reading, unpacking Excel, AND parsing all run off the UI thread so large files
            // (up to 64 MiB) never freeze frames and raw text is dropped on the worker thread.
            let (parsed, path) = cx
                .background_spawn(async move {
                    let result = metra_app::read_capped(&path, metra_app::SHEET_MAX)
                        .map_err(|error| t!("sheet.not_read", path = path.display(), error = error).to_string())
                        .and_then(|bytes| import_text(bytes, excel).map_err(|rule| rule_in_words(&rule)))
                        .and_then(|text| match what {
                            Exchange::Sheet => sheet::parse_sheet(&text).map(ParsedExchange::Sheet).map_err(|rule| rule_in_words(&rule)),
                            Exchange::Indices => parse_indices(&text).map(ParsedExchange::Indices).map_err(|rule| rule_in_words(&rule)),
                            Exchange::Inputs => {
                                let snap = snapshot_for_inputs.as_ref().expect("captured for Inputs");
                                sheet::parse_inputs_csv(&text)
                                    .and_then(|rows| sheet::plan_input_import(rows, snap))
                                    .map(ParsedExchange::Inputs)
                                    .map_err(|rule| rule_in_words(&rule))
                            }
                        });
                    metra_ui::files::trim_working_set();
                    (result, path)
                })
                .await;
            if let Err(error) = &parsed {
                tracing::warn!("import from {} failed: {error}", path.display());
            }
            let _ = this.update(cx, |state, cx| match parsed {
                Err(error) => state.submit(Err(error), cx),
                Ok(ParsedExchange::Sheet(file)) if state.snapshot.items.is_empty() => {
                    if !file.repeated.is_empty() {
                        state.saved_message = Some(t!("sheet.repeated_codes", codes = sheet::some_codes(&file.repeated)).into());
                    }
                    state.run(Some(BudgetChange::Import { rows: file.rows, mode: ImportMode::MetradoAdd }), cx)
                }
                Ok(ParsedExchange::Sheet(file)) => {
                    state.sheet.pending_repeat = file.repeated;
                    state.sheet.pending_import = Some(file.rows);
                    cx.notify();
                }
                Ok(ParsedExchange::Indices(file)) => state.import_index_file(file, cx),
                Ok(ParsedExchange::Inputs(plan)) if plan.changes.is_empty() => {
                    state.status.say(t!("sheet.prices_unchanged", count = plan.unchanged));
                    cx.notify();
                }
                Ok(ParsedExchange::Inputs(plan)) => {
                    // Said when the save ends; refused while another runs, it says so instead.
                    if !state.status.busy {
                        state.saved_message = Some(t!("sheet.prices_imported", updated = plan.updated, created = plan.created, unchanged = plan.unchanged).into());
                    }
                    state.run_all(plan.changes, cx);
                }
            });
        })
        .detach();
    }
    /// Runs the import waiting for a choice, or drops it with `None`. Replacing asks first.
    pub(crate) fn finish_import(&mut self, mode: Option<ImportMode>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rows) = self.sheet.pending_import.take() else {
            return;
        };
        let repeated = std::mem::take(&mut self.sheet.pending_repeat);
        let said = |count: usize| {
            let mut said = t!("sheet.metrados_imported", count = count).to_string();
            if !repeated.is_empty() {
                said.push(' ');
                said.push_str(&t!("sheet.repeated_codes", codes = sheet::some_codes(&repeated)));
            }
            said
        };
        match mode {
            Some(mode @ (ImportMode::Metrado | ImportMode::MetradoAdd)) => {
                self.saved_message = Some(said(rows.iter().filter(|row| !row.title).count()).into());
                self.run(Some(BudgetChange::Import { rows, mode }), cx)
            }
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
