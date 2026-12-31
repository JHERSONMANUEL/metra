//! Metra's report model as pure data: [`Document`], [`PageSetup`], [`PrintPackage`], and plain
//! data sheets ([`excel::Sheet`], [`excel::to_csv`], [`excel::ExportTablePackage`]).
//!
//! Rendering to PDF (Typst), formatted `.xlsx` (`rust_xlsxwriter`) and Windows GDI printing live
//! in `metra_impresion_core`, so `metra.exe` and `metra_cronograma.exe` never compile or link them.

pub mod document;
pub mod excel;
pub mod page;

pub use document::{Align, Bar, Block, Cell, Column, Curve, Document, Intro, Labels, Levels, Look, PrintPackage, ReportStyle, Row, RowStyle, Table, Tick, Timeline};
pub use page::{Margins, PageSetup, Paper, PrintSettings};
