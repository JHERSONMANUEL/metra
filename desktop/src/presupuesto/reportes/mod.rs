//! What goes in and out of the budget as files or paper: `exchange` (import, export and the
//! reports, printed through the shared dialog in `crate::comun::impresion`) and `import_guide`
//! (what an import file must look like).

mod examples;
pub(in crate::presupuesto) mod exchange;
pub(in crate::presupuesto) mod import_guide;
