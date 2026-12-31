//! The limits' side panel (Configurar ▸ Límites, or the button of the recursos tab): the
//! limits of the whole works (most workers and machines a day, fewest workers a day, most
//! cuadrillas a partida for «Calcular duración») and the limits of single inputs, picked from
//! a searchable list of the project's labor and equipment. Limits only warn: the charts and
//! «Verificar» mark the days over or under them; nothing is moved or refused. Each field is
//! saved with the project as it is left (Enter or leaving it).

use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        searchable_list::{SearchableListItem, SearchableVec},
        select::{Select, SelectEvent, SelectState},
    },
    prelude::FluentBuilder,
    *,
};
use metra_comun::RecordId;
use metra_cronograma::{Limits, MAX_CREWS, MAX_LIMIT, ResourceLimit};
use metra_datos::InputType;
use rust_i18n::t;

use super::Schedule;

/// A labor or equipment input to pick.
#[derive(Clone)]
struct Choice {
    input: RecordId,
    name: SharedString,
    unit: SharedString,
    labor: bool,
}

impl SearchableListItem for Choice {
    type Value = RecordId;

    fn title(&self) -> SharedString {
        self.name.clone()
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let kind = if self.labor { t!("schedule.labor") } else { t!("schedule.equipment") };
        div().flex().items_center().gap_2().child(div().flex_1().truncate().child(self.name.clone())).child(div().text_xs().text_color(cx.theme().muted_foreground).child(kind.to_string()))
    }

    fn value(&self) -> &RecordId {
        &self.input
    }
}

/// One input's limits on screen.
struct Row {
    choice: Choice,
    most: Entity<InputState>,
    least: Entity<InputState>,
    _subs: [Subscription; 2],
}

pub(super) struct LimitsPanel {
    schedule: WeakEntity<Schedule>,
    workers: Entity<InputState>,
    machines: Entity<InputState>,
    least: Entity<InputState>,
    crews: Entity<InputState>,
    picker: Entity<SelectState<SearchableVec<Choice>>>,
    rows: Vec<Row>,
    error: Option<SharedString>,
    subscriptions: Vec<Subscription>,
}

/// A count as typed: empty is none, else a number over 0 and up to `max`.
fn count(text: &str, max: f64) -> Result<Option<f64>, ()> {
    let text = text.trim().replace(',', ".");
    match text.parse::<f64>() {
        _ if text.is_empty() => Ok(None),
        Ok(value) if value > 0. && value <= max => Ok(Some(value)),
        _ => Err(()),
    }
}

fn shown(value: Option<f64>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

impl LimitsPanel {
    fn new(schedule: WeakEntity<Schedule>, limits: Limits, inputs: Vec<(ResourceLimit, Choice)>, choices: Vec<Choice>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |value: Option<f64>, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(t!("schedule.no_limit")).default_value(shown(value)));
        let workers = field(limits.workers, window, cx);
        let machines = field(limits.machines, window, cx);
        let least = field(limits.least, window, cx);
        let crews = field(limits.crews.map(f64::from), window, cx);
        let picker = cx.new(|cx| SelectState::new(SearchableVec::new(choices), None, window, cx).searchable(true));
        let mut panel = Self { schedule, workers, machines, least, crews, picker, rows: Vec::new(), error: None, subscriptions: Vec::new() };
        for input in [panel.workers.clone(), panel.machines.clone(), panel.least.clone(), panel.crews.clone()] {
            panel.watch(&input, cx);
        }
        let picked = cx.subscribe_in(&panel.picker, window, |this, picker, event: &SelectEvent<SearchableVec<Choice>>, window, cx| {
            let SelectEvent::Confirm(Some(input)) = event else { return };
            let choice = this.choice(input, cx);
            picker.update(cx, |picker, cx| picker.set_selected_index(None, window, cx));
            if let Some(choice) = choice.filter(|choice| !this.rows.iter().any(|row| row.choice.input == choice.input)) {
                this.add_row(None, None, choice, window, cx);
                if let Some(row) = this.rows.last() {
                    row.most.update(cx, |state, cx| state.focus(window, cx));
                }
                cx.notify();
            }
        });
        panel.subscriptions.push(picked);
        for (limit, choice) in inputs {
            panel.add_row(limit.most, limit.least, choice, window, cx);
        }
        panel
    }

    /// The input picked in the list, with its name.
    fn choice(&self, input: &RecordId, cx: &App) -> Option<Choice> {
        let schedule = self.schedule.upgrade()?;
        let snapshot = &schedule.read(cx).snapshot;
        snapshot.input(input).map(|found| Choice { input: found.id.clone(), name: found.name.clone().into(), unit: found.unit_name.clone().into(), labor: InputType::is_labor(&found.type_id) })
    }

    fn add_row(&mut self, most: Option<f64>, least: Option<f64>, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let most = cx.new(|cx| InputState::new(window, cx).placeholder("—").default_value(shown(most)));
        let least = cx.new(|cx| InputState::new(window, cx).placeholder("—").default_value(shown(least)));
        let subs = [self.subscribe_input(&most, cx), self.subscribe_input(&least, cx)];
        self.rows.push(Row { choice, most, least, _subs: subs });
    }

    fn subscribe_input(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.save(cx);
            }
        })
    }

    /// Saves every limit when a field is left.
    fn watch(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        let watched = self.subscribe_input(input, cx);
        self.subscriptions.push(watched);
    }

    fn remove(&mut self, input: &RecordId, cx: &mut Context<Self>) {
        self.rows.retain(|row| row.choice.input != *input);
        self.save(cx);
    }

    /// Reads every field; one out of range is said and nothing is saved.
    fn save(&mut self, cx: &mut Context<Self>) {
        let read = |input: &Entity<InputState>, max: f64| count(&input.read(cx).value(), max);
        let limits = (|| -> Result<(Limits, Vec<ResourceLimit>), ()> {
            let crews = read(&self.crews, f64::from(MAX_CREWS))?.map(|crews| crews.floor().max(1.) as u32);
            let limits = Limits { workers: read(&self.workers, MAX_LIMIT)?, machines: read(&self.machines, MAX_LIMIT)?, least: read(&self.least, MAX_LIMIT)?, crews };
            let rows = self
                .rows
                .iter()
                .map(|row| Ok(ResourceLimit { input: row.choice.input.clone(), most: read(&row.most, MAX_LIMIT)?, least: read(&row.least, MAX_LIMIT)? }))
                .collect::<Result<Vec<_>, ()>>()?;
            Ok((limits, rows))
        })();
        let Ok((limits, rows)) = limits else {
            self.error = Some(t!("schedule.limit_wrong", max = MAX_LIMIT).into());
            return cx.notify();
        };
        self.error = None;
        let _ = self.schedule.update(cx, |schedule, cx| schedule.set_all_limits(limits, rows, cx));
        cx.notify();
    }
}

