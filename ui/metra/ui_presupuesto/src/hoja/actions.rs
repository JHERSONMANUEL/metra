//! What the sheet does with its rows: select, insert (at the end, before or after a row),
//! edit, move (up, down, out of or into a title), fold and delete.

use gpui_kit::*;
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, BudgetItem, ItemKind, Parts};
use rust_i18n::t;

use crate::{Budget, Edit};
use metra_app::marks;

/// `01.03` → `01.04`; `None` past 99.
pub(crate) fn next_code(code: &str) -> Option<String> {
    let (prefix, last) = code.rsplit_once('.').map_or(("", code), |(p, l)| (p, l));
    let next = last.parse::<u8>().ok()? + 1;
    if next > 99 {
        return None;
    }
    Some(if prefix.is_empty() { format!("{next:02}") } else { format!("{prefix}.{next:02}") })
}

/// Where a row moves with the arrows of the toolbar.
#[derive(Clone, Copy)]
pub(crate) enum Move {
    Up,
    Down,
    /// One level up: out of its title.
    Out,
    /// One level down: into the title just above it.
    In,
}

impl Budget {
    pub(crate) fn select(&mut self, id: RecordId, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        if self.sheet.selected.as_ref() != Some(&id) {
            if !self.keep_typed(cx) {
                return;
            }
            self.leave_row(cx);
        }
        self.sheet.selected = Some(id);
        self.sheet.marked.clear();
        cx.notify();
    }

    /// Ctrl+click: the row joins the marked ones, or leaves them. With `range` (Shift and the
    /// keys that select): every row in sight from the selected one to it is marked. The detail
    /// shows that row.
    pub(crate) fn mark(&mut self, id: RecordId, range: bool, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let from = self.sheet.selected.clone();
        let mut marked = std::mem::take(&mut self.sheet.marked);
        marked.extend(from.clone());
        if range {
            if let Some(from) = &from {
                marked.extend(marks::span(self.visible_rows().into_iter().map(|(_, item)| &item.id), from, &id));
            }
            marked.insert(id.clone());
        } else if marked.len() < 2 || !marked.remove(&id) {
            marked.insert(id.clone());
        }
        // Unmarked: the detail goes back to the row it showed, or to another marked one.
        let shown = match marked.contains(&id) {
            true => Some(id),
            false => from.filter(|row| marked.contains(row)).or_else(|| marked.iter().next().cloned()),
        };
        if let Some(shown) = shown {
            self.select(shown, cx);
        }
        // One row alone is just the selected one.
        if marked.len() > 1 {
            self.sheet.marked = marked;
        }
        cx.notify();
    }

    /// New title or item: inside the selected title, or next to the selected item.
    pub(crate) fn add(&mut self, kind: ItemKind, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.current_item().and_then(|item| if item.is_title() { Some(item.id.clone()) } else { item.parent.clone() });
        self.insert(kind, parent, None, window, cx);
    }

    /// New row inside `parent`, at `code` when given (what is there moves one down),
    /// else after the last row of that title.
    pub(crate) fn insert(&mut self, kind: ItemKind, parent: Option<RecordId>, code: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = &parent {
            self.sheet.unfold(parent);
        }
        self.edit(Edit::Item { id: None, kind, parent, code, recode: false }, window, cx);
    }

    /// Right-click "before / after": a sibling taking the row's place or the next one.
    pub(crate) fn insert_beside(&mut self, row: RecordId, kind: ItemKind, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.snapshot.item(&row) else {
            return;
        };
        let parent = item.parent.clone();
        let code = if after { next_code(&item.code) } else { Some(item.code.clone()) };
        let Some(code) = code else {
            self.submit(Err(t!("sheet.level_full_99").to_string()), cx);
            return;
        };
        self.sheet.selected = Some(row);
        self.insert(kind, parent, Some(code), window, cx);
    }

