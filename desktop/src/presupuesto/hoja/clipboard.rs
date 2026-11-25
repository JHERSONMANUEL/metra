//! Copy and paste of rows: what was copied (a partida and which of its parts, or a title with all
//! it holds) waits in the sheet's state; pasting makes a new row with it, or puts a partida's
//! parts over another one's.

use bix_core::comun::RecordId;
use bix_core::presupuesto::{BudgetChange, ItemKind, Parts, Paste};
use gpui_kit::*;
use rust_i18n::t;

use crate::presupuesto::{
    Budget,
    hoja::{actions::next_code, menu::Copied},
};

impl Budget {
    /// Remembers `parts` of the row `id` for pasting: a title goes whole, with all it holds.
    pub(in crate::presupuesto) fn copy_item(&mut self, id: RecordId, parts: Parts, cx: &mut Context<Self>) {
        let Some(item) = self.snapshot.item(&id) else {
            return;
        };
        let title = item.is_title();
        let (parts, said) = if title { (Parts::ALL, "sheet.copied_title") } else { (parts, "sheet.copied") };
        self.error = false;
        self.message = t!(said, item = item.item).into();
        self.sheet.copied = Some((id, Copied { parts, title }));
        cx.notify();
    }

    /// A new row with what was copied, named as the one copied: at the end of `at` with `inside`
    /// (a title), else right after it.
    pub(in crate::presupuesto) fn paste_new(&mut self, at: &RecordId, inside: bool, cx: &mut Context<Self>) {
        let Some((source, Copied { parts, title })) = self.sheet.copied.clone() else {
            return;
        };
        let (Some(copied), Some(row)) = (self.snapshot.item(&source), self.snapshot.item(at)) else {
            self.submit(Err(t!("sheet.copied_gone").to_string()), cx);
            return;
        };
        let (parent, code) = if inside && row.is_title() {
            self.sheet.unfold(at);
            (Some(at.clone()), self.free_code(Some(row)))
        } else {
            (row.parent.clone(), next_code(&row.code))
        };
        let kind = if title { ItemKind::Title } else { ItemKind::Item };
        let change = code.ok_or_else(|| t!("sheet.level_full_99").to_string()).map(|code| BudgetChange::PasteItem {
            source,
            into: Paste::new_row(parent, code, kind, copied.item.clone(), copied.unit.clone()),
            parts,
        });
        self.submit(change, cx);
    }

    /// `parts` of the partida copied over the partida `at`, once the user accepts: they replace its own.
    pub(in crate::presupuesto) fn paste_over(&mut self, at: RecordId, parts: Parts, window: &mut Window, cx: &mut Context<Self>) {
        let Some((source, _)) = self.sheet.copied.clone() else {
            return;
        };
        if self.snapshot.item(&source).is_none() {
            self.submit(Err(t!("sheet.copied_gone").to_string()), cx);
            return;
        }
        let change = BudgetChange::PasteItem { source, into: Paste::Over(at), parts };
        self.confirm(change, "sheet.paste_title", "sheet.paste_warning", window, cx);
    }
}
