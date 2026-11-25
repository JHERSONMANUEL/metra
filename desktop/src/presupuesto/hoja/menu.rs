//! The right-click menu of a row, in three short groups, always in this order. The row itself:
//! Nuevo ▸, «Editar ítem» (the one place where the code is typed; BIX numbers the rows otherwise)
//! and Eliminar (the row or, when it is one of the rows marked with Ctrl+click or by dragging,
//! all of them). Where it goes: Copiar (a title, whole) or Copiar ▸ (a partida, whole or one
//! part), Pegar ▸ (when something was copied) and Mover ▸. How it is seen: a title unfolds or
//! folds all it holds.

use bix_core::comun::RecordId;
use bix_core::presupuesto::{ItemKind, Parts};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use rust_i18n::t;

use crate::presupuesto::{
    Budget,
    hoja::actions::Move,
    pick_items::Pick,
    widgets::{entry, entry_keys},
};

/// What the menu of one row needs, read when the sheet is drawn.
#[derive(Clone)]
pub(super) struct RowMenu {
    pub(super) id: RecordId,
    pub(super) title: bool,
    /// What was copied, when something is.
    pub(super) copied: Option<Copied>,
    /// What was copied is this row.
    pub(super) own: bool,
    /// How many rows are marked, when this is one of them.
    pub(super) marked: usize,
}

/// What waits to be pasted (besides which row), decided when it is copied.
#[derive(Clone, Copy)]
pub(in crate::presupuesto) struct Copied {
    pub(in crate::presupuesto) parts: Parts,
    /// A title with all it holds: it only goes in as a new row.
    pub(in crate::presupuesto) title: bool,
}

/// A menu entry that acts on the row `id`.
fn act(budget: &WeakEntity<Budget>, id: &RecordId, label: impl Into<SharedString>, f: impl Fn(&mut Budget, RecordId, &mut Window, &mut Context<Budget>) + 'static) -> PopupMenuItem {
    let id = id.clone();
    entry(label, budget, move |this, window, cx| f(this, id.clone(), window, cx))
}

/// The same, with the keys that do it from the sheet.
fn act_keys(budget: &WeakEntity<Budget>, id: &RecordId, label: impl Into<SharedString>, keys: &str, f: impl Fn(&mut Budget, RecordId, &mut Window, &mut Context<Budget>) + 'static) -> PopupMenuItem {
    let id = id.clone();
    entry_keys(label, t!(keys), budget, move |this, window, cx| f(this, id.clone(), window, cx))
}

/// The parts one by one, with their labels.
const PARTS: [(&str, Parts); 3] = [
    ("sheet.part_acu", Parts { acu: true, takeoff: false, specs: false }),
    ("sheet.part_takeoff", Parts { acu: false, takeoff: true, specs: false }),
    ("sheet.part_specs", Parts { acu: false, takeoff: false, specs: true }),
];

