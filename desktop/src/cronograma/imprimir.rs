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
use crate::comun::estilo::toolbar::tool;
use crate::comun::i18n::words;
use crate::comun::impresion::{Builder, Output, PrintJob, deliver, open_print};
use crate::comun::on_tokio;
use crate::{comun::errores::explain, conexion::server::renewing};

/// Makes the open tab's report for a header and a sheet. Owns a copy of what it shows (the
/// plan, the amounts), so it lays out off the UI thread.
type Maker = Arc<dyn Fn(&ReportHeader, &PageSetup) -> Document + Send + Sync>;

impl Schedule {
    pub(super) fn print_tools(&self, cx: &mut Context<Self>) -> Div {
        let locked = self.plan.is_none() || self.busy;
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
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        let read = on_tokio(&self.runtime, async move { renewing(credentials.as_ref(), repository.connection(), || repository.report_header()).await });
        cx.background_spawn(async move { read.await.map_err(|error| explain(&error)) })
    }

    /// Opens the print dialog on the open tab's report.
    pub(super) fn open_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(maker) = self.maker() else { return };
        let read = self.read_header(cx);
        let build = cx.background_spawn(async move {
            let header = read.await?;
            let builder: Builder = Arc::new(move |settings: &PrintSettings| maker(&header, &settings.page));
            Ok(builder)
        });
        let schedule = cx.entity().downgrade();
        let deliver = Rc::new(move |settings: PrintSettings, output: Output, cx: &mut App| {
            let _ = schedule.update(cx, |schedule, cx| schedule.print_report(settings, output, cx));
        });
        let name = self.report_name();
        let file = crate::comun::file_safe(&name);
        open_print(PrintJob { name, file, wide: true, build, deliver }, window, cx);
    }

    /// Makes the open tab's report into `output`: reads the header, then builds and lays it out
    /// off the UI thread, and says how it went.
    fn print_report(&mut self, settings: PrintSettings, output: Output, cx: &mut Context<Self>) {
        let Some(maker) = self.maker() else { return };
        let name = self.report_name();
        self.error = false;
        self.message = t!("print.working", report = name).into();
        cx.notify();
        let read = self.read_header(cx);
        cx.spawn(async move |this, cx| {
            let result = match read.await {
                Ok(header) => cx.background_spawn(async move { deliver(&maker(&header, &settings.page), &output, &settings, &name) }).await,
                Err(error) => Err(error),
            };
            if let Err(error) = &result {
                tracing::warn!("schedule report not delivered: {error}");
            }
            let _ = this.update(cx, |this, cx| {
                this.error = result.is_err();
                this.message = result.unwrap_or_else(|error| error).into();
                cx.notify();
            });
        })
        .detach();
    }
}
