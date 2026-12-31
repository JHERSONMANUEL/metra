//! How Metra looks, in one place, for every screen: the theme (colours, text size), the sheet's
//! look level by level, the bars of tools, the row numbers and the lists that scroll; the sizes
//! of every table (text, row height, padding) in `medidas`. A screen
//! takes its pieces from here; a change of look is made here and reaches them all.

pub mod icons;
pub mod medidas;
pub mod menu;
pub mod row;
pub mod row_number;
pub mod scroll;
pub mod sheet_style;
pub mod table;
pub mod theme;
pub mod title_bar;
pub mod toolbar;
