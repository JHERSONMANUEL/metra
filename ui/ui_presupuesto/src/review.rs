//! «Verificar»: the dialog that lists what the budget still lacks or has wrong (the core's
//! `review`). One kind of issue is on screen at a time, picked on a side menu that shows only
//! the kinds found, each with its count; a click on a row opens that partida where it is fixed
//! (its metrado or its ACU).

use std::sync::Arc;

use gpui_kit::{
    base::StyledExt,
    component::{ActiveTheme, WindowExt},
    prelude::FluentBuilder,
    *,
};
use metra_core::comun::RecordId;
use metra_core::comun::verificado::Verified;
use metra_core::presupuesto::{
    IndexedSnapshot,
    format::display_code,
    review::{Finding, Issue, fingerprint, review},
};
use rust_i18n::t;

use metra_app::estilo::row_number::numbered;

use super::{Budget, Module, detalle::Tab};

/// What the dialog keeps: the budget as it was when opened, what was found (grouped by issue,
/// in the core's order) and the issue on screen.
struct Review {
    budget: WeakEntity<Budget>,
    snapshot: Arc<IndexedSnapshot>,
    found: Vec<Finding>,
    /// Precomputed contiguous slice in `found` for each `Issue` in `Issue::ALL` order (O(1) per frame).
    ranges: [std::ops::Range<usize>; Issue::ALL.len()],
    open: Option<Issue>,
}

fn build_ranges(found: &[Finding]) -> [std::ops::Range<usize>; Issue::ALL.len()] {
    let mut ranges = std::array::from_fn(|_| 0..0);
    let mut at = 0;
    while at < found.len() {
        let issue = found[at].issue;
        let start = at;
        while at < found.len() && found[at].issue == issue {
            at += 1;
        }
        if let Some(pos) = Issue::ALL.iter().position(|&item| item == issue) {
            ranges[pos] = start..at;
        }
    }
    ranges
}

impl Review {
    /// Where the findings of `issue` are in `found` (precomputed once on open).
    fn range(&self, issue: Issue) -> std::ops::Range<usize> {
        Issue::ALL.iter().position(|&item| item == issue).map_or(0..0, |pos| self.ranges[pos].clone())
    }

    /// Opens the partida of a finding where it is fixed, and closes the dialog.
    fn go(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = self.found.get(at) else {
            return;
        };
        let (id, issue) = (finding.item.clone(), finding.issue);
        let _ = self.budget.update(cx, |budget, cx| budget.show_finding(id, issue, cx));
        window.close_dialog(cx);
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border, accent) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().accent);
        let Some(open) = self.open else {
            return div().py_6().text_sm().text_color(muted).child(t!("review.clean"));
        };
        let mut menu = div().w(px(220.)).flex_none().flex().flex_col().gap_1();
        for issue in Issue::ALL {
            let count = self.range(issue).len();
            if count == 0 {
                continue;
            }
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("review-{}", issue.key())))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|row| row.bg(accent))
                    .when(issue == open, |row| row.bg(accent).font_semibold())
                    .child(div().flex_none().size_2().rounded_full().bg(if issue.blocks() { cx.theme().danger } else { cx.theme().warning }))
                    .child(div().flex_1().min_w_0().truncate().child(t!(format!("review.{}", issue.key())).to_string()))
                    .child(div().flex_none().text_xs().text_color(muted).child(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open = Some(issue);
                        cx.notify();
                    })),
            );
        }
        let range = self.range(open);
        let first = range.start;
        let list = uniform_list(
            "review-rows",
            range.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let at = first + index;
                        let finding = &this.found[at];
                        let input = finding.input.as_ref().and_then(|id| this.snapshot.input(id));
                        // A subpartida shows the code it is printed with (or that it is unused).
                        let (code, name) = match (this.snapshot.item(&finding.item), this.snapshot.subitem(&finding.item)) {
                            (Some(item), _) => (display_code(&item.code), item.item.clone()),
                            (None, Some(sub)) => match this.snapshot.subitem_code(&sub.id) {
                                "" => (t!("budget.sub_no_code").to_string(), sub.item.clone()),
                                code => (code.to_owned(), sub.item.clone()),
                            },
                            (None, None) => Default::default(),
                        };
                        let row = div()
                            .id(("review-row", at))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h_8()
                            .px_2()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .cursor_pointer()
                            .map(|row| metra_app::estilo::row::hoverable(row, false, cx))
                            .child(div().w(px(90.)).flex_none().text_xs().text_color(cx.theme().muted_foreground).child(code))
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                            .children(input.map(|input| div().w(px(220.)).flex_none().truncate().text_xs().child(input.name.clone())))
                            .on_click(cx.listener(move |this, _, window, cx| this.go(at, window, cx)));
                        numbered(index + 1, this.found.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(400.));
        let page = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(format!("{} {}", t!(if open.blocks() { "verify.error_tag" } else { "verify.warning_tag" }), t!(format!("review.{}_hint", open.key())))))
            .child(div().border_1().border_color(border).rounded_md().overflow_hidden().child(list));
        div().flex().gap_4().py_2().child(menu).child(page)
    }
}

