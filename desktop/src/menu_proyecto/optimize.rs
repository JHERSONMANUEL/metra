//! «Parecidos» inside Catálogos: entries written twice, grouped. The user picks the one that
//! stays and the others are replaced by it in every project. Inputs, partidas and units.

use bix_core::menu_proyecto::{CatalogChange, CatalogEntry, CatalogList};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        checkbox::Checkbox,
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;
use std::rc::Rc;

use crate::comun::{
    estilo::{scroll::scrolled, table::record_id},
    on_tokio,
};
use crate::conexion::error::SessionError;
use crate::inicio::Home;

/// A line of the groups: a group's heading, or an entry of a group.
#[derive(Clone, Copy)]
enum Line {
    Group(usize),
    Entry(usize, usize),
}

/// The groups the «Parecidos» tab keeps while the list is open (let go when it closes).
pub(crate) struct Optimize {
    pub(super) list: CatalogList,
    groups: Vec<Vec<CatalogEntry>>,
    /// The entry that stays, per group.
    keep: Vec<usize>,
    lines: Rc<[Line]>,
    scroll: UniformListScrollHandle,
}

impl Default for Optimize {
    fn default() -> Self {
        Self { list: CatalogList::Inputs, groups: Vec::new(), keep: Vec::new(), lines: Rc::from([]), scroll: UniformListScrollHandle::new() }
    }
}

impl Optimize {
    pub(crate) fn let_go(&mut self) {
        let list = self.list;
        *self = Self { list, ..Self::default() };
    }

    fn set_groups(&mut self, groups: Vec<Vec<CatalogEntry>>) {
        self.keep = vec![0; groups.len()];
        self.lines = groups.iter().enumerate().flat_map(|(g, group)| std::iter::once(Line::Group(g)).chain((0..group.len()).map(move |at| Line::Entry(g, at)))).collect();
        self.groups = groups;
    }
}

impl Home {
    /// Reads the groups of parecidos of the list open in Catálogos.
    pub(crate) fn load_similar_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let list = self.optimize.list;
        self.begin(t!("optimize.loading"), cx);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.renewing(|| async { session.similar_catalog(list).await.map_err(SessionError::from) }).await }).await;
            let _ = this.update(cx, |state, cx| {
                state.busy = false;
                let keep = std::mem::take(&mut state.catalogs.keep_message);
                // A slow answer for a view the user already left is dropped.
                if state.optimize.list != list || !state.catalogs.similar {
                    return;
                }
                match result {
                    Ok(groups) => {
                        if !keep {
                            state.message = t!("optimize.found_similar", count = groups.len()).into();
                            state.error = false;
                        }
                        state.optimize.set_groups(groups);
                    }
                    Err(error) => {
                        tracing::warn!("similar not read: {error}");
                        state.error = true;
                        state.message = error.into();
                        state.optimize.set_groups(Vec::new());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn unify(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entries) = self.optimize.groups.get(group) else { return };
        let keep = self.optimize.keep[group];
        let to = entries[keep].clone();
        let from: Vec<&CatalogEntry> = entries.iter().enumerate().filter(|(at, _)| *at != keep).map(|(_, entry)| entry).collect();
        let names = from.iter().map(|entry| format!("«{}»", entry.name)).collect::<Vec<_>>().join(", ");
        let uses: u32 = from.iter().map(|entry| entry.uses).sum();
        let change = CatalogChange::Replace { list: self.optimize.list, from: from.iter().map(|entry| entry.id.clone()).collect(), to: to.id };
        let description = t!("catalogs.replace_confirm", from = names, to = to.name, uses = uses).to_string();
        self.confirm_replace(change, description, window, cx);
    }

    /// Asks before a replace reaches every project, then does it.
    pub(super) fn confirm_replace(&mut self, change: CatalogChange, description: String, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (weak, change) = (weak.clone(), change.clone());
            dialog.title(t!("catalogs.replace_confirm_title")).description(description.clone()).confirm().ok_text(t!("catalogs.replace_go")).ok_variant(ButtonVariant::Danger).on_ok(move |_, _, cx| {
                let change = change.clone();
                let _ = weak.update(cx, |state, cx| state.change_catalog(change, |left| t!("catalogs.replaced", count = left).to_string(), cx));
                true
            })
        });
    }

    /// The groups of parecidos, drawn in place of the rows of Catálogos.
    pub(super) fn similar_panel(&self, cx: &mut Context<Self>) -> Div {
        let editable = !self.busy && self.session.as_ref().is_some_and(|session| session.may_edit_catalogs());
        let count = self.optimize.lines.len();
        let muted = cx.theme().muted_foreground;
        let bar = div().flex().items_center().gap_2().child(div().flex_1().text_xs().text_color(muted).child(t!("optimize.similar_hint")));
        let list =
            uniform_list("optimize-similar-rows", count, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| range.map(|at| this.similar_line(at, editable, cx)).collect::<Vec<_>>()));
        let list = scrolled(div().flex_1().min_h_0(), list, &self.optimize.scroll);
        let table = div().flex().flex_col().flex_1().min_h_0().border_1().border_color(cx.theme().border).rounded_md().overflow_hidden().child(list);
        let empty = (count == 0 && !self.busy).then(|| div().text_xs().text_color(muted).child(t!("optimize.empty_similar")));
        div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_3().child(bar).child(table).children(empty)
    }

    fn similar_line(&self, at: usize, editable: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let line = |id: ElementId| div().id(id).w_full().h(crate::comun::estilo::medidas::LIST_ROW).flex().items_center().gap_3().px_3().border_b_1().border_color(theme.border).text_sm();
        let cells = |entry: &CatalogEntry| [entry.a.clone(), entry.b.clone()].into_iter().map(|text| div().w_32().flex_none().truncate().child(text)).collect::<Vec<_>>();
        match self.optimize.lines[at] {
            Line::Group(g) => {
                let entries = &self.optimize.groups[g];
                let keep = &entries[self.optimize.keep[g]];
                line(ElementId::NamedInteger("optimize-group".into(), g as u64))
                    .bg(theme.muted)
                    .font_semibold()
                    .child(div().flex_1().child(t!("optimize.group", count = entries.len())))
                    .child(
                        Button::new(("optimize-unify", g))
                            .primary()
                            .xsmall()
                            .icon(IconName::Replace)
                            .label(t!("optimize.unify", name = keep.name.clone()))
                            .disabled(!editable)
                            .on_click(cx.listener(move |this, _, window, cx| this.unify(g, window, cx))),
                    )
                    .into_any_element()
            }
            Line::Entry(g, at) => {
                let entry = &self.optimize.groups[g][at];
                let kept = self.optimize.keep[g] == at;
                line(record_id("optimize-entry", &entry.id))
                    .cursor_pointer()
                    .when(kept, |line| line.text_color(theme.primary))
                    .child(Checkbox::new(record_id("optimize-keep", &entry.id)).checked(kept).on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.optimize.keep[g] = at;
                        cx.notify();
                    })))
                    .child(div().flex_1().min_w_0().truncate().child(entry.name.clone()))
                    .children(cells(entry))
                    .child(div().w_20().flex_none().flex().justify_end().child(entry.uses.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.optimize.keep[g] = at;
                        cx.notify();
                    }))
                    .into_any_element()
            }
        }
    }
}