/// A heading with its explanation.
fn section(title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    div().flex().flex_col().gap_0p5().child(div().text_sm().font_semibold().child(title.into())).child(div().text_xs().text_color(cx.theme().muted_foreground).child(hint.into()))
}

/// A labeled field of the whole works' limits.
fn field(label: impl Into<SharedString>, hint: Option<std::borrow::Cow<'static, str>>, input: &Entity<InputState>, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().font_semibold().child(label.into()))
        .child(Input::new(input).small())
        .children(hint.map(|hint| div().text_xs().text_color(cx.theme().muted_foreground).child(SharedString::from(hint))))
}

impl Render for LimitsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let works = div()
            .grid()
            .grid_cols(2)
            .gap_3()
            .child(field(t!("schedule.workers_limit"), None, &self.workers, cx))
            .child(field(t!("schedule.machines_limit"), None, &self.machines, cx))
            .child(field(t!("schedule.workers_least"), None, &self.least, cx))
            .child(field(t!("schedule.crews_limit"), Some(t!("schedule.crews_limit_hint")), &self.crews, cx));
        let heading = div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h_7()
            .text_xs()
            .text_color(muted)
            .child(div().flex_1().child(t!("schedule.col_resource").to_string()))
            .child(div().w_20().child(t!("schedule.most_day").to_string()))
            .child(div().w_20().child(t!("schedule.least_day").to_string()))
            .child(div().w_7());
        let rows = self.rows.iter().map(|row| {
            let input = row.choice.input.clone();
            let kind = if row.choice.labor { IconName::Users } else { IconName::Settings };
            div()
                .id(SharedString::from(format!("limit-{:?}", row.choice.input)))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(border)
                .child(Icon::new(kind).small().text_color(muted))
                .child(
                    div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_sm().child(row.choice.name.clone())).child(div().text_xs().text_color(muted).child(row.choice.unit.clone())),
                )
                .child(div().w_20().child(Input::new(&row.most).small()))
                .child(div().w_20().child(Input::new(&row.least).small()))
                .child(
                    Button::new(SharedString::from(format!("limit-remove-{:?}", row.choice.input)))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Delete)
                        .tooltip(t!("schedule.limit_remove"))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(&input, cx))),
                )
        });
        let inputs = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(border)
            .rounded_md()
            .child(heading)
            .children(rows)
            .when(self.rows.is_empty(), |list| list.child(div().px_3().py_4().border_t_1().border_color(border).text_xs().text_color(muted).child(t!("schedule.no_input_limits").to_string())));
        div()
            .flex()
            .flex_col()
            .gap_5()
            .pb_4()
            .child(div().text_xs().text_color(muted).child(t!("schedule.limits_intro").to_string()))
            .child(div().flex().flex_col().gap_3().child(section(t!("schedule.limits_works"), t!("schedule.limits_works_hint"), cx)).child(works))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(section(t!("schedule.limits_inputs"), t!("schedule.limits_inputs_hint"), cx))
                    .child(Select::new(&self.picker).small().placeholder(t!("schedule.add_input")).search_placeholder(t!("schedule.search_input")).icon(IconName::Plus))
                    .child(inputs),
            )
            .children(self.error.clone().map(|error| div().text_xs().text_color(cx.theme().danger).child(error)))
    }
}

impl Schedule {
    /// Opens the limits' side panel with what is stored.
    pub(super) fn open_limits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else { return };
        let choice = |input: &metra_datos::ProjectInput| Choice {
            input: input.id.clone(),
            name: input.name.clone().into(),
            unit: input.unit_name.clone().into(),
            labor: InputType::is_labor(&input.type_id),
        };
        let mut choices: Vec<Choice> = self.snapshot.sheet.inputs.iter().filter(|input| InputType::priced_by_crew(&input.type_id, &input.unit_name)).map(choice).collect();
        choices.sort_by(|a, b| b.labor.cmp(&a.labor).then_with(|| a.name.cmp(&b.name)));
        let inputs: Vec<(ResourceLimit, Choice)> = data.resource_limits.iter().filter_map(|limit| Some((limit.clone(), self.snapshot.input(&limit.input).map(choice)?))).collect();
        let (limits, weak) = (data.limits, cx.entity().downgrade());
        let panel = cx.new(|cx| LimitsPanel::new(weak, limits, inputs, choices, window, cx));
        window.open_sheet(cx, move |sheet, _, _| sheet.title(SharedString::from(t!("schedule.limits_title"))).size(px(480.)).child(panel.clone()));
    }
}
