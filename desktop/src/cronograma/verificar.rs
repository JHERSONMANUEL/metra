//! «Verificar» del cronograma: every rule of the core's `verificacion` at once, in a dialog
//! like the budget's. A side menu lists only the checks found (red: error, amber: advertencia)
//! with their count; a row opens the partida on the Gantt or the day on the recursos tab.
//! With no error the schedule may print until something changes (`comun::verificar`); printing
//! without it asks to verify first.

use std::sync::Arc;

use bix_core::comun::verificado::Verified;
use bix_core::cronograma::verificacion::{Check, Finding, fingerprint, verify};
use bix_core::presupuesto::IndexedSnapshot;
use bix_core::presupuesto::format::{display_code, money};
use gpui_kit::{
    base::StyledExt,
    component::{ActiveTheme, WindowExt},
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use super::{Schedule, Tab};
use crate::comun::estilo::row_number::numbered;

/// What the dialog keeps: what was found, precomputed per-check index ranges, the dates of the
/// working days, and the check on screen.
struct Verify {
    schedule: WeakEntity<Schedule>,
    snapshot: Arc<IndexedSnapshot>,
    found: Vec<Finding>,
    ranges: [std::ops::Range<usize>; Check::ALL.len()],
    dates: Vec<SharedString>,
    open: Option<Check>,
}

impl Verify {
    fn build_ranges(found: &[Finding]) -> [std::ops::Range<usize>; Check::ALL.len()] {
        let mut ranges: [std::ops::Range<usize>; Check::ALL.len()] = std::array::from_fn(|_| 0..0);
        let mut cursor = 0;
        for (slot, check) in Check::ALL.iter().enumerate() {
            let start = cursor;
            while cursor < found.len() && found[cursor].check == *check {
                cursor += 1;
            }
            ranges[slot] = start..cursor;
        }
        ranges
    }

    /// Where the findings of `check` are in `found` (O(1) lookup).
    #[inline]
    fn range(&self, check: Check) -> std::ops::Range<usize> {
        let slot = Check::ALL.iter().position(|c| *c == check).unwrap_or(0);
        self.ranges[slot].clone()
    }

    /// What a row says: the partida, or the input and the day, or the counts.
    fn describe(&self, finding: &Finding) -> (String, String, String) {
        let counts = || t!("schedule.verify_counts", found = money(finding.found, 1), expected = money(finding.expected, 1)).to_string();
        if let Some(item) = finding.item.as_ref().and_then(|id| self.snapshot.item(id)) {
            return (display_code(&item.code), item.item.clone(), String::new());
        }
        let day = finding.day.and_then(|day| self.dates.get(day as usize)).map(ToString::to_string).unwrap_or_default();
        if let Some(input) = finding.input.as_ref().and_then(|id| self.snapshot.input(id)) {
            return (day, input.name.clone(), counts());
        }
        match finding.check {
            Check::TermMismatch => (String::new(), t!("schedule.verify_term", days = finding.found, term = finding.expected).to_string(), String::new()),
            _ if finding.day.is_some() => (day, t!(format!("schedule.check_{}", finding.check.key())).to_string(), counts()),
            _ => (String::new(), t!(format!("schedule.check_{}_hint", finding.check.key())).to_string(), String::new()),
        }
    }

    /// Opens where a finding is fixed and closes the dialog: the partida on the Gantt, a day
    /// on the recursos tab, the plazo on the Gantt's top bar.
    fn go(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = self.found.get(at).cloned() else { return };
        let _ = self.schedule.update(cx, |schedule, cx| {
            if let Some(item) = finding.item {
                schedule.open_tab(Tab::Gantt, cx);
                schedule.reveal_row(&item);
                schedule.table.marks.only(item);
            } else if finding.day.is_some() {
                schedule.open_tab(Tab::Resources, cx);
            }
            cx.notify();
        });
        window.close_dialog(cx);
    }
}

impl Render for Verify {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border, accent) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().accent);
        let Some(open) = self.open else {
            return div().py_6().text_sm().text_color(muted).child(t!("schedule.verify_clean"));
        };
        let mut menu = div().w(px(240.)).flex_none().flex().flex_col().gap_1();
        for check in Check::ALL {
            let count = self.range(check).len();
            if count == 0 {
                continue;
            }
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("verify-{}", check.key())))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|row| row.bg(accent))
                    .when(check == open, |row| row.bg(accent).font_semibold())
                    .child(div().flex_none().size_2().rounded_full().bg(if check.blocks() { cx.theme().danger } else { cx.theme().warning }))
                    .child(div().flex_1().min_w_0().truncate().child(t!(format!("schedule.check_{}", check.key())).to_string()))
                    .child(div().flex_none().text_xs().text_color(muted).child(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = Some(check);
                        cx.notify();
                    })),
            );
        }
        let range = self.range(open);
        let first = range.start;
        let list = uniform_list(
            "verify-rows",
            range.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let at = first + index;
                        let finding = &this.found[at];
                        let (lead, name, counts) = this.describe(finding);
                        let goes = finding.item.is_some() || finding.day.is_some();
                        let row = div()
                            .id(("verify-row", at))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h_8()
                            .px_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .when(goes, |row| row.cursor_pointer().map(|row| crate::comun::estilo::row::hoverable(row, false, cx)))
                            .child(div().w(px(90.)).flex_none().text_xs().text_color(cx.theme().muted_foreground).child(lead))
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                            .when(!counts.is_empty(), |row| row.child(div().w(px(160.)).flex_none().flex().justify_end().text_xs().child(counts)))
                            .when(goes, |row| row.on_click(cx.listener(move |this, _, window, cx| this.go(at, window, cx))));
                        numbered(index + 1, this.found.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(380.));
        let tag = t!(if open.blocks() { "verify.error_tag" } else { "verify.warning_tag" });
        let page = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(format!("{tag} {}", t!(format!("schedule.check_{}_hint", open.key())))))
            .child(div().border_1().border_color(border).rounded_md().overflow_hidden().child(list));
        div().flex().gap_4().py_2().child(menu).child(page)
    }
}

