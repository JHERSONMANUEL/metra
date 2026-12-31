//! One thing done to several partidas at once, picked from a list searched by code or name: an
//! input put into their ACU or taken out of it, the amounts of one of its rows given to the
//! others, another input put in its place, or parts of a partida (ACU, metrado, specifications)
//! pasted over them. Its own entity, so typing redraws only the dialog; the rows
//! are a virtual list.

use std::sync::Arc;

use gpui_kit::{
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, BudgetItem, IndexedSnapshot, InputType, Parts, Paste, format::display_code, is_percent_of_labor, review::has_labor, search::fold};
use rust_i18n::t;

use metra_app::estilo::{
    row_number::numbered,
    table::{compact_row, record_id},
};

use super::{
    Budget,
    editor::{is_type, number},
};

/// What is done to the partidas picked.
#[derive(Clone)]
pub(super) enum Pick {
    /// This input goes into their ACU, with one crew or quantity for all.
    Insert(RecordId),
    /// This input leaves their ACU.
    Remove(RecordId),
    /// The crew, quantity and waste of this ACU row go to the rows of the same input in theirs.
    Amounts(RecordId),
    /// The input of this ACU row leaves theirs and the one `with` adds (an `AddAcu`) takes its
    /// place; each partida keeps its own amounts when the new input is measured the same way.
    Swap { row: RecordId, with: Box<BudgetChange> },
    /// These parts of `source` replace theirs.
    Paste { source: RecordId, parts: Parts },
}

impl Pick {
    /// The dialog's title, hint and button.
    fn texts(&self) -> [&'static str; 3] {
        match self {
            Self::Insert(_) => ["pick.insert_title", "pick.insert_hint", "pick.insert_ok"],
            Self::Remove(_) => ["pick.remove_title", "pick.remove_hint", "pick.remove_ok"],
            Self::Amounts(_) => ["pick.amounts_title", "pick.amounts_hint", "pick.amounts_ok"],
            Self::Swap { .. } => ["pick.swap_title", "pick.swap_hint", "pick.swap_ok"],
            Self::Paste { .. } => ["pick.paste_title", "pick.paste_hint", "pick.paste_ok"],
        }
    }

    /// Whether `item` can be picked: a partida without the input, with it, or other than the source.
    fn takes(&self, snapshot: &IndexedSnapshot, item: &BudgetItem) -> bool {
        !item.is_title()
            && match self {
                // Hand tools (`%mo`) only go where there is labor to take the percentage of.
                Self::Insert(input) => {
                    snapshot.acu_row_of(&item.id, input).is_none() && (snapshot.input(input).is_none_or(|input| !is_percent_of_labor(&input.unit_name)) || has_labor(snapshot, &item.id))
                }
                Self::Remove(input) => snapshot.acu_row_of(&item.id, input).is_some(),
                Self::Amounts(row) => snapshot.acu(row).is_some_and(|row| row.item_id != item.id && snapshot.acu_row_of(&item.id, &row.input_id).is_some()),
                Self::Swap { row, with } => snapshot.acu(row).is_some_and(|row| {
                    let new = match &**with {
                        BudgetChange::AddAcu { input, .. } => input.as_ref(),
                        _ => None,
                    };
                    snapshot.acu_row_of(&item.id, &row.input_id).is_some() && new.is_none_or(|new| snapshot.acu_row_of(&item.id, new).is_none())
                }),
                Self::Paste { source, .. } => item.id != *source,
            }
    }

    /// What it does to `item`, one of the partidas picked; `amount` is the one typed to insert.
    pub(super) fn changes(&self, snapshot: &IndexedSnapshot, item: &BudgetItem, amount: f64, by_crew: bool) -> Vec<BudgetChange> {
        let change = match self {
            Self::Insert(input) => {
                Some(BudgetChange::SaveAcu { id: None, item: item.id.clone(), input: input.clone(), quantity: if by_crew { 0. } else { amount }, crew: if by_crew { amount } else { 0. }, waste: 0. })
            }
            Self::Remove(input) => snapshot.acu_row_of(&item.id, input).map(|row| BudgetChange::DeleteAcu(row.id.clone())),
            Self::Amounts(row) => snapshot.acu(row).and_then(|from| {
                let theirs = snapshot.acu_row_of(&item.id, &from.input_id)?;
                Some(BudgetChange::SaveAcu {
                    id: Some(theirs.id.clone()),
                    item: item.id.clone(),
                    input: from.input_id.clone(),
                    quantity: from.quantity.get(),
                    crew: from.crew_size.get(),
                    waste: from.waste.get(),
                })
            }),
            Self::Swap { row, with } => {
                let Some(theirs) = snapshot.acu(row).and_then(|from| snapshot.acu_row_of(&item.id, &from.input_id)) else {
                    return Vec::new();
                };
                let mut add = (**with).clone();
                if let BudgetChange::AddAcu { item: into, kind, quantity, crew, waste, .. } = &mut add {
                    *into = item.id.clone();
                    // The row the change started from takes what was typed; the others keep
                    // their own amounts while both inputs go by crew or both by quantity.
                    if theirs.id != *row && (theirs.crew_size.get() > 0.) == (*crew > 0.) {
                        *quantity = theirs.quantity.get();
                        *crew = theirs.crew_size.get();
                        *waste = if is_type(kind, "material") { theirs.waste.get() } else { 0. };
                    }
                }
                return vec![add, BudgetChange::DeleteAcu(theirs.id.clone())];
            }
            Self::Paste { source, parts } => Some(BudgetChange::PasteItem { source: source.clone(), into: Paste::Over(item.id.clone()), parts: *parts }),
        };
        change.into_iter().collect()
    }
}