    /// Where a new row will show up in the sheet: its typed place, or the end of its title.
    pub(crate) fn new_row_code(&self) -> Option<String> {
        match &self.editor.as_ref()?.kind {
            Edit::Item { id: None, parent, code, .. } => code.clone().or_else(|| {
                let parent = parent.as_ref().and_then(|id| self.snapshot.item(id));
                self.free_code(parent)
            }),
            _ => None,
        }
    }

    /// Edits a row in place: its name and unit, and its code too with `recode` («Editar ítem»).
    pub(crate) fn edit_item(&mut self, id: RecordId, recode: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Rows are edited in the sheet, where a subpartida has none.
        let Some(item) = self.snapshot.item(&id).filter(|item| !item.is_subitem()) else {
            return;
        };
        let kind = if item.is_title() { ItemKind::Title } else { ItemKind::Item };
        let parent = item.parent.clone();
        self.edit(Edit::Item { id: Some(id), kind, parent, code: None, recode }, window, cx);
    }

    /// The rows directly under `parent`, in code order: rows come in that order, so a title's
    /// are within the range it holds.
    fn sibling_codes(&self, parent: Option<&BudgetItem>) -> Vec<&BudgetItem> {
        let items = &self.snapshot.items;
        let within = match parent {
            Some(title) => {
                let start = items.partition_point(|other| other.code <= title.code);
                &items[start..start + self.rows_below(title)]
            }
            None => &items[..],
        };
        let id = parent.map(|title| &title.id);
        within.iter().filter(|item| item.parent.as_ref() == id).collect()
    }

    /// The next free code inside `parent`: after the last one, or the first gap when full.
    pub(crate) fn free_code(&self, parent: Option<&BudgetItem>) -> Option<String> {
        let prefix = parent.map(|p| format!("{}.", p.code)).unwrap_or_default();
        let used: Vec<u8> = self.sibling_codes(parent).iter().filter_map(|item| item.code.rsplit('.').next()?.parse().ok()).collect();
        let last = used.iter().copied().max().unwrap_or(0);
        let next = if last < 99 { Some(last + 1) } else { (1..=99).find(|n| !used.contains(n)) };
        next.map(|n| format!("{prefix}{n:02}"))
    }

    /// Up and down swap with the neighbor; out and in change the title that contains the row.
    pub(crate) fn move_selected(&mut self, direction: Move, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        // A subpartida has no place in the sheet to move from.
        let Some(item) = self.current_item().filter(|item| !item.is_subitem()) else {
            return;
        };
        let parent = item.parent.as_ref().and_then(|id| self.snapshot.item(id));
        let siblings = self.sibling_codes(parent);
        let position = siblings.iter().position(|s| s.id == item.id).unwrap_or(0);
        let full = || t!("sheet.level_has_99").to_string();
        let relocate = |code: String| BudgetChange::SaveItem {
            id: Some(item.id.clone()),
            parent: None,
            kind: if item.is_title() { ItemKind::Title } else { ItemKind::Item },
            code: Some(code),
            name: item.item.clone(),
            unit: item.unit.clone(),
            productivity: item.productivity.get(),
        };
        let mut unfold = None;
        let change = match direction {
            Move::Up | Move::Down => {
                let neighbor = match direction {
                    Move::Up => position.checked_sub(1).and_then(|i| siblings.get(i)),
                    _ => siblings.get(position + 1),
                };
                let Some(neighbor) = neighbor else {
                    return;
                };
                self.free_code(parent).ok_or_else(full).map(|temp| BudgetChange::SwapItems { first: item.id.clone(), second: neighbor.id.clone(), temp })
            }
            // Right after the title it leaves: the rows after that title move one place down.
            Move::Out => {
                let Some(parent) = parent else {
                    return;
                };
                next_code(&parent.code).ok_or_else(full).map(relocate)
            }
            Move::In => match position.checked_sub(1).and_then(|i| siblings.get(i)).filter(|s| s.is_title()) {
                Some(title) => {
                    unfold = Some(title.id.clone());
                    self.free_code(Some(title)).ok_or_else(full).map(relocate)
                }
                None => Err(t!("sheet.indent_needs_title").to_string()),
            },
        };
        if let Some(title) = unfold {
            self.sheet.unfold(&title);
        }
        self.submit(change, cx);
    }

