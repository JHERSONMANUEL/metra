//! The page drawn: the bar of actions, the usage tabs and the search, the virtual list of rows
//! with its heading and each row's menu.

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        menu::ContextMenuExt,
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};
use metra_presupuesto::catalogs::{CATALOG_PAGE, CatalogList, Usage};
use metra_ui::estilo::icons::{self, ModuleVisual};
use metra_ui::form::{Tone, card, heading, loading_inline, loading_state, pager, pager_button, pill_toned, search_box};
use rust_i18n::t;

use crate::comun::estilo::menu::entry;
use crate::comun::{
    estilo::{
        row_number::{gutter, numbered},
        scroll::scrolled,
        table::{cell, grid_row, header_cell, header_row, number_cell, record_id},
    },
    marks::{ListActions, keyed, markable},
};
use crate::inicio::Home;

use super::form::{COL_W, NUM_W};

/// Canonical color & icon badge for each catalog tile on the hub.
fn catalog_visual(list: CatalogList) -> ModuleVisual {
    let color = match list {
        CatalogList::Inputs => 0x2563EB,
        CatalogList::Items => 0x4F46E5,
        CatalogList::Indices => 0x0D9488,
        CatalogList::Units => 0x7C3AED,
        CatalogList::Bars => 0xEA580C,
    };
    ModuleVisual { icon: super::icon(list), color }
}

impl Home {
    /// The page: lands on a clean zero-query overview hub until the user picks a catalog (via
    /// a tile card or the trail spine menu), then shows the paginated spreadsheet table.
    pub(crate) fn catalogs_panel(&self, cx: &mut Context<Self>) -> Div {
        if !self.catalogs.open {
            return self.catalogs_hub(cx);
        }
        let mut panel = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_3();
        // Responsive bar: compact modern actions on the left, usage filter + search on the right.
        // Never overflows the card even at minimum window widths.
        let right = div()
            .flex()
            .flex_1()
            .min_w(px(280.))
            .items_center()
            .justify_end()
            .gap_2()
            .child(div().flex_none().child(self.usage_tabs(cx)))
            .child(self.catalog_search(cx));
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .min_w_0()
            .child(self.catalog_toolbar(cx))
            .child(right);
        panel = panel.child(bar);
        if let Some(month) = self.month_panel(cx) {
            panel = panel.child(month);
        }
        panel = panel.child(self.catalog_table(cx));
        panel = panel.child(self.catalog_footer(cx));
        card(cx).flex_1().min_h_0().child(panel)
    }

    /// Clean, instant landing page for Catálogos: zero DB queries on open, modern module tiles
    /// matching `Menú del proyecto`, and a concise overview of available actions.
    fn catalogs_hub(&self, cx: &mut Context<Self>) -> Div {
        let caps = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(pill_toned(t!("catalogs.hub_cap_inline"), Tone::Accent, cx))
            .child(pill_toned(t!("catalogs.hub_cap_replace"), Tone::Accent, cx))
            .child(pill_toned(t!("catalogs.hub_cap_paged"), Tone::Muted, cx));

        let mut grid = div().flex().flex_wrap().gap_4();
        for list in CatalogList::ALL {
            let key = list.key();
            let tile = icons::module_tile(
                SharedString::from(format!("catalog-tile-{key}")),
                catalog_visual(list),
                t!(format!("catalogs.{key}")),
                t!(format!("catalogs.hub_{key}")),
                cx,
            )
            .when(!self.status.busy, |tile| {
                tile.cursor_pointer()
                    .hover(|tile| tile.border_color(cx.theme().primary).shadow_sm())
                    .on_click(cx.listener(move |this, _, _, cx| this.show_catalog(list, cx)))
            });
            grid = grid.child(tile);
        }

        card(cx)
            .flex_1()
            .min_h_0()
            .gap_5()
            .child(heading(t!("catalogs.hub_title"), t!("catalogs.hub_subtitle"), cx))
            .child(caps)
            .child(grid)
    }

