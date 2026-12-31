//! Global cross-project clipboard & paste-options dialog.
//!
//! Copying extracts a self-contained [`ClipboardBundle`] directly from the in-memory
//! [`IndexedSnapshot`] (zero DB round-trips) and stores it in GPUI's global [`BudgetClipboard`],
//! so it survives switching between open project tabs, databases, and namespaces.
//!
//! Pasting runs `BudgetStore::paste_bundle` in one database transaction, either immediately with
//! [`PasteOptions::ALL`] (`Ctrl+V`) or via the interactive «Pegar con opciones» dialog
//! (`Ctrl+Shift+V` / context menu).

use std::sync::Arc;

use gpui_kit::{
    base::StyledExt,
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
    },
    prelude::FluentBuilder,
    *,
};
use metra_app::{errores::explain, on_tokio};
use metra_comun::RecordId;
use metra_presupuesto::{BudgetChange, BudgetItem, BudgetStore, ClipboardBundle, IndexedSnapshot, ItemKind, PasteOptions};

use crate::{Budget, hoja::actions::next_code};

/// Origin of a Cut (`Ctrl+X`) operation:
/// - Pasting inside the *same* project relocates records in-place (preserving `RecordId`s, ACUs,
///   takeoffs, specs, and Cronograma links).
/// - Pasting into a *different* project pastes the bundle and then deletes the cut items from
///   the source project (just like Copy+Paste, except the source items are removed).
#[derive(Clone)]
pub struct CutSource {
    pub project: RecordId,
    pub source_ctx: metra_app::proyecto::ProjectContext,
    /// Top-level roots to relocate or delete from source, in sheet order.
    pub ids: Vec<RecordId>,
}

/// Process-wide clipboard shared across all open project tabs.
pub struct BudgetClipboard {
    pub bundle: Arc<ClipboardBundle>,
    pub cut: Option<CutSource>,
    pub last_options: PasteOptions,
}

impl Global for BudgetClipboard {}

/// Where a pasted bundle is placed relative to the selected target row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastePlace {
    /// Below the selected row, at the same hierarchy level.
    Below,
    /// Above the selected row, at the same hierarchy level.
    Above,
    /// One level deeper, inside the selected title.
    Inside,
}

struct PasteDialog {
    budget: WeakEntity<Budget>,
    at: Option<RecordId>,
    target_is_title: bool,
    place: PastePlace,
    bundle: Arc<ClipboardBundle>,
    options: PasteOptions,
}

impl PasteDialog {
    fn toggle(&mut self, f: impl FnOnce(&mut PasteOptions), cx: &mut Context<Self>) {
        f(&mut self.options);
        cx.notify();
    }

    fn set_place(&mut self, place: PastePlace, cx: &mut Context<Self>) {
        self.place = place;
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = self.options;
        if cx.has_global::<BudgetClipboard>() {
            cx.global_mut::<BudgetClipboard>().last_options = options;
        }
        let at = self.at.clone();
        let place = self.place;
        let budget = self.budget.clone();
        window.close_dialog(cx);
        let _ = budget.update(cx, |this, cx| {
            this.paste_bundle_at(at.as_ref(), place, options, cx);
        });
    }
}

