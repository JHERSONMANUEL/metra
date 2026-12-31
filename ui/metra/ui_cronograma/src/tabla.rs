//! The rows of the schedule: every title and partida of the budget in code order, each with its
//! days, dates, predecesoras, holgura and avance, and the Gantt bar beside it. The budget's
//! titles are shown as they are, never folded nor moved here (that is the budget's work); the
//! search shows what it finds with its titles (the sheet's tree: `metra_app::arbol`). A partida is edited in place like a spreadsheet: Enter or a double click
//! opens its cells (días, cuadrillas, inicio, fin, predecesoras, avance), Enter saves, Esc
//! cancels. Inicio and fin are picked on a calendar and saved at once: the inicio is the
//! «no comenzar antes de», the fin gives the working days from the inicio. Empty días come
//! from the metrado and the rendimiento.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{
    component::{
        Sizable,
        date_picker::{DatePicker, DatePickerEvent, DatePickerState},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::{RecordId, Rule};
use metra_cronograma::{Date, Source, TaskSettings, check_cycle, needed_crews, parse_links, write_links};
use metra_datos::BudgetItem;
use metra_datos::format::{display_code, money};
use metra_datos::search;
use rust_i18n::t;

use super::Schedule;
use super::flechas::{Arrow, ArrowIndex};
use super::gantt::Frame;
use metra_app::arbol::{SearchIn, Tree, search_in_picker};
use metra_app::errores::rule_in_words;
use metra_app::estilo::row_number::{gutter, numbered};
use metra_app::estilo::sheet_style::tree_row;
use metra_app::estilo::table::{ColWidths, Colors, ColEdge, cell, colors, grid_row, header_cell_resizable, header_row, input_cell, record_id};
use metra_app::fecha::{date_state, picked};
use metra_app::marks::{ListActions, Marks, keyed, markable};

pub(super) const CODE: f32 = 84.;
pub(super) const NAME: f32 = 240.;
const DAYS: f32 = 48.;
const CREWS: f32 = 52.;
const DATE: f32 = 82.;
const LINKS: f32 = 104.;
const FLOAT: f32 = 52.;
const PROGRESS: f32 = 54.;

/// What the rows keep: their search, the rows picked, the scroll and the row edited.
pub(super) struct TableState {
    tree: Tree,
    /// The search field, built on render (it needs a window).
    search: Option<(Entity<InputState>, Subscription)>,
    /// What is typed in it, in lower case; empty shows every row.
    query: String,
    search_in: SearchIn,
    /// The rows' names folded for the search: once per budget, and only once something is typed.
    names: Option<Rc<[String]>>,
    pub(super) marks: Marks,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) editor: Option<Editor>,
    /// The positions (in `snapshot.items`) drawn, worked out again when the budget or the search
    /// change, never per frame.
    rows: RefCell<Option<Rc<[usize]>>>,
    /// The arrows between those rows, indexed once per plan and search.
    pub(super) arrows: RefCell<Option<Rc<ArrowIndex>>>,
    /// Resizable column widths (`[Ítem, Nombre, Días, Cuad., Inicio, Fin, Pred., Holg., Avance]`).
    pub(super) cols: ColWidths<9>,
}

impl Default for TableState {
    fn default() -> Self {
        Self {
            tree: Tree::default(),
            search: None,
            query: String::new(),
            search_in: SearchIn::Name,
            names: None,
            marks: Marks::default(),
            scroll: UniformListScrollHandle::new(),
            editor: None,
            rows: RefCell::new(None),
            arrows: RefCell::new(None),
            cols: ColWidths::new(
                [CODE, NAME, DAYS, CREWS, DATE, DATE, LINKS, FLOAT, PROGRESS],
                [48., 100., 36., 38., 66., 66., 56., 38., 42.],
                [180., 560., 100., 110., 130., 130., 260., 110., 110.],
            ),
        }
    }
}

impl TableState {
    pub(super) fn forget_rows(&mut self) {
        *self.rows.get_mut() = None;
        *self.arrows.get_mut() = None;
    }

