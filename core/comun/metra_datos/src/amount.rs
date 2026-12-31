//! `Amount`: a number of the budget (price, quantity, yield, measure…) as `f64`, read once from
//! whatever the database stored. The engine keeps `5` as an integer and `5.5` as a real, and a
//! plain `f64` refuses integers, so every read went through `Number` and every reader converted
//! it again; now the load converts and the rest of Metra only sees `f64`.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_and_floats_read_as_f64() {
        for (json, expected) in [("5", 5.), ("2.5", 2.5)] {
            assert_eq!(serde_json::from_str::<Amount>(json).unwrap().get(), expected);
        }
        assert!(serde_json::from_str::<Amount>("\"5\"").is_err(), "text is not a number");
        assert_eq!(serde_json::from_str::<Amount>(&serde_json::to_string(&Amount::new(3.25)).unwrap()).unwrap(), Amount::new(3.25));
    }
}