impl Render for PasteDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().muted;
        let scope_label = self
            .bundle
            .source_scope
            .as_ref()
            .map(|s| format!(" ({}/{})", s.namespace(), s.database()))
            .unwrap_or_default();
        let summary = format!(
            "Origen: {}{} · {} raíz(ces), {} ítem(s), {} insumo(s), {} subpartida(s)",
            self.bundle.source_project,
            scope_label,
            self.bundle.root_count(),
            self.bundle.total_nodes(),
            self.bundle.inputs.len(),
            self.bundle.subitems.len()
        );
        let has_children = self.bundle.has_titles_with_children();
        let opts = self.options;
        let place = self.place;
        let has_target = self.at.is_some();
        let target_is_title = self.target_is_title;

        div()
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(summary),
            )
            .when(has_target, |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(div().text_xs().font_medium().text_color(muted).child("Ubicación al pegar"))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Button::new("paste-place-below")
                                        .xsmall()
                                        .label("Al pie (mismo nivel)")
                                        .when(place == PastePlace::Below, |b| b.primary())
                                        .when(place != PastePlace::Below, |b| b.outline())
                                        .on_click(cx.listener(|this, _, _, cx| this.set_place(PastePlace::Below, cx))),
                                )
                                .child(
                                    Button::new("paste-place-above")
                                        .xsmall()
                                        .label("Encima (mismo nivel)")
                                        .when(place == PastePlace::Above, |b| b.primary())
                                        .when(place != PastePlace::Above, |b| b.outline())
                                        .on_click(cx.listener(|this, _, _, cx| this.set_place(PastePlace::Above, cx))),
                                )
                                .when(target_is_title, |row| {
                                    row.child(
                                        Button::new("paste-place-inside")
                                            .xsmall()
                                            .label("Dentro (nivel inferior)")
                                            .when(place == PastePlace::Inside, |b| b.primary())
                                            .when(place != PastePlace::Inside, |b| b.outline())
                                            .on_click(cx.listener(|this, _, _, cx| this.set_place(PastePlace::Inside, cx))),
                                    )
                                }),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(div().text_xs().font_medium().text_color(muted).child("Contenido a pegar"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("paste-preset-all")
                                    .outline()
                                    .xsmall()
                                    .label("Todo")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.options = PasteOptions::ALL;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("paste-preset-no-takeoff")
                                    .outline()
                                    .xsmall()
                                    .label("Sin metrados")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.options = PasteOptions { takeoff: false, ..PasteOptions::ALL };
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("paste-preset-structure")
                                    .outline()
                                    .xsmall()
                                    .label("Solo estructura")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.options = PasteOptions {
                                            children: true,
                                            yields: false,
                                            acu_inputs: false,
                                            subitems: false,
                                            takeoff: false,
                                            specs: false,
                                            overwrite_prices: false,
                                        };
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(has_children, |col| {
                        col.child(
                            Checkbox::new("paste-opt-children")
                                .checked(opts.children)
                                .label("Incluir hijos (subtítulos y partidas del título)")
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.toggle(|o| o.children = *checked, cx);
                                })),
                        )
                    })
                    .child(
                        Checkbox::new("paste-opt-yields")
                            .checked(opts.yields)
                            .label("Rendimientos y jornada (h/día)")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.yields = *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("paste-opt-acu")
                            .checked(opts.acu_inputs)
                            .label("ACU e insumos")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.acu_inputs = *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("paste-opt-subitems")
                            .checked(opts.subitems)
                            .label("Subpartidas (con sus ACU e insumos)")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.subitems = *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("paste-opt-takeoff")
                            .checked(opts.takeoff)
                            .label("Metrados y acero")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.takeoff = *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("paste-opt-specs")
                            .checked(opts.specs)
                            .label("Especificaciones técnicas")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.specs = *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("paste-opt-prices")
                            .checked(opts.overwrite_prices)
                            .label("Sobrescribir precios de insumos existentes en destino")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.toggle(|o| o.overwrite_prices = *checked, cx);
                            })),
                    ),
            )
    }
}

impl Budget {
    /// Whether the process-wide cross-project clipboard holds copied or cut rows.
    pub(crate) fn has_clipboard(&self, cx: &App) -> bool {
        cx.try_global::<BudgetClipboard>().is_some()
    }

    /// Whether the clipboard currently holds a Cut (`Ctrl+X`) originating from *this* project.
    pub(crate) fn is_cut_in_this_project(&self, cx: &App) -> bool {
        cx.try_global::<BudgetClipboard>().and_then(|c| c.cut.as_ref()).is_some_and(|cut| {
            cut.project == self.snapshot.project && cut.source_ctx.repository.scope() == self.ctx.repository.scope()
        })
    }