pub(super) struct PickItems {
    budget: WeakEntity<Budget>,
    /// The budget as it was when the dialog opened.
    snapshot: Arc<IndexedSnapshot>,
    pick: Pick,
    /// What the dialog is about: the input's name, or the partida's.
    about: String,
    /// Labor and equipment go in by crew, the rest by quantity.
    by_crew: bool,
    /// The partidas that can be picked: their position in the snapshot and their code and name
    /// as the search reads them, folded once here and not on every key.
    rows: Vec<(usize, String)>,
    /// The rows the search leaves, filtered when it changes and not on every frame or click.
    shown: std::rc::Rc<[usize]>,
    search: Entity<InputState>,
    amount: Entity<InputState>,
    picked: rustc_hash::FxHashSet<RecordId>,
    error: Option<String>,
    _changes: Vec<Subscription>,
}

impl PickItems {
    fn new(budget: WeakEntity<Budget>, snapshot: Arc<IndexedSnapshot>, pick: Pick, first: Option<RecordId>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = match &pick {
            Pick::Insert(id) | Pick::Remove(id) => snapshot.input(id),
            Pick::Amounts(row) | Pick::Swap { row, .. } => snapshot.acu(row).and_then(|row| snapshot.input(&row.input_id)),
            Pick::Paste { .. } => None,
        };
        let rows: Vec<(usize, String)> = snapshot
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| pick.takes(&snapshot, item))
            .map(|(at, item)| (at, fold(&format!("{} {} {}", item.code, display_code(&item.code), item.item))))
            .collect();
        let by_crew = input.is_some_and(|row| InputType::priced_by_crew(&row.type_id, &row.unit_name));
        let about = match &pick {
            Pick::Paste { source, .. } => snapshot.item(source).map(|item| item.item.clone()),
            // The input that leaves and the one that takes its place.
            Pick::Swap { with, .. } => input.map(|row| match &**with {
                BudgetChange::AddAcu { name, .. } => format!("{} → {}", row.name, name),
                _ => row.name.clone(),
            }),
            _ => input.map(|row| row.name.clone()),
        }
        .unwrap_or_default();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("pick.search")));
        let label = if by_crew { t!("budget.crew") } else { t!("budget.quantity") };
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder(label.to_string()).default_value("1"));
        let changes = vec![cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.shown = this.shown(cx);
                cx.notify();
            }
        })];
        search.update(cx, |state, cx| state.focus(window, cx));
        let picked = first.into_iter().filter(|id| snapshot.item(id).is_some_and(|item| pick.takes(&snapshot, item))).collect();
        let shown = rows.iter().map(|(at, _)| *at).collect();
        Self { budget, snapshot, pick, about, by_crew, rows, shown, search, amount, picked, error: None, _changes: changes }
    }

    /// The partidas that can be picked, filtered by what is typed: positions in the snapshot.
    fn shown(&self, cx: &App) -> std::rc::Rc<[usize]> {
        let typed = fold(self.search.read(cx).value().trim());
        self.rows.iter().filter(|(_, key)| typed.is_empty() || key.contains(typed.as_str())).map(|(at, _)| *at).collect()
    }

    fn refuse(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    /// Does it to every partida picked, in the order of the sheet, and closes the dialog.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Pick::Paste { parts, .. } = self.pick
            && !parts.acu
            && !parts.takeoff
            && !parts.specs
        {
            return self.refuse(t!("pick.no_parts").to_string(), cx);
        }
        if self.picked.is_empty() {
            return self.refuse(t!("pick.none").to_string(), cx);
        }
        let amount = match (&self.pick, number(self.amount.read(cx).value().trim(), false)) {
            (Pick::Insert(_), Ok(Some(amount))) if amount > 0. => amount,
            (Pick::Insert(_), Ok(_)) => return self.refuse(t!("sheet.quantity_needed").to_string(), cx),
            (Pick::Insert(_), Err(error)) => return self.refuse(error, cx),
            _ => 0.,
        };
        let changes: Vec<BudgetChange> =
            self.snapshot.items.iter().filter(|item| self.picked.contains(&item.id)).flat_map(|item| self.pick.changes(&self.snapshot, item, amount, self.by_crew)).collect();
        let _ = self.budget.update(cx, |budget, cx| budget.run_all(changes, cx));
        window.close_dialog(cx);
    }
}

