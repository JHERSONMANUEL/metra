//! Keyboard for the budget sheet, as in a spreadsheet; the row's menu and the bar's tooltips
//! show the same keys (`keys.*` in the locales: Supr / Del and Ins depend on the language).
//!
//! - Moving: ↑ ↓ the row before and after · Home End the first and the last · Page Up / Page
//!   Down a screen · with Shift, all the rows on the way are marked too · Ctrl+A marks every
//!   row in sight · ← folds a title, or goes to the title above · → unfolds a title, or goes
//!   into it.
//! - Acting: Enter or F2 edits the row · Supr deletes it (or the marked ones) · Ins adds a
//!   partida below · Ctrl+C copies it · Ctrl+V pastes below · Alt+↑ ↓ moves it among its
//!   siblings · Alt+← takes it out of its title · Alt+→ puts it into the title above.

use gpui_kit::*;
use metra_presupuesto::ItemKind;

use crate::{
    Budget,
    hoja::{actions::Move, clipboard::PastePlace},
};

/// Rows Page Up and Page Down move: about a screen of the sheet.
const PAGE: isize = 20;

impl Budget {
    pub(crate) fn sheet_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // While a row is edited its fields own the keys.
        if self.editor.is_some() || self.status.busy || !self.focus.is_focused(window) {
            return;
        }
        let keys = &event.keystroke;
        let (ctrl, alt, shift) = (keys.modifiers.control, keys.modifiers.alt, keys.modifiers.shift);
        let by = match (keys.key.as_str(), ctrl, alt) {
            ("a", true, false) => {
                let rows: Vec<_> = self.visible_rows().into_iter().map(|(_, item)| item.id.clone()).collect();
                if let Some(first) = rows.first().filter(|_| self.sheet.selected.is_none()).cloned() {
                    self.select(first, cx);
                }
                self.sheet.marked = rows.into_iter().collect();
                cx.notify();
                return cx.stop_propagation();
            }
            ("up", false, false) => -1,
            ("down", false, false) => 1,
            ("pageup", false, false) => -PAGE,
            ("pagedown", false, false) => PAGE,
            ("home", false, false) => isize::MIN,
            ("end", false, false) => isize::MAX,
            ("left", false, false) => return self.key_left(cx),
            ("right", false, false) => return self.key_right(cx),
            _ => return self.act_key(keys.key.as_str(), ctrl, alt, shift, window, cx),
        };
        self.step(by, shift, cx);
        cx.stop_propagation();
    }

    /// The keys that change the budget: none while it is locked (saving, out of date or
    /// read-only), as the bar's buttons.
    fn act_key(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if (key, ctrl, alt, shift) == ("escape", false, false, false) && self.is_cut_in_this_project(cx) {
            self.cancel_cut(cx);
            return cx.stop_propagation();
        }
        let Some(id) = self.sheet.selected.clone() else {
            if !self.locked() {
                if key == "insert" && !ctrl && !alt {
                    self.add(ItemKind::Item, window, cx);
                    cx.stop_propagation();
                } else if key == "v" && ctrl && !alt && self.has_clipboard(cx) {
                    if shift && !self.is_cut_in_this_project(cx) {
                        self.open_paste_dialog(None, PastePlace::Below, window, cx);
                    } else {
                        self.paste_new(None, PastePlace::Below, cx);
                    }
                    cx.stop_propagation();
                }
            }
            return;
        };
        // Copying changes nothing: allowed even read-only.
        if (key, ctrl, alt) == ("c", true, false) {
            self.copy_item(id, cx);
            return cx.stop_propagation();
        }
        if self.locked() {
            return;
        }
        match (key, ctrl, alt, shift) {
            ("enter" | "f2", false, false, _) => self.edit_selected(window, cx),
            ("delete", false, false, _) => self.delete_rows(&id, window, cx),
            ("insert", false, false, _) => self.insert_beside(id, ItemKind::Item, true, window, cx),
            ("x", true, false, false) => self.cut_item(id, cx),
            ("escape", false, false, false) if self.is_cut_in_this_project(cx) => self.cancel_cut(cx),
            ("v", true, false, false) if self.has_clipboard(cx) => self.paste_new(Some(&id), PastePlace::Below, cx),
            ("v", true, false, true) if self.has_clipboard(cx) && !self.is_cut_in_this_project(cx) => self.open_paste_dialog(Some(id), PastePlace::Below, window, cx),
            ("up", false, true, _) => self.move_selected(Move::Up, cx),
            ("down", false, true, _) => self.move_selected(Move::Down, cx),
            ("left", false, true, _) => self.move_selected(Move::Out, cx),
            ("right", false, true, _) => self.move_selected(Move::In, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// ← on an open title folds it; on anything else, goes to the title above.
    fn key_left(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current_item() else {
            return;
        };
        if item.is_title() && !self.sheet.is_folded(&item.id) {
            let id = item.id.clone();
            self.toggle_collapse(id, cx);
        } else {
            if let Some(parent) = item.parent.clone() {
                let row = self.visible_rows().into_iter().find(|(_, row)| row.id == parent).map(|(row, _)| row);
                if let Some(row) = row {
                    self.sheet.scroll.scroll_to_item(row, ScrollStrategy::Center);
                }
                self.select(parent, cx);
            }
        }
        cx.stop_propagation();
    }

    /// → on a folded title unfolds it; on an open one, goes to its first row.
    fn key_right(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.current_item().filter(|item| item.is_title()) else {
            return;
        };
        if self.sheet.is_folded(&item.id) {
            let id = item.id.clone();
            self.toggle_collapse(id, cx);
        } else {
            self.step(1, false, cx);
        }
        cx.stop_propagation();
    }

    /// Selects the visible row `by` rows away (clamped), and scrolls to it; `marking` keeps the
    /// rows on the way marked.
    fn step(&mut self, by: isize, marking: bool, cx: &mut Context<Self>) {
        let visible = self.visible_rows();
        if visible.is_empty() {
            return;
        }
        let current = self.sheet.selected.as_ref().and_then(|id| visible.iter().position(|(_, item)| &item.id == id));
        let last = visible.len() as isize - 1;
        let next = match current {
            Some(index) => (index as isize).saturating_add(by).clamp(0, last),
            None if by < 0 => last,
            None => 0,
        } as usize;
        let (row, item) = visible[next];
        let id = item.id.clone();
        self.sheet.scroll.scroll_to_item(row, ScrollStrategy::Center);
        if marking { self.mark(id, true, cx) } else { self.select(id, cx) }
    }
}
