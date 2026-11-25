//! The sizes every table of Metra is drawn with, in one place: change one here and every table
//! (the sheet, ACU, insumos, metrados, gastos generales, pie, catálogos) follows.
//!
//! Sizes in `Rems` grow with the text size chosen in Settings (`BASE_TEXT` until one is chosen):
//! a bigger base makes text, rows, padding and the columns sized by their content bigger
//! together. Sizes in pixels stay put. The budget's column widths and the indent of its levels
//! are the budget's own, in `presupuesto/widgets.rs` (`UNIT`, `AMOUNT`…, `INDENT`); the sheet's «Ítem» column and the row numbers are as wide as what they hold.

use gpui_kit::Rems;

/// The base text size, in pixels: 1 rem, until Settings chooses another. GPUI Kit's default is 16.
pub const BASE_TEXT: f32 = 14.;
/// The text sizes Settings offers, in pixels.
pub const TEXT_SIZES: std::ops::RangeInclusive<u8> = 11..=18;

/// The height of a table's row (1.75 rem: 24.5 px with a base of 14). The sheet is a virtual
/// list: every row keeps this one height, whatever its text, so long budgets scroll fast.
pub const ROW: Rems = Rems(1.75);

/// The height of a row of a plain list (catálogos), with a box to mark it.
pub const LIST_ROW: Rems = Rems(2.25);

/// The height of a table's heading row.
pub const HEADER: Rems = Rems(2.);

/// The space at each side of a cell's text.
pub const CELL_PADDING: Rems = Rems(0.375);

/// The text of a sheet's partida, in rem (12.25 px with a base of 14), and how much bigger the
/// titles write, as a share of it: levels 1 and 2 8 % (about 1 px), level 3 and deeper 4 %.
pub const SHEET_TEXT: f32 = 0.875;
pub const TITLE_GROW: f32 = 0.08;
pub const SUBTITLE_GROW: f32 = 0.04;

/// The size of the row numbers, in rem (about 9 px with a base of 14).
pub const GUTTER_TEXT: f32 = 0.65;

/// How wide a digit and a dot write, in ems of their text: Segoe UI's (0.565 and 0.256) and a hair more, so a
/// column sized by its widest number never cuts it. Only arithmetic: no text is measured.
pub const DIGIT: f32 = 0.58;
pub const DOT: f32 = 0.28;

/// The fold arrow of a sheet's title, in rem: the kit's extra-small button.
pub const FOLD: Rems = Rems(1.25);
