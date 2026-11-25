//! Actividades: the partidas of the budget as tasks. A partida needs metrado ÷ rendimiento
//! jornadas of its cuadrilla; its incidencia (cuadrillas a day: 2, 1, 0.3…) spreads them over
//! days, each day full but the last, which takes what is left. A duration typed instead (0: a
//! hito) spreads them evenly. What the user set for a partida (`TaskSettings`) is all the
//! schedule stores; titles are never tasks: they span what they hold.

use super::calendario::Date;
use super::dependencias::Link;
use crate::comun::rule::Rule;
use crate::presupuesto::BudgetItem;

/// The longest duration accepted: a hundred years of working days.
pub const MAX_DAYS: u32 = 36_500;
/// Most cuadrillas a day one partida may work with.
pub const MAX_CREWS: u32 = 99;
/// The least incidencia a partida may have: a hundredth of a cuadrilla a day.
pub const MIN_RATE: f64 = 0.01;

/// What the user set for one partida. A partida with nothing set has no stored row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskSettings {
    /// Working days typed by hand (0: a hito); none: from metrado and rendimiento.
    pub days: Option<u32>,
    /// Incidencia: cuadrillas at work a day (1 when none; 0.3: a part of the day). The days
    /// from the rendimiento divide by it.
    pub crews: Option<f64>,
    pub links: Vec<Link>,
    /// «No comenzar antes de»: where a bar dragged on the Gantt was left.
    pub start: Option<Date>,
    /// Avance real, 0–100 %.
    pub progress: f64,
}

impl TaskSettings {
    /// Nothing set: the stored row goes.
    pub fn is_empty(&self) -> bool {
        self.days.is_none() && self.crews.is_none_or(|crews| crews == 1.) && self.links.is_empty() && self.start.is_none() && self.progress == 0.
    }

    /// Checks what a user may type.
    pub fn check(&self) -> Result<(), Rule> {
        if self.days.is_some_and(|days| days > MAX_DAYS) {
            return Err(Rule::TaskDays { max: MAX_DAYS });
        }
        if self.crews.is_some_and(|crews| !(MIN_RATE..=f64::from(MAX_CREWS)).contains(&crews)) {
            return Err(Rule::Crews { max: MAX_CREWS });
        }
        if !(0. ..=100.).contains(&self.progress) {
            return Err(Rule::Progress);
        }
        Ok(())
    }
}

/// Where a partida's duration comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Typed by hand.
    Typed,
    /// Metrado ÷ (rendimiento × incidencia).
    Yield,
    /// No metrado or no rendimiento: one day until one is given.
    Missing,
}

/// The jornadas of its cuadrilla a partida needs: metrado ÷ rendimiento; none without both.
pub fn jornadas(item: &BudgetItem) -> Option<f64> {
    let (metrado, productivity) = (item.total_quantity.get(), item.productivity.get());
    (metrado > 0. && productivity > 0.).then(|| metrado / productivity)
}

/// A partida's working days and where they come from.
pub fn duration(item: &BudgetItem, settings: Option<&TaskSettings>) -> (u32, Source) {
    if let Some(days) = settings.and_then(|settings| settings.days) {
        return (days, Source::Typed);
    }
    let Some(jornadas) = jornadas(item) else { return (1, Source::Missing) };
    let rate = settings.and_then(|settings| settings.crews).unwrap_or(1.).max(MIN_RATE);
    // A hair under the whole number stays in it: 10 ÷ (10/3 × 3) is 3 days, not 4.
    let days = (jornadas / rate - 1e-9).ceil().clamp(1., MAX_DAYS as f64);
    (days as u32, Source::Yield)
}

/// How a partida's cuadrillas work over its days: `rate` each day but the last, which has
/// `last` (no more than `rate`). 1.5 jornadas at 1 a day: 1 and 0.5; 2.85 at 0.3: 0.3 nine
/// days and 0.15.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub days: u32,
    pub rate: f64,
    pub last: f64,
}

impl Profile {
    /// The cuadrillas at work on `day` (0: its first).
    pub fn on(&self, day: u32) -> f64 {
        match day {
            day if day + 1 < self.days => self.rate,
            day if day + 1 == self.days => self.last,
            _ => 0.,
        }
    }
}

