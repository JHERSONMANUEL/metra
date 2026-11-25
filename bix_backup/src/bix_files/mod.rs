//! A project as one file, `.bix`: everything its budget is made of (the project's data, inputs
//! and prices, partidas with their measurements, ACU and subpartidas, gastos generales, pie and
//! the fórmula's settings, and the cronograma), to carry it to another database or keep a copy.
//!
//! Layout: the magic `BIXPROJ\0`, then the JSON of `ProjectFile` compressed with zstd, with its
//! checksum (a damaged file is refused, not read). Rows are named by what they are, not by id:
//! inputs by name, partidas by code, subpartidas by name, so a file reads the same in any
//! database. Costs are not stored: whoever reads the file computes them.
//!
//! This module is only the format. BIX's export and import live
//! in `bix_core::presupuesto::reportes::transfer`.

mod check;
mod error;
mod format;
mod model;
#[cfg(test)]
mod tests;

pub use error::FileError;
pub use model::*;
