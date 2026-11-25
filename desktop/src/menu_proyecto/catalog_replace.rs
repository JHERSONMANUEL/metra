//! «Reemplazar…» in Catálogos (inputs, partidas, units): the marked entries are replaced by the
//! one typed and picked, in every project of the database (`CatalogChange::Replace`).

use bix_core::comun::RecordId;
use bix_core::menu_proyecto::{CatalogChange, CatalogEntry, Usage};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    *,
};
use rust_i18n::t;

use crate::comun::{estilo::table::record_id, on_tokio};
use crate::conexion::error::SessionError;
use crate::inicio::Home;

/// The most entries offered for what is typed.
const OFFERED: usize = 8;

/// The entries that leave and the search for the one that stays.
pub(crate) struct Replacing {
    from: Vec<CatalogEntry>,
    search: Entity<InputState>,
    found: Vec<CatalogEntry>,
    _typed: Subscription,
}

impl Home {
    /// Opens the panel for `id` (and the rows marked with it).
    pub(super) fn open_replace(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.catalogs.list.replaceable() {
            return;
        }
        let ids = self.catalogs.marks.with(id);
        let from: Vec<CatalogEntry> = self.catalogs.rows.iter().filter(|row| ids.contains(&row.id)).cloned().collect();
        if from.is_empty() {
            return;
        }
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("catalogs.replace_hint")));
        let typed = cx.subscribe_in(&search, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.find_replacement(cx);
            }
        });
        search.update(cx, |search, cx| search.focus(window, cx));
        self.catalogs.close_form();
        self.catalogs.replace = Some(Replacing { from, search, found: Vec::new(), _typed: typed });
        cx.notify();
    }

    /// Reads the entries named like what is typed (not the ones that leave).
    fn find_replacement(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(replace)) = (self.session.clone(), &self.catalogs.replace) else { return };
        let typed = replace.search.read(cx).value().trim().to_string();
        if typed.is_empty() {
            if let Some(replace) = &mut self.catalogs.replace {
                replace.found.clear();
            }
            cx.notify();
            return;
        }
        let list = self.catalogs.list;
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let asked = typed.clone();
            let result = on_tokio(&runtime, async move { session.renewing(|| async { session.catalog(list, &typed, Usage::All).await.map_err(SessionError::from) }).await }).await;
            let _ = this.update(cx, |state, cx| {
                let Some(replace) = &mut state.catalogs.replace else { return };
                // Only the answer for what is typed now.
                if replace.search.read(cx).value().trim() != asked || state.catalogs.list != list {
                    return;
                }
                // A failed read offers nothing: never the entries of what was typed before.
                replace.found = match result {
                    Ok((rows, _)) => rows.into_iter().filter(|row| !replace.from.iter().any(|from| from.id == row.id)).take(OFFERED).collect(),
                    Err(error) => {
                        tracing::warn!("replacement not read: {error}");
                        Vec::new()
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_replacement(&mut self, to: CatalogEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(replace) = &self.catalogs.replace else { return };
        let names = replace.from.iter().map(|entry| format!("«{}»", entry.name)).collect::<Vec<_>>().join(", ");
        let uses: u32 = replace.from.iter().map(|entry| entry.uses).sum();
        let change = CatalogChange::Replace { list: self.catalogs.list, from: replace.from.iter().map(|entry| entry.id.clone()).collect(), to: to.id };
        let description = t!("catalogs.replace_confirm", from = names, to = to.name, uses = uses).to_string();
        self.confirm_replace(change, description, window, cx);
    }

    /// The panel above the list while replacing.
    pub(super) fn replace_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let replace = self.catalogs.replace.as_ref()?;
        let theme = cx.theme();
        let names = replace.from.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>().join(", ");
        let offers = replace.found.iter().map(|entry| {
            let to = entry.clone();
            Button::new(record_id("replace-to", &entry.id))
                .ghost()
                .small()
                .icon(IconName::Replace)
                .label(format!("{} · {}", entry.name, entry.a))
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| this.pick_replacement(to.clone(), window, cx)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(theme.border)
                .rounded_md()
                .child(div().text_sm().font_semibold().truncate().child(t!("catalogs.replace_by", from = names)))
                .child(div().flex().gap_2().child(div().flex_1().child(Input::new(&replace.search))).child(Button::new("replace-cancel").outline().label(t!("catalogs.cancel")).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.catalogs.replace = None;
                        cx.notify();
                    },
                ))))
                .child(div().flex().flex_col().items_start().children(offers)),
        )
    }
}
