//! The right-click menu of a row, organized into clear groups:
//! Insertar ▸, Editar ítem…, Cortar, Copiar, Pegar ▸, Replicar (partidas),
//! Desplegar/Contraer (títulos), and Eliminar ▸ (completo o por partes).

use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::{ItemKind, Parts};
use rust_i18n::t;

use crate::{
    Budget,
    hoja::clipboard::PastePlace,
    pick_items::Pick,
    widgets::{entry, entry_keys},
};

/// What the menu of one row needs, read when the sheet is drawn.
#[derive(Clone)]
pub(super) struct RowMenu {
    pub(super) id: std::rc::Rc<RecordId>,
    pub(super) title: bool,
    pub(super) has_copied: bool,
    pub(super) is_cut: bool,
    pub(super) marked: usize,
}

fn act(budget: &WeakEntity<Budget>, id: &RecordId, label: impl Into<SharedString>, f: impl Fn(&mut Budget, RecordId, &mut Window, &mut Context<Budget>) + 'static) -> PopupMenuItem {
    let id = id.clone();
    entry(label, budget, move |this, window, cx| f(this, id.clone(), window, cx))
}

fn act_keys(budget: &WeakEntity<Budget>, id: &RecordId, label: impl Into<SharedString>, keys: &str, f: impl Fn(&mut Budget, RecordId, &mut Window, &mut Context<Budget>) + 'static) -> PopupMenuItem {
    let id = id.clone();
    entry_keys(label, t!(keys), budget, move |this, window, cx| f(this, id.clone(), window, cx))
}