    /// Another budget: its names are read again for the search.
    pub(super) fn forget_names(&mut self) {
        self.names = None;
    }

    pub(super) fn reset_window_inputs(&mut self) {
        self.search = None;
        self.editor = None;
    }
}

/// The cells of the partida being edited.
pub(super) struct Editor {
    item: RecordId,
    /// Its place in the budget (and in the plan).
    at: usize,
    days: Entity<InputState>,
    crews: Entity<InputState>,
    start: Entity<DatePickerState>,
    finish: Entity<DatePickerState>,
    links: Entity<InputState>,
    progress: Entity<InputState>,
    _changes: Vec<Subscription>,
}

impl Schedule {
    /// The rows drawn: every row of the budget, or what the search finds.
    pub(super) fn rows(&self) -> Rc<[usize]> {
        self.table.rows.borrow_mut().get_or_insert_with(|| self.table.tree.rows(&self.snapshot.items).collect::<Vec<_>>().into()).clone()
    }

    fn row_order(&self) -> Vec<RecordId> {
        self.rows().iter().map(|&at| self.snapshot.items[at].id.clone()).collect()
    }

    /// Shows what the search finds in the budget on screen (everything when nothing is typed).
    pub(super) fn filter_rows(&mut self) {
        let names = match self.table.query.is_empty() {
            true => None,
            false => Some(self.table.names.get_or_insert_with(|| self.snapshot.items.iter().map(|item| search::fold(&item.item)).collect()).clone()),
        };
        self.table.tree.search(&self.snapshot.items, names.as_deref().unwrap_or_default(), &self.table.query, self.table.search_in);
        self.table.forget_rows();
    }

    fn search_in(&mut self, within: SearchIn, cx: &mut Context<Self>) {
        self.table.search_in = within;
        self.filter_rows();
        cx.notify();
    }

