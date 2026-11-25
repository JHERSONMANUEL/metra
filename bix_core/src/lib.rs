//! BIX's core, one folder per module, as in `desktop`: what every module shares (`comun`), the
//! connection to a database (`conexion`), the projects of a database (`menu_proyecto`), the
//! budget (`presupuesto`), its schedule (`cronograma`) and the assistants (`ia`).

pub mod comun;
pub mod conexion;
pub mod cronograma;
pub mod ia;
pub mod menu_proyecto;
pub mod presupuesto;
