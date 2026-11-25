//! Metrado de acero: a partida measured in kilos from its bars. Each row is a group of equal
//! bars (how many, of which bar, how long, with which hooks and splices); the partida's
//! metrado is the sum of their weights. Waste is not here: it belongs to the ACU, like any input.
//!
//! The bars of the database (`SteelBar`, shared by every project) only fill a new row in: a
//! row keeps its own weight, hook and splice, so editing the catalog changes no metrado.

use surrealdb::types::SurrealValue;

use crate::comun::RecordId;

use crate::comun::DbError;
use crate::presupuesto::{
    Amount,
    format::{MONEY, rounded},
    model::nonnegative,
};

/// A bar of the database's catalog: what a new steel row starts with.
#[derive(Clone, Debug, PartialEq, SurrealValue)]
pub struct SteelBar {
    pub id: RecordId,
    /// As drawings name it: `3/8"`, `12 mm`.
    pub name: String,
    /// Nominal diameter, in millimetres.
    pub diameter: Amount,
    /// Kilos per metre.
    pub weight: Amount,
    /// Length of one standard hook, in metres.
    pub hook: Amount,
    /// Length of one lap splice, in metres.
    pub splice: Amount,
}

/// Kilos per metre of a round steel bar of `diameter` millimetres: what a new bar starts with
/// (7 850 kg/m³; the usual `d² / 162`).
pub fn nominal_weight(diameter: f64) -> f64 {
    rounded(diameter * diameter / 162., 3)
}

/// A group of equal bars in a partida's metrado de acero.
#[derive(Clone, Debug, PartialEq, SurrealValue)]
pub struct SteelRow {
    pub description: String,
    /// Equal elements (three footings alike).
    pub similar: Amount,
    /// Bars in each element.
    pub count: Amount,
    /// The bar's name, as the catalog had it when the row was written.
    pub bar: String,
    /// Kilos per metre.
    pub weight: Amount,
    /// Straight length of one bar, in metres.
    pub length: Amount,
    /// Whether the hooks count; their number and length stay when they do not.
    pub hooks: bool,
    pub hook_count: Amount,
    pub hook_length: Amount,
    /// Whether the splices count, like the hooks.
    pub splices: bool,
    pub splice_count: Amount,
    pub splice_length: Amount,
}

impl SteelRow {
    /// Length of one bar with its hooks and splices, in metres.
    pub fn partial(&self) -> f64 {
        let extra = |on: bool, count: &Amount, length: &Amount| if on { count.get() * length.get() } else { 0. };
        self.length.get() + extra(self.hooks, &self.hook_count, &self.hook_length) + extra(self.splices, &self.splice_count, &self.splice_length)
    }

    /// Metres of every bar of the row.
    pub fn meters(&self) -> f64 {
        self.similar.get() * self.count.get() * self.partial()
    }

    /// The row's weight in kilos, with the decimals it is shown with: the metrado is their sum.
    /// Worked out from the figures the sheet prints (the partial with 2 decimals, the weight
    /// with 3): the printed row reproduces its kilos.
    pub fn kilos(&self) -> f64 {
        rounded(self.similar.get() * self.count.get() * rounded(self.partial(), MONEY) * rounded(self.weight.get(), 3), MONEY)
    }

    pub fn validate(&self) -> Result<(), DbError> {
        for number in [&self.similar, &self.count, &self.weight, &self.length, &self.hook_count, &self.hook_length, &self.splice_count, &self.splice_length] {
            nonnegative(number.get())?;
        }
        nonnegative(self.kilos())
    }
}

/// The metrado of a partida measured as steel: the kilos of its rows.
pub fn kilos(rows: &[SteelRow]) -> f64 {
    rounded(rows.iter().map(SteelRow::kilos).sum(), MONEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(similar: f64, count: f64, weight: f64, length: f64) -> SteelRow {
        SteelRow {
            description: "Zapata Z-1".into(),
            similar: Amount::new(similar),
            count: Amount::new(count),
            bar: "1/2\"".into(),
            weight: Amount::new(weight),
            length: Amount::new(length),
            hooks: false,
            hook_count: Amount::new(2.),
            hook_length: Amount::new(0.15),
            splices: false,
            splice_count: Amount::new(1.),
            splice_length: Amount::new(0.5),
        }
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn a_straight_bar_weighs_its_length() {
        // 3 footings × 8 bars × 2.40 m × 0.994 kg/m.
        let row = row(3., 8., 0.994, 2.4);
        close(row.partial(), 2.4);
        close(row.meters(), 57.6);
        close(row.kilos(), 57.25);
    }

    #[test]
    fn hooks_and_splices_count_only_when_they_are_on() {
        let mut bar = row(1., 10., 0.994, 6.);
        bar.hooks = true;
        close(bar.partial(), 6.3);
        bar.splices = true;
        close(bar.partial(), 6.8);
        close(bar.kilos(), 67.59);
        // Switched off, their values stay for when they come back.
        bar.hooks = false;
        close(bar.partial(), 6.5);
        assert_eq!(bar.hook_count.get(), 2.);
    }

    #[test]
    fn the_metrado_is_the_sum_of_what_each_row_shows() {
        let rows = [row(1., 3., 0.56, 1.11), row(1., 3., 0.56, 1.11), row(1., 3., 0.56, 1.11)];
        // Each row shows 1.86 kg (1.8648): the metrado is 5.58, not the 5.59 of the exact sum.
        close(rows[0].kilos(), 1.86);
        close(kilos(&rows), 5.58);
    }

    #[test]
    fn a_new_bar_starts_with_its_nominal_weight() {
        close(nominal_weight(9.5), 0.557);
        close(nominal_weight(12.7), 0.996);
        close(nominal_weight(25.4), 3.982);
    }

    #[test]
    fn negative_numbers_are_refused() {
        let mut bar = row(1., 1., 0.994, 1.);
        assert!(bar.validate().is_ok());
        bar.hook_length = Amount::new(-0.1);
        assert!(bar.validate().is_err());
    }
}