    /// True if `item` (or any of its ancestors) is currently cut in this project.
    pub(crate) fn is_row_cut(&self, item: &BudgetItem, cx: &App) -> bool {
        let Some(cut) = cx.try_global::<BudgetClipboard>().and_then(|c| c.cut.as_ref()) else {
            return false;
        };
        if cut.project != self.snapshot.project || cut.source_ctx.repository.scope() != self.ctx.repository.scope() {
            return false;
        }
        cut.ids.iter().any(|root_id| {
            if root_id == &item.id {
                return true;
            }
            self.snapshot.item(root_id).is_some_and(|root| {
                item.code.len() > root.code.len()
                    && item.code.starts_with(&root.code)
                    && item.code.as_bytes().get(root.code.len()) == Some(&b'.')
            })
        })
    }

    /// Cancels an active Cut operation without modifying the budget.
    pub(crate) fn cancel_cut(&mut self, cx: &mut Context<Self>) {
        if self.is_cut_in_this_project(cx) {
            cx.remove_global::<BudgetClipboard>();
            self.status.say("Corte cancelado");
            cx.notify();
        }
    }

    /// Cuts the active row (or all marked rows) so the user can choose where to paste/move them:
    /// Above (same level), Below (same level), or Inside a title (lower level).
    pub(crate) fn cut_item(&mut self, id: RecordId, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let raw_ids: Vec<RecordId> = if self.sheet.marked.len() > 1 && self.sheet.marked.contains(&id) {
            self.snapshot.items.iter().filter(|row| self.sheet.marked.contains(&row.id)).map(|row| row.id.clone()).collect()
        } else {
            vec![id]
        };
        // Keep only top-level roots (skip rows whose ancestor is also selected) and exclude subitems.
        let mut root_ids: Vec<RecordId> = Vec::with_capacity(raw_ids.len());
        let mut root_codes: Vec<&str> = Vec::with_capacity(raw_ids.len());
        for rid in &raw_ids {
            let Some(row) = self.snapshot.item(rid).filter(|r| !r.is_subitem()) else {
                continue;
            };
            let covered = root_codes.iter().any(|p| row.code.len() > p.len() && row.code.starts_with(p) && row.code.as_bytes().get(p.len()) == Some(&b'.'));
            if !covered {
                root_ids.push(row.id.clone());
                root_codes.push(&row.code);
            }
        }
        if root_ids.is_empty() {
            return;
        }
        let Some(bundle) = ClipboardBundle::from_snapshot(
            &self.snapshot,
            &root_ids,
            self.project_name.to_string(),
            self.ctx.repository.scope().cloned(),
        ) else {
            return;
        };
        let roots = root_ids.len();
        let total = bundle.total_nodes();
        let last_options = cx.try_global::<BudgetClipboard>().map(|c| c.last_options).unwrap_or(PasteOptions::ALL);
        cx.set_global(BudgetClipboard {
            bundle: Arc::new(bundle),
            cut: Some(CutSource {
                project: self.snapshot.project.clone(),
                source_ctx: self.ctx.clone(),
                ids: root_ids,
            }),
            last_options,
        });
        if roots == 1 && total == 1 {
            self.status.say("Cortado: 1 elemento. Elige dónde pegar (Encima, Al pie o Dentro) o pulsa Esc para cancelar.");
        } else {
            self.status.say(format!("Cortado: {roots} raíz(ces) ({total} elementos). Elige dónde pegar o pulsa Esc para cancelar."));
        }
        cx.notify();
    }

