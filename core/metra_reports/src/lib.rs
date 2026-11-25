//! Metra's reports, apart from what they report: a report is a [`Document`] (data: heading,
//! project lines, tables with the role of each row), and this crate gives it every output.
//!
//! Without features it is data only (what `metra.exe` builds); each output is a feature:
//!
//! - `pdf` (feature `pdf`): Typst lays it out (template `document.typ`, fonts embedded: no
//!   program, no system font) into a PDF, or into page images.
//! - [`excel`]: plain data tables ([`excel::Sheet`]) as CSV and as a job for the reports studio
//!   ([`excel::ExportTablePackage`]), always; `.xlsx` writing, of a table or of a document as a
//!   formatted sheet, with the feature `excel`.
//! - `printer` (feature `printer`, Windows): the printers of this computer and print jobs.
//! - feature `full`: all of them, for the reports studio.
//! - [`page`]: paper, orientation and margins, and the print settings an app remembers.
//!
//! Anything new that prints (another report, a list, a certificate) builds a `Document`; nothing
//! here knows of budgets.

pub mod document;
pub mod excel;
pub mod page;
#[cfg(feature = "pdf")]
pub mod pdf;
#[cfg(all(windows, feature = "printer"))]
pub mod printer;

pub use document::{Align, Bar, Block, Cell, Column, Curve, Document, Intro, Labels, Levels, Look, PrintPackage, ReportStyle, Row, RowStyle, Table, Tick, Timeline};
pub use page::{Margins, PageSetup, Paper, PrintSettings, parse_page_ranges};
