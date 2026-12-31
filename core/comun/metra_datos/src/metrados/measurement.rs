//! Metrado by rows: a partida measured from what is counted and its dimensions. Each row is
//! «N.° veces» × «Cant.» × largo × ancho × alto, an empty dimension counting as 1; the partida's
//! metrado is the sum of the rows' partials, each rounded as it is shown. The other way to
//! measure a partida is by its bars (`steel.rs`); it has rows of one kind only.
//!
//! What is not a box (an irregular section, a circle, a slope) is a row with a formula in place
//! of the three dimensions: its own variables and what they give, `area=0.32; largo=4.65;
//! area*largo`, which also says on paper where the number comes from. Its partial is
//! «N.° veces» × «Cant.» × the formula's value.

use serde::{Deserialize, Serialize};

use crate::{
    Amount,
    expr::evaluate,
    format::{MONEY, rounded},
    model::nonnegative,
};
use metra_comun::{
    DbError,
    rule::{Field, Rule},
};

/// The longest formula of a row.
const FORMULA_MAX: usize = 255;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub description: String,
    /// «N.° veces»: how many times what the row measures repeats.
    pub times: Amount,
    /// «Cant.»: the elements measured each time.
    pub count: Amount,
    pub length: Option<Amount>,
    pub width: Option<Amount>,
    pub height: Option<Amount>,
    /// In place of the dimensions: variables and what they give (`formula_value`).
    pub formula: Option<String>,
}

/// The value of a row's formula. Its parts go between `;`: `name = expression` gives a variable
/// (it may use the ones before it; case does not matter) and a part without `=` is the result.
/// With variables alone, the result is their product: `area=0.32; largo=4.65` is 1.488.
pub fn formula_value(text: &str) -> Result<f64, Rule> {
    let mut inline: [(&str, f64); 8] = [("", 0.0); 8];
    let mut inline_len = 0usize;
    let mut overflow: Vec<(&str, f64)> = Vec::new();
    let mut result = None;
    for part in text.split(';').map(str::trim).filter(|part| !part.is_empty()) {
        let vars = if overflow.is_empty() { &inline[..inline_len] } else { overflow.as_slice() };
        let known = |name: &str| {
            vars.iter()
                .rfind(|(key, _)| key.eq_ignore_ascii_case(name) || (!name.is_ascii() && key.chars().flat_map(char::to_lowercase).eq(name.chars().flat_map(char::to_lowercase))))
                .map(|(_, value)| *value)
                .ok_or_else(|| Rule::UnknownAlias(name.to_lowercase()))
        };
        match part.split_once('=') {
            Some((name, expression)) => {
                let name = name.trim();
                let named = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && name.chars().all(|c| c.is_alphanumeric() || c == '_');
                if !named {
                    return Err(Rule::AliasFormat);
                }
                let value = evaluate(expression, &known)?;
                if overflow.is_empty() && inline_len < inline.len() {
                    inline[inline_len] = (name, value);
                    inline_len += 1;
                } else {
                    if overflow.is_empty() {
                        overflow.extend_from_slice(&inline[..inline_len]);
                    }
                    overflow.push((name, value));
                }
            }
            None => result = Some(evaluate(part, &known)?),
        }
    }
    let vars = if overflow.is_empty() { &inline[..inline_len] } else { overflow.as_slice() };
    let value = match result {
        Some(value) => value,
        None if vars.is_empty() => return Err(Rule::Empty(Field::Formula)),
        None => vars.iter().map(|(_, value)| value).product(),
    };
    if value.is_finite() { Ok(value) } else { Err(Rule::DivisionByZero) }
}

