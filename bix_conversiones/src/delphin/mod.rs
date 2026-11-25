//! Delphin Express: its SQLite databases to `.bix` (`read` + `to_bix`, checked by `verify`) and
//! a `.bix` back to a Delphin database (`from_bix`).

pub mod from_bix;
pub mod read;
pub mod to_bix;
pub mod verify;

#[cfg(test)]
mod tests;
