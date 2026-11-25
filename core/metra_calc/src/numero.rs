//! How Metra writes and rounds its figures. Costs are computed with what is shown, so on screen, in
//! the report, in Excel and in a converted file a partial is its quantity × price, a unit cost
//! the sum of its partials and a total its metrado × unit cost, to the cent.

/// Decimals of amounts and metrados (prices, partials, unit costs, totals).
pub const MONEY: usize = 2;
/// Decimals of an ACU row's quantity (crew rows: crew × hours / productivity).
pub const QUANTITY: usize = 4;
/// Decimals of a metrado's dimension: a 2.5 cm cover (0.025 m) is measured as typed.
pub const DIMENSION: usize = 3;
/// Decimals of a steel bar's weight per metre.
pub const WEIGHT: usize = 3;

/// Precomputed powers of 10 for common precisions, avoiding `f64::powi` in hot cost loops.
const POW10: [f64; 9] = [1., 10., 100., 1_000., 10_000., 100_000., 1_000_000., 10_000_000., 100_000_000.];

/// `value` with `decimals` decimals, the way it is shown.
///
/// A decimal tie rounds away from zero as written, as Excel does: `1.005` is stored as
/// 1.00499999…, so its product with the scale is nudged by a few units of its last bit first.
#[inline]
pub fn rounded(value: f64, decimals: usize) -> f64 {
    let scale = POW10.get(decimals).copied().unwrap_or_else(|| 10f64.powi(decimals as i32));
    let scaled = value * scale;
    (scaled + scaled * (f64::EPSILON * 64.)).round() / scale
}

/// `value` with two decimals, or as many more (up to `most`) as it has: `5.125` stays `5.125`.
pub fn up_to(value: f64, most: usize) -> String {
    let value = rounded(value, most);
    let decimals = (MONEY..most).find(|&decimals| rounded(value, decimals) == value).unwrap_or(most);
    money(value, decimals)
}

/// `1503.78` → `1,503.78`, with `decimals` decimals.
/// One allocation per number: called for every visible cell and every cell of a report.
pub fn money(value: f64, decimals: usize) -> String {
    use std::fmt::Write;
    let mut shown = String::with_capacity(24);
    // Rounded as the costs are, so a tie shows as it is stored (1.005 → 1.01).
    let _ = write!(shown, "{:.decimals$}", rounded(value.abs(), decimals));
    // No "-0.00" for a value that rounds to zero.
    let negative = value < 0. && shown.bytes().any(|b| b != b'0' && b != b'.');
    // Separators from the right of the whole part: a few bytes moved, nothing allocated.
    let mut at = shown.find('.').unwrap_or(shown.len());
    while at > 3 {
        at -= 3;
        shown.insert(at, ',');
    }
    if negative {
        shown.insert(0, '-');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_tie_rounds_up_as_written() {
        assert_eq!(rounded(1.005, 2), 1.01);
        assert_eq!(rounded(-1.005, 2), -1.01);
        assert_eq!(rounded(2.675, 2), 2.68);
        assert_eq!(rounded(1.0049, 2), 1.0);
    }

    #[test]
    fn amounts_read_like_a_budget() {
        assert_eq!(money(346843.171, 2), "346,843.17");
        assert_eq!(money(1503.78, 2), "1,503.78");
        assert_eq!(money(0.4, 4), "0.4000");
        assert_eq!(money(999.995, 2), "1,000.00");
        assert_eq!(money(-1234.5, 1), "-1,234.5");
        assert_eq!(money(-0.001, 2), "0.00");
        assert_eq!(money(1_234_567.891, 2), "1,234,567.89");
        assert_eq!(up_to(5.125, 3), "5.125");
        assert_eq!(up_to(5.1, 3), "5.10");
    }
}
