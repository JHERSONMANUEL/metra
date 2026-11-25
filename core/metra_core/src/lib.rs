//! Metra's core: the connection to a database (`conexion`), the projects of a database
//! (`proyecto`) and a project as one `.metra` file (`transferencia`), over the crates `metra_comun`
//! (what every part shares), `metra_presupuesto` (the budget) and `metra_cronograma` (its schedule),
//! re-exported here as `comun`, `presupuesto` and `cronograma`. The assistants are `metra_ia`.

pub mod conexion;
pub mod proyecto;
pub mod transferencia;

/// The shared parts, the budget and the schedule are crates of their own (each builds apart);
/// here under their old names, so `metra_core::presupuesto::…` keeps working.
pub use metra_comun as comun;
pub use metra_cronograma as cronograma;
pub use metra_presupuesto as presupuesto;
