//! Modal «Reemplazar…» dialog for Catálogos (inputs, partidas, units).
//!
//! Supports two directions cleanly:
//! - **Keep target (default when 1 row is clicked):** keep the clicked entry as the canonical
//!   destination (`to`), search on demand (Enter / Buscar), check one or many entries (`from`)
//!   with checkboxes (across pages too), and merge & delete them in one atomic transaction.
//! - **Replace marked (default when multiple rows are marked, or toggled):** replace the marked
//!   entries (`from`) by a single searched destination (`to`).
//!
//! Uses `uniform_list` virtualization, unified `metra_ui::estilo::table` cells, `FxHashSet` O(1)
//! checkbox state, and drops completely when closed (zero retained memory in `Home`).

use std::sync::Arc;

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_presupuesto::CatalogStore;
use metra_presupuesto::catalogs::{CATALOG_PAGE, CatalogChange, CatalogEntry, CatalogList, Usage};
use metra_ui::form::{empty_pane, loading_state, pager, pager_button};
use rust_i18n::t;
use rustc_hash::FxHashSet;

use crate::comun::{
    estilo::{
        row::hoverable,
        scroll::scrolled,
        table::{cell, grid_row, header_cell, header_row, number_cell, record_id},
    },
    on_tokio,
};
use crate::conexion::server::ServerSession;
use crate::inicio::Home;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReplaceMode {
    /// Keep `anchors[0]` as destination (`to`); check multiple entries (`from`) to replace into it.
    KeepTarget,
    /// Replace all `anchors` (`from`) by one searched destination (`to`).
    ReplaceAnchors,
}

struct ReplaceDialog {
    home: WeakEntity<Home>,
    session: ServerSession,
    runtime: Arc<tokio::runtime::Runtime>,
    list: CatalogList,
    anchors: Vec<CatalogEntry>,
    anchor_ids: FxHashSet<RecordId>,
    mode: ReplaceMode,

    search: Entity<InputState>,
    rows: Vec<CatalogEntry>,
    page: usize,
    total: usize,
    more: bool,
    searching: bool,
    searched: bool,
    search_gen: u64,
    scroll: UniformListScrollHandle,

    /// Multi-selected entries (`from`) in `KeepTarget` mode, with O(1) membership.
    picked_ids: FxHashSet<RecordId>,
    picked_uses: rustc_hash::FxHashMap<RecordId, (String, u32)>,
    /// Single selected destination (`to`) in `ReplaceAnchors` mode.
    target: Option<CatalogEntry>,
}

