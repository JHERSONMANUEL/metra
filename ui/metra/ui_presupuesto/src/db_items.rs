//! Paginated, fully virtualized browser to insert partidas (with ACU and specifications) from
//! any project in the database, or apply an external ACU onto the current partida.
//!
//! Efficiency guarantees:
//! - Both lists (`db-items-results` and `db-items-preview-acu`) use `uniform_list` virtualization.
//! - Display strings are converted to `SharedString` once on load (zero per-frame heap clones).
//! - Project list is stored as `Rc<[DbProject]>` (zero per-frame `Vec` clones).
//! - Preview keeps only formatted rows + header meta (no duplicate raw `DbItemPreview` in RAM).
//! - Catalog/project queries are keyset-paginated (`DB_ITEMS_PAGE` rows) with debounced search
//!   and automatic cancellation of superseded async tasks.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder,
    *,
};
use metra_app::{
    estilo::{
        row_number::numbered,
        table::compact_row,
    },
    on_tokio,
};
use metra_comun::RecordId;
use metra_presupuesto::{
    BudgetChange, BudgetRepository, BudgetStore, ClipboardBundle, DB_ITEMS_PAGE, DbCursor, DbItemHit, DbItemPreview, DbProject, IndexedSnapshot, Parts, PasteOptions, format::display_code,
};
use rust_i18n::t;
use rustc_hash::FxHashSet;

use super::{Budget, hoja::actions::next_code};

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(120);
const PREFETCH_THRESHOLD: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewTab {
    Acu,
    Specs,
}

/// Pre-interned catalog/project row for zero-allocation virtual scrolling.
struct RowItem {
    catalog: RecordId,
    name: SharedString,
    unit: SharedString,
    source: Option<RecordId>,
    code: Option<SharedString>,
}

impl From<DbItemHit> for RowItem {
    fn from(hit: DbItemHit) -> Self {
        Self {
            catalog: hit.catalog,
            name: hit.name.into(),
            unit: hit.unit.into(),
            source: hit.source,
            code: hit.code.map(|c| display_code(&c).into()),
        }
    }
}

#[derive(Clone)]
struct PickedEntry {
    name: SharedString,
    unit: SharedString,
    source: Option<RecordId>,
}

struct SourceChip {
    source: RecordId,
    label: SharedString,
}

struct PreviewMeta {
    yield_info: SharedString,
    specs: SharedString,
}

/// One virtualized row in the ACU preview, pre-formatted once on load.
struct PreviewRow {
    tag: SharedString,
    name: SharedString,
    unit: SharedString,
    amount: SharedString,
    price_label: SharedString,
    accent_tag: bool,
    accent_price: bool,
}

struct DbItemsInit {
    budget: WeakEntity<Budget>,
    repository: Arc<BudgetRepository>,
    runtime: Arc<tokio::runtime::Runtime>,
    anchor: RecordId,
    anchor_is_title: bool,
    own_inputs: FxHashSet<String>,
    /// When `Some`, `repository` points to a local read-only external catalog `.db` file.
    external_label: Option<SharedString>,
}

pub(super) struct DbItemsDialog {
    budget: WeakEntity<Budget>,
    repository: Arc<BudgetRepository>,
    runtime: Arc<tokio::runtime::Runtime>,
    anchor: RecordId,
    anchor_is_title: bool,
    own_inputs: FxHashSet<String>,
    external_label: Option<SharedString>,

    search: Entity<InputState>,
    unit: Entity<InputState>,
    projects: Rc<[DbProject]>,
    filter_project: Option<RecordId>,

    rows: Vec<RowItem>,
    next_cursor: Option<DbCursor>,
    loading: bool,
    loading_more: bool,
    error: Option<SharedString>,

    selected: Option<usize>,
    picked: Vec<(RecordId, PickedEntry)>,
    picked_ids: FxHashSet<RecordId>,

    sources: Vec<SourceChip>,
    active_source: Option<RecordId>,
    loading_sources: bool,

    preview_meta: Option<PreviewMeta>,
    preview_rows: Vec<PreviewRow>,
    loading_preview: bool,
    preview_tab: PreviewTab,

    parts: Parts,