/// How a partida's cuadrillas work over its days; none for a hito. Without metrado or
/// rendimiento it works one cuadrilla (its incidencia) every day; with days typed the
/// incidencia is kept when it fills them, else its jornadas spread evenly.
pub fn profile(item: &BudgetItem, settings: Option<&TaskSettings>) -> Option<Profile> {
    let (days, _) = duration(item, settings);
    if days == 0 {
        return None;
    }
    let typed = settings.and_then(|settings| settings.crews).map(|rate| rate.max(MIN_RATE));
    let rate = typed.unwrap_or(1.);
    let Some(jornadas) = jornadas(item) else { return Some(Profile { days, rate, last: rate }) };
    let last = jornadas - rate * f64::from(days - 1);
    if last > 1e-9 && last <= rate + 1e-9 {
        return Some(Profile { days, rate, last: last.min(rate) });
    }
    let even = jornadas / f64::from(days);
    Some(Profile { days, rate: even, last: even })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::comun::RecordId;
    use crate::presupuesto::Amount;

    pub(in crate::cronograma) fn item(code: &str, metrado: f64, productivity: f64) -> BudgetItem {
        BudgetItem {
            id: RecordId::new("project_item", code),
            item: format!("Partida {code}"),
            code: code.to_owned(),
            kind: "item".into(),
            parent: None,
            unit: "m3".into(),
            specs: String::new(),
            productivity: Amount::new(productivity),
            hours_per_day: Amount::new(8.),
            total_quantity: Amount::new(metrado),
            unit_cost: Amount::default(),
            total_cost: Amount::default(),
            quantities: Vec::new(),
            steel: Vec::new(),
        }
    }

    #[test]
    fn days_come_from_metrado_yield_and_crews_unless_typed() {
        assert_eq!(duration(&item("01", 100., 25.), None), (4, Source::Yield));
        assert_eq!(duration(&item("01", 101., 25.), None), (5, Source::Yield), "a part of a day is a day");
        assert_eq!(duration(&item("01", 10., 10. / 3.), None), (3, Source::Yield), "no float noise");
        assert_eq!(duration(&item("01", 1., 25.), None), (1, Source::Yield));
        let crews = TaskSettings { crews: Some(2.), ..Default::default() };
        assert_eq!(duration(&item("01", 100., 25.), Some(&crews)), (2, Source::Yield));
        let typed = TaskSettings { days: Some(0), ..Default::default() };
        assert_eq!(duration(&item("01", 100., 25.), Some(&typed)), (0, Source::Typed), "a hito");
        assert_eq!(duration(&item("01", 0., 25.), None), (1, Source::Missing));
        assert_eq!(duration(&item("01", 10., 0.), None), (1, Source::Missing));
        let part = TaskSettings { crews: Some(0.3), ..Default::default() };
        assert_eq!(duration(&item("01", 285., 100.), Some(&part)), (10, Source::Yield), "2.85 jornadas at 0.3 a day");
    }

    #[test]
    fn the_last_day_takes_what_is_left() {
        let close = |profile: Option<Profile>, days: u32, rate: f64, last: f64| {
            let profile = profile.unwrap();
            assert_eq!(profile.days, days);
            assert!((profile.rate - rate).abs() < 1e-9 && (profile.last - last).abs() < 1e-9, "{profile:?}");
        };
        close(profile(&item("01", 900., 600.), None), 2, 1., 0.5);
        close(profile(&item("01", 285., 100.), Some(&TaskSettings { crews: Some(0.3), ..Default::default() })), 10, 0.3, 0.15);
        close(profile(&item("01", 500., 100.), Some(&TaskSettings { crews: Some(2.), ..Default::default() })), 3, 2., 1.);
        close(profile(&item("01", 900., 600.), Some(&TaskSettings { days: Some(2), ..Default::default() })), 2, 1., 0.5);
        close(profile(&item("01", 900., 600.), Some(&TaskSettings { days: Some(3), ..Default::default() })), 3, 0.5, 0.5);
        close(profile(&item("01", 0., 600.), None), 1, 1., 1.);
        assert_eq!(profile(&item("01", 900., 600.), Some(&TaskSettings { days: Some(0), ..Default::default() })), None, "a hito");
        let on = profile(&item("01", 900., 600.), None).unwrap();
        assert_eq!([on.on(0), on.on(1), on.on(2)], [1., 0.5, 0.]);
    }

    #[test]
    fn settings_are_checked_and_empty_ones_dropped() {
        assert!(TaskSettings::default().is_empty());
        assert!(TaskSettings { crews: Some(1.), ..Default::default() }.is_empty(), "one crew is the default");
        assert!(!TaskSettings { progress: 10., ..Default::default() }.is_empty());
        assert_eq!(TaskSettings { crews: Some(0.), ..Default::default() }.check(), Err(Rule::Crews { max: MAX_CREWS }));
        assert_eq!(TaskSettings { crews: Some(0.3), ..Default::default() }.check(), Ok(()));
        assert_eq!(TaskSettings { days: Some(MAX_DAYS + 1), ..Default::default() }.check(), Err(Rule::TaskDays { max: MAX_DAYS }));
        assert_eq!(TaskSettings { progress: 101., ..Default::default() }.check(), Err(Rule::Progress));
        assert_eq!(TaskSettings { progress: 55.5, days: Some(3), crews: Some(2.), ..Default::default() }.check(), Ok(()));
    }
}
