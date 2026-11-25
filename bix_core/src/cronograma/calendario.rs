//! Calendario laboral: dates, the working days of the week and the holidays, and the run of
//! working days of a schedule. The rule lives in `bix_calc` (BIX Conversiones counts the same
//! days); here it only speaks the core's errors.

pub use bix_calc::calendario::*;

use crate::comun::rule::Rule;

impl From<NoWorkdays> for Rule {
    fn from(_: NoWorkdays) -> Self {
        Rule::NoWorkdays
    }
}