    /// The rows, a virtual list that fills its widget and scrolls on its own.
    fn catalog_table(&self, cx: &mut Context<Self>) -> Div {
        let has_new = self.catalogs.form.as_ref().is_some_and(|f| f.is_new());
        let count = self.catalogs.rows.len() + usize::from(has_new);
        let frame = div().flex().flex_col().flex_1().min_h_0().border_1().border_color(cx.theme().border).rounded_md().overflow_hidden().child(self.catalog_head(cx));
        if self.catalogs.loading && count == 0 {
            return frame.child(loading_state(t!("catalogs.loading"), cx));
        }
        let rows = uniform_list(
            "catalog-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let is_new = this.catalogs.form.as_ref().is_some_and(|f| f.is_new());
                range
                    .map(|index| {
                        if is_new && index == 0 {
                            let max_num = this.catalogs.total.max(this.catalogs.rows.len()).max(1);
                            return div()
                                .w_full()
                                .flex()
                                .child(gutter(None, max_num, cx))
                                .child(div().flex_1().min_w_0().child(this.catalog_inline_row(cx)))
                                .into_any_element();
                        }
                        this.catalog_row(index - usize::from(is_new), cx)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        let rows = scrolled(div().flex_1().min_h_0(), rows, &self.catalogs.scroll);
        let rows = keyed(
            self,
            rows,
            |this| &this.catalogs.focus,
            ListActions::<Self, _> {
                marks: |this| &mut this.catalogs.marks,
                order: Self::catalog_order,
                edit: Self::edit_catalog_row,
                delete: Self::delete_catalog_rows,
                add: |this, window, cx| this.open_catalog_form(None, window, cx),
                reveal: Some(Self::reveal_catalog_row),
            },
            cx,
        );
        frame.child(rows)
    }

    /// Footer under the table: total / range / marked summary on the left, pagination on the right.
    fn catalog_footer(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let total = self.catalogs.total;
        let len = self.catalogs.rows.len();
        let page = self.catalogs.page;
        let start = page * CATALOG_PAGE + 1;
        let end = page * CATALOG_PAGE + len;
        let pages = total.div_ceil(CATALOG_PAGE).max(1);

        let left_text = if len == 0 && !self.status.busy && !self.catalogs.loading {
            t!(format!("catalogs.empty_{}", self.catalogs.usage.key())).to_string()
        } else if !self.catalogs.marks.rows.is_empty() {
            let marked = t!("catalogs.marked", count = self.catalogs.marks.rows.len()).to_string();
            format!("{marked} · {}", t!("catalogs.total_count", total = total))
        } else if total > 0 {
            t!("catalogs.showing_range", from = start, to = end, total = total).to_string()
        } else {
            self.marked_hint()
        };

        let left = if self.catalogs.loading {
            loading_inline(t!("catalogs.loading"), cx)
        } else {
            div().text_xs().text_color(muted).child(left_text)
        };

        let paged = page > 0 || self.catalogs.more || pages > 1;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(left)
            .when(paged, |bar| {
                bar.child(pager(
                    t!("catalogs.page_of", page = page + 1, pages = pages),
                    pager_button("catalog-prev-page", false, self.status.busy || page == 0)
                        .label(t!("project_browser.previous"))
                        .on_click(cx.listener(move |this, _, _, cx| this.go_catalog_page(page.saturating_sub(1), cx))),
                    pager_button("catalog-next-page", true, self.status.busy || !self.catalogs.more)
                        .label(t!("project_browser.next"))
                        .on_click(cx.listener(move |this, _, _, cx| this.go_catalog_page(page + 1, cx))),
                    cx,
                ))
            })
    }

    /// Under the rows: how to mark them, or how many are marked (no boxes say it).
    fn marked_hint(&self) -> String {
        match self.catalogs.marks.rows.len() {
            0 => t!("catalogs.mark_hint").to_string(),
            marked => t!("catalogs.marked", count = marked).to_string(),
        }
    }

    /// The cells of a line: unified spreadsheet grid (`grid_row`, `cell`, `number_cell`), identical
    /// to Presupuesto and Cronograma.
    fn catalog_line(&self, name: SharedString, cells: impl IntoIterator<Item = SharedString>, cx: &App) -> Div {
        let columns = self.catalogs.list.columns();
        let mut row = grid_row(cx).child(cell(None, cx).text_sm().child(div().truncate().child(name)));
        for (at, value) in cells.into_iter().enumerate() {
            if at >= columns {
                row = row.child(number_cell(px(NUM_W), value, cx));
            } else {
                row = row.child(cell(Some(px(COL_W)), cx).text_sm().child(div().truncate().child(value)));
            }
        }
        row
    }

    /// The heading of the rows (unified `header_row` + `header_cell`, matching Presupuesto).
    fn catalog_head(&self, cx: &mut Context<Self>) -> Div {
        let list = self.catalogs.list;
        let max_num = self.catalogs.total.max(self.catalogs.rows.len()).max(1);
        let mut head = header_row(cx)
            .child(gutter(None, max_num, cx))
            .child(header_cell(None, t!("catalogs.name"), cx));
        for column in 1..=list.columns() {
            head = head.child(header_cell(Some(px(COL_W)), t!(format!("catalogs.{}_{column}", list.key())), cx));
        }
        if list.per_project() {
            head = head.child(header_cell(Some(px(NUM_W)), t!("catalogs.projects"), cx));
        }
        head.child(header_cell(Some(px(NUM_W)), t!(format!("catalogs.uses_{}", list.key())), cx))
    }

    /// Row `at`: a click picks it, Ctrl+click adds it to the marked ones or takes it out, dragging marks a range and a double click edits inline; its menu holds CRUD + Replace.
    fn catalog_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let list = self.catalogs.list;
        let row = &self.catalogs.rows[at];
        let row_num = self.catalogs.page * CATALOG_PAGE + at + 1;
        let max_num = self.catalogs.total.max(row_num);
        if self.catalogs.form.as_ref().is_some_and(|f| f.is_editing(&row.id)) {
            return numbered(row_num, max_num, self.catalog_inline_row(cx), cx);
        }
        let cells = [&row.a, &row.b, &row.c, &row.d]
            .into_iter()
            .take(list.columns())
            .map(|text| SharedString::from(text.clone()))
            .chain(list.per_project().then(|| SharedString::from(row.projects.to_string())))
            .chain(std::iter::once(SharedString::from(row.uses.to_string())));
        let line = self.catalog_line(row.name.clone().into(), cells, cx).id(record_id("catalog-row", &row.id)).debug_selector(|| format!("catalog-{}", row.name));
        // What nothing uses is shown lighter: it can leave without touching any project.
        let line = line.when(row.uses == 0, |line| line.text_color(cx.theme().muted_foreground));
        let line = markable(line, &row.id, &self.catalogs.marks, |this: &mut Home| &mut this.catalogs.marks, Self::catalog_order, Self::edit_catalog_row, cx);
        if !self.may_edit_catalogs() {
            return numbered(row_num, max_num, line, cx);
        }
        // The row's CRUD + Replace; delete and replace count the marked rows when this row is marked.
        let together = self.catalogs.marks.count_with(&row.id);
        let replaceable = list.replaceable();
        let (id, home) = (row.id.clone(), cx.entity().downgrade());
        let line = line.context_menu(move |menu, _, _| {
            let (edit, replace_id, delete) = (id.clone(), id.clone(), id.clone());
            let delete_label = match together > 1 {
                true => t!("catalogs.delete_marked", count = together).to_string(),
                false => t!("catalogs.delete").to_string(),
            };
            let replace_label = match together > 1 {
                true => t!("catalogs.replace_marked", count = together).to_string(),
                false => t!("catalogs.replace_menu").to_string(),
            };
            let menu = menu
                .item(entry(t!("catalogs.new"), &home, |this, window, cx| this.open_catalog_form(None, window, cx)))
                .item(entry(t!("catalogs.edit"), &home, move |this, window, cx| this.edit_catalog_row(&edit, window, cx)));
            let menu = if replaceable {
                menu.separator().item(entry(replace_label, &home, move |this, window, cx| this.open_replace(&replace_id, window, cx)))
            } else {
                menu
            };
            menu.separator().item(entry(delete_label, &home, move |this, window, cx| this.delete_catalog_rows(&delete, window, cx)))
        });
        // The menu sizes its element to its content: a full-width column stretches it back.
        numbered(row_num, max_num, div().w_full().flex().flex_col().child(line), cx)
    }

    /// En uso y Todos: las opciones de Catálogos, sin barra lateral.
    fn usage_tabs(&self, cx: &mut Context<Self>) -> TabBar {
        let home = cx.entity().downgrade();
        let shown = usize::from(self.catalogs.usage == Usage::All);
        let labels = [t!("catalogs.usage_used").to_string(), t!("catalogs.usage_all").to_string()];
        TabBar::new("catalog-usage").segmented().selected_index(shown).children(labels).on_click(move |index, _, cx| {
            let _ = home.update(cx, |this, cx| {
                if this.status.busy {
                    return;
                }
                let usage = match *index {
                    1 => Usage::All,
                    _ => Usage::Used,
                };
                if this.catalogs.usage == usage {
                    return;
                }
                this.catalogs.marks.clear();
                this.catalogs.form = None;
                this.catalogs.usage = usage;
                this.catalogs.page = 0;
                this.load_catalog(cx);
            });
        })
    }

    /// Compact modern toolbar: back, primary `+ Nuevo`, and crisp icon-only actions with tooltips
    /// so the bar never crowds or overflows the card.
    fn catalog_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let editable = self.may_edit_catalogs();
        let marked = self.catalogs.marks.rows.len();
        let first = self.catalogs.marks.rows.first().cloned();
        let delete_tip = match marked > 1 {
            true => t!("catalogs.delete_marked", count = marked).to_string(),
            false => t!("catalogs.delete").to_string(),
        };
        let replace_tip = match marked > 1 {
            true => t!("catalogs.replace_marked", count = marked).to_string(),
            false => t!("catalogs.replace_hint").to_string(),
        };
        let (edit, delete, replace) = (first.clone(), first.clone(), first);
        let indices = self.catalogs.list == CatalogList::Indices;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .child(
                Button::new("catalog-back-hub")
                    .ghost()
                    .rounded_md()
                    .icon(IconName::ChevronLeft)
                    .tooltip(t!("catalogs.hub_crumb"))
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.catalogs.let_go();
                        metra_ui::files::trim_working_set();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("catalog-new")
                    .primary()
                    .rounded_md()
                    .icon(IconName::Plus)
                    .label(t!("catalogs.new"))
                    .disabled(!editable)
                    .on_click(cx.listener(|this, _, window, cx| this.open_catalog_form(None, window, cx))),
            )
            .child(
                Button::new("catalog-edit")
                    .outline()
                    .rounded_md()
                    .icon(IconName::Pencil)
                    .tooltip(t!("catalogs.edit"))
                    .disabled(!editable || marked != 1)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(id) = &edit {
                            this.edit_catalog_row(id, window, cx);
                        }
                    })),
            )
            .child(
                Button::new("catalog-delete")
                    .outline()
                    .rounded_md()
                    .icon(IconName::Delete)
                    .tooltip(delete_tip)
                    .disabled(!editable || marked == 0)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(id) = &delete {
                            this.delete_catalog_rows(id, window, cx);
                        }
                    })),
            )
            .when(self.catalogs.list.replaceable(), |bar| {
                bar.child(
                    Button::new("catalog-replace")
                        .outline()
                        .rounded_md()
                        .icon(IconName::Replace)
                        .tooltip(replace_tip)
                        .disabled(!editable || marked == 0)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(id) = &replace {
                                this.open_replace(id, window, cx);
                            }
                        })),
                )
            })
            .when(indices, |bar| {
                bar.child(
                    Button::new("catalog-import")
                        .outline()
                        .rounded_md()
                        .icon(IconName::FolderOpen)
                        .tooltip(t!("catalogs.import_indices_hint"))
                        .disabled(!editable)
                        .on_click(cx.listener(|this, _, window, cx| this.open_index_guide(window, cx))),
                )
            })
    }

    /// Responsive search bar: shrinks smoothly with the window, paired with a modern primary
    /// `Buscar` button with live async spinner.
    fn catalog_search(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_1()
            .min_w(px(180.))
            .max_w(px(380.))
            .items_center()
            .gap_1p5()
            .child(search_box(&self.catalogs.query, self.status.busy))
            .child(
                Button::new("catalog-search")
                    .flex_none()
                    .primary()
                    .rounded_md()
                    .icon(IconName::Search)
                    .label(t!("project_browser.search"))
                    .loading(self.catalogs.loading)
                    .disabled(self.status.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.load_catalog(cx))),
            )
    }
}
