//! How the budget writes its numbers for people: codes (`01.02.03` → `1.2.3`) and amounts
//! (`1503.78` → `1,503.78`). The sheet, the exports, the printed report and the assistants use
//! these, so a code or an amount reads the same everywhere.

/// Stored `01.01.02` is shown as `1.1.2`; the padding only keeps the database order right.
pub fn display_code(code: &str) -> String {
    let mut shown = String::with_capacity(code.len());
    for (at, part) in code.split('.').enumerate() {
        if at > 0 {
            shown.push('.');
        }
        let part = part.trim_start_matches('0');
        shown.push_str(if part.is_empty() { "0" } else { part });
    }
    shown
}

/// Decimals of amounts and metrados (prices, partials, unit costs, totals).
pub const MONEY: usize = 2;
/// Decimals of an ACU row's quantity (crew rows: crew × hours / productivity).
pub const QUANTITY: usize = 4;
/// Decimals of a metrado's dimension: a 2.5 cm cover (0.025 m) is measured as typed.
pub const DIMENSION: usize = 3;

/// A dimension as shown: two decimals, or three when the third is not zero (`0.025`), so the
/// printed row reproduces its partial (`Measurement::total` multiplies these figures).
pub fn dimension(value: f64) -> String {
    up_to(value, DIMENSION)
}

/// `value` with two decimals, or as many more (up to `most`) as it has: `5.125` stays `5.125`.
pub fn up_to(value: f64, most: usize) -> String {
    let value = rounded(value, most);
    let decimals = (MONEY..most).find(|&decimals| rounded(value, decimals) == value).unwrap_or(most);
    money(value, decimals)
}

/// `value` with `decimals` decimals, the way it is shown. Costs are computed with what is
/// shown, so on screen, in the report and in Excel a partial is its quantity × price, a unit
/// cost the sum of its partials and a total its metrado × unit cost, to the cent.
///
/// A decimal tie rounds away from zero as written, as Excel does: `1.005` is stored as
/// 1.00499999…, so its product with the scale is nudged by a few units of its last bit first.
pub fn rounded(value: f64, decimals: usize) -> f64 {
    let scale = 10f64.powi(decimals as i32);
    let scaled = value * scale;
    (scaled + scaled * (f64::EPSILON * 64.)).round() / scale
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
    #[test]
    fn a_decimal_tie_rounds_up_as_written() {
        assert_eq!(super::rounded(1.005, 2), 1.01);
        assert_eq!(super::rounded(-1.005, 2), -1.01);
        assert_eq!(super::rounded(2.675, 2), 2.68);
        assert_eq!(super::rounded(1.0049, 2), 1.0);
    }

    use super::*;

    #[test]
    fn codes_and_amounts_read_like_a_budget() {
        assert_eq!(display_code("01.01.02"), "1.1.2");
        assert_eq!(display_code("10.01"), "10.1");
        assert_eq!(money(346843.171, 2), "346,843.17");
        assert_eq!(money(1503.78, 2), "1,503.78");
        assert_eq!(money(0.4, 4), "0.4000");
        assert_eq!(money(999.995, 2), "1,000.00");
        assert_eq!(money(-1234.5, 1), "-1,234.5");
        assert_eq!(money(-0.001, 2), "0.00");
        assert_eq!(money(1_234_567.891, 2), "1,234,567.89");
    }
}
