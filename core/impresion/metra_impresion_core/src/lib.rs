//! Metra's report rendering engine over [`metra_documento`]:
//! - `pdf` (feature `pdf`): modern high-performance pure-Rust PDF vector layout via `krilla`.
//! - `excel` (feature `excel`): formatted `.xlsx` writing via `rust_xlsxwriter`.

pub use metra_documento::{
    Align, Bar, Block, Cell, Column, Curve, Document, Intro, Labels, Levels, Look, Margins, PageSetup, Paper, PrintPackage, PrintSettings, ReportStyle, Row, RowStyle, Table, Tick, Timeline,
    document, page,
};

pub mod excel;
pub mod html;
#[cfg(feature = "pdf")]
pub mod pdf;
