//! How the budget writes its numbers for people: codes (`01.02.03` → `1.2.3`) and amounts
//! (`1503.78` → `1,503.78`). The sheet, the exports, the printed report and the assistants use
//! these, so a code or an amount reads the same everywhere. The rounding itself is `metra_calc`'s,
//! the same Metra Conversiones uses.

pub use metra_calc::numero::{DIMENSION, MONEY, QUANTITY, money, rounded, up_to};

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

/// A dimension as shown: two decimals, or three when the third is not zero (`0.025`), so the
/// printed row reproduces its partial (`Measurement::total` multiplies these figures).
pub fn dimension(value: f64) -> String {
    up_to(value, DIMENSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_read_like_a_budget() {
        assert_eq!(display_code("01.01.02"), "1.1.2");
        assert_eq!(display_code("10.01"), "10.1");
        assert_eq!(dimension(0.025), "0.025");
        assert_eq!(dimension(2.5), "2.50");
    }
}