    pub(crate) fn toggle_collapse(&mut self, id: RecordId, cx: &mut Context<Self>) {
        self.sheet.toggle_fold(id);
        cx.notify();
    }

    /// The pointer is over `to` with the button held since another row: the rows in sight from
    /// that one to this are the marked ones, and going back unmarks. The detail stays on the row
    /// the drag began on.
    pub(crate) fn drag_to(&mut self, to: &RecordId, cx: &mut Context<Self>) {
        if self.status.busy {
            return;
        }
        let Some(from) = marks::reached(&mut self.sheet.drag, to) else {
            return;
        };
        let rows = marks::span(self.visible_rows().into_iter().map(|(_, item)| &item.id), &from, to);
        self.select(from, cx);
        // Back on the row it began on, one row alone is just the selected one.
        if rows.len() > 1 {
            self.sheet.marked = rows.into_iter().collect();
        }
    }

    pub(crate) fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.sheet.selected.clone() {
            self.edit_item(id, false, window, cx);
        }
    }

    pub(crate) fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.sheet.selected.clone() {
            self.delete_rows(&id, window, cx);
        }
    }

    /// Deletes the row, or every marked row when it is one of them, once the user accepts a
    /// dialog that counts what leaves: a title or subtitle takes all it holds.
    pub(crate) fn delete_rows(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        let marked = &self.sheet.marked;
        let together = marked.contains(id);
        let (mut changes, mut titles, mut items) = (Vec::new(), 0, 0);
        // In code order a title comes before what it holds: those rows leave with it, so they
        // are counted and never deleted on their own.
        let mut under: Option<&str> = None;
        for item in &self.snapshot.items {
            let inside = under.is_some_and(|code| item.code.strip_prefix(code).is_some_and(|rest| rest.starts_with('.')));
            if !inside {
                under = None;
                if !(if together { marked.contains(&item.id) } else { item.id == *id }) {
                    continue;
                }
                changes.push(BudgetChange::DeleteItem(item.id.clone()));
                if item.is_title() {
                    under = Some(&item.code);
                }
            }
            if item.is_title() {
                titles += 1;
            } else {
                items += 1;
            }
        }
        let warning = rust_i18n::t!("sheet.delete_rows_warning", titles = titles, items = items).to_string();
        self.confirm_all(changes, "budget.delete_title", warning, |state| state.sheet.marked.clear(), window, cx);
    }

    /// Clears only selected parts (metrados, ACU/subpartidas, or especificaciones) of `id`
    /// (and all its children if it is a title, or all marked rows if `id` is among them),
    /// keeping the budget tree intact.
    pub(crate) fn clear_parts(&mut self, id: &RecordId, parts: Parts, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let marked = &self.sheet.marked;
        let together = marked.contains(id);
        let include_titles = parts.specs && !parts.acu && !parts.takeoff;
        let (mut targets, mut titles, mut partidas) = (Vec::new(), 0usize, 0usize);
        let mut under: Option<&str> = None;
        for item in &self.snapshot.items {
            let inside = under.is_some_and(|code| item.code.strip_prefix(code).is_some_and(|rest| rest.starts_with('.')));
            if !inside {
                under = None;
                if !(if together { marked.contains(&item.id) } else { item.id == *id }) {
                    continue;
                }
                if item.is_title() {
                    under = Some(&item.code);
                }
            }
            if item.is_title() {
                if include_titles {
                    targets.push(item.id.clone());
                    titles += 1;
                }
            } else {
                targets.push(item.id.clone());
                partidas += 1;
            }
        }
        if targets.is_empty() {
            self.status.say("No hay partidas para limpiar en la selección.");
            cx.notify();
            return;
        }
        let what = match (parts.takeoff, parts.acu, parts.specs) {
            (true, false, false) => "los metrados (y acero)",
            (false, true, false) => "el ACU (insumos y subpartidas)",
            (false, false, true) => "las especificaciones técnicas (ET)",
            _ => "el contenido seleccionado",
        };
        let scope = match (titles, partidas) {
            (0, 1) => "1 partida".to_owned(),
            (0, n) => format!("{n} partidas"),
            (1, 0) => "1 título".to_owned(),
            (t, 0) => format!("{t} títulos"),
            (1, 1) => "1 título y 1 partida".to_owned(),
            (t, p) => format!("{t} título(s) y {p} partida(s)"),
        };
        let warning = format!("Se eliminará {what} de {scope}. La estructura y el resto de datos se mantienen.");
        self.confirm_all(vec![BudgetChange::ClearParts { items: targets, parts }], "budget.delete_title", warning, |_| {}, window, cx);
    }
}