impl Budget {
    /// Prints `what` once the budget on screen was verified with no error; else asks to
    /// verify first.
    pub(super) fn print_verified(&mut self, what: crate::reportes::exchange::Report, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let (repository, runtime) = (self.ctx.repository.clone(), self.ctx.runtime.clone());
        let print = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.open_print(what, window, cx);
        };
        metra_app::verificar::print_verified(repository, runtime, Verified::Budget, move || fingerprint(&snapshot), print, Self::open_review, window, cx);
    }

    /// Opens «Verificar» on the budget as it is now; the pass over it runs off the window's
    /// thread. With no error found, the budget may print until it changes (`comun::verificar`).
    pub(super) fn open_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (snapshot, found, print) = cx
                .background_spawn(async move {
                    let found = review(&snapshot);
                    let print = fingerprint(&snapshot);
                    (snapshot, found, print)
                })
                .await;
            // The dialog keeps the budget it was asked on, as it always did.
            let _ = this.update_in(cx, |this, window, cx| {
                let errors = found.iter().filter(|finding| finding.issue.blocks()).count();
                metra_app::verificar::remember(this.ctx.repository.clone(), &this.ctx.runtime, Verified::Budget, (errors == 0).then_some(print), cx);
                let title = match (found.len(), errors) {
                    (0, _) => t!("review.title").to_string(),
                    (count, 0) => t!("review.title_warnings", count = count).to_string(),
                    (count, errors) => t!("review.title_errors", count = count, errors = errors).to_string(),
                };
                let open = found.first().map(|finding| finding.issue);
                let ranges = build_ranges(&found);
                let budget = cx.entity().downgrade();
                let dialog = cx.new(|_| Review { budget, snapshot, found, ranges, open });
                window.open_dialog(cx, move |modal, _, _| modal.title(title.clone()).w(px(860.)).child(dialog.clone()));
            });
        })
        .detach();
    }

    /// Shows the partida `id` where `issue` is fixed: unfolded, selected, in sight, with its
    /// metrado or its ACU open. A subpartida on its own page, a partida on the sheet.
    fn show_finding(&mut self, id: RecordId, issue: Issue, cx: &mut Context<Self>) {
        let module = if self.snapshot.subitem(&id).is_some() { Module::Subitems } else { Module::Items };
        if self.module != module {
            if self.status.busy || !self.keep_typed(cx) {
                return;
            }
            self.open_module(module, cx);
        }
        match issue {
            Issue::EmptyTitle | Issue::NoUnit => {}
            Issue::NoMeasure => self.detail.tab = Tab::Measurements,
            Issue::NoAcu | Issue::ZeroRow | Issue::ToolsWithoutLabor | Issue::NoPrice => self.detail.tab = Tab::Acu,
        }
        if module == Module::Subitems {
            self.show_subitem(id, cx);
            return;
        }
        // Only the titles above it open: the rest of the sheet stays folded as the user left it.
        if let Some(code) = self.snapshot.item(&id).map(|item| item.code.clone()) {
            let above: Vec<RecordId> =
                self.snapshot.items.iter().filter(|title| title.is_title() && code.strip_prefix(title.code.as_str()).is_some_and(|rest| rest.starts_with('.'))).map(|title| title.id.clone()).collect();
            for title in &above {
                self.sheet.unfold(title);
            }
        }
        let row = self.visible_rows().into_iter().find(|(_, item)| item.id == id).map(|(row, _)| row);
        if let Some(row) = row {
            self.sheet.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        self.select(id, cx);
    }
}
