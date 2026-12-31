//! The sheet of partidas: its rows and columns (`items`), what it does with them (`actions`:
//! select, add, move, delete; `clipboard`: copy and paste), a row's right-click menu (`menu`)
//! and its keyboard (`keys`).

pub(crate) mod actions;
pub(crate) mod clipboard;
pub(crate) mod items;
mod keys;
mod menu;
