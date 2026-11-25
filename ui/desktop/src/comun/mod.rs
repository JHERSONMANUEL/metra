//! App-local assets (`app_assets`) plus everything shared across UI crates (`metra_app`).

pub mod app_assets;

pub use metra_app::*;

/// A fresh path for a test's files: `metra_core`'s, one sweep for the whole run.
#[cfg(test)]
pub(crate) use metra_core::comun::test_path;