impl Render for PickItems {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let rows = self.shown.clone();
        let all = rows.clone();
        let count = rows.len();
        let list = uniform_list(
            "pick-items-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let muted = cx.theme().muted_foreground;
                range
                    .map(|index| {
                        let item = &this.snapshot.items[rows[index]];
                        let toggle = item.id.clone();
                        let row = compact_row(record_id("pick-item", &item.id), cx)
                            .cursor_pointer()
                            .map(|row| metra_app::estilo::row::hoverable(row, false, cx))
                            .child(Checkbox::new(("pick-check", index)).checked(this.picked.contains(&item.id)))
                            .child(div().w(px(90.)).flex_none().text_xs().text_color(muted).child(display_code(&item.code)))
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(item.item.clone()))
                            .child(div().w(px(48.)).flex_none().text_xs().child(item.unit.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.picked.remove(&toggle) {
                                    this.picked.insert(toggle.clone());
                                }
                                cx.notify();
                            }));
                        numbered(index + 1, rows.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(360.));
        let inserting = matches!(self.pick, Pick::Insert(_));
        let pasting = match self.pick {
            Pick::Paste { parts, .. } => Some(parts),
            _ => None,
        };
        let amount_label = if self.by_crew { t!("budget.crew") } else { t!("budget.quantity") }.to_string();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_2()
            .child(div().text_sm().child(t!(self.pick.texts()[1], name = self.about).to_string()))
            .when_some(pasting, |body, parts| {
                let part_toggle = |id: &'static str, label: String, on: bool, toggle: fn(&mut Parts, bool)| {
                    div()
                        .id(id)
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .border_1()
                        .border_color(if on { cx.theme().primary } else { border })
                        .cursor_pointer()
                        .child(Checkbox::new((id, 0usize)).checked(on).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            if let Pick::Paste { parts, .. } = &mut this.pick {
                                toggle(parts, *checked);
                                this.error = None;
                            }
                            cx.notify();
                        })))
                        .child(div().text_xs().child(label))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Pick::Paste { parts, .. } = &mut this.pick {
                                toggle(parts, !on);
                                this.error = None;
                            }
                            cx.notify();
                        }))
                };
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_xs().text_color(muted).child(t!("pick.parts_label").to_string()))
                        .child(part_toggle("pick-part-acu", t!("pick.part_acu").to_string(), parts.acu, |p, v| p.acu = v))
                        .child(part_toggle("pick-part-takeoff", t!("pick.part_takeoff").to_string(), parts.takeoff, |p, v| p.takeoff = v))
                        .child(part_toggle("pick-part-specs", t!("pick.part_specs").to_string(), parts.specs, |p, v| p.specs = v)),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.search).small()))
                    .when(inserting, |bar| bar.child(div().text_xs().text_color(muted).child(amount_label)).child(div().w_24().child(Input::new(&self.amount).small())))
                    .child(Button::new("pick-all").outline().small().label(t!("pick.all")).on_click(cx.listener(move |this, _, _, cx| {
                        let shown: Vec<RecordId> = all.iter().map(|&at| this.snapshot.items[at].id.clone()).collect();
                        // All of them picked already: the button clears them.
                        if shown.iter().all(|id| this.picked.contains(id)) {
                            for id in &shown {
                                this.picked.remove(id);
                            }
                        } else {
                            this.picked.extend(shown);
                        }
                        cx.notify();
                    }))),
            )
            .child(div().border_1().border_color(border).rounded_md().overflow_hidden().child(list))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(muted).child(t!("pick.picked", count = self.picked.len(), shown = count)))
                    .children(self.error.clone().map(|error| div().text_color(cx.theme().danger).child(error))),
            )
    }
}

impl Budget {
    /// Opens the dialog that does `pick` to the partidas picked in it; `first` starts picked.
    pub(super) fn open_pick(&mut self, pick: Pick, first: Option<RecordId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let [title, _, ok] = pick.texts();
        let budget = cx.entity().downgrade();
        let snapshot = self.snapshot.clone();
        let dialog = cx.new(|cx| PickItems::new(budget, snapshot, pick, first, window, cx));
        window.open_dialog(cx, move |modal, _, _| {
            let apply = dialog.clone();
            modal
                .title(t!(title).to_string())
                .w(px(680.))
                .child(dialog.clone())
                .footer(DialogFooter::new().child(Button::new("pick-items-ok").primary().label(t!(ok)).on_click(move |_, window, cx| apply.update(cx, |this, cx| this.apply(window, cx)))))
        });
    }
}
