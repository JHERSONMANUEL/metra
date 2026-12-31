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
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, BudgetItem};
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

/// What the Especificaciones tab keeps: the form of the row on screen + lazy DB fetch tracker.
#[derive(Default)]
pub(super) struct SpecsState {
    pub(super) form: Option<SpecsForm>,
    /// Row id whose `specs` were already fetched lazily from SQLite (or are in flight).
    fetched: Option<RecordId>,
}

impl Budget {
    /// Saves any unsaved edits in the open specifications form and clears it.
    pub(super) fn flush_specs(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.specs.form.take() else {
            return;
        };
        let typed = form.text.read(cx).value();
        if typed.as_ref() != form.saved && !self.locked() {
            let change = BudgetChange::SaveSpecs { item: form.item, text: typed.to_string() };
            self.submit(Ok(change), cx);
        }
    }

    /// The form of the row on screen: built lazily only when the Especificaciones tab is active
    /// without running DB saves inside a render pass.
    pub(super) fn ensure_specs_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.detail.tab == crate::Tab::Specs && matches!(self.module, crate::Module::Items | crate::Module::Subitems);
        let item = active.then(|| self.current_item()).flatten();
        let Some(item) = item else {
            self.specs.form = None;
            self.specs.fetched = None;
            return;
        };
        if let Some(form) = &self.specs.form {
            let typed = form.text.read(cx).value();
            let edited = typed.as_ref() != form.saved;
            if form.item == item.id && (form.saved == item.specs || item.specs.is_empty() || edited) {
                // Same row: kept while nothing changed underneath, or while it is being written.
                return;
            }
        }
        let (id, specs) = (item.id.clone(), item.specs.clone());
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(12).default_value(specs.clone()));
        self.specs.form = Some(SpecsForm { item: id.clone(), text, saved: specs.clone() });
        // Lite UI snapshots omit `specs` to save RAM; fetch this single row lazily on Tokio.
        if specs.is_empty() && self.specs.fetched.as_ref() != Some(&id) {
            self.specs.fetched = Some(id.clone());
            let ctx = self.ctx.clone();
            let runtime = self.ctx.runtime.clone();
            let target = id;
            cx.spawn_in(window, async move |this, cx| {
                let fetch_id = target.clone();
                let loaded = metra_app::on_tokio(&runtime, async move { ctx.repository.load_item_specs(&fetch_id).await }).await;
                if let Ok(loaded) = loaded
                    && !loaded.is_empty()
                {
                    let _ = this.update_in(cx, |budget, window, cx| {
                        if let Some(form) = budget.specs.form.as_mut()
                            && form.item == target
                            && form.text.read(cx).value().as_ref() == form.saved
                        {
                            form.saved = loaded.clone();
                            form.text.update(cx, |s, cx| s.set_value(loaded, window, cx));
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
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
