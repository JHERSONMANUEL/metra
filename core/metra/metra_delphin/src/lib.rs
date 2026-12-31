//! Pure Delphin Express conversion engine (no UI, no GPUI, no Turso):
//! - `delphin::read` + `delphin::to_metra`: SQLite Delphin databases → `.metra` (`ProjectFile`).
//! - `delphin::nrbf` + `delphin::dprj`: MS-NRBF binary reader/writer and `.metra` → `.dprj` export.
//! - `costos` and `fechas`: adapt Delphin to `metra_calc`'s rules.

pub mod costos;
pub mod delphin;
pub mod fechas;
