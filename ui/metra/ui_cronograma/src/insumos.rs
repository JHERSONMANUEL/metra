//! The cronograma de adquisición de insumos tab: what the works spend on each input by month or
//! week, bought some working days ahead, as money or as the quantity it buys, by type (mano de
//! obra, materiales, equipos). The periods pan with Shift+wheel.

use std::rc::Rc;

use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        input::{Input, InputEvent, InputState},
        tab::TabBar,
    },
    *,
};
use metra_cronograma::Supplies;
use metra_datos::format::money;
use rust_i18n::t;

use super::Schedule;
use super::tabla::{CODE, NAME};
use super::valorizado::{AMOUNT, across, periods_window, shown};
use metra_app::estilo::row::summary;
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::estilo::table::{cell, grid_row, group_row, header_cell, header_row};
use metra_app::estilo::toolbar::{bar, rule};

/// The most working days ahead an input may be bought.
const MAX_LEAD: u32 = 365;

#[derive(Default)]
pub(super) struct SuppliesState {
    pub(super) offset: f32,
    scroll: UniformListScrollHandle,
    /// Quantities instead of money.
    quantities: bool,
    /// Cached grouped rows for the current `Supplies` snapshot (cleared when results reset).
    lines: std::cell::RefCell<Option<Rc<[Line]>>>,
    /// The «días de anticipación» field, built when the tab is first shown.
    lead: Option<(Entity<InputState>, Subscription)>,
}

impl SuppliesState {
    pub(super) fn forget(&mut self) {
        *self.lines.get_mut() = None;
    }

    pub(super) fn reset_window_inputs(&mut self) {
        self.lead = None;
    }
}

/// A row of the list: a type's heading or an input by its place in `Supplies::inputs`.
enum Line {
    Group(SharedString),
    Input(usize),
}

impl Schedule {
    pub(super) fn ensure_lead_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.supplies_page.lead.is_some() {
            return;
        }
        let lead = self.lead.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("0").default_value(lead));
        let typed = cx.subscribe(&input, |this, state, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                return;
            }
            let text = state.read(cx).value().trim().to_owned();
            match text.parse::<u32>() {
                Ok(lead) if lead <= MAX_LEAD => {
                    if lead != this.lead {
                        this.lead = lead;
                        *this.supplies.get_mut() = None;
                        this.supplies_page.forget();
                    }
                    this.status.clear();
                }
                _ if text.is_empty() => {
                    if this.lead != 0 {
                        this.lead = 0;
                        *this.supplies.get_mut() = None;
                        this.supplies_page.forget();
                    }
                    this.status.clear();
                }
                _ => {
                    this.status.say_error(t!("schedule.lead_wrong", max = MAX_LEAD));
                }
            }
            cx.notify();
        });
        self.supplies_page.lead = Some((input, typed));
    }

    pub(super) fn supplies_tab(&self, cx: &mut Context<Self>) -> Div {
        let Some(supplies) = self.supplies() else { return div() };
        let shown_as = TabBar::new("schedule-supplies-as")
            .segmented()
            .small()
            .selected_index(usize::from(self.supplies_page.quantities))
            .children([t!("schedule.as_money").to_string(), t!("schedule.as_quantity").to_string()])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.supplies_page.quantities = *index == 1;
                cx.notify();
            }));
        let lead = self
            .supplies_page
            .lead
            .as_ref()
            .map(|(input, _)| div().flex().items_center().gap_2().px_2().text_xs().child(t!("schedule.lead")).child(div().w_16().child(Input::new(input).small())).child(t!("schedule.lead_days")));
        let tools = bar(cx)
            .child(div().flex().items_center().px_2().child(self.period_tool("schedule-supplies-period", cx)))
            .child(div().flex().items_center().px_2().child(shown_as))
            .child(rule(cx))
            .children(lead)
            .child(div().flex_1().min_w_0().flex().items_center().px_3().text_xs().text_color(cx.theme().muted_foreground).truncate().child(t!("schedule.supplies_hint")));
        let lines = self.supplies_page.lines.borrow_mut().get_or_insert_with(|| self.supply_lines(&supplies).into()).clone();
        let count = lines.len();
        let (offset, period, quantities) = (self.supplies_page.offset, self.period, self.supplies_page.quantities);
        let heading = header_row(cx)
            .child(gutter(None, count, cx))
            .child(header_cell(Some(px(CODE + NAME)), t!("schedule.col_input"), cx))
            .child(header_cell(Some(px(56.)), t!("schedule.col_unit"), cx))
            .child(header_cell(Some(px(AMOUNT)), t!("schedule.col_amount"), cx))
            .child(periods_window(offset, supplies.periods.len(), |col| header_cell(Some(px(AMOUNT)), supplies.periods[col].label(period), cx)));
        let source = supplies.clone();
        let list = uniform_list(
            "schedule-supplies-rows",
            count,
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let row = match &lines[index] {
                            Line::Group(name) => group_row(name.clone(), cx),
                            Line::Input(at) => {
                                let supply = &source.inputs[*at];
                                let value = |amount: f64| match quantities {
                                    true => supply.quantity(amount).filter(|quantity| quantity.abs() >= 0.005).map(|quantity| money(quantity, 2)).unwrap_or_default(),
                                    false => shown(amount),
                                };
                                let amounts = source.row(*at);
                                grid_row(cx)
                                    .child(cell(Some(px(CODE + NAME)), cx).text_sm().child(div().truncate().child(SharedString::from(&supply.name))))
                                    .child(cell(Some(px(56.)), cx).justify_center().text_sm().child(SharedString::from(&supply.unit)))
                                    .child(cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(value(supply.total)))
                                    .child(periods_window(offset, amounts.len(), |col| cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(value(amounts[col]))))
                            }
                        };
                        numbered(index + 1, count, row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.supplies_page.scroll);
        let total: f64 = supplies.totals.iter().sum();
        let foot = summary(div().flex_none().flex().w_full().border_t_1().border_color(cx.theme().border), cx).child(gutter(None, count, cx)).child(
            grid_row(cx)
                .child(cell(Some(px(CODE + NAME + 56.)), cx).text_sm().child(t!("schedule.period_total")))
                .child(cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(money(total, 2)))
                .child(periods_window(offset, supplies.totals.len(), |col| cell(Some(px(AMOUNT)), cx).justify_end().text_sm().child(money(supplies.totals[col], 2)))),
        );
        let empty = supplies.inputs.is_empty().then(|| div().p_4().text_sm().text_color(cx.theme().muted_foreground).child(t!("schedule.no_supplies")));
        div().size_full().flex().flex_col().child(tools).children(empty).child(heading).child(list).child(foot).on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            if let Some(across) = across(event) {
                let next = (this.supplies_page.offset - across).max(0.);
                if next != this.supplies_page.offset {
                    this.supplies_page.offset = next;
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }))
    }

    /// The inputs under a heading per type, in the order they come (by type, then name).
    fn supply_lines(&self, supplies: &Supplies) -> Vec<Line> {
        let mut lines = Vec::with_capacity(supplies.inputs.len() + 4);
        let mut kind = None;
        for (at, supply) in supplies.inputs.iter().enumerate() {
            if kind != Some(&supply.type_id) {
                kind = Some(&supply.type_id);
                let name = self.snapshot.input_types.iter().find(|input_type| input_type.id == supply.type_id).map(|input_type| input_type.name.to_uppercase()).unwrap_or_default();
                lines.push(Line::Group(name.into()));
            }
            lines.push(Line::Input(at));
        }
        lines
    }
}
