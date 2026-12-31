//! Recursos diarios: how many workers (mano de obra) and machines (equipos) the works need on
//! each working day. A partida works with its ACU's cuadrilla (each labor and equipment row's
//! `crew_size`) times its incidencia of the day (`Profile`: full days, and a last one with what
//! is left), so the days add up to the ACU's exact horas. Each day adds up the partidas at work
//! on it; the limits per day (all workers, all machines, or one input) tell the days that go
//! over them or stay under. They never stop anything: `durations` only proposes crews.

use metra_comun::RecordId;
use rustc_hash::FxHashMap;

use super::ruta_critica::Plan;
use super::tareas::{MAX_CREWS, Source, TaskSettings, duration, profile};
use metra_datos::{BudgetItem, IndexedSnapshot, InputType};

/// The incidencia typed days give a partida (its jornadas spread over them). None when its
/// days come from the rendimiento, or it is a hito.
pub fn needed_crews(item: &BudgetItem, settings: Option<&TaskSettings>) -> Option<f64> {
    let (_, source) = duration(item, settings);
    (source == Source::Typed).then(|| profile(item, settings)).flatten().map(|profile| profile.rate)
}

/// The cuadrillas a partida has at work on a full day (1 for a hito).
pub fn crews_at_work(item: &BudgetItem, settings: Option<&TaskSettings>) -> f64 {
    profile(item, settings).map_or(1., |profile| profile.rate)
}

/// One labor or equipment input of the works.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub input: RecordId,
    pub name: String,
    pub unit: String,
    /// Mano de obra (else equipos).
    pub labor: bool,
    /// The most needed on one day, and the first day it is (working day from the start).
    pub peak: f64,
    pub peak_day: u32,
    /// Total resource-days across the entire schedule (precomputed once, zero per-frame sums).
    pub total: f64,
}

/// What the works need each working day.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    /// Working days from the start of the works.
    pub days: u32,
    /// Mano de obra first, then equipos; by name.
    pub resources: Vec<Resource>,
    /// `resources × days`, resource by resource.
    per_day: Vec<f64>,
    /// Workers on each day (every labor input).
    pub workers: Vec<f64>,
    /// Machines on each day (every equipment input).
    pub machines: Vec<f64>,
    /// Each row of the budget (same order): the workers and the machines it has on a day at work.
    pub by_item: Vec<(f64, f64)>,
}

impl Resources {
    pub fn row(&self, at: usize) -> &[f64] {
        let width = self.days as usize;
        self.per_day.get(at * width..(at + 1) * width).unwrap_or(&[])
    }

    /// The days whose workers (or machines) go over `limit`.
    pub fn over(daily: &[f64], limit: f64) -> impl Iterator<Item = u32> + use<'_> {
        daily.iter().enumerate().filter(move |(_, count)| **count > limit + 1e-6).map(|(day, _)| day as u32)
    }

    /// The days whose workers (or machines) stay under `least` (none at work, too).
    pub fn under(daily: &[f64], least: f64) -> impl Iterator<Item = u32> + use<'_> {
        daily.iter().enumerate().filter(move |(_, count)| **count < least - 1e-6).map(|(day, _)| day as u32)
    }
}

/// The most of workers or machines a limit may say.
pub const MAX_LIMIT: f64 = 9_999.;

/// The most and the fewest of one labor or equipment input a day (none: no limit).
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceLimit {
    pub input: RecordId,
    pub most: Option<f64>,
    pub least: Option<f64>,
}

impl ResourceLimit {
    /// The same with what is out of range left out; none when nothing is left.
    pub fn checked(self) -> Option<Self> {
        let count = |value: Option<f64>| value.filter(|value| *value > 0. && *value <= MAX_LIMIT);
        let limit = Self { most: count(self.most), least: count(self.least), ..self };
        (limit.most.is_some() || limit.least.is_some()).then_some(limit)
    }
}

