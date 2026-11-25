//! BIX's core: the connection to a database (`conexion`), the projects of a database
//! (`proyecto`) and a project as one `.bix` file (`transferencia`), over the crates `bix_comun`
//! (what every part shares), `bix_presupuesto` (the budget) and `bix_cronograma` (its schedule),
//! re-exported here as `comun`, `presupuesto` and `cronograma`. The assistants are `bix_ia`.

pub mod conexion;
pub mod proyecto;
pub mod transferencia;

/// The shared parts, the budget and the schedule are crates of their own (each builds apart);
/// here under their old names, so `bix_core::presupuesto::…` keeps working.
pub use bix_comun as comun;
pub use bix_cronograma as cronograma;
pub use bix_presupuesto as presupuesto;
