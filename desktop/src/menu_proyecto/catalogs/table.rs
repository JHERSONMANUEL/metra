//! The page drawn: the bar of actions, the usage tabs and the search, the virtual list of rows
//! with its heading and each row's menu.

use bix_ui::form::{card, search_box};
use bix_core::menu_proyecto::{CATALOG_PAGE, CatalogList, Usage};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        menu::{ContextMenuExt, PopupMenuItem},
        tab::TabBar,
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::comun::{
    estilo::{
        medidas::LIST_ROW,
        row_number::{gutter, numbered},
        scroll::scrolled,
        table::record_id,
        toolbar::tool,
    },
    marks::{ListActions, keyed, markable},
};
use crate::inicio::{
    Home,
};

/// A menu entry that acts on the catalogs screen.
fn entry(label: impl Into<SharedString>, home: &WeakEntity<Home>, f: impl Fn(&mut Home, &mut Window, &mut Context<Home>) + 'static) -> PopupMenuItem {
    let home = home.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = home.update(cx, |this, cx| f(this, window, cx));
    })
}

impl Home {
    /// The page: a compact catalogue picker in the trail, the rows and the actions over them.
    pub(crate) fn catalogs_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_3();
        // One bar: the actions on the left, what is shown and the search on the right.
        let mut bar = div().flex().items_stretch().h_9().gap_1();
        if !self.catalogs.similar {
            bar = bar.child(self.catalog_toolbar(cx));
        }
        bar = bar.child(div().flex_1()).child(div().flex().items_center().child(self.usage_tabs(cx)));
        if !self.catalogs.similar {
            bar = bar.child(self.catalog_search(cx));
        }
        panel = panel.child(bar);
        if self.catalogs.similar {
            panel = panel.child(self.similar_panel(cx));
        } else {
            if let Some(month) = self.month_panel(cx) {
                panel = panel.child(month);
            }
            if let Some(form) = self.catalog_form(cx) {
                panel = panel.child(form);
            }
            if let Some(replacing) = self.replace_panel(cx) {
                panel = panel.child(replacing);
            }
            panel = panel.child(self.catalog_table(cx));
            let note = match (self.catalogs.rows.len(), self.busy, self.catalogs.more) {
                (0, false, _) => t!(format!("catalogs.empty_{}", self.catalogs.usage.key())).to_string(),
                (_, _, true) => t!("catalogs.more", count = CATALOG_PAGE).to_string(),
                _ => self.marked_hint(),
            };
            panel = panel.child(div().text_xs().text_color(cx.theme().muted_foreground).child(note));
        }
        card(cx).flex_1().min_h_0().child(panel)
    }

    /// The rows, a virtual list that fills its widget and scrolls on its own.
    fn catalog_table(&self, cx: &mut Context<Self>) -> Div {
        let count = self.catalogs.rows.len();
        let rows = uniform_list("catalog-rows", count, cx.processor(|this, range: std::ops::Range<usize>, _, cx| range.map(|at| this.catalog_row(at, cx)).collect::<Vec<_>>()));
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
        div().flex().flex_col().flex_1().min_h_0().border_1().border_color(cx.theme().border).rounded_md().overflow_hidden().child(self.catalog_head(cx)).child(rows)
    }

    /// Under the rows: how to mark them, or how many are marked (no boxes say it).
    fn marked_hint(&self) -> String {
        match self.catalogs.marks.rows.len() {
            0 => t!("catalogs.mark_hint").to_string(),
            marked => t!("catalogs.marked", count = marked).to_string(),
        }
    }

    /// The cells of a line: the name, the list's columns and the counts at the end.
    fn catalog_line(&self, name: SharedString, cells: Vec<SharedString>, cx: &App) -> Div {
        let columns = self.catalogs.list.columns();
        let mut row = div().w_full().h(LIST_ROW).flex().items_center().gap_3().px_3().border_b_1().border_color(cx.theme().border).text_sm();
        row = row.child(div().flex_1().min_w_0().truncate().child(name));
        for (at, cell) in cells.into_iter().enumerate() {
            // The counts, last, are numbers: narrow and to the right.
            let cell_div = match at >= columns {
                true => div().w_20().flex_none().flex().justify_end(),
                false => div().w_32().flex_none().truncate(),
            };
            row = row.child(cell_div.child(cell));
        }
        row
    }

    /// The heading of the rows (Ctrl+A marks every row shown, as in a spreadsheet).
    fn catalog_head(&self, cx: &mut Context<Self>) -> Div {
        let list = self.catalogs.list;
        let mut heads: Vec<SharedString> = (1..=list.columns()).map(|column| t!(format!("catalogs.{}_{column}", list.key())).into()).collect();
        if list.per_project() {
            heads.push(t!("catalogs.projects").into());
        }
        heads.push(t!(format!("catalogs.uses_{}", list.key())).into());
        let line = self.catalog_line(t!("catalogs.name").into(), heads, cx).font_semibold().bg(cx.theme().muted);
        div().flex().w_full().child(gutter(None, self.catalogs.rows.len(), cx)).child(div().flex_1().min_w_0().child(line))
    }

    /// Row `at`: a click picks it, Ctrl+click adds it to the marked ones or takes it out, dragging marks a range and a double click edits; its menu holds its CRUD.
    fn catalog_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let list = self.catalogs.list;
        let row = &self.catalogs.rows[at];
        let mut cells: Vec<SharedString> = [&row.a, &row.b, &row.c, &row.d].into_iter().take(list.columns()).map(|text| SharedString::from(text.clone())).collect();
        if list.per_project() {
            cells.push(row.projects.to_string().into());
        }
        cells.push(row.uses.to_string().into());
        let line = self.catalog_line(row.name.clone().into(), cells, cx).id(record_id("catalog-row", &row.id)).debug_selector(|| format!("catalog-{}", row.name));
        // What nothing uses is shown lighter: it can leave without touching any project.
        let line = line.when(row.uses == 0, |line| line.text_color(cx.theme().muted_foreground));
        let line = markable(line, &row.id, &self.catalogs.marks, |this: &mut Home| &mut this.catalogs.marks, Self::catalog_order, Self::edit_catalog_row, cx);
        if !self.may_edit_catalogs() {
            return numbered(at + 1, self.catalogs.rows.len(), line, cx);
        }
        // The row's CRUD; the delete counts the marked rows when it is one of them.
        let together = self.catalogs.marks.count_with(&row.id);
        let (id, home) = (row.id.clone(), cx.entity().downgrade());
        let line = line.context_menu(move |menu, _, _| {
            let (edit, delete) = (id.clone(), id.clone());
            let delete_label = match together > 1 {
                true => t!("catalogs.delete_marked", count = together).to_string(),
                false => t!("catalogs.delete").to_string(),
            };
            menu.item(entry(t!("catalogs.new"), &home, |this, window, cx| this.open_catalog_form(None, window, cx)))
                .item(entry(t!("catalogs.edit"), &home, move |this, window, cx| this.edit_catalog_row(&edit, window, cx)))
                .item(entry(delete_label, &home, move |this, window, cx| this.delete_catalog_rows(&delete, window, cx)))
        });
        // The menu sizes its element to its content: a full-width column stretches it back.
        numbered(at + 1, self.catalogs.rows.len(), div().w_full().flex().flex_col().child(line), cx)
    }

    /// En uso, todos y similares: las opciones de Catálogos, sin barra lateral.
    fn usage_tabs(&self, cx: &mut Context<Self>) -> TabBar {
        let home = cx.entity().downgrade();
        let shown = match (self.catalogs.similar, self.catalogs.usage) {
            (true, _) => 2,
            (false, Usage::All) => 1,
            _ => 0,
        };
        let mut labels = vec![t!("catalogs.usage_used").to_string(), t!("catalogs.usage_all").to_string()];
        // Only a list whose rows can be joined has similar ones to offer.
        if self.catalogs.list.replaceable() {
            labels.push(t!("optimize.similar").to_string());
        }
        TabBar::new("catalog-usage").segmented().selected_index(shown).children(labels).on_click(move |index, _, cx| {
            let _ = home.update(cx, |this, cx| {
                if this.busy {
                    return;
                }
                let usage = match *index {
                    1 => Usage::All,
                    _ => Usage::Used,
                };
                let similar = *index == 2;
                if this.catalogs.usage == usage && this.catalogs.similar == similar {
                    return;
                }
                this.catalogs.marks.clear();
                this.catalogs.form = None;
                this.catalogs.replace = None;
                this.catalogs.usage = usage;
                this.catalogs.similar = similar;
                this.reload(cx);
            });
        })
    }

    /// New, edit and delete first (delete last, counting the marked rows); then how the list is
    /// seen: used, unused, all or similar, and the search (Enter or its button).
    fn catalog_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let editable = self.may_edit_catalogs();
        let marked = self.catalogs.marks.rows.len();
        let first = self.catalogs.marks.rows.first().cloned();
        let delete_label = match marked > 1 {
            true => t!("catalogs.delete_marked", count = marked).to_string(),
            false => t!("catalogs.delete").to_string(),
        };
        let (edit, delete, replace) = (first.clone(), first.clone(), first);
        let indices = self.catalogs.list == CatalogList::Indices;
        div()
            .flex()
            .items_stretch()
            .gap_1()
            .child(
                tool(Button::new("catalog-new"))
                    .primary()
                    .icon(IconName::Plus)
                    .label(t!("catalogs.new"))
                    .disabled(!editable)
                    .on_click(cx.listener(|this, _, window, cx| this.open_catalog_form(None, window, cx))),
            )
            .child(tool(Button::new("catalog-edit")).outline().label(t!("catalogs.edit")).disabled(!editable || marked != 1).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(id) = &edit {
                    this.edit_catalog_row(id, window, cx);
                }
            })))
            .child(tool(Button::new("catalog-delete")).outline().icon(IconName::Delete).label(delete_label).disabled(!editable || marked == 0).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(id) = &delete {
                    this.delete_catalog_rows(id, window, cx);
                }
            })))
            .when(self.catalogs.list.replaceable(), |bar| {
                bar.child(
                    tool(Button::new("catalog-replace"))
                        .outline()
                        .icon(IconName::Replace)
                        .label(t!("catalogs.replace_go"))
                        .tooltip(t!("catalogs.replace_hint"))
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
                    tool(Button::new("catalog-import"))
                        .outline()
                        .icon(IconName::FolderOpen)
                        .label(t!("catalogs.import_indices"))
                        .tooltip(t!("catalogs.import_indices_hint"))
                        .disabled(!editable)
                        .on_click(cx.listener(|this, _, window, cx| this.open_index_guide(window, cx))),
                )
            })
    }

    /// The search over the list: the box and its button, beside the tabs.
    fn catalog_search(&self, cx: &mut Context<Self>) -> Div {
        div().flex().items_stretch().h_8().gap_1().w(px(360.)).flex_none().child(search_box(&self.catalogs.query, self.busy)).child(
            tool(Button::new("catalog-search"))
                .flex_none()
                .outline()
                .icon(IconName::Search)
                .tooltip(t!("project_browser.search"))
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.load_catalog(cx))),
        )
    }
}