    /// Builds the search field once a window is at hand. Enter goes to the rows, on the first
    /// partida found.
    pub(super) fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.search.is_some() {
            return;
        }
        let initial = self.table.query.clone();
        let input = cx.new(|cx| {
            let state = InputState::new(window, cx).placeholder(t!("budget.search_sheet"));
            if initial.is_empty() { state } else { state.default_value(initial) }
        });
        let typed = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.table.query = state.read(cx).value().trim().to_lowercase();
                this.filter_rows();
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let rows = this.rows();
                let first = rows.iter().map(|&at| &this.snapshot.items[at]).find(|item| !item.is_title()).or_else(|| rows.first().map(|&at| &this.snapshot.items[at])).map(|item| item.id.clone());
                window.focus(&this.focus, cx);
                if let Some(id) = first {
                    this.reveal_row(&id);
                    this.table.marks.only(id);
                }
                cx.notify();
            }
            _ => {}
        });
        self.table.search = Some((input, typed));
    }

    /// The search field with its picker, for the tools over the rows.
    pub(super) fn search_field(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (search, _) = self.table.search.as_ref()?;
        Some(div().w_72().child(Input::new(search).small().cleanable(true).prefix(search_in_picker(self.table.search_in, cx.entity().downgrade(), Self::search_in))))
    }

    pub(super) fn reveal_row(&self, id: &RecordId) {
        if let Some(index) = self.rows().iter().position(|&at| self.snapshot.items[at].id == *id) {
            self.table.scroll.scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    fn col_widths(&self) -> [Pixels; 9] {
        [
            self.table.cols.px(0),
            self.table.cols.px(1),
            self.table.cols.px(2),
            self.table.cols.px(3),
            self.table.cols.px(4),
            self.table.cols.px(5),
            self.table.cols.px(6),
            self.table.cols.px(7),
            self.table.cols.px(8),
        ]
    }

    /// The heading of the rows and of the timeline beside them.
    pub(super) fn table_header(&self, frame: &Frame, cx: &mut Context<Self>) -> Div {
        let cols = self.col_widths();
        header_row(cx)
            .child(gutter(None, self.rows().len(), cx))
            .child(header_cell_resizable("sch-col-item", cols[0], t!("schedule.col_item"), 0, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-name", cols[1], t!("schedule.col_name"), 1, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-days", cols[2], t!("schedule.col_days"), 2, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-crews", cols[3], t!("schedule.col_crews"), 3, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-start", cols[4], t!("schedule.col_start"), 4, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-finish", cols[5], t!("schedule.col_finish"), 5, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-links", cols[6], t!("schedule.col_links"), 6, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-float", cols[7], t!("schedule.col_float"), 7, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(header_cell_resizable("sch-col-prog", cols[8], t!("schedule.col_progress"), 8, ColEdge::Right, |this| &mut this.table.cols, cx))
            .child(self.timeline(frame, cx))
    }

    /// The rows with their bars, a virtual list: only the rows in sight are built.
    pub(super) fn table_body(&self, frame: Rc<Frame>, cx: &mut Context<Self>) -> Div {
        let rows = self.rows();
        let count = rows.len();
        let cols = self.col_widths();
        let list = uniform_list(
            "schedule-rows",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let colors = colors(cx);
                // Only the arrows that cross the rows in sight reach them (O(log E + K)).
                let arrows: Vec<Arrow> = if frame.show.links { this.arrows().visible(&range) } else { Vec::new() };
                range.map(|index| numbered(index + 1, count, this.row(rows[index], index as u32, &arrows, &frame, cols, colors, cx), cx)).collect::<Vec<_>>()
            }),
        );
        let list = metra_app::estilo::scroll::scrolled(div().w_full().flex_1().min_h_0(), list, &self.table.scroll);
        keyed(
            self,
            list,
            |this| &this.focus,
            ListActions::<Self, RecordId> {
                marks: |this| &mut this.table.marks,
                order: Self::row_order,
                edit: |this, id, window, cx| this.edit_row(id, window, cx),
                // A partida's schedule is reset from its cells (empty them); nothing is deleted here.
                delete: |_, _, _, _| {},
                add: |_, _, _| {},
                reveal: Some(Self::reveal_row),
            },
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&self, at: usize, index: u32, arrows: &[Arrow], frame: &Frame, cols: [Pixels; 9], colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let item = &self.snapshot.items[at];
        let task = self.plan.as_ref().and_then(|plan| plan.tasks.get(at)).and_then(Option::as_ref);
        let settings = self.data.as_ref().and_then(|data| data.tasks.get(&item.id));
        let title = item.is_title();
        let editing = self.table.editor.as_ref().filter(|editor| editor.item == item.id);
        let row = markable(
            grid_row(cx).id(record_id("schedule-row", &item.id)),
            &item.id,
            &self.table.marks,
            |this| &mut this.table.marks,
            Self::row_order,
            |this, id, window, cx| this.edit_row(id, window, cx),
            cx,
        );
        // The same look as the budget's sheet, level by level (`tree_row`); the cells take its size.
        let row = tree_row(row, title, item.depth(), self.table.marks.has(&item.id), cx);
        let code = cell(Some(cols[0]), cx).child(div().truncate().child(display_code(&item.code)));
        let name = cell(Some(cols[1]), cx).child(div().truncate().child(SharedString::from(&item.item)));
        let row = row.child(code).child(name);
        let row = match (editing, task) {
            (Some(editor), _) => row
                .child(input_cell(Some(cols[2]), &editor.days, false, cx))
                .child(input_cell(Some(cols[3]), &editor.crews, false, cx))
                .child(date_cell(cols[4], &editor.start, task.map(|task| task.start), cx))
                .child(date_cell(cols[5], &editor.finish, task.map(|task| task.finish), cx))
                .child(input_cell(Some(cols[6]), &editor.links, false, cx))
                .child(cell(Some(cols[7]), cx))
                .child(input_cell(Some(cols[8]), &editor.progress, false, cx))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.table.editor = None;
                        cx.notify();
                    }
                })),
            (None, Some(task)) => {
                // Días typed by hand show as such; a partida with no metrado or rendimiento warns.
                let days =
                    div().child(task.days.to_string()).when(task.source == Source::Missing && !title, |days| days.text_color(colors.warning)).when(task.source == Source::Typed, |days| days.italic());
                // Días typed: the incidencia they give (jornadas ÷ días), in italics.
                let crews = match needed_crews(item, settings) {
                    Some(needed) => div().italic().child(money(needed, 2)),
                    None => div().child(settings.and_then(|settings| settings.crews).filter(|crews| *crews != 1.).map(|crews| money(crews, 2)).unwrap_or_default()),
                };
                let links = settings.map(|settings| write_links(&settings.links, |id| self.snapshot.item(id).map(|row| row.code.as_str()))).unwrap_or_default();
                let float = if title { String::new() } else { task.total_float.to_string() };
                let progress = settings.map(|settings| settings.progress).filter(|progress| *progress > 0.).map(|progress| format!("{} %", money(progress, 0))).unwrap_or_default();
                let start = div().child(task.start.display()).when(settings.is_some_and(|settings| settings.start.is_some()), |start| start.italic());
                row.child(cell(Some(cols[2]), cx).justify_end().child(days))
                    .child(cell(Some(cols[3]), cx).justify_end().child(crews))
                    .child(cell(Some(cols[4]), cx).justify_center().child(start))
                    .child(cell(Some(cols[5]), cx).justify_center().child(task.finish.display()))
                    .child(cell(Some(cols[6]), cx).child(div().truncate().child(links)))
                    .child(cell(Some(cols[7]), cx).justify_end().when(task.critical && !title, |cell| cell.text_color(colors.danger)).child(float))
                    .child(cell(Some(cols[8]), cx).justify_end().child(progress))
            }
            (None, None) => row
                .child(cell(Some(cols[2]), cx))
                .child(cell(Some(cols[3]), cx))
                .child(cell(Some(cols[4]), cx))
                .child(cell(Some(cols[5]), cx))
                .child(cell(Some(cols[6]), cx))
                .child(cell(Some(cols[7]), cx))
                .child(cell(Some(cols[8]), cx)),
        };
        row.child(self.bar_cell(at, index, arrows, task, settings, frame, colors, cx)).into_any_element()
    }

    /// Opens the cells of a partida (a title has none of its own).
    fn edit_row(&mut self, id: &RecordId, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || self.snapshot.item(id).is_none_or(BudgetItem::is_title) {
            return;
        }
        let settings = self.data.as_ref().and_then(|data| data.tasks.get(id)).cloned().unwrap_or_default();
        let codes = |link: &RecordId| self.snapshot.item(link).map(|row| row.code.as_str());
        let Some(at) = self.snapshot.item_position(id) else { return };
        let values = [
            (settings.days.map(|days| days.to_string()).unwrap_or_default(), t!("schedule.days_hint").to_string()),
            (settings.crews.map(|crews| money(crews, 2)).unwrap_or_default(), "1".to_owned()),
            (write_links(&settings.links, codes), t!("schedule.links_hint").to_string()),
            (if settings.progress > 0. { money(settings.progress, 2) } else { String::new() }, "0".to_owned()),
        ];
        let [days, crews, links, progress] = values.map(|(value, placeholder)| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value)));
        // The inicio shows the «no antes de» set (empty: as the predecesoras say); the fin starts
        // empty, the planned one as its placeholder.
        let start = date_state(settings.start, window, cx);
        let finish = date_state(None, window, cx);
        let mut changes: Vec<Subscription> = [&days, &crews, &links, &progress]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_row(cx);
                    }
                })
            })
            .collect();
        changes.push(cx.subscribe_in(&start, window, |this, _, _: &DatePickerEvent, window, cx| this.dates_picked(window, cx)));
        changes.push(cx.subscribe_in(&finish, window, |this, _, _: &DatePickerEvent, window, cx| this.dates_picked(window, cx)));
        links.update(cx, |state, cx| state.focus(window, cx));
        self.table.marks.only(id.clone());
        self.table.editor = Some(Editor { item: id.clone(), at, days, crews, start, finish, links, progress, _changes: changes });
        self.status.error = false;
        cx.notify();
    }

    /// The edited cells become the partida's settings, checked here (codes, cycles, numbers)
    /// before they are saved.
    fn save_row(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.table.editor else { return };
        let Some(data) = &self.data else { return };
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let item = editor.item.clone();
        let read = || -> Result<TaskSettings, Rule> {
            let whole = |text: String, wrong: Rule| -> Result<Option<u32>, Rule> { if text.is_empty() { Ok(None) } else { text.parse::<u32>().map(Some).map_err(|_| wrong) } };
            let days = whole(value(&editor.days), Rule::TaskDays { max: metra_cronograma::MAX_DAYS })?;
            let crews = match value(&editor.crews).replace(',', ".") {
                text if text.is_empty() => None,
                text => Some(text.parse::<f64>().ok().filter(|crews| crews.is_finite()).ok_or(Rule::Crews { max: metra_cronograma::MAX_CREWS })?),
            };
            let start = picked(editor.start.read(cx));
            let progress = match value(&editor.progress).trim_end_matches('%').trim().replace(',', ".") {
                text if text.is_empty() => 0.,
                text => text.parse::<f64>().ok().filter(|progress| progress.is_finite()).ok_or(Rule::Progress)?,
            };
            // Codes are a partida's (never a title's), as stored.
            let raw_links = value(&editor.links);
            let links = if raw_links.is_empty() {
                Vec::new()
            } else {
                let by_code: rustc_hash::FxHashMap<&str, &RecordId> = self.snapshot.items.iter().filter(|row| !row.is_title()).map(|row| (row.code.as_str(), &row.id)).collect();
                parse_links(&raw_links, &item, |code| by_code.get(code).map(|id| (*id).clone()))?
            };
            let waits_for = |at: &RecordId| data.tasks.get(at).map_or(&[][..], |task| task.links.as_slice());
            let code = |at: &RecordId| self.snapshot.item(at).map(|row| display_code(&row.code)).unwrap_or_default();
            check_cycle(&item, &links, waits_for, code)?;
            let settings = TaskSettings { days, crews, links, start, progress };
            settings.check()?;
            Ok(settings)
        };
        match read() {
            Ok(settings) if data.tasks.get(&item).is_some_and(|stored| *stored == settings) || (settings.is_empty() && !data.tasks.contains_key(&item)) => {
                self.table.editor = None;
                cx.notify();
            }
            Ok(settings) => self.save_task(item, settings, cx),
            Err(rule) => self.say_error(rule_in_words(&rule), cx),
        }
    }

    /// An inicio or a fin was picked: a fin gives the días from the inicio (the one picked, else
    /// the planned one), and the row is saved at once.
    fn dates_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wrong = {
            let (Some(editor), Some(data), Some(plan)) = (&self.table.editor, &self.data, &self.plan) else { return };
            match picked(editor.finish.read(cx)) {
                None => None,
                Some(finish) => {
                    let planned = plan.tasks.get(editor.at).and_then(Option::as_ref).map(|task| task.start);
                    let Some(start) = picked(editor.start.read(cx)).or(planned) else { return };
                    match data.calendar.workdays_between(start, finish) {
                        Some(days) => {
                            editor.days.update(cx, |state, cx| state.set_value(days.to_string(), window, cx));
                            None
                        }
                        None => Some(t!("schedule.finish_before_start", start = start.display()).to_string()),
                    }
                }
            }
        };
        match wrong {
            Some(message) => self.say_error(message, cx),
            None => self.save_row(cx),
        }
    }
}

/// A date cell of the row edited: a calendar to pick from, the planned date as its placeholder.
fn date_cell(width: Pixels, state: &Entity<DatePickerState>, planned: Option<Date>, cx: &mut Context<Schedule>) -> Div {
    let picker = DatePicker::new(state).xsmall().cleanable(true).placeholder(planned.map(Date::display).unwrap_or_default());
    cell(Some(width), cx).p_0().child(div().size_full().child(picker))
}