impl ReplaceDialog {
    fn new(
        home: WeakEntity<Home>,
        session: ServerSession,
        runtime: Arc<tokio::runtime::Runtime>,
        list: CatalogList,
        anchors: Vec<CatalogEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode = if anchors.len() == 1 { ReplaceMode::KeepTarget } else { ReplaceMode::ReplaceAnchors };
        let anchor_ids: FxHashSet<RecordId> = anchors.iter().map(|e| e.id.clone()).collect();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("catalogs.replace_hint")));
        search.update(cx, |s, cx| s.focus(window, cx));
        Self {
            home,
            session,
            runtime,
            list,
            anchors,
            anchor_ids,
            mode,
            search,
            rows: Vec::new(),
            page: 0,
            total: 0,
            more: false,
            searching: false,
            searched: false,
            search_gen: 0,
            scroll: UniformListScrollHandle::new(),
            picked_ids: FxHashSet::default(),
            picked_uses: rustc_hash::FxHashMap::default(),
            target: None,
        }
    }

    fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        if self.anchors.len() != 1 {
            return;
        }
        self.mode = match self.mode {
            ReplaceMode::KeepTarget => ReplaceMode::ReplaceAnchors,
            ReplaceMode::ReplaceAnchors => ReplaceMode::KeepTarget,
        };
        self.picked_ids.clear();
        self.picked_uses.clear();
        self.target = None;
        cx.notify();
    }

    fn run_search(&mut self, page: usize, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).value().trim().to_string();
        self.search_gen = self.search_gen.wrapping_add(1);
        let generation = self.search_gen;
        self.searching = true;
        self.page = page;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();

        let session = self.session.clone();
        let runtime = self.runtime.clone();
        let list = self.list;
        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { session.call(|| session.catalog(list, &typed, Usage::All, page)).await }).await;
            let _ = this.update(cx, |state, cx| {
                // Drop stale responses if a newer search or page change was started.
                if state.search_gen != generation {
                    return;
                }
                state.searching = false;
                state.searched = true;
                match result {
                    Ok(loaded) => {
                        state.rows = loaded.rows.into_iter().filter(|row| !state.anchor_ids.contains(&row.id)).collect();
                        state.total = loaded.total.saturating_sub(state.anchor_ids.len());
                        state.page = loaded.page;
                        state.more = loaded.more;
                    }
                    Err(error) => {
                        tracing::warn!("replacement search failed: {error}");
                        state.rows.clear();
                        state.total = 0;
                        state.more = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else { return };
        match self.mode {
            ReplaceMode::KeepTarget => {
                if !self.picked_ids.remove(&row.id) {
                    self.picked_ids.insert(row.id.clone());
                    self.picked_uses.insert(row.id.clone(), (row.name.clone(), row.uses));
                } else {
                    self.picked_uses.remove(&row.id);
                }
            }
            ReplaceMode::ReplaceAnchors => {
                if self.target.as_ref().is_some_and(|t| t.id == row.id) {
                    self.target = None;
                } else {
                    self.target = Some(row.clone());
                }
            }
        }
        cx.notify();
    }

    fn select_all_page(&mut self, cx: &mut Context<Self>) {
        if self.mode != ReplaceMode::KeepTarget {
            return;
        }
        for row in &self.rows {
            self.picked_ids.insert(row.id.clone());
            self.picked_uses.insert(row.id.clone(), (row.name.clone(), row.uses));
        }
        cx.notify();
    }

    fn clear_picked(&mut self, cx: &mut Context<Self>) {
        self.picked_ids.clear();
        self.picked_uses.clear();
        self.target = None;
        cx.notify();
    }

    fn can_apply(&self) -> bool {
        !self.searching
            && match self.mode {
                ReplaceMode::KeepTarget => !self.picked_ids.is_empty(),
                ReplaceMode::ReplaceAnchors => self.target.is_some(),
            }
    }

    fn action_label(&self) -> String {
        match self.mode {
            ReplaceMode::KeepTarget => {
                if self.picked_ids.is_empty() {
                    t!("catalogs.replace_go").to_string()
                } else {
                    t!("catalogs.replace_apply_many", count = self.picked_ids.len()).to_string()
                }
            }
            ReplaceMode::ReplaceAnchors => t!("catalogs.replace_go").to_string(),
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (change, description) = match self.mode {
            ReplaceMode::KeepTarget => {
                if self.picked_ids.is_empty() {
                    return;
                }
                let to = &self.anchors[0];
                let from: Vec<RecordId> = self.picked_ids.iter().cloned().collect();
                let mut names: Vec<&str> = self.picked_uses.values().map(|(n, _)| n.as_str()).take(4).collect();
                let extra = self.picked_uses.len().saturating_sub(names.len());
                if extra > 0 {
                    names.push("…");
                }
                let uses: u32 = self.picked_uses.values().map(|(_, u)| *u).sum();
                let change = CatalogChange::Replace { list: self.list, from, to: to.id.clone() };
                let description = t!("catalogs.replace_confirm", from = names.join(", "), to = to.name.as_str(), uses = uses).to_string();
                (change, description)
            }
            ReplaceMode::ReplaceAnchors => {
                let Some(to) = &self.target else { return };
                let names = self.anchors.iter().map(|e| format!("«{}»", e.name)).collect::<Vec<_>>().join(", ");
                let uses: u32 = self.anchors.iter().map(|e| e.uses).sum();
                let from: Vec<RecordId> = self.anchors.iter().map(|e| e.id.clone()).collect();
                let change = CatalogChange::Replace { list: self.list, from, to: to.id.clone() };
                let description = t!("catalogs.replace_confirm", from = names, to = to.name.as_str(), uses = uses).to_string();
                (change, description)
            }
        };
        let home = self.home.clone();
        window.close_dialog(cx);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (home, change) = (home.clone(), change.clone());
            dialog
                .title(t!("catalogs.replace_confirm_title"))
                .description(description.clone())
                .confirm()
                .ok_text(t!("catalogs.replace_go"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let change = change.clone();
                    let _ = home.update(cx, |state, cx| state.change_catalog(change, |left| t!("catalogs.replaced", count = left).to_string(), cx));
                    true
                })
        });
    }
}

impl Render for ReplaceDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let is_keep = self.mode == ReplaceMode::KeepTarget;
        let has_unit = self.list.columns() >= 1;
        let has_type = self.list.columns() >= 2;

        // Top summary banner explaining clearly which entry stays and which leave.
        let summary = match self.mode {
            ReplaceMode::KeepTarget => {
                let target = &self.anchors[0];
                let suffix = if target.a.is_empty() { String::new() } else { format!(" ({})", target.a) };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.accent)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().text_xs().text_color(muted).child(t!("catalogs.replace_keep_label")))
                            .child(div().text_sm().font_semibold().truncate().child(format!("{}{suffix}", target.name))),
                    )
                    .child(
                        Button::new("replace-flip-mode")
                            .outline()
                            .xsmall()
                            .label(t!("catalogs.replace_switch_to_replace"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_mode(cx))),
                    )
            }
            ReplaceMode::ReplaceAnchors => {
                let names = self.anchors.iter().take(3).map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
                let extra = self.anchors.len().saturating_sub(3);
                let label = if extra > 0 { format!("{names} (+{extra})") } else { names };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.accent)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(div().text_xs().text_color(muted).child(t!("catalogs.replace_from_label", count = self.anchors.len())))
                            .child(div().text_sm().font_semibold().truncate().child(label)),
                    )
                    .when(self.anchors.len() == 1, |row| {
                        row.child(
                            Button::new("replace-flip-mode")
                                .outline()
                                .xsmall()
                                .label(t!("catalogs.replace_switch_to_keep"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_mode(cx))),
                        )
                    })
            }
        };

        // Modern search bar: comfortable height; Enter triggers search via Dialog::on_ok (returning false so the dialog stays open).
        let search_bar = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search)
                        .rounded_md()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small().text_color(muted)),
                ),
            )
            .child(
                Button::new("replace-dialog-search")
                    .primary()
                    .rounded_md()
                    .icon(IconName::Search)
                    .label(t!("project_browser.search"))
                    .loading(self.searching)
                    .on_click(cx.listener(|this, _, _, cx| this.run_search(0, cx))),
            );

        // Unified spreadsheet table for results.
        let mut head = header_row(cx)
            .child(cell(Some(px(34.)), cx).justify_center())
            .child(header_cell(None, t!("catalogs.name"), cx));
        if has_unit {
            head = head.child(header_cell(Some(px(84.)), t!(format!("catalogs.{}_1", self.list.key())), cx));
        }
        if has_type {
            head = head.child(header_cell(Some(px(108.)), t!(format!("catalogs.{}_2", self.list.key())), cx));
        }
        head = head.child(header_cell(Some(px(72.)), t!(format!("catalogs.uses_{}", self.list.key())), cx));

        let body: AnyElement = if self.searching {
            loading_state(t!("catalogs.replace_searching"), cx).into_any_element()
        } else if !self.searched {
            empty_pane(t!("catalogs.replace_prompt"), cx).into_any_element()
        } else if self.rows.is_empty() {
            empty_pane(t!("catalogs.replace_empty"), cx).into_any_element()
        } else {
            let count = self.rows.len();
            let list = uniform_list(
                "replace-dialog-rows",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|index| {
                            let row = &this.rows[index];
                            let checked = match this.mode {
                                ReplaceMode::KeepTarget => this.picked_ids.contains(&row.id),
                                ReplaceMode::ReplaceAnchors => this.target.as_ref().is_some_and(|t| t.id == row.id),
                            };
                            let mut line = hoverable(grid_row(cx).h(px(34.)).id(record_id("replace-hit", &row.id)), checked, cx)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_pick(index, cx)))
                                .child(
                                    cell(Some(px(34.)), cx).justify_center().child(
                                        Checkbox::new(record_id("replace-chk", &row.id))
                                            .checked(checked)
                                            .on_click(cx.listener(move |this, _: &bool, _, cx| this.toggle_pick(index, cx))),
                                    ),
                                )
                                .child(cell(None, cx).text_sm().child(div().truncate().child(row.name.clone())));
                            if has_unit {
                                line = line.child(cell(Some(px(84.)), cx).text_sm().child(div().truncate().child(row.a.clone())));
                            }
                            if has_type {
                                line = line.child(cell(Some(px(108.)), cx).text_sm().child(div().truncate().child(row.b.clone())));
                            }
                            line.child(number_cell(px(72.), row.uses.to_string(), cx)).into_any_element()
                        })
                        .collect::<Vec<_>>()
                }),
            );
            scrolled(div().flex_1().min_h_0(), list, &self.scroll).into_any_element()
        };

        let table = div()
            .flex()
            .flex_col()
            .h(px(320.))
            .border_1()
            .border_color(theme.border)
            .rounded_md()
            .overflow_hidden()
            .child(head)
            .child(body);

        // Selection & pagination strip under the results table.
        let page = self.page;
        let pages = self.total.div_ceil(CATALOG_PAGE).max(1);
        let status_left = if is_keep && !self.picked_ids.is_empty() {
            t!("catalogs.replace_picked_count", count = self.picked_ids.len()).to_string()
        } else if !is_keep && let Some(target) = &self.target {
            t!("catalogs.replace_target_picked", name = target.name.as_str()).to_string()
        } else if self.searched {
            t!("catalogs.total_count", total = self.total).to_string()
        } else {
            t!("catalogs.replace_how_it_works").to_string()
        };

        let controls = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_xs().text_color(muted).truncate().child(status_left))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(is_keep && !self.rows.is_empty(), |bar| {
                        bar.child(Button::new("replace-select-all").ghost().xsmall().label(t!("catalogs.replace_select_page")).on_click(cx.listener(|this, _, _, cx| this.select_all_page(cx))))
                    })
                    .when(!self.picked_ids.is_empty() || self.target.is_some(), |bar| {
                        bar.child(Button::new("replace-clear-sel").ghost().xsmall().label(t!("catalogs.replace_clear_sel")).on_click(cx.listener(|this, _, _, cx| this.clear_picked(cx))))
                    })
                    .when(page > 0 || self.more, |bar| {
                        bar.child(pager(
                            t!("catalogs.page_of", page = page + 1, pages = pages),
                            pager_button("replace-prev", false, self.searching || page == 0)
                                .on_click(cx.listener(move |this, _, _, cx| this.run_search(page.saturating_sub(1), cx))),
                            pager_button("replace-next", true, self.searching || !self.more)
                                .on_click(cx.listener(move |this, _, _, cx| this.run_search(page + 1, cx))),
                            cx,
                        ))
                    }),
            );

        div().flex().flex_col().gap_3().child(summary).child(search_bar).child(table).child(controls)
    }
}

