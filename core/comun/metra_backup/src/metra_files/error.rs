//! Why a `.metra` could not be written or read, as data: whoever shows it words it (Metra turns each
//! one into its `Rule`, a converter into its own message).

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// The bytes start as a `.metra` but are damaged (bad compression, checksum or JSON), or the
    /// data could not be written.
    Broken,
    /// The bytes do not start with the `.metra` magic.
    NotMetra,
    /// The JSON inside unpacks to more than `MAX_JSON`.
    TooLarge,
    /// A row names something the file does not hold: `partida 01.02`, `insumo Cemento`…
    Inconsistent(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Broken => f.write_str("the .metra file is damaged"),
            Self::NotMetra => f.write_str("not a .metra project file"),
            Self::TooLarge => f.write_str("the .metra file unpacks to more than the limit"),
            Self::Inconsistent(what) => write!(f, "the .metra file names what it does not hold: {what}"),
        }
    }
}

impl std::error::Error for FileError {}