impl RowMenu {
    pub(super) fn build(self, budget: &WeakEntity<Budget>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let RowMenu { id, title, has_copied, is_cut, marked } = self;

        // ── 1. Insertar y editar ─────────────────────────────────────────────
        let mut menu = menu.submenu("Insertar", window, cx, {
            let (budget, id) = (budget.clone(), id.clone());
            move |mut menu, _, _| {
                for (section, kind) in [("Título", ItemKind::Title), ("Partida", ItemKind::Item)] {
                    menu = menu
                        .label(section)
                        .item(act(&budget, &id, "Encima (mismo nivel)", move |this, id, w, cx| this.insert_beside(id, kind, false, w, cx)))
                        .item(match kind {
                            ItemKind::Item => act_keys(&budget, &id, "Al pie (mismo nivel)", "keys.insert", move |this, id, w, cx| this.insert_beside(id, kind, true, w, cx)),
                            _ => act(&budget, &id, "Al pie (mismo nivel)", move |this, id, w, cx| this.insert_beside(id, kind, true, w, cx)),
                        });
                    if title {
                        menu = menu.item(act(&budget, &id, "Dentro (nivel inferior)", move |this, id, w, cx| this.insert(kind, Some(id), None, w, cx)));
                    }
                    if kind == ItemKind::Title {
                        menu = menu.separator();
                    }
                }
                menu.separator()
                    .label("Insertar todo")
                    .item(act(&budget, &id, "De mi base de datos…", move |this, id, w, cx| this.open_db_items(id, title, w, cx)))
                    .item(act(&budget, &id, "De base de datos externa…", move |this, id, w, cx| this.open_external_db_items(id, title, w, cx)))
            }
        });

        menu = menu.item(act(budget, &id, "Editar código y descripción…", |this, id, w, cx| {
            this.select(id.clone(), cx);
            this.edit_item(id, true, w, cx);
        }));

        // ── 2. Portapapeles (cortar / copiar / pegar) ───────────────────────
        menu = menu.separator();
        let cut_label = if marked > 1 {
            format!("Cortar ({marked} marcados) — Ctrl+X")
        } else if title {
            "Cortar título y contenido — Ctrl+X".to_owned()
        } else {
            "Cortar partida — Ctrl+X".to_owned()
        };
        menu = menu.item(act(budget, &id, cut_label, |this, id, _, cx| this.cut_item(id, cx)));

        let copy_label = if marked > 1 {
            format!("Copiar ({marked} marcados)")
        } else if title {
            "Copiar título y contenido".to_owned()
        } else {
            "Copiar partida".to_owned()
        };
        menu = menu.item(act_keys(budget, &id, copy_label, "keys.copy", |this, id, _, cx| this.copy_item(id, cx)));

        if has_copied {
            let paste_title = if is_cut { "Pegar aquí (mover)" } else { "Pegar" };
            menu = menu.submenu(paste_title, window, cx, {
                let (budget, id) = (budget.clone(), id.clone());
                move |mut menu, _, _| {
                    menu = menu
                        .item(act(&budget, &id, "Arriba (misma jerarquía)", |this, id, _, cx| this.paste_new(Some(&id), PastePlace::Above, cx)))
                        .item(act_keys(&budget, &id, "Abajo (misma jerarquía)", "keys.paste", |this, id, _, cx| this.paste_new(Some(&id), PastePlace::Below, cx)));
                    if title {
                        menu = menu.item(act(&budget, &id, "Dentro (jerarquía inferior)", |this, id, _, cx| this.paste_new(Some(&id), PastePlace::Inside, cx)));
                    }
                    if is_cut {
                        menu.separator().item(act(&budget, &id, "Cancelar corte (Esc)", |this, _, _, cx| this.cancel_cut(cx)))
                    } else {
                        menu.separator().item(act(&budget, &id, "Pegar con opciones… (Ctrl+Shift+V)", |this, id, w, cx| {
                            this.open_paste_dialog(Some(id), PastePlace::Below, w, cx);
                        }))
                    }
                }
            });
        }

        if !title {
            menu = menu.item(act(budget, &id, "Replicar ACU / datos en este proyecto…", |this, id, w, cx| {
                this.open_pick(Pick::Paste { source: id, parts: Parts { acu: true, takeoff: false, specs: false } }, None, w, cx);
            }));
        }

        // ── 3. Desplegar / Contraer (títulos) ────────────────────────────────
        if title {
            menu = menu
                .separator()
                .item(act(budget, &id, "Desplegar todo el título", |this, id, _, cx| this.fold_all(Some(&id), false, cx)))
                .item(act(budget, &id, "Contraer todo el título", |this, id, _, cx| this.fold_all(Some(&id), true, cx)));
        }

        // ── 4. Niveles de borrado ────────────────────────────────────────────
        let delete_menu_label = if marked > 1 { format!("Eliminar ({marked} marcados)") } else { "Eliminar".to_owned() };
        menu.separator().submenu(delete_menu_label, window, cx, {
            let budget = budget.clone();
            move |menu, _, _| {
                let full_label = if marked > 1 {
                    format!("Eliminar todo ({marked} marcados)")
                } else if title {
                    "Eliminar título y todo su contenido".to_owned()
                } else {
                    "Eliminar partida completa".to_owned()
                };
                let (takeoff_label, acu_label, specs_label) = if title && marked <= 1 {
                    ("Vaciar solo metrados del título", "Vaciar solo ACU del título", "Vaciar solo especificaciones (ET)")
                } else {
                    ("Eliminar solo metrados", "Eliminar solo ACU (insumos y subpartidas)", "Eliminar solo especificaciones (ET)")
                };
                menu.item(act_keys(&budget, &id, full_label, "keys.delete", |this, id, w, cx| this.delete_rows(&id, w, cx)))
                    .separator()
                    .label("Limpiar sin borrar la estructura")
                    .item(act(&budget, &id, takeoff_label, |this, id, w, cx| {
                        this.clear_parts(&id, Parts { acu: false, takeoff: true, specs: false }, w, cx);
                    }))
                    .item(act(&budget, &id, acu_label, |this, id, w, cx| {
                        this.clear_parts(&id, Parts { acu: true, takeoff: false, specs: false }, w, cx);
                    }))
                    .item(act(&budget, &id, specs_label, |this, id, w, cx| {
                        this.clear_parts(&id, Parts { acu: false, takeoff: false, specs: true }, w, cx);
                    }))
            }
        })
    }
}