impl Home {
    /// Opens the modal Replace dialog for `id` (and any rows marked with it).
    pub(super) fn open_replace(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_edit_catalogs() || !self.catalogs.list.replaceable() {
            return;
        }
        let Some(session) = self.session.clone() else { return };
        let ids = self.catalogs.marks.with(id);
        let anchors: Vec<CatalogEntry> = self.catalogs.rows.iter().filter(|row| ids.contains(&row.id)).cloned().collect();
        if anchors.is_empty() {
            return;
        }
        self.catalogs.close_form();
        let home = cx.entity().downgrade();
        let runtime = self.runtime.clone();
        let list = self.catalogs.list;
        let dialog = cx.new(|cx| ReplaceDialog::new(home, session, runtime, list, anchors, window, cx));
        window.open_dialog(cx, move |modal, _, cx| {
            let state = dialog.read(cx);
            let can_apply = state.can_apply();
            let apply_label = state.action_label();
            let submit_dialog = dialog.clone();
            let search_dialog = dialog.clone();
            let footer = DialogFooter::new()
                .child(Button::new("replace-dialog-cancel").outline().label(t!("catalogs.cancel").to_string()).on_click(|_, window, cx| {
                    window.close_dialog(cx);
                }))
                .child(
                    Button::new("replace-dialog-apply")
                        .danger()
                        .icon(IconName::Replace)
                        .label(apply_label)
                        .disabled(!can_apply)
                        .on_click(move |_, window, cx| {
                            submit_dialog.update(cx, |this, cx| this.submit(window, cx));
                        }),
                );
            modal
                .title(t!("catalogs.replace_dialog_title"))
                .w(px(740.))
                .on_ok(move |_, _, cx| {
                    // Enter runs the search and returns `false` so the dialog stays open.
                    search_dialog.update(cx, |this, cx| this.run_search(0, cx));
                    false
                })
                .child(dialog.clone())
                .footer(footer)
        });
    }
}