    /// Copies the active row (or all marked rows when multiple are marked) into the global
    /// cross-project clipboard with zero DB round-trips.
    pub(crate) fn copy_item(&mut self, id: RecordId, cx: &mut Context<Self>) {
        let ids: Vec<RecordId> = if self.sheet.marked.len() > 1 && self.sheet.marked.contains(&id) {
            self.snapshot.items.iter().filter(|item| self.sheet.marked.contains(&item.id)).map(|item| item.id.clone()).collect()
        } else {
            vec![id]
        };
        let Some(bundle) = ClipboardBundle::from_snapshot(
            &self.snapshot,
            &ids,
            self.project_name.to_string(),
            self.ctx.repository.scope().cloned(),
        ) else {
            return;
        };
        let roots = bundle.root_count();
        let total = bundle.total_nodes();
        let last_options = cx.try_global::<BudgetClipboard>().map(|c| c.last_options).unwrap_or(PasteOptions::ALL);
        cx.set_global(BudgetClipboard { bundle: Arc::new(bundle), cut: None, last_options });
        if roots == 1 && total == 1 {
            self.status.say(format!("Copiado: 1 elemento de {}", self.project_name));
        } else {
            self.status.say(format!("Copiado: {roots} raíz(ces) ({total} elementos) de {}", self.project_name));
        }
        cx.notify();
    }

    /// Fast paste: if the clipboard holds a Cut from *this* project, relocates those rows in-place
    /// (preserving IDs and Cronograma links); otherwise pastes the copied bundle with `PasteOptions::ALL`.
    pub(crate) fn paste_new(&mut self, at: Option<&RecordId>, place: PastePlace, cx: &mut Context<Self>) {
        if self.is_cut_in_this_project(cx) {
            self.move_cut_to(at, place, cx);
        } else {
            self.paste_bundle_at(at, place, PasteOptions::ALL, cx);
        }
    }