impl Schedule {
    /// Opens «Verificar» on the schedule as it is now. The rules read the plan already worked
    /// out; the fingerprint is made off the window's thread.
    pub(super) fn open_verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(data), Some(plan), Some(resources)) = (self.data.clone(), self.plan.clone(), self.resources()) else { return };
        let found = verify(&self.snapshot, &data, &plan, &resources);
        let dates: Vec<SharedString> = (0..resources.days).map(|day| plan.days.known(day).display().into()).collect();
        let snapshot = self.snapshot.clone();
        cx.spawn_in(window, async move |this, cx| {
            let print = cx.background_spawn({
                let snapshot = snapshot.clone();
                async move { fingerprint(&snapshot, &data) }
            });
            let print = print.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let errors = found.iter().filter(|finding| finding.check.blocks()).count();
                crate::comun::verificar::remember(this.repository.clone(), &this.runtime, Verified::Schedule, (errors == 0).then_some(print), cx);
                let title = match (found.len(), errors) {
                    (0, _) => t!("schedule.verify_title").to_string(),
                    (count, 0) => t!("schedule.verify_title_warnings", count = count).to_string(),
                    (count, errors) => t!("schedule.verify_title_errors", count = count, errors = errors).to_string(),
                };
                let open = found.first().map(|finding| finding.check);
                let ranges = Verify::build_ranges(&found);
                let schedule = cx.entity().downgrade();
                let dialog = cx.new(|_| Verify { schedule, snapshot, found, ranges, dates, open });
                window.open_dialog(cx, move |modal, _, _| modal.title(title.clone()).w(px(860.)).child(dialog.clone()));
            });
        })
        .detach();
    }

    /// Prints once the schedule on screen was verified with no error; else asks to verify
    /// first.
    pub(super) fn print_verified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else { return };
        let (repository, runtime, snapshot) = (self.repository.clone(), self.runtime.clone(), self.snapshot.clone());
        cx.spawn_in(window, async move |this, cx| {
            let now = cx.background_spawn(async move { fingerprint(&snapshot, &data) }).await;
            let verified = crate::comun::verificar::is_verified(repository, runtime, Verified::Schedule, now).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if verified {
                    return this.open_print(window, cx);
                }
                let schedule = cx.entity().downgrade();
                crate::comun::verificar::ask_to_verify(window, cx, move |window, cx| {
                    let _ = schedule.update(cx, |this, cx| this.open_verify(window, cx));
                });
            });
        })
        .detach();
    }
}
