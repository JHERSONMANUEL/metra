//! Calendario laboral: dates, the working days of the week and the holidays, and the run of
//! working days of a schedule. The rule lives in `bix_calc` (BIX Conversiones counts the same
//! days); its error reads as `Rule::NoWorkdays` (`bix_comun`).

pub use bix_calc::calendario::*;