/// The daily limits of the works, stored with the project: the most workers and machines a day
/// (also what a partida may take when its duration is worked out), the most crews of one
/// partida and the fewest workers a day should have. None: no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub crews: Option<u32>,
    pub workers: Option<f64>,
    pub machines: Option<f64>,
    pub least: Option<f64>,
}

impl Limits {
    /// The same with what is out of range left out (none).
    pub fn checked(self) -> Self {
        let count = |value: Option<f64>| value.filter(|value| *value > 0. && *value <= MAX_LIMIT);
        Self { crews: self.crews.filter(|crews| (1..=MAX_CREWS).contains(crews)), workers: count(self.workers), machines: count(self.machines), least: count(self.least) }
    }

    /// The most crews of a partida: the ones set; without them, as many as the workers or
    /// machines allow, or one when no limit is set.
    pub fn crews(&self) -> u32 {
        let any = self.workers.is_some() || self.machines.is_some();
        self.crews.unwrap_or(if any { MAX_CREWS } else { 1 }).clamp(1, MAX_CREWS)
    }
}

/// The workers and the machines of one of a partida's cuadrillas (its ACU's `crew_size`).
fn cuadrilla(snapshot: &IndexedSnapshot, item: &RecordId) -> (f64, f64) {
    let (mut workers, mut machines) = (0., 0.);
    for acu in snapshot.acu_rows(item).filter(|acu| acu.crew_size.get() > 0.) {
        let Some(input) = snapshot.input(&acu.input_id).filter(|input| InputType::uses_crew(&input.type_id)) else { continue };
        if InputType::is_labor(&input.type_id) {
            workers += acu.crew_size.get();
        } else {
            machines += acu.crew_size.get();
        }
    }
    (workers, machines)
}

/// Calcular duración de partidas: each partida with metrado and rendimiento works with as many
/// crews as `limits` allow (no more than its work needs, one at least), and its days come from
/// them (typed days are cleared). Predecesoras, starts and avance stay. Only the partidas that
/// change, in the budget's order.
pub fn durations(snapshot: &IndexedSnapshot, settings: &FxHashMap<RecordId, TaskSettings>, limits: Limits) -> Vec<(RecordId, TaskSettings)> {
    let mut changed = Vec::new();
    for item in snapshot.items.iter().filter(|item| !item.is_title()) {
        let (metrado, productivity) = (item.total_quantity.get(), item.productivity.get());
        if !(metrado > 0. && productivity > 0.) {
            continue;
        }
        let (workers, machines) = cuadrilla(snapshot, &item.id);
        let mut crews = f64::from(limits.crews());
        for (limit, per_crew) in [(limits.workers, workers), (limits.machines, machines)] {
            if let Some(limit) = limit.filter(|_| per_crew > 0.) {
                crews = crews.min((limit / per_crew + 1e-9).floor());
            }
        }
        // More crews than days of work for one would stand idle.
        let crews = crews.min((metrado / productivity - 1e-9).ceil()).max(1.) as u32;
        let next_crews = (crews > 1).then_some(f64::from(crews));
        let current = settings.get(&item.id);
        let cur_days = current.and_then(|s| s.days);
        let cur_crews = current.and_then(|s| s.crews).unwrap_or(1.);
        if cur_days.is_some() || next_crews.unwrap_or(1.) != cur_crews {
            let mut next = current.cloned().unwrap_or_default();
            next.days = None;
            next.crews = next_crews;
            changed.push((item.id.clone(), next));
        }
    }
    changed
}

