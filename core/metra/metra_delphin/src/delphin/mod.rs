//! Delphin Express: its SQLite databases to `.metra` (`read` + `to_metra`, checked by `verify`) and
//! a `.metra` back to a Delphin database (`from_metra`).

pub mod dprj;
#[cfg(test)]
pub mod from_metra;
pub mod nrbf;
pub mod read;
mod sqlite;
pub mod to_metra;
#[cfg(test)]
pub mod verify;

#[cfg(test)]
mod tests;