/// The sheet's rows in the editor (`editor.rs`).
impl Budget {
    /// A partida or title: its name and unit, and its code with `recode` (Metra numbers the rows:
    /// the cell shows the code it has or will take).
    pub(crate) fn item_fields(&self, id: Option<&RecordId>, parent: Option<&RecordId>, code: Option<&String>, recode: bool) -> crate::editor::Start {
        let item = id.and_then(|id| self.snapshot.item(id));
        let mut fields = Vec::with_capacity(3);
        if recode {
            let container = parent.and_then(|id| self.snapshot.item(id));
            let code = match item {
                Some(item) => Some(item.code.clone()),
                None => code.cloned().or_else(|| self.free_code(container)),
            };
            fields.push(("budget.code", code.map(|code| metra_presupuesto::format::display_code(&code)).unwrap_or_default()));
        }
        fields.push(("budget.description", item.map(|item| item.item.clone()).unwrap_or_default()));
        fields.push(("budget.item_unit", item.map(|item| item.unit.clone()).unwrap_or_default()));
        crate::editor::Start { focus: usize::from(recode), fields, ..Default::default() }
    }

    pub(crate) fn item_change(
        &self,
        typed: &crate::editor::Typed,
        id: Option<&RecordId>,
        kind: ItemKind,
        parent: Option<&RecordId>,
        place: Option<&String>,
        recode: bool,
    ) -> Result<BudgetChange, String> {
        // A new subpartida may start as a copy of what was picked on its page.
        if id.is_none() && kind == ItemKind::Subitem {
            return self.create_sub_change(typed.text("budget.description"), typed.text("budget.item_unit"));
        }
        let stored = id.and_then(|id| self.snapshot.item(id));
        // Typed only with «Editar ítem»; else a new row takes its place (or the end of its title)
        // and an edited one keeps its code.
        let code = if recode {
            match typed.text("budget.code").as_str() {
                "" => None,
                text => Some(metra_presupuesto::normalize_code(text).ok_or_else(|| t!("sheet.bad_code", typed = text).to_string())?),
            }
        } else {
            place.cloned()
        };
        Ok(BudgetChange::SaveItem {
            id: id.cloned(),
            parent: parent.cloned(),
            kind,
            code,
            name: typed.text("budget.description"),
            unit: typed.text("budget.item_unit"),
            // Productivity is edited in the ACU; a new row starts at 1.
            productivity: stored.map_or(1., |item| item.productivity.get()),
        })
    }

    /// A partida name already used somewhere: name and unit fill in, Enter saves.
    pub(crate) fn pick_item_name(&mut self, name: &str, unit: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        if let Some(field) = editor.field("budget.description") {
            field.update(cx, |state, cx| state.set_value(name.to_string(), window, cx));
        }
        if let Some(field) = editor.field("budget.item_unit") {
            field.update(cx, |state, cx| {
                state.set_value(unit.to_string(), window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }
}
