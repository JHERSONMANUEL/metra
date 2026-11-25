//! Reads from other projects, made only when the screen asks for them: catalog names for what
//! is typed (searched in the database through its indexes, after a short pause in typing), and
//! the analyses to copy while an empty ACU is on screen. Opening a budget reads that project
//! alone, however many projects or names the database holds.

use std::time::Duration;

use gpui_kit::*;
use metra_core::comun::RecordId;
use metra_core::presupuesto::{CatalogKind, CopySource};

use metra_app::on_tokio;

use super::{Budget, Edit, Module, Tab};

/// Typing faster than this asks once, for the last text.
const PAUSE: Duration = Duration::from_millis(90);

/// The analyses offered to the empty ACU of `item`; `sources` is `None` while being read.
pub(super) struct CopySources {
    pub item: RecordId,
    pub sources: Option<Vec<CopySource>>,
}

impl Budget {
    /// The catalog and the text a suggestion list on screen needs, if any: the description of a
    /// new or edited partida, of a new subpartida copied from the database (until its start is
    /// picked), or the input named in the ACU's add row (its subpartidas are this project's).
    fn wanted_names(&self, cx: &App) -> Option<(CatalogKind, String)> {
        let (kind, field) = if let Some(editor) = &self.editor {
            match &editor.kind {
                Edit::Item { kind: metra_core::presupuesto::ItemKind::Item, .. } => {}
                Edit::Item { id: None, kind: metra_core::presupuesto::ItemKind::Subitem, .. } if self.subitems_from_database() => {}
                _ => return None,
            }
            (CatalogKind::Items, editor.field("budget.description")?)
        } else {
            let form = self.acu.form.as_ref().filter(|_| self.acu.adding && !self.adding_sub())?;
            if form.input.is_some() {
                return None;
            }
            (CatalogKind::Inputs, &form.name)
        };
        let value = field.read(cx).value();
        metra_core::presupuesto::search::asks_catalog(&value).then(|| (kind, value.trim().to_owned()))
    }

    /// Called on render: when the text a list needs changed, asks the database for it after a
    /// pause. While waiting, the names found last are ranked with what is typed now.
    pub(super) fn ensure_catalog(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted_names(cx);
        if wanted == self.catalog_asked {
            return;
        }
        self.catalog_asked = wanted.clone();
        let Some((kind, typed)) = wanted else {
            return;
        };
        let repository = self.ctx.repository.clone();
        let runtime = self.ctx.runtime.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let asked = (kind, typed.clone());
            let still = |state: &Self| state.catalog_asked.as_ref() == Some(&asked);
            if !this.read_with(cx, |state, _| still(state)).unwrap_or(false) {
                return;
            }
            let result = on_tokio(&runtime, async move { repository.search_catalog(kind, &typed).await }).await;
            let _ = this.update(cx, |state, cx| {
                // A failed search offers nothing new; typing on asks again.
                if let (true, Ok(found)) = (still(state), result) {
                    state.catalog = found;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Called on render: asks for the analyses to copy once per partida whose ACU is empty and
    /// on screen. Any other partida, or one with rows, reads nothing.
    pub(super) fn ensure_copy_sources(&mut self, cx: &mut Context<Self>) {
        if self.module != Module::Items || self.detail.tab != Tab::Acu || self.acu.adding || self.locked() {
            return;
        }
        let Some(item) = self.current_item().filter(|item| !item.is_title()) else {
            return;
        };
        if self.acu.copy_sources.as_ref().is_some_and(|known| known.item == item.id) || self.snapshot.acu_rows(&item.id).next().is_some() || self.snapshot.sub_rows(&item.id).next().is_some() {
            return;
        }
        let id = item.id.clone();
        self.acu.copy_sources = Some(CopySources { item: id.clone(), sources: None });
        let repository = self.ctx.repository.clone();
        let runtime = self.ctx.runtime.clone();
        cx.spawn(async move |this, cx| {
            let asked = id.clone();
            let result = on_tokio(&runtime, async move { repository.copy_sources(&asked).await }).await;
            let _ = this.update(cx, |state, cx| {
                // Only if still the one asked for: moving on meanwhile asked for another.
                if let Some(known) = state.acu.copy_sources.as_mut().filter(|known| known.item == id) {
                    // A failed read offers nothing; the ACU can still be written by hand.
                    known.sources = Some(result.unwrap_or_default());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Called on render: the other projects with gastos generales, read once each time the tab
    /// opens (an indexed count by project).
    pub(super) fn ensure_overhead_sources(&mut self, cx: &mut Context<Self>) {
        if self.module != Module::Overheads || self.overheads.sources.is_some() || self.read_only() {
            return;
        }
        self.overheads.sources = Some(None);
        let repository = self.ctx.repository.clone();
        let runtime = self.ctx.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { repository.overhead_sources().await }).await;
            let _ = this.update(cx, |state, cx| {
                if matches!(state.overheads.sources, Some(None)) {
                    // A failed read offers nothing to copy; the rows can still be written.
                    state.overheads.sources = Some(Some(result.unwrap_or_default()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The analyses read for `item`, if they are the ones on screen.
    pub(super) fn copy_sources_of(&self, item: &RecordId) -> &[CopySource] {
        self.acu.copy_sources.as_ref().filter(|known| known.item == *item).and_then(|known| known.sources.as_deref()).unwrap_or_default()
    }

    /// A refresh asks again for what is on screen.
    pub(super) fn forget_lookups(&mut self) {
        self.catalog_asked = None;
        self.acu.copy_sources = None;
        // The catalogs may have renamed, joined or dropped indices: read again when next shown.
        self.formula.indices = None;
        if self.formula.page.as_ref().is_none_or(|view| view.pending.is_none() && view.renaming.is_none()) {
            self.formula.page = None;
        }
    }
}
