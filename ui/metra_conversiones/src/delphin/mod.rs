//! Delphin Express: its SQLite databases to `.metra` (`read` + `to_metra`, checked by `verify`) and
//! a `.metra` back to a Delphin database (`from_metra`).

pub mod from_metra;
pub mod read;
pub mod to_metra;
pub mod verify;

#[cfg(test)]
mod tests;
