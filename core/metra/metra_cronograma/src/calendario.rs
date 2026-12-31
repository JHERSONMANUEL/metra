//! Calendario laboral: dates, the working days of the week and the holidays, and the run of
//! working days of a schedule. The rule lives in `metra_calc` (Metra Conversiones counts the same
//! days); its error reads as `Rule::NoWorkdays` (`metra_comun`).

pub use metra_calc::calendario::*;
