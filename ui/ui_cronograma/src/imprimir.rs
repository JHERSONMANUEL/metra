//! The open tab as a report, through the print dialog every page shares (sheet A4 to A0,
//! orientation, margins, preview; printer, PDF or Excel): the programación from the Gantt and
//! the calendar, the cronograma valorizado (or de desembolsos) and the de adquisición de
//! insumos, with the period, basis and anticipación on screen. It opens on a landscape sheet.

use std::rc::Rc;
use std::sync::Arc;

use bix_core::cronograma::reportes::{programming, supplies, valued};
use bix_core::cronograma::{Plan, Supplies, Valued};
use bix_core::presupuesto::reportes::{Document, PageSetup, ReportHeader};
use bix_reports::PrintSettings;
use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
    },
    *,
};
use rust_i18n::t;

use super::{Schedule, Tab};
use bix_app::errores::explain;
use bix_app::estilo::toolbar::tool;
use bix_app::i18n::words;
use bix_app::impresion::{Builder, BuiltReport, Output, PrintJob, deliver, deliver_in_background, open_print};
use bix_app::on_tokio;

/// Makes the open tab's report for a header and a sheet. Owns a copy of what it shows (the
/// plan, the amounts), so it lays out off the UI thread.
type Maker = Arc<dyn Fn(&ReportHeader, &PageSetup) -> Document + Send + Sync>;

impl Schedule {
    pub(super) fn print_tools(&self, cx: &mut Context<Self>) -> Div {
        let locked = self.plan.is_none() || self.status.busy;
        div().flex().items_stretch().child(
            tool(Button::new("schedule-print"))
                .ghost()
                .small()
                .icon(IconName::Printer)
                .label(t!("schedule.print"))
                .tooltip(t!("schedule.print_tip"))
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| this.print_verified(window, cx))),
        )
    }

    /// What the report of the open tab is called.
    fn report_name(&self) -> String {
        match self.tab {
            Tab::Gantt | Tab::Resources | Tab::Calendar => t!("schedule.report_programming"),
            Tab::Valued if self.with_pie => t!("schedule.report_disbursements"),
            Tab::Valued => t!("schedule.report_valued"),
            Tab::Supplies => t!("schedule.report_supplies"),
        }
        .to_string()
    }

    /// How the open tab's report is made, from what is on screen; none before the first plan.
    fn maker(&self) -> Option<Maker> {
        let plan = self.plan.as_ref()?;
        let data = self.data.as_ref()?;
        let snapshot = self.snapshot.clone();
        let (period, with_pie, lead) = (self.period, self.with_pie, self.lead);
        Some(match self.tab {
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

    /// Opens the print dialog on the open tab's report.
    pub(super) fn open_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(maker) = self.maker() else { return };
        let read = self.read_header(cx);
        let build = cx.background_spawn(async move {
            let header = read.await?;
            let doc: Builder = Arc::new(move |settings: &PrintSettings| maker(&header, &settings.page));
            Ok(BuiltReport { doc, excel_tabs: None })
        });
        let schedule = cx.entity().downgrade();
        let deliver = Rc::new(move |settings: PrintSettings, output: Output, cx: &mut App| {
            let _ = schedule.update(cx, |schedule, cx| schedule.print_report(settings, output, cx));
        });
        let name = self.report_name();
        let file = bix_app::file_safe(&name);
        open_print(PrintJob { name, file, wide: true, build, deliver }, window, cx);
    }

    /// Makes the open tab's report into `output`: reuses the preview's layout when ready, else
    /// reads the header, builds and lays it out off the UI thread.
    fn print_report(&mut self, settings: PrintSettings, output: Output, cx: &mut Context<Self>) {
        let name = self.report_name();
        self.status.say(t!("print.working", report = name));
        cx.notify();
        if matches!(&output, Output::Printer(Some(_)) | Output::Pdf(_, Some(_))) {
            deliver_in_background(cx, |this| &mut this.status, async move { output.deliver_ready(&settings, &name).unwrap() });
            return;
        }
        let Some(maker) = self.maker() else { return };
        let read = self.read_header(cx);
        deliver_in_background(cx, |this| &mut this.status, async move {
            let header = read.await?;
            deliver(&maker(&header, &settings.page), &output, &settings, &name)
        });
    }
}
