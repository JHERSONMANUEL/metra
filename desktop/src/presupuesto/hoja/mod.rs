//! The sheet of partidas: its rows and columns (`items`), what it does with them (`actions`:
//! select, add, move, delete; `clipboard`: copy and paste), a row's right-click menu (`menu`)
//! and its keyboard (`keys`).

pub(in crate::presupuesto) mod actions;
mod clipboard;
pub(in crate::presupuesto) mod items;
mod keys;
mod menu;
