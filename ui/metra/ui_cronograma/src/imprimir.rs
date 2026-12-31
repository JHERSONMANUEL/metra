//! The open tab as a report, through the print dialog every page shares (sheet A4 to A0,
//! orientation, margins, preview; printer, PDF or Excel): the programación from the Gantt and
//! the calendar, the cronograma valorizado (or de desembolsos) and the de adquisición de
//! insumos, with the period, basis and anticipación on screen. It opens on a landscape sheet.

use std::sync::Arc;

use gpui_kit::*;
use metra_cronograma::reportes::{programming, supplies, valued};
use metra_cronograma::{Plan, Supplies, Valued};
use metra_datos::report::{Document, PageSetup, ReportHeader};
use metra_documento::PrintSettings;
use rust_i18n::t;

use super::{Schedule, Tab};
use metra_app::errores::explain;
use metra_app::i18n::words;
use metra_app::impresion::{Builder, BuiltReport, PrintJob, export_report_xlsx, open_print};
use metra_app::on_tokio;

/// Makes a schedule report for a header and a sheet. Owns a copy of what it shows (the
/// plan, the amounts), so it lays out off the UI thread.
type Maker = Arc<dyn Fn(&ReportHeader, &PageSetup) -> Document + Send + Sync>;

impl Schedule {
    /// What the report of `tab` is called.
    fn report_name_for(&self, tab: Tab) -> String {
        match tab {
            Tab::Gantt | Tab::Resources | Tab::Calendar => t!("schedule.report_programming"),
            Tab::Valued if self.with_pie => t!("schedule.report_disbursements"),
            Tab::Valued => t!("schedule.report_valued"),
            Tab::Supplies => t!("schedule.report_supplies"),
        }
        .to_string()
    }

    /// How `tab`'s report is made, from what is on screen; none before the first plan.
    fn maker_for(&self, tab: Tab) -> Option<Maker> {
        let plan = self.plan.as_ref()?;
        let data = self.data.as_ref()?;
        let snapshot = self.snapshot.clone();
        let (period, with_pie, lead) = (self.period, self.with_pie, self.lead);
        Some(match tab {
            Tab::Gantt | Tab::Resources | Tab::Calendar => {
                let (plan, tasks) = (Plan::clone(plan), data.tasks.clone());
                Arc::new(move |header, setup| programming(header, setup, words, &snapshot.items, &plan, &tasks))
            }
            Tab::Valued => {
                let amounts = Valued::clone(&*self.valued()?);
                Arc::new(move |header, setup| valued(header, setup, words, &snapshot.items, &amounts, period, with_pie))
            }
            Tab::Supplies => {
                let bought = Supplies::clone(&*self.supplies()?);
                Arc::new(move |header, setup| supplies(header, setup, words, &bought, period, lead))
            }
        })
    }

    /// Reads the project's header, for the reports' heading.
    fn read_header(&self, cx: &App) -> Task<Result<ReportHeader, String>> {
        let ctx = self.ctx.clone();
        let read = on_tokio(&self.ctx.runtime, async move { ctx.renewing(|| ctx.repository.report_header()).await });
        cx.background_spawn(async move { read.await.map_err(|error| explain(&error)) })
    }

    /// Builds the shared [`PrintJob`] for `tab` (reused by both Print/PDF and direct Excel export).
    fn report_job(&self, tab: Tab, cx: &App) -> Option<PrintJob> {
        let maker = self.maker_for(tab)?;
        let read = self.read_header(cx);
        let build = cx.background_spawn(async move {
            let header = read.await?;
            let doc: Builder = Arc::new(move |settings: &PrintSettings| maker(&header, &settings.page));
            Ok(BuiltReport { doc, excel_tabs: None })
        });
        let name = self.report_name_for(tab);
        let file = metra_app::file_safe(&name);
        Some(PrintJob { name, file, wide: true, build })
    }

    /// Opens the Print / PDF dialog for the open tab.
    pub(super) fn open_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(job) = self.report_job(self.tab, cx) {
            open_print(job, window, cx);
        }
    }

    /// Exports `tab` (Valorizado or Insumos — everything except Gantt) directly to Excel (`.xlsx`).
    pub(super) fn export_excel_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if let Some(job) = self.report_job(tab, cx) {
            export_report_xlsx(job, cx);
        }
    }
}
