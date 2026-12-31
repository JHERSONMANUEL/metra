//! Metra's rules as plain arithmetic, apart from any database, file or window:
//!
//! - [`numero`]: the decimals each figure is shown with, rounding as Excel does, and amounts
//!   written for people (`1,503.78`).
//! - [`calendario`]: dates without a time zone, the working days of the week, the holidays and
//!   the run of working days of a schedule.
//! - [`costo`]: the cost of one row (ACU, subpartida, metrado, acero) from its figures.
//!
//! `metra_core` costs a budget with these and Metra Conversiones costs a `.metra` file with the same
//! ones: there is one rule, never a copy of it.

pub mod calendario;
pub mod costo;
pub mod numero;
