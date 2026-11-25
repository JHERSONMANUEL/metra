//! `Amount`: a number of the budget (price, quantity, yield, measure…) as `f64`, read once from
//! whatever the database stored. SurrealDB keeps `5` as an integer and `5.5` as a float, and a
//! plain `f64` refuses integers, so every read went through `Number` and every reader converted
//! it again; now the load converts and the rest of Metra only sees `f64`.

use std::fmt;

use surrealdb::types::{Kind, Number, SurrealValue, Value};

#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
pub struct Amount(f64);

impl Amount {
    pub const fn new(value: f64) -> Self {
        Self(value)
    }

    /// Once: «N.° veces» when nothing says otherwise.
    pub const fn one() -> Self {
        Self(1.)
    }

    pub const fn get(self) -> f64 {
        self.0
    }
}

impl From<f64> for Amount {
    fn from(value: f64) -> Self {
        Self(value)
    }
}

impl From<Amount> for f64 {
    fn from(amount: Amount) -> Self {
        amount.0
    }
}

impl fmt::Debug for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl SurrealValue for Amount {
    fn kind_of() -> Kind {
        Number::kind_of()
    }

    fn is_value(value: &Value) -> bool {
        Number::is_value(value)
    }

    fn into_value(self) -> Value {
        Number::from_float(self.0).into_value()
    }

    /// Integer, float or decimal alike. A decimal beyond `f64` (never written by Metra) reads as NaN,
    /// which every check refuses.
    fn from_value(value: Value) -> Result<Self, surrealdb::types::Error> {
        Number::from_value(value).map(|number| Self(number.to_f64().unwrap_or(f64::NAN)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_floats_and_decimals_read_as_f64() {
        for (value, expected) in [(Value::from_t(5_i64), 5.), (Value::from_t(2.5_f64), 2.5)] {
            assert_eq!(Amount::from_value(value).unwrap().get(), expected);
        }
        assert!(Amount::from_value(Value::from_t("5".to_owned())).is_err(), "text is not a number");
        assert_eq!(Amount::from_value(Amount::new(3.25).into_value()).unwrap(), Amount::new(3.25));
    }
}
