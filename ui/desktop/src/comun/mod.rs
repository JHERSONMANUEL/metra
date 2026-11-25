//! App-local assets (`app_assets`) plus everything shared across UI crates (`bix_app`).

pub mod app_assets;

pub use bix_app::*;

/// A fresh path for a test's files: `bix_core`'s, one sweep for the whole run.
#[cfg(test)]
pub(crate) use bix_core::comun::test_path;