impl Measurement {
    /// The row's partial, with the decimals it is shown with: the metrado is their sum.
    pub fn total(&self) -> f64 {
        // A formula goes in place of the dimensions: any left from before it was written do not
        // multiply it. One that cannot be worked out measures nothing (`validate` says why).
        let measure = match self.formula.as_deref() {
            Some(formula) => formula_value(formula).unwrap_or(0.),
            // Each dimension as shown (`format::dimension`): the printed row reproduces its partial.
            None => metra_calc::costo::dimensions(self.length.map(Amount::get), self.width.map(Amount::get), self.height.map(Amount::get)),
        };
        metra_calc::costo::measurement_partial(self.times.get(), self.count.get(), measure)
    }

    pub fn validate(&self) -> Result<(), DbError> {
        for number in [Some(&self.times), Some(&self.count), self.length.as_ref(), self.width.as_ref(), self.height.as_ref()].into_iter().flatten() {
            nonnegative(number.get())?;
        }
        if let Some(formula) = &self.formula {
            if formula.chars().count() > FORMULA_MAX {
                return Err(Rule::TooLong { field: Field::Formula, max: FORMULA_MAX }.into());
            }
            nonnegative(formula_value(formula)?)?;
        }
        nonnegative(self.total())
    }
}

/// The metrado of a partida measured by rows: the sum of their partials, as shown.
pub fn rows_total(rows: &[Measurement]) -> f64 {
    rounded(rows.iter().map(Measurement::total).sum(), MONEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(times: f64, count: f64, length: Option<f64>, width: Option<f64>, height: Option<f64>) -> Measurement {
        Measurement {
            description: "Muro".into(),
            times: Amount::new(times),
            count: Amount::new(count),
            length: length.map(Amount::new),
            width: width.map(Amount::new),
            height: height.map(Amount::new),
            formula: None,
        }
    }

    #[test]
    fn a_partial_multiplies_times_count_and_the_dimensions_given() {
        assert_eq!(row(1., 180., None, None, None).total(), 180.);
        assert_eq!(row(2., 3., Some(4.), None, Some(0.5)).total(), 12.);
        assert_eq!(row(0., 3., Some(4.), None, None).total(), 0.);
    }

    #[test]
    fn partials_add_up_as_they_are_shown() {
        // 1.005 shows as 1.01 (or 1.00, as f64 holds it) on each row: the total is twice that,
        // never the unrounded sum rounded once.
        let third = row(1., 1., Some(0.3333), None, None);
        assert_eq!(third.total(), 0.33);
        assert_eq!(rows_total(&[third.clone(), third.clone(), third]), 0.99);
        assert_eq!(rows_total(&[]), 0.);
    }

    #[test]
    fn a_formula_takes_the_place_of_the_dimensions() {
        let value = |text: &str| formula_value(text).map(|value| rounded(value, 4));
        assert_eq!(value("area=0.32; largo=4.65; area*largo"), Ok(1.488));
        assert_eq!(formula_value("Area = 0,5; L = 4"), Ok(2.), "variables alone: their product");
        assert_eq!(value("r=1.5; a=3.1416*r*r; a/2"), Ok(3.5343), "a variable uses the ones before it");
        assert_eq!(formula_value("(2+3)*4"), Ok(20.));
        assert!(matches!(formula_value("a=2; b*a"), Err(Rule::UnknownAlias(_))));
        assert_eq!(formula_value("1/0"), Err(Rule::DivisionByZero));
        assert_eq!(formula_value(" ; "), Err(Rule::Empty(Field::Formula)));
        let mut irregular = row(2., 3., None, None, None);
        irregular.formula = Some("area=0.32; largo=4.65".into());
        assert_eq!(irregular.total(), 8.93, "2 × 3 × 1.488");
        assert!(irregular.validate().is_ok());
        irregular.formula = Some("area=".into());
        assert_eq!(irregular.total(), 0.);
        assert!(irregular.validate().is_err());
    }

    #[test]
    fn negative_numbers_are_refused() {
        assert!(row(1., 2., Some(3.), None, None).validate().is_ok());
        assert!(row(-1., 2., None, None, None).validate().is_err());
        assert!(row(1., 2., None, Some(-3.), None).validate().is_err());
    }
}
