//! Plain sheet types re-exported from [`metra_documento::excel`], plus `.xlsx` writers behind
//! the `excel` feature.

pub use metra_documento::excel::*;

#[cfg(feature = "excel")]
mod xlsx;
#[cfg(feature = "excel")]
pub use xlsx::{ExcelError, document_xlsx, documents_xlsx, to_xlsx};
