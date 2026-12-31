//! The cost of one row from its figures, each with the decimals it is shown with
//! ([`crate::numero`]), so what is seen adds up to the cent:
//!
//! - with a crew (labor, equipment): crew × hours per day / productivity × price
//! - unit `%mo` (e.g. tools):        quantity / 100 × labor subtotal of the analysis
//! - any other row:                  quantity × (1 + waste / 100) × price
//! - a subpartida row:               quantity × (1 + waste / 100) × the unit cost it uses
//!
//! Whoever walks a budget (`metra_core` over the database, Metra Conversiones over a `.metra` file)
//! adds these up; neither restates them.

use crate::numero::{DIMENSION, MONEY, QUANTITY, WEIGHT, rounded};

/// The unit of a percentage of the labor subtotal (`%mo`).
pub const PERCENT_OF_LABOR: &str = "%mo";

/// Whether `unit` is a percentage of the labor subtotal: `%mo` as written, spaces around allowed.
#[inline]
pub fn is_percent_of_labor(unit: &str) -> bool {
    unit.trim() == PERCENT_OF_LABOR
}

/// Quantity per unit of an analysis row: crew × hours / productivity with a crew (none when the
/// productivity is not set), else the typed quantity; to 4 decimals.
pub fn row_quantity(quantity: f64, crew: f64, hours: f64, productivity: f64) -> f64 {
    let per_unit = if crew > 0. { if productivity > 0. { crew * hours / productivity } else { 0. } } else { quantity };
    rounded(per_unit, QUANTITY)
}

/// Partial of a row priced per unit (an input or a subpartida): `quantity` (already to 4
/// decimals) × (1 + waste / 100) × `price`. The waste counts with 2 decimals.
pub fn priced_partial(quantity: f64, waste: f64, price: f64) -> f64 {
    rounded(quantity * (1. + rounded(waste, MONEY) / 100.) * price, MONEY)
}

/// Partial of a `%mo` row: `quantity` percent of the analysis' labor subtotal (as shown).
pub fn percent_partial(quantity: f64, labor: f64) -> f64 {
    rounded(quantity / 100. * rounded(labor, MONEY), MONEY)
}

/// A metrado row's dimensions multiplied, each as shown (a missing one counts 1).
pub fn dimensions(length: Option<f64>, width: Option<f64>, height: Option<f64>) -> f64 {
    let shown = |n: Option<f64>| n.map_or(1., |n| rounded(n, DIMENSION));
    shown(length) * shown(width) * shown(height)
}

/// A metrado row's partial: times × count (2 decimals each) × its measure (its dimensions, or
/// what its formula gives).
pub fn measurement_partial(times: f64, count: f64, measure: f64) -> f64 {
    rounded(rounded(times, MONEY) * rounded(count, MONEY) * measure, MONEY)
}

/// Hooks or splices of a steel bar: `count` × `length` when they count.
pub fn bar_extra(on: bool, count: f64, length: f64) -> f64 {
    if on { count * length } else { 0. }
}

/// Kilos of a steel row: similar × count × the bar's length with hooks and splices (2 decimals)
/// × its weight per metre (3 decimals). The printed row reproduces them.
pub fn steel_kilos(similar: f64, count: f64, bar_length: f64, weight: f64) -> f64 {
    rounded(similar * count * rounded(bar_length, MONEY) * rounded(weight, WEIGHT), MONEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_cost_with_the_figures_shown() {
        assert!(is_percent_of_labor(" %mo "));
        assert!(!is_percent_of_labor("%MO"), "as written, the core's rule");
        // 1 crew × 8 h / 25 per day = 0.32; with no productivity, nothing.
        assert_eq!(row_quantity(9., 1., 8., 25.), 0.32);
        assert_eq!(row_quantity(9., 1., 8., 0.), 0.);
        assert_eq!(row_quantity(0.123456, 0., 8., 25.), 0.1235);
        // Waste with 2 decimals: 5.004 % counts as 5 %.
        assert_eq!(priced_partial(1., 5.004, 100.), 105.);
        assert_eq!(percent_partial(3., 200.005), 6.);
        assert_eq!(dimensions(Some(2.0004), None, Some(0.025)), 2. * 0.025);
        assert_eq!(measurement_partial(1.005, 2., 1.), 2.02);
        assert_eq!(steel_kilos(1., 10., 6.005 + bar_extra(true, 2., 0.1) + bar_extra(false, 1., 9.), 0.5604), 34.78);
    }
}