impl RowMenu {
    pub(super) fn build(self, budget: &WeakEntity<Budget>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let RowMenu { id, title, copied, own, marked } = self;
        let mut menu = menu.submenu(t!("sheet.menu_new"), window, cx, {
            let (budget, id) = (budget.clone(), id.clone());
            move |mut menu, _, _| {
                for (label, kind) in [("budget.menu_new_title", ItemKind::Title), ("budget.menu_new_item", ItemKind::Item)] {
                    menu = menu.separator().label(t!(label)).item(act(&budget, &id, t!("budget.menu_above"), move |this, id, w, cx| this.insert_beside(id, kind, false, w, cx))).item(match kind {
                        // Ins adds a partida right there.
                        ItemKind::Item => act_keys(&budget, &id, t!("budget.menu_below"), "keys.insert", move |this, id, w, cx| this.insert_beside(id, kind, true, w, cx)),
                        _ => act(&budget, &id, t!("budget.menu_below"), move |this, id, w, cx| this.insert_beside(id, kind, true, w, cx)),
                    });
                    if title {
                        menu = menu.item(act(&budget, &id, t!("budget.menu_inside"), move |this, id, w, cx| this.insert(kind, Some(id), None, w, cx)));
                    }
                }
                menu
            }
        });
        menu = menu.item(act(budget, &id, t!("sheet.edit_item"), |this, id, w, cx| {
            this.select(id.clone(), cx);
            this.edit_item(id, true, w, cx);
        }));
        let delete = if marked > 1 { t!("sheet.delete_marked", count = marked) } else { t!("budget.delete") };
        menu = menu.item(act_keys(budget, &id, delete, "keys.delete", |this, id, w, cx| this.delete_rows(&id, w, cx))).separator();
        // A title goes whole; a partida, whole or one of its parts.
        if title {
            menu = menu.item(act_keys(budget, &id, t!("sheet.copy_title"), "keys.copy", |this, id, _, cx| this.copy_item(id, Parts::ALL, cx)));
        } else {
            menu = menu.submenu(t!("sheet.menu_copy"), window, cx, {
                let (budget, id) = (budget.clone(), id.clone());
                move |mut menu, _, _| {
                    menu = menu.item(act_keys(&budget, &id, t!("sheet.copy_all"), "keys.copy", |this, id, _, cx| this.copy_item(id, Parts::ALL, cx)));
                    for (label, parts) in PARTS {
                        menu = menu.item(act(&budget, &id, t!(label), move |this, id, _, cx| this.copy_item(id, parts, cx)));
                    }
                    // Straight over several partidas, picked from a list: no paste afterwards.
                    menu = menu.separator().label(t!("sheet.copy_to_several"));
                    for (label, parts) in [("sheet.copy_all", Parts::ALL)].into_iter().chain(PARTS) {
                        menu = menu.item(act(&budget, &id, format!("{}…", t!(label)), move |this, id, w, cx| this.open_pick(Pick::Paste { source: id, parts }, None, w, cx)));
                    }
                    menu
                }
            });
        }
        if let Some(copied) = copied {
            // The one part copied, when it is not the whole partida: the menu says it and offers
            // only that, first where it is most likely wanted (over this partida).
            let Copied { parts: copied, title: copied_title } = copied;
            let has = move |part: Parts| (part.acu && copied.acu) || (part.takeoff && copied.takeoff) || (part.specs && copied.specs);
            let only = (copied != Parts::ALL).then(|| PARTS.into_iter().find(|(_, part)| has(*part))).flatten();
            let label = match only {
                Some((part, _)) => format!("{} · {}", t!("sheet.menu_paste"), t!(part)),
                None => t!("sheet.menu_paste").to_string(),
            };
            menu = menu.submenu(label, window, cx, {
                let (budget, id) = (budget.clone(), id.clone());
                move |mut menu, _, _| {
                    // A copied partida over another one: all that was copied, or one part.
                    if !title && !own && !copied_title {
                        menu = menu.label(t!("sheet.paste_replace"));
                        if only.is_none() {
                            menu = menu.item(act(&budget, &id, t!("sheet.paste_copied"), move |this, id, w, cx| this.paste_over(id, copied, w, cx)));
                        }
                        for (label, part) in PARTS.into_iter().filter(|(_, part)| has(*part)) {
                            menu = menu.item(act(&budget, &id, t!(label), move |this, id, w, cx| this.paste_over(id, part, w, cx)));
                        }
                        menu = menu.separator();
                    }
                    menu = menu.item(act_keys(&budget, &id, t!("sheet.paste_below"), "keys.paste", |this, id, _, cx| this.paste_new(&id, false, cx)));
                    if title {
                        menu = menu.item(act(&budget, &id, t!("sheet.paste_inside"), |this, id, _, cx| this.paste_new(&id, true, cx)));
                    }
                    menu
                }
            });
        }
        menu = menu.submenu(t!("sheet.menu_move"), window, cx, {
            let (budget, id) = (budget.clone(), id.clone());
            move |mut menu, _, _| {
                for (label, keys, direction) in [
                    ("sheet.move_up", "keys.move_up", Move::Up),
                    ("sheet.move_down", "keys.move_down", Move::Down),
                    ("sheet.move_out", "keys.move_out", Move::Out),
                    ("sheet.move_in", "keys.move_in", Move::In),
                ] {
                    menu = menu.item(act_keys(&budget, &id, t!(label), keys, move |this, id, _, cx| {
                        this.select(id, cx);
                        this.move_selected(direction, cx);
                    }));
                }
                menu
            }
        });
        // A title opens or folds with every title it holds.
        if title {
            menu = menu.separator().item(act(budget, &id, t!("sheet.unfold_inside"), |this, id, _, cx| this.fold_all(Some(&id), false, cx))).item(act(
                budget,
                &id,
                t!("sheet.fold_inside"),
                |this, id, _, cx| this.fold_all(Some(&id), true, cx),
            ));
        }
        menu
    }
}