    /// Relocates the cut rows inside this project to `place` relative to `at`, preserving every
    /// `RecordId` (so ACUs, takeoffs, specs and Cronograma links remain intact).
    pub(crate) fn move_cut_to(&mut self, at: Option<&RecordId>, place: PastePlace, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(cut_ids) = cx.try_global::<BudgetClipboard>().and_then(|c| c.cut.as_ref()).map(|c| c.ids.clone()) else {
            return;
        };
        if cut_ids.is_empty() {
            return;
        }
        // Reject pasting onto one of the cut items or inside any cut title.
        if let Some(target_row) = at.and_then(|id| self.snapshot.item(id)) {
            for root_id in &cut_ids {
                if root_id == &target_row.id {
                    self.status.say_error("No puedes pegar un elemento sobre sí mismo.");
                    cx.notify();
                    return;
                }
                if let Some(root) = self.snapshot.item(root_id)
                    && target_row.code.len() > root.code.len()
                    && target_row.code.starts_with(&root.code)
                    && target_row.code.as_bytes().get(root.code.len()) == Some(&b'.')
                {
                    self.status.say_error("No puedes mover un título dentro de sí mismo.");
                    cx.notify();
                    return;
                }
            }
            if place == PastePlace::Inside && target_row.is_title() {
                self.sheet.unfold(&target_row.id);
            }
        }

        let target_id = at.cloned();
        let mut snap = (*self.snapshot).clone();
        let ctx = self.ctx.clone();
        let count = cut_ids.len();
        self.status.busy = true;
        self.status.error = false;
        self.status.message = format!("Moviendo {count} elemento(s)…").into();
        cx.notify();

        let worker = ctx.runtime.clone();
        let moved_first = cut_ids.first().cloned();
        cx.spawn(async move |this, cx| {
            let result: Result<IndexedSnapshot, (Option<IndexedSnapshot>, metra_comun::DbError)> = on_tokio(&worker, async move {
                let mut current_target = target_id;
                let mut current_place = place;
                let mut moved_any = false;
                for root_id in &cut_ids {
                    let Some(src) = snap.sheet.items.iter().find(|it| &it.id == root_id) else {
                        continue;
                    };
                    let Some(new_code) = compute_relocate_code(&snap.sheet.items, src, current_target.as_ref(), current_place) else {
                        return Err((moved_any.then(|| IndexedSnapshot::new(snap)), metra_comun::rule::Rule::LevelFull.into()));
                    };
                    if new_code != src.code {
                        let change = BudgetChange::SaveItem {
                            id: Some(src.id.clone()),
                            parent: None,
                            kind: if src.is_title() { ItemKind::Title } else { ItemKind::Item },
                            code: Some(new_code),
                            name: src.item.clone(),
                            unit: src.unit.clone(),
                            productivity: src.productivity.get(),
                        };
                        snap = match ctx
                            .renewing(|| {
                                let repo = ctx.repository.clone();
                                let c = change.clone();
                                async move { repo.apply_all(vec![c]).await }
                            })
                            .await
                        {
                            Ok(next) => {
                                moved_any = true;
                                next
                            }
                            Err(err) => return Err((moved_any.then(|| IndexedSnapshot::new(snap)), err)),
                        };
                    }
                    // Subsequent cut roots land right below the previous relocated root.
                    current_target = Some(root_id.clone());
                    current_place = PastePlace::Below;
                }
                Ok(IndexedSnapshot::new(snap))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok(indexed) => {
                        cx.remove_global::<BudgetClipboard>();
                        state.set_snapshot(indexed, cx);
                        if let Some(first) = moved_first {
                            state.sheet.selected = Some(first);
                            state.sheet.marked.clear();
                        }
                        state.status.say(format!("Movido: {count} elemento(s)"));
                    }
                    Err((partial, error)) => {
                        if let Some(indexed) = partial {
                            cx.remove_global::<BudgetClipboard>();
                            state.set_snapshot(indexed, cx);
                        }
                        tracing::warn!("move cut items failed: {error}");
                        state.status.say_error(explain(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the interactive «Pegar con opciones» dialog for pasting from the global clipboard.
    pub(crate) fn open_paste_dialog(&mut self, at: Option<RecordId>, place: PastePlace, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(clip) = cx.try_global::<BudgetClipboard>() else {
            return;
        };
        let target_is_title = at.as_ref().and_then(|id| self.snapshot.item(id)).is_some_and(|row| row.is_title());
        let place = if place == PastePlace::Inside && !target_is_title { PastePlace::Below } else { place };
        let bundle = clip.bundle.clone();
        let options = clip.last_options;
        let budget = cx.entity().downgrade();
        let dialog = cx.new(|_| PasteDialog { budget, at, target_is_title, place, bundle, options });
        let confirm_dialog = dialog.clone();
        window.open_dialog(cx, move |modal, _, _| {
            let confirm_dialog = confirm_dialog.clone();
            let footer = DialogFooter::new()
                .child(Button::new("paste-cancel").ghost().label("Cancelar").on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }))
                .child(Button::new("paste-confirm").primary().label("Pegar").on_click(move |_, window, cx| {
                    confirm_dialog.update(cx, |this, cx| this.confirm(window, cx));
                }));
            modal.title("Pegar con opciones").w(px(480.)).child(dialog.clone()).footer(footer)
        });
    }

    /// Executes `BudgetStore::paste_bundle` asynchronously on Tokio with automatic session renewal.
    pub(crate) fn paste_bundle_at(&mut self, at: Option<&RecordId>, place: PastePlace, options: PasteOptions, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some((bundle, cross_cut)) = cx.try_global::<BudgetClipboard>().map(|c| {
            let cross = c.cut.as_ref().filter(|cut| cut.project != self.snapshot.project || cut.source_ctx.repository.scope() != self.ctx.repository.scope()).cloned();
            (c.bundle.clone(), cross)
        }) else {
            return;
        };
        let (parent, code) = match at.and_then(|id| self.snapshot.item(id)) {
            Some(row) if place == PastePlace::Inside && row.is_title() => {
                self.sheet.unfold(&row.id);
                (Some(row.id.clone()), self.free_code(Some(row)))
            }
            Some(row) if place == PastePlace::Above => (row.parent.clone(), Some(row.code.clone())),
            Some(row) => (row.parent.clone(), next_code(&row.code)),
            None => (None, self.free_code(None)),
        };
        let Some(code) = code else {
            self.status.say_error("El nivel ya alcanzó el máximo de 99 elementos.");
            cx.notify();
            return;
        };

        let ctx = self.ctx.clone();
        let count = if options.children { bundle.total_nodes() } else { bundle.root_count() };
        self.status.busy = true;
        self.status.error = false;
        self.status.message = format!("Pegando {count} elemento(s)…").into();
        cx.notify();

        let worker = ctx.runtime.clone();
        let was_cross_cut = cross_cut.is_some();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&worker, async move {
                let snap = ctx.renewing(|| async { ctx.repository.paste_bundle(&bundle, parent.clone(), &code, options).await }).await?;
                // Cross-project Cut: remove the cut items from the source project after pasting succeeds.
                let cross_cut_err = if let Some(cut) = cross_cut {
                    let changes: Vec<BudgetChange> = cut.ids.into_iter().rev().map(BudgetChange::DeleteItem).collect();
                    cut.source_ctx
                        .renewing(|| {
                            let repo = cut.source_ctx.repository.clone();
                            let c = changes.clone();
                            async move { repo.apply_all(c).await }
                        })
                        .await
                        .err()
                } else {
                    None
                };
                Ok::<_, metra_comun::DbError>((IndexedSnapshot::new(snap), cross_cut_err))
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                state.status.busy = false;
                match result {
                    Ok((indexed, cross_cut_err)) => {
                        state.set_snapshot(indexed, cx);
                        state.sheet.marked.clear();
                        if let Some(err) = cross_cut_err {
                            tracing::warn!("cross-project cut source cleanup failed: {err}");
                            state.status.say_error(format!("Pegado en destino, pero no se pudo quitar del origen: {}", explain(&err)));
                        } else {
                            if was_cross_cut {
                                cx.remove_global::<BudgetClipboard>();
                            }
                            state.status.say(if was_cross_cut {
                                format!("Movido desde otro proyecto: {count} elemento(s)")
                            } else {
                                format!("Pegado: {count} elemento(s)")
                            });
                        }
                    }
                    Err(error) => {
                        tracing::warn!("paste bundle failed: {error}");
                        state.status.say_error(explain(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Computes the exact target code for `SaveItem` when relocating `src` to `place` relative to
/// `target_id`. Accounts for closing the source gap shifting later siblings up by 1 when `src` and
/// `target` share the same parent and `src` comes before `target`.
fn compute_relocate_code(items: &[BudgetItem], src: &BudgetItem, target_id: Option<&RecordId>, place: PastePlace) -> Option<String> {
    let free_under = |parent: Option<&BudgetItem>| -> Option<String> {
        let prefix = parent.map(|p| format!("{}.", p.code)).unwrap_or_default();
        let pid = parent.map(|p| &p.id);
        let used: Vec<u8> = items
            .iter()
            .filter(|it| it.parent.as_ref() == pid && !it.is_subitem())
            .filter_map(|it| it.code.rsplit('.').next()?.parse().ok())
            .collect();
        let last = used.iter().copied().max().unwrap_or(0);
        let next = if last < 99 { Some(last + 1) } else { (1..=99).find(|n| !used.contains(n)) };
        next.map(|n| format!("{prefix}{n:02}"))
    };
    let Some(target) = target_id.and_then(|id| items.iter().find(|it| &it.id == id)) else {
        return free_under(None);
    };
    if place == PastePlace::Inside && target.is_title() {
        return free_under(Some(target));
    }
    let same_parent = src.parent == target.parent;
    let src_before_target = same_parent && src.code < target.code;
    match (place, src_before_target) {
        (PastePlace::Above, false) => Some(target.code.clone()),
        (PastePlace::Below, false) => next_code(&target.code),
        // After closing the source gap, `target` shifts down by 1; placing at `target_num - 1` lands
        // above `target`, and placing at `target_num` lands right below `target`.
        (PastePlace::Above, true) => {
            let (prefix, last) = target.code.rsplit_once('.').map_or(("", target.code.as_str()), |(p, l)| (p, l));
            let prev = last.parse::<u8>().ok()?.checked_sub(1)?.max(1);
            Some(if prefix.is_empty() { format!("{prev:02}") } else { format!("{prefix}.{prev:02}") })
        }
        (PastePlace::Below, true) => Some(target.code.clone()),
        (PastePlace::Inside, _) => next_code(&target.code),
    }
}
