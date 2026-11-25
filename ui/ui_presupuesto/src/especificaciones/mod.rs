//! Especificaciones técnicas of the row on screen: one text per partida or title, written in
//! its tab of the detail panel and saved whole.

use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Textarea, TextareaState},
    },
    *,
};
use metra_core::comun::RecordId;
use metra_core::presupuesto::{BudgetChange, BudgetItem};
use rust_i18n::t;

use super::{
    Budget,
    widgets::{money, text},
};

/// The text being written, and whose it is.
pub(super) struct SpecsForm {
    pub(super) item: RecordId,
    pub(super) text: Entity<TextareaState>,
    /// The saved text the form was built from: what tells an edit from a change that came from
    /// elsewhere (paste, import, assistant).
    saved: String,
}

/// What the Especificaciones tab keeps: the form of the row on screen.
#[derive(Default)]
pub(super) struct SpecsState {
    pub(super) form: Option<SpecsForm>,
}

impl Budget {
    /// The form of the row on screen: built when the selection changes, with what it has saved.
    pub(super) fn ensure_specs_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        if let Some(form) = &self.specs.form {
            let typed = form.text.read(cx).value();
            let edited = typed.as_ref() != form.saved;
            if form.item == item.id && (form.saved == item.specs || edited) {
                // Same row: kept while nothing changed underneath, or while it is being written.
                return;
            }
            if form.item != item.id && edited && !self.locked() {
                // Leaving a row with text not saved saves it, as a spreadsheet keeps what is typed.
                let change = BudgetChange::SaveSpecs { item: form.item.clone(), text: typed.to_string() };
                self.submit(Ok(change), cx);
            }
        }
        let Some(item) = self.current_item() else {
            return;
        };
        let (id, specs) = (item.id.clone(), item.specs.clone());
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(12).default_value(specs.clone()));
        self.specs.form = Some(SpecsForm { item: id, text, saved: specs });
    }

    pub(super) fn specs(&self, item: &BudgetItem, detail: Div, cx: &mut Context<Self>) -> Div {
        let disabled = self.locked();
        let Some(form) = &self.specs.form else {
            return detail;
        };
        let mut body = div().flex_1().min_h_0().flex().flex_col().gap_2().p_2();
        if item.is_title() {
            body = body.child(text(format!("{}: {} · {}: {}", t!("budget.children"), self.rows_below(item), t!("budget.title_total"), money(self.title_total(item), 2))));
        }
        detail.child(
            body.child(text(t!("budget.specs_hint")).text_xs().text_color(cx.theme().muted_foreground))
                .child(div().flex_1().min_h_0().child(Textarea::new(&form.text).h_full().disabled(disabled)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(Button::new("save-specs").primary().small().label(t!("budget.save")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.save_specs(cx)))),
                ),
        )
    }

    pub(super) fn save_specs(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.specs.form else {
            return;
        };
        let change = BudgetChange::SaveSpecs { item: form.item.clone(), text: form.text.read(cx).value().to_string() };
        self.submit(Ok(change), cx);
    }
}