    search_seq: u64,
    _search_task: Option<Task<()>>,
    detail_seq: u64,
    _detail_task: Option<Task<()>>,
    preview_seq: u64,
    _preview_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl DbItemsDialog {
    fn new(init: DbItemsInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("db_items.search_placeholder")));
        let unit = cx.new(|cx| InputState::new(window, cx).placeholder(t!("db_items.unit_placeholder")));
        let subs = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.schedule_search(true, cx);
                }
            }),
            cx.subscribe(&unit, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.schedule_search(true, cx);
                }
            }),
        ];
        search.update(cx, |state, cx| state.focus(window, cx));

        let mut dialog = Self {
            budget: init.budget,
            repository: init.repository,
            runtime: init.runtime,
            anchor: init.anchor,
            anchor_is_title: init.anchor_is_title,
            own_inputs: init.own_inputs,
            external_label: init.external_label,
            search,
            unit,
            projects: Rc::from([]),
            filter_project: None,
            rows: Vec::new(),
            next_cursor: None,
            loading: true,
            loading_more: false,
            error: None,
            selected: None,
            picked: Vec::new(),
            picked_ids: FxHashSet::default(),
            sources: Vec::new(),
            active_source: None,
            loading_sources: false,
            preview_meta: None,
            preview_rows: Vec::new(),
            loading_preview: false,
            preview_tab: PreviewTab::Acu,
            parts: Parts { acu: true, takeoff: false, specs: true },
            search_seq: 0,
            _search_task: None,
            detail_seq: 0,
            _detail_task: None,
            preview_seq: 0,
            _preview_task: None,
            _subs: subs,
        };
        dialog.load_projects(cx);
        dialog.schedule_search(false, cx);
        dialog
    }

    fn load_projects(&mut self, cx: &mut Context<Self>) {
        let repo = self.repository.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(projects) = on_tokio(&runtime, async move { repo.list_db_projects().await }).await {
                let _ = this.update(cx, |this, cx| {
                    this.projects = Rc::from(projects);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn schedule_search(&mut self, debounce: bool, cx: &mut Context<Self>) {
        self.search_seq = self.search_seq.wrapping_add(1);
        let seq = self.search_seq;
        let typed = self.search.read(cx).value().trim().to_owned();
        let unit = self.unit.read(cx).value().trim().to_owned();
        let filter_project = self.filter_project.clone();
        let repo = self.repository.clone();
        let runtime = self.runtime.clone();

        self.loading = true;
        self.loading_more = false;
        self.error = None;
        cx.notify();

        self._search_task = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            }
            let result = on_tokio(&runtime, async move {
                repo.search_db_items(&typed, &unit, filter_project.as_ref(), DbCursor::Start).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq != seq {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(page) => {
                        this.rows.clear();
                        if this.rows.capacity() > DB_ITEMS_PAGE * 4 {
                            this.rows.shrink_to(DB_ITEMS_PAGE);
                        }
                        this.rows.extend(page.rows.into_iter().map(RowItem::from));
                        this.next_cursor = page.next;
                        if this.rows.is_empty() {
                            this.clear_detail();
                        } else {
                            this.select_row(0, cx);
                        }
                    }
                    Err(err) => {
                        this.rows.clear();
                        this.next_cursor = None;
                        this.clear_detail();
                        this.error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn load_more(&mut self, notify: bool, cx: &mut Context<Self>) {
        if self.loading || self.loading_more {
            return;
        }
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        let seq = self.search_seq;
        let typed = self.search.read(cx).value().trim().to_owned();
        let unit = self.unit.read(cx).value().trim().to_owned();
        let filter_project = self.filter_project.clone();
        let repo = self.repository.clone();
        let runtime = self.runtime.clone();

        self.loading_more = true;
        if notify {
            cx.notify();
        }

        cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move {
                repo.search_db_items(&typed, &unit, filter_project.as_ref(), cursor).await
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq != seq {
                    return;
                }
                this.loading_more = false;
                if let Ok(page) = result {
                    this.rows.extend(page.rows.into_iter().map(RowItem::from));
                    this.next_cursor = page.next;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_detail(&mut self) {
        self.selected = None;
        self.sources.clear();
        self.active_source = None;
        self.loading_sources = false;
        self.preview_meta = None;
        self.preview_rows.clear();
        self.loading_preview = false;
        self._detail_task = None;
        self._preview_task = None;
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let catalog = row.catalog.clone();
        let direct_source = row.source.clone();

        self.selected = Some(index);
        self.preview_tab = PreviewTab::Acu;
        self.detail_seq = self.detail_seq.wrapping_add(1);
        let seq = self.detail_seq;

        if let Some(source) = direct_source {
            self.sources.clear();
            self.loading_sources = false;
            self.active_source = Some(source.clone());
            self.load_preview(source, cx);
            cx.notify();
            return;
        }

        self.sources.clear();
        self.active_source = None;
        self.preview_meta = None;
        self.preview_rows.clear();
        self.loading_sources = true;
        self.loading_preview = false;
        cx.notify();

        let repo = self.repository.clone();
        let runtime = self.runtime.clone();
        self._detail_task = Some(cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { repo.db_item_sources(&catalog).await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_seq != seq {
                    return;
                }
                this.loading_sources = false;
                match result {
                    Ok(sources) => {
                        let first = sources.first().map(|s| s.source.clone());
                        this.sources = sources
                            .into_iter()
                            .take(6)
                            .map(|s| SourceChip { source: s.source, label: format!("{} ({})", s.project_name, s.rows).into() })
                            .collect();
                        this.active_source = first.clone();
                        if let Some(src) = first {
                            if let Some(sel) = this.selected.and_then(|i| this.rows.get(i))
                                && let Some((_, entry)) = this.picked.iter_mut().find(|(id, _)| *id == sel.catalog)
                                && entry.source.is_none()
                            {
                                entry.source = Some(src.clone());
                            }
                            this.load_preview(src, cx);
                        }
                    }
                    Err(err) => {
                        this.error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn load_preview(&mut self, source: RecordId, cx: &mut Context<Self>) {
        self.preview_seq = self.preview_seq.wrapping_add(1);
        let seq = self.preview_seq;
        self.loading_preview = true;
        self.preview_meta = None;
        self.preview_rows.clear();
        cx.notify();

        let repo = self.repository.clone();
        let runtime = self.runtime.clone();
        self._preview_task = Some(cx.spawn(async move |this, cx| {
            let result = on_tokio(&runtime, async move { repo.db_item_preview(&source).await }).await;
            let _ = this.update(cx, |this, cx| {
                if this.preview_seq != seq {
                    return;
                }
                this.loading_preview = false;
                if let Ok(preview) = result {
                    this.preview_meta = preview.header.as_ref().map(|h| PreviewMeta {
                        yield_info: t!(
                            "db_items.yield_info",
                            yield_val = format!("{:.2}", h.productivity),
                            unit = h.unit,
                            hours = format!("{:.0}", h.hours_per_day)
                        )
                        .to_string()
                        .into(),
                        specs: h.specs.trim().to_owned().into(),
                    });
                    this.preview_rows = build_preview_rows(&preview, &this.own_inputs);
                }
                cx.notify();
            });
        }));
    }

    fn is_picked(&self, catalog: &RecordId) -> bool {
        self.picked_ids.contains(catalog)
    }

    fn toggle_pick(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if self.picked_ids.remove(&row.catalog) {
            if let Some(pos) = self.picked.iter().position(|(id, _)| *id == row.catalog) {
                self.picked.remove(pos);
            }
            cx.notify();
            return;
        }
        let catalog = row.catalog.clone();
        let source = row.source.clone().or_else(|| (self.selected == Some(index)).then(|| self.active_source.clone()).flatten());
        let entry = PickedEntry { name: row.name.clone(), unit: row.unit.clone(), source: source.clone() };
        self.picked_ids.insert(catalog.clone());
        self.picked.push((catalog.clone(), entry));
        cx.notify();

        if source.is_none() {
            let repo = self.repository.clone();
            let runtime = self.runtime.clone();
            let key = catalog.clone();
            cx.spawn(async move |this, cx| {
                if let Ok(sources) = on_tokio(&runtime, async move { repo.db_item_sources(&catalog).await }).await
                    && let Some(best) = sources.first()
                {
                    let best_id = best.source.clone();
                    let _ = this.update(cx, |this, cx| {
                        if let Some((_, entry)) = this.picked.iter_mut().find(|(id, _)| *id == key)
                            && entry.source.is_none()
                        {
                            entry.source = Some(best_id);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
    }

    fn pick_source(&mut self, source: RecordId, cx: &mut Context<Self>) {
        self.active_source = Some(source.clone());
        if let Some(sel) = self.selected.and_then(|i| self.rows.get(i))
            && let Some((_, entry)) = self.picked.iter_mut().find(|(id, _)| *id == sel.catalog)
        {
            entry.source = Some(source.clone());
        }
        self.load_preview(source, cx);
        cx.notify();
    }

    fn insert_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries: Vec<PickedEntry> = if !self.picked.is_empty() {
            self.picked.iter().map(|(_, e)| e.clone()).collect()
        } else if let Some(row) = self.selected.and_then(|i| self.rows.get(i)) {
            vec![PickedEntry {
                name: row.name.clone(),
                unit: row.unit.clone(),
                source: row.source.clone().or_else(|| self.active_source.clone()),
            }]
        } else {
            self.error = Some(t!("db_items.none_selected").to_string().into());
            cx.notify();
            return;
        };

        let anchor = self.anchor.clone();
        let inside = self.anchor_is_title;
        let parts = self.parts;

        if let Some(ext_label) = self.external_label.clone() {
            let source_repo = self.repository.clone();
            let runtime = self.runtime.clone();
            let budget = self.budget.clone();
            let raw_entries: Vec<(String, String, Option<RecordId>)> =
                entries.into_iter().map(|e| (e.name.to_string(), e.unit.to_string(), e.source)).collect();
            let target_info = budget.update(cx, |b, cx| {
                let Some(row) = b.snapshot.item(&anchor).cloned() else {
                    return Err(t!("sheet.copied_gone").to_string());
                };
                let (parent, first_code) = if inside && row.is_title() {
                    b.sheet.unfold(&anchor);
                    (Some(anchor.clone()), b.free_code(Some(&row)))
                } else {
                    (row.parent.clone(), next_code(&row.code))
                };
                let Some(code) = first_code else {
                    return Err(t!("sheet.level_full_99").to_string());
                };
                b.status.begin(t!("budget.loading"));
                cx.notify();
                Ok((b.ctx.clone(), parent, code))
            });
            let (ctx, parent, code) = match target_info {
                Ok(Ok(info)) => info,
                Ok(Err(msg)) => {
                    self.error = Some(msg.into());
                    cx.notify();
                    return;
                }
                Err(_) => {
                    window.close_dialog(cx);
                    return;
                }
            };
            let options = PasteOptions {
                children: false,
                yields: parts.acu,
                acu_inputs: parts.acu,
                subitems: parts.acu,
                takeoff: false,
                specs: parts.specs,
                overwrite_prices: false,
            };
            let count = raw_entries.len();
            window.close_dialog(cx);
            cx.spawn(async move |_, cx| {
                let result = on_tokio(&runtime, async move {
                    let bundle = ClipboardBundle::from_external_db(&source_repo, &raw_entries, ext_label.to_string()).await?;
                    let snap = ctx.renewing(|| async { ctx.repository.paste_bundle(&bundle, parent.clone(), &code, options).await }).await?;
                    Ok::<_, metra_comun::DbError>(IndexedSnapshot::new(snap))
                })
                .await;
                let _ = budget.update(cx, |state, cx| {
                    state.status.busy = false;
                    match result {
                        Ok(indexed) => {
                            state.set_snapshot(indexed, cx);
                            state.sheet.marked.clear();
                            state.status.say(format!("Insertado desde catálogo externo: {count} partida(s)"));
                        }
                        Err(err) => {
                            state.status.say_error(metra_app::errores::explain(&err));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let ok = self.budget.update(cx, |budget, cx| {
            let Some(row) = budget.snapshot.item(&anchor).cloned() else {
                return Err(t!("sheet.copied_gone").to_string());
            };
            let (parent, first_code) = if inside && row.is_title() {
                budget.sheet.unfold(&anchor);
                (Some(anchor.clone()), budget.free_code(Some(&row)))
            } else {
                (row.parent.clone(), next_code(&row.code))
            };
            let mut next = first_code;
            let mut changes = Vec::with_capacity(entries.len());
            for entry in entries {
                let Some(code) = next else {
                    return Err(t!("sheet.level_full_99").to_string());
                };
                next = next_code(&code);
                changes.push(BudgetChange::insert_from_db(
                    parent.clone(),
                    code,
                    entry.name.to_string(),
                    entry.unit.to_string(),
                    entry.source,
                    parts,
                ));
            }
            budget.run_all(changes, cx);
            Ok(())
        });

        match ok {
            Ok(Ok(())) => window.close_dialog(cx),
            Ok(Err(msg)) => {
                self.error = Some(msg.into());
                cx.notify();
            }
            Err(_) => window.close_dialog(cx),
        }
    }

    fn apply_to_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.anchor_is_title {
            return;
        }
        let Some(source) = self.active_source.clone() else {
            self.error = Some(t!("db_items.no_acu_source").to_string().into());
            cx.notify();
            return;
        };
        if !self.parts.acu && !self.parts.takeoff && !self.parts.specs {
            self.error = Some(t!("pick.no_parts").to_string().into());
            cx.notify();
            return;
        }
        let change = BudgetChange::ApplyFromDb {
            item: self.anchor.clone(),
            source,
            parts: self.parts,
        };
        let _ = self.budget.update(cx, |budget, cx| budget.run_all(vec![change], cx));
        window.close_dialog(cx);
    }
}

fn build_preview_rows(preview: &DbItemPreview, own_inputs: &FxHashSet<String>) -> Vec<PreviewRow> {
    let price_own: SharedString = t!("db_items.price_own").to_string().into();
    let sub_tag: SharedString = t!("db_items.sub_tag").to_string().into();
    let mut rows = Vec::with_capacity(preview.acus.len() + preview.subs.len());
    for acu in &preview.acus {
        let amount = if acu.crew_size > 0. {
            format!("cuad. {:.4}", acu.crew_size)
        } else if acu.waste > 0. {
            format!("{:.4} (+{:.1}%)", acu.quantity, acu.waste)
        } else {
            format!("{:.4}", acu.quantity)
        };
        let in_project = own_inputs.contains(&acu.key);
        rows.push(PreviewRow {
            tag: acu.input_type.clone().into(),
            name: acu.name.clone().into(),
            unit: acu.unit.clone().into(),
            amount: amount.into(),
            price_label: if in_project { price_own.clone() } else { format!("{:.2}", acu.price).into() },
            accent_tag: false,
            accent_price: in_project,
        });
    }
    for sub in &preview.subs {
        let amount = if sub.waste > 0. {
            format!("{:.4} (+{:.1}%)", sub.quantity, sub.waste)
        } else {
            format!("{:.4}", sub.quantity)
        };
        rows.push(PreviewRow {
            tag: sub_tag.clone(),
            name: sub.name.clone().into(),
            unit: sub.unit.clone().into(),
            amount: amount.into(),
            price_label: SharedString::default(),
            accent_tag: true,
            accent_price: false,
        });
    }
    rows
}

impl Render for DbItemsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border, secondary) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().secondary);
        let project_label = match &self.filter_project {
            None => t!("db_items.all_projects").to_string(),
            Some(id) => self.projects.iter().find(|p| &p.id == id).map(|p| p.name.clone()).unwrap_or_else(|| t!("db_items.all_projects").to_string()),
        };

        let dialog_weak = cx.entity().downgrade();
        let project_btn = Button::new("db-items-project-filter")
            .outline()
            .small()
            .label(project_label)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, cx| {
                let all_weak = dialog_weak.clone();
                menu = menu.item(PopupMenuItem::new(t!("db_items.all_projects").to_string()).on_click(move |_, _, cx| {
                    let _ = all_weak.update(cx, |this, cx| {
                        if this.filter_project.is_some() {
                            this.filter_project = None;
                            this.schedule_search(false, cx);
                        }
                    });
                }));
                let projects: Vec<(RecordId, String)> = dialog_weak
                    .upgrade()
                    .map(|entity| entity.read(cx).projects.iter().map(|p| (p.id.clone(), p.name.clone())).collect())
                    .unwrap_or_default();
                if !projects.is_empty() {
                    menu = menu.separator();
                }
                for (id, name) in projects {
                    let weak = dialog_weak.clone();
                    menu = menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.filter_project.as_ref() != Some(&id) {
                                this.filter_project = Some(id.clone());
                                this.schedule_search(false, cx);
                            }
                        });
                    }));
                }
                menu
            });

        // Left panel: virtualized paginated results list.
        let count = self.rows.len();
        let left_list = uniform_list(
            "db-items-results",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                // Trigger next keyset page without synchronous notify during paint.
                if range.end + PREFETCH_THRESHOLD >= this.rows.len() && this.next_cursor.is_some() && !this.loading_more && !this.loading {
                    this.load_more(false, cx);
                }
                let muted = cx.theme().muted_foreground;
                range
                    .map(|index| {
                        let item = &this.rows[index];
                        let is_selected = this.selected == Some(index);
                        let is_picked = this.is_picked(&item.catalog);
                        let row = compact_row(("db-item-hit", index), cx)
                            .cursor_pointer()
                            .map(|row| metra_app::estilo::row::hoverable(row, is_selected, cx))
                            .child(Checkbox::new(("db-pick", index)).checked(is_picked).on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_pick(index, cx);
                            })))
                            .when_some(item.code.clone(), |row, code| {
                                row.child(div().w(px(64.)).flex_none().text_xs().text_color(muted).child(code))
                            })
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(item.name.clone()))
                            .child(div().w(px(46.)).flex_none().text_right().text_xs().text_color(muted).child(item.unit.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| this.select_row(index, cx)));
                        numbered(index + 1, this.rows.len(), row, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(370.));

        // Right panel: virtualized ACU preview.
        let preview_count = self.preview_rows.len();
        let preview_list = uniform_list(
            "db-items-preview-acu",
            preview_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let (muted, border, primary) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().primary);
                range
                    .map(|index| {
                        let row = &this.preview_rows[index];
                        div()
                            .id(("db-preview-row", index))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h_7()
                            .px_2()
                            .border_b_1()
                            .border_color(border)
                            .child(div().w(px(54.)).flex_none().truncate().text_xs().text_color(if row.accent_tag { primary } else { muted }).child(row.tag.clone()))
                            .child(div().flex_1().min_w_0().truncate().text_xs().child(row.name.clone()))
                            .child(div().w(px(36.)).flex_none().text_xs().text_color(muted).child(row.unit.clone()))
                            .child(div().w(px(86.)).flex_none().text_right().text_xs().child(row.amount.clone()))
                            .child(
                                div()
                                    .w(px(74.))
                                    .flex_none()
                                    .text_right()
                                    .text_xs()
                                    .text_color(if row.accent_price { primary } else { muted })
                                    .child(row.price_label.clone()),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(230.));

        let selected_header = self.selected.and_then(|i| self.rows.get(i)).map(|r| (r.name.clone(), r.unit.clone()));
        let has_specs = self.preview_meta.as_ref().is_some_and(|m| !m.specs.is_empty());

        let toggle_option = |id: &'static str, label: String, on: bool, set: fn(&mut DbItemsDialog, bool)| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .child(Checkbox::new((id, 0usize)).checked(on).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    set(this, *checked);
                    cx.notify();
                })))
                .child(div().text_xs().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, !on);
                    cx.notify();
                }))
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .py_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.search).small()))
                    .child(div().w(px(96.)).child(Input::new(&self.unit).small()))
                    .child(project_btn),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .h(px(404.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .border_1()
                            .border_color(border)
                            .rounded_md()
                            .overflow_hidden()
                            .child(if self.loading {
                                metra_ui::form::loading_state(t!("db_items.loading"), cx).into_any_element()
                            } else if self.rows.is_empty() {
                                metra_ui::form::empty_pane(t!("db_items.empty"), cx).into_any_element()
                            } else {
                                left_list.into_any_element()
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2()
                                    .h_8()
                                    .border_t_1()
                                    .border_color(border)
                                    .bg(secondary)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(if self.picked.is_empty() {
                                        t!("db_items.loaded", count = count).to_string()
                                    } else {
                                        t!("db_items.loaded_picked", count = count, picked = self.picked.len()).to_string()
                                    })
                                    .when(self.next_cursor.is_some(), |bar| {
                                        bar.child(
                                            Button::new("db-items-load-more")
                                                .ghost()
                                                .xsmall()
                                                .disabled(self.loading_more)
                                                .label(if self.loading_more { t!("db_items.loading_more").to_string() } else { t!("db_items.load_more").to_string() })
                                                .on_click(cx.listener(|this, _, _, cx| this.load_more(true, cx))),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(430.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .border_1()
                            .border_color(border)
                            .rounded_md()
                            .overflow_hidden()
                            .child(match selected_header {
                                None => metra_ui::form::empty_pane(t!("db_items.select_hint"), cx).into_any_element(),
                                Some((name, unit)) => div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .min_h_0()
                                    .child(
                                        div()
                                            .px_3()
                                            .py_2()
                                            .border_b_1()
                                            .border_color(border)
                                            .bg(secondary)
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(name))
                                                    .child(div().text_xs().text_color(muted).child(unit)),
                                            )
                                            .when(!self.sources.is_empty(), |hdr| {
                                                hdr.child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap_1()
                                                        .children(self.sources.iter().enumerate().map(|(idx, src)| {
                                                            let active = self.active_source.as_ref() == Some(&src.source);
                                                            let src_id = src.source.clone();
                                                            Button::new(("db-src-chip", idx))
                                                                .xsmall()
                                                                .map(|b| if active { b.primary() } else { b.outline() })
                                                                .label(src.label.clone())
                                                                .on_click(cx.listener(move |this, _, _, cx| this.pick_source(src_id.clone(), cx)))
                                                        })),
                                                )
                                            }),
                                    )
                                    .when_some(self.preview_meta.as_ref(), |pane, meta| {
                                        pane.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .px_3()
                                                .py_1p5()
                                                .border_b_1()
                                                .border_color(border)
                                                .text_xs()
                                                .child(div().text_color(muted).child(meta.yield_info.clone()))
                                                .when(has_specs, |bar| {
                                                    bar.child(
                                                        div()
                                                            .flex()
                                                            .gap_1()
                                                            .child(
                                                                Button::new("db-tab-acu")
                                                                    .xsmall()
                                                                    .map(|b| if self.preview_tab == PreviewTab::Acu { b.primary() } else { b.ghost() })
                                                                    .label(format!("ACU ({preview_count})"))
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.preview_tab = PreviewTab::Acu;
                                                                        cx.notify();
                                                                    })),
                                                            )
                                                            .child(
                                                                Button::new("db-tab-specs")
                                                                    .xsmall()
                                                                    .map(|b| if self.preview_tab == PreviewTab::Specs { b.primary() } else { b.ghost() })
                                                                    .label(t!("pick.part_specs").to_string())
                                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                                        this.preview_tab = PreviewTab::Specs;
                                                                        cx.notify();
                                                                    })),
                                                            ),
                                                    )
                                                }),
                                        )
                                    })
                                    .child(if self.loading_sources || self.loading_preview {
                                        metra_ui::form::loading_state(t!("db_items.loading_acu"), cx).into_any_element()
                                    } else if self.active_source.is_none() {
                                        metra_ui::form::empty_pane(t!("db_items.no_acu_source"), cx).into_any_element()
                                    } else if self.preview_tab == PreviewTab::Specs {
                                        let specs = self.preview_meta.as_ref().map(|m| m.specs.clone()).unwrap_or_default();
                                        div().id("db-preview-specs-scroll").flex_1().overflow_y_scroll().p_3().text_xs().child(specs).into_any_element()
                                    } else if self.preview_rows.is_empty() {
                                        metra_ui::form::empty_pane(t!("db_items.no_acu_source"), cx).into_any_element()
                                    } else {
                                        preview_list.into_any_element()
                                    })
                                    .into_any_element(),
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(toggle_option("db-opt-acu", t!("db_items.include_acu").to_string(), self.parts.acu, |this, v| this.parts.acu = v))
                            .when(self.external_label.is_none(), |row| {
                                row.child(toggle_option("db-opt-takeoff", t!("db_items.include_takeoff").to_string(), self.parts.takeoff, |this, v| this.parts.takeoff = v))
                            })
                            .child(toggle_option("db-opt-specs", t!("db_items.include_specs").to_string(), self.parts.specs, |this, v| this.parts.specs = v)),
                    )
                    .children(self.error.clone().map(|err| div().text_xs().text_color(cx.theme().danger).child(err))),
            )
    }
}

impl Budget {
    /// Opens the paginated, virtualized database partida browser anchored at `anchor`.
    pub(super) fn open_db_items(&mut self, anchor: RecordId, anchor_is_title: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_db_items_with(anchor, anchor_is_title, self.ctx.repository.clone(), None, window, cx);
    }

    /// Opens the same virtualized browser pointed at the configured local External Master Catalog `.db`.
    /// If none is configured yet, prompts the user to select a `.db` file and saves it.
    pub(super) fn open_external_db_items(&mut self, anchor: RecordId, anchor_is_title: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let configured = metra_app::config::read_config()
            .and_then(|c| c.external_catalog)
            .filter(|p| !p.trim().is_empty())
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_file());
        let runtime = self.ctx.runtime.clone();
        if let Some(path) = configured {
            cx.spawn_in(window, async move |this, cx| {
                let label: SharedString = path.file_name().map_or_else(|| "Catálogo externo".into(), |n| n.to_string_lossy().into_owned()).into();
                let opened = on_tokio(&runtime, async move { BudgetRepository::open_external_catalog(&path).await }).await;
                let _ = this.update_in(cx, |budget, window, cx| match opened {
                    Ok(repo) => budget.open_db_items_with(anchor, anchor_is_title, Arc::new(repo), Some(label), window, cx),
                    Err(err) => {
                        budget.status.say_error(err.to_string());
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Selecciona una base de datos de catálogo externo (.db)".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = chosen.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            let label: SharedString = path.file_name().map_or_else(|| "Catálogo externo".into(), |n| n.to_string_lossy().into_owned()).into();
            let path_for_save = path.to_string_lossy().into_owned();
            let opened = on_tokio(&runtime, async move { BudgetRepository::open_external_catalog(&path).await }).await;
            let _ = this.update_in(cx, |budget, window, cx| match opened {
                Ok(repo) => {
                    let _ = metra_app::config::save_external_catalog(Some(path_for_save));
                    budget.open_db_items_with(anchor, anchor_is_title, Arc::new(repo), Some(label), window, cx);
                }
                Err(err) => {
                    budget.status.say_error(err.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_db_items_with(
        &mut self,
        anchor: RecordId,
        anchor_is_title: bool,
        repository: Arc<BudgetRepository>,
        external_label: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked() {
            return;
        }
        let mut own_inputs = FxHashSet::with_capacity_and_hasher(self.snapshot.inputs.len(), Default::default());
        own_inputs.extend(self.snapshot.inputs.iter().map(|i| i.name.trim().to_lowercase()));
        let dialog_title = match &external_label {
            Some(name) => format!("Catálogo externo — {name}"),
            None => t!("db_items.title").to_string(),
        };
        let is_external = external_label.is_some();
        let init = DbItemsInit {
            budget: cx.entity().downgrade(),
            repository,
            runtime: self.ctx.runtime.clone(),
            anchor,
            anchor_is_title,
            own_inputs,
            external_label,
        };
        let dialog = cx.new(|cx| DbItemsDialog::new(init, window, cx));
        window.open_dialog(cx, move |modal, _, cx| {
            let state = dialog.read(cx);
            let picked_len = state.picked.len();
            let can_apply = !is_external && !anchor_is_title && state.active_source.is_some();
            let insert_label = if picked_len > 1 {
                t!("db_items.insert_many", count = picked_len).to_string()
            } else if anchor_is_title {
                t!("db_items.insert_inside").to_string()
            } else {
                t!("db_items.insert_below").to_string()
            };
            let insert_dialog = dialog.clone();
            let apply_dialog = dialog.clone();
            let mut footer = DialogFooter::new();
            if can_apply {
                footer = footer.child(Button::new("db-items-apply").outline().label(t!("db_items.apply_current").to_string()).on_click(move |_, window, cx| {
                    apply_dialog.update(cx, |this, cx| this.apply_to_current(window, cx));
                }));
            }
            footer = footer.child(Button::new("db-items-insert").primary().label(insert_label).on_click(move |_, window, cx| {
                insert_dialog.update(cx, |this, cx| this.insert_selected(window, cx));
            }));
            modal.title(dialog_title.clone()).w(px(940.)).child(dialog.clone()).footer(footer)
        });
    }
}
