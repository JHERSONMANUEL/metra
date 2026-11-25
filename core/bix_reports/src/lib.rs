//! BIX's reports, apart from what they report: a report is a [`Document`] (data: heading,
//! project lines, tables with the role of each row), and this crate gives it every output.
//!
//! - [`pdf`]: Typst lays it out (template `document.typ`, fonts embedded: no program, no
//!   system font) into a PDF, or into page images.
//! - [`excel`]: the same document as a formatted Excel sheet; plain data tables ([`excel::Sheet`])
//!   as Excel or CSV.
//! - `printer` (feature `printer`, Windows): the printers of this computer and print jobs.
//! - [`page`]: paper, orientation and margins, and the print settings an app remembers.
//!
//! Anything new that prints (another report, a list, a certificate) builds a `Document`; nothing
//! here knows of budgets.

pub mod document;
pub mod excel;
pub mod page;
pub mod pdf;
#[cfg(all(windows, feature = "printer"))]
pub mod printer;

pub use document::{Align, Bar, Block, Cell, Column, Curve, Document, Intro, Labels, Levels, Look, PrintPackage, ReportStyle, Row, RowStyle, Table, Tick, Timeline};
pub use page::{Margins, PageSetup, Paper, PrintSettings, parse_page_ranges};