/// What the budget scheduled as `plan` needs each working day.
pub fn resources(snapshot: &IndexedSnapshot, plan: &Plan, settings: &FxHashMap<RecordId, TaskSettings>) -> Resources {
    let width = plan.workdays as usize;
    let items = &snapshot.items;
    let mut rows = vec![u32::MAX; snapshot.inputs.len()];
    let mut resources: Vec<Option<Resource>> = Vec::new();
    // Per-resource change arrays (+ where a partida starts, − where it ends): each resource
    // allocates its own row once, avoiding O(R² · W) flat-vec reallocations as new resources appear.
    let mut steps: Vec<Vec<f64>> = Vec::new();
    let mut by_item = vec![(0., 0.); items.len()];
    for (at, item) in items.iter().enumerate().filter(|(_, item)| !item.is_title()) {
        let Some(task) = plan.tasks.get(at).and_then(Option::as_ref) else { continue };
        if task.ef <= task.es {
            continue;
        }
        let Some(profile) = profile(item, settings.get(&item.id)) else { continue };
        for acu in snapshot.acu_rows(&item.id) {
            let count = acu.crew_size.get() * profile.rate;
            if count <= 0. {
                continue;
            }
            let Some(input_idx) = snapshot.input_at(&acu.input_id) else { continue };
            let input = &snapshot.inputs[input_idx];
            if !InputType::uses_crew(&input.type_id) {
                continue;
            }
            let labor = InputType::is_labor(&input.type_id);
            let row = if rows[input_idx] != u32::MAX {
                rows[input_idx] as usize
            } else {
                let next = resources.len();
                rows[input_idx] = next as u32;
                resources.push(Some(Resource { input: input.id.clone(), name: input.name.clone(), unit: input.unit_name.clone(), labor, peak: 0., peak_day: 0, total: 0. }));
                steps.push(vec![0.; width + 1]);
                next
            };
            let line = &mut steps[row];
            // Full days from its start; the last one has what is left.
            let last = acu.crew_size.get() * profile.last;
            line[(task.es as usize).min(width)] += count;
            line[(task.ef.saturating_sub(1).max(task.es) as usize).min(width)] -= count - last;
            line[(task.ef as usize).min(width)] -= last;
            if labor {
                by_item[at].0 += count;
            } else {
                by_item[at].1 += count;
            }
        }
    }
    let mut order: Vec<usize> = (0..resources.len()).collect();
    order.sort_by(|&a, &b| {
        let ra = resources[a].as_ref().unwrap();
        let rb = resources[b].as_ref().unwrap();
        rb.labor.cmp(&ra.labor).then_with(|| ra.name.cmp(&rb.name))
    });
    let mut per_day = Vec::with_capacity(order.len() * width);
    let (mut workers, mut machines) = (vec![0.; width], vec![0.; width]);
    let mut sorted = Vec::with_capacity(order.len());
    for &row in &order {
        let mut resource = resources[row].take().unwrap();
        let line = std::mem::take(&mut steps[row]);
        let mut running = 0.;
        for (day, step) in line[..width].iter().enumerate() {
            running += step;
            // What a sum of fractions leaves over a whole number is not a worker.
            let count = if running.abs() < 1e-9 { 0. } else { running };
            per_day.push(count);
            resource.total += count;
            if count > resource.peak + 1e-9 {
                (resource.peak, resource.peak_day) = (count, day as u32);
            }
            if resource.labor {
                workers[day] += count;
            } else {
                machines[day] += count;
            }
        }
        sorted.push(resource);
    }
    Resources { days: plan.workdays, resources: sorted, per_day, workers, machines, by_item }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendario::{Calendar, Date};
    use crate::ruta_critica::schedule;
    use crate::tareas::tests::item;
    use metra_datos::{AcuRow, Amount, BudgetSnapshot, ProjectInput, Sheet};
    use std::sync::Arc;

    fn input(key: &str, kind: &str) -> ProjectInput {
        ProjectInput {
            id: RecordId::new("project_input", key),
            input: RecordId::new("input", key),
            name: key.to_owned(),
            price: Amount::new(10.),
            unit_name: "hh".into(),
            type_id: RecordId::new("input_type", kind),
            type_name: kind.to_owned(),
            index: None,
        }
    }

    #[test]
    fn typed_days_give_the_crews_and_each_day_adds_up_its_partidas() {
        // A: 100 m3 at 10 m3/day with a cuadrilla of 1 operario + 2 peones + 1 mezcladora, typed
        // as 5 days: 2 crews. B: 15 m3 at 10 m3/day, after nothing: 1.5 jornadas, so a full day
        // and a half one.
        let a = item("01", 100., 10.);
        let b = item("02", 15., 10.);
        let (operario, peon, mixer) = (input("operario", "labor"), input("peon", "labor"), input("mezcladora", "equipment"));
        let acu = |key: &str, of: &BudgetItem, input: &ProjectInput, crew: f64| AcuRow {
            id: RecordId::new("project_acu", key),
            item_id: of.id.clone(),
            input_id: input.id.clone(),
            quantity: Amount::default(),
            crew_size: Amount::new(crew),
            waste: Amount::default(),
            labor_base: Amount::default(),
            applied_price: Amount::default(),
            partial_cost: Amount::default(),
        };
        let acus = vec![acu("1", &a, &operario, 1.), acu("2", &a, &peon, 2.), acu("3", &a, &mixer, 1.), acu("4", &b, &peon, 3.)];
        let sheet = Sheet { items: vec![a.clone(), b.clone()], inputs: vec![operario, peon, mixer], acus, ..Default::default() };
        let snapshot = IndexedSnapshot::new(BudgetSnapshot {
            project: RecordId::new("projects", "p"),
            sheet: Arc::new(sheet),
            overhead: Default::default(),
            footer: Default::default(),
            footer_templates: Default::default(),
            overhead_templates: Default::default(),
            steel_bars: Default::default(),
        });
        let mut settings = FxHashMap::default();
        settings.insert(a.id.clone(), TaskSettings { days: Some(5), ..Default::default() });
        assert_eq!(needed_crews(&a, settings.get(&a.id)), Some(2.));
        assert_eq!(needed_crews(&b, None), None, "days from the rendimiento");
        let calendar = Calendar::new(0b1_1111, Vec::new()).unwrap();
        let plan = schedule(&snapshot.items, &settings, &calendar, Date::parse("2026-01-26").unwrap());
        let found = resources(&snapshot, &plan, &settings);
        assert_eq!(found.resources.iter().map(|resource| resource.name.as_str()).collect::<Vec<_>>(), ["operario", "peon", "mezcladora"], "labor first");
        // Both start on day 0: 2 + 4 + 3 workers, then B's half day, then A's 6.
        assert_eq!(found.workers, [9., 7.5, 6., 6., 6.]);
        assert_eq!(found.machines, [2.; 5]);
        assert_eq!((found.resources[1].peak, found.resources[1].peak_day), (7., 0));
        assert_eq!(Resources::over(&found.workers, 8.).collect::<Vec<_>>(), [0]);
        assert_eq!(found.by_item, [(6., 2.), (3., 0.)]);
        assert_eq!(Resources::under(&found.workers, 7.).collect::<Vec<_>>(), [2, 3, 4]);

        // A's cuadrilla has 3 workers and 1 machine, B's 3 workers: 10 workers allow 3 crews,
        // 2 machines 2 for A; B's 1.5 jornadas need no more than 2. A's typed days go.
        let limits = Limits { crews: Some(5), workers: Some(10.), machines: Some(2.), least: None };
        assert_eq!(Limits { crews: None, ..limits }.crews(), MAX_CREWS, "the workers and machines set it");
        let found = durations(&snapshot, &settings, limits);
        assert_eq!(found, [(a.id.clone(), TaskSettings { crews: Some(2.), ..Default::default() }), (b.id, TaskSettings { crews: Some(2.), ..Default::default() })]);
        let one = Limits::default();
        assert_eq!(Limits { crews: Some(0), workers: Some(-1.), machines: Some(1e6), least: Some(3.) }.checked(), Limits { least: Some(3.), ..Limits::default() });
        assert_eq!(one.crews(), 1);
        assert_eq!(durations(&snapshot, &settings, one), [(a.id, TaskSettings::default())], "B already works with one");
    }
}
