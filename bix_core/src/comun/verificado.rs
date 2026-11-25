//! «Verificar antes de imprimir»: what was verified is remembered as a fingerprint of the data
//! (a hash of all of it), stored with the project. Printing compares it with the data on
//! screen: any edit since changes the fingerprint, and printing asks to verify again. Undoing
//! the edit gives the old fingerprint back, so nothing is asked twice for the same data.
//! Reading and storing it is the budget's (`presupuesto::verificado`).

use std::fmt::{self, Debug, Write};
use std::hash::Hasher;

use rustc_hash::FxHasher;

/// What a fingerprint is of: the budget or the schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verified {
    Budget,
    Schedule,
}

impl Verified {
    /// The project's field that holds it.
    pub(crate) fn field(self) -> &'static str {
        match self {
            Self::Budget => "verified_budget",
            Self::Schedule => "verified_schedule",
        }
    }
}

/// Feeds what `Debug` writes into the hasher without building the text.
struct Feed(FxHasher);

impl Write for Feed {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.write(text.as_bytes());
        Ok(())
    }
}

/// The fingerprint of everything `parts` hold: equal data, equal fingerprint. Parts are hashed
/// as their `Debug` says, so a map must come sorted.
pub fn fingerprint(parts: &[&dyn Debug]) -> String {
    let mut feed = Feed(FxHasher::default());
    for part in parts {
        let _ = write!(feed, "{part:?}\u{1f}");
    }
    format!("{:016x}", feed.0.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_data_gives_the_same_fingerprint() {
        let (one, two) = (vec![1., 2.5], "a");
        assert_eq!(fingerprint(&[&one, &two]), fingerprint(&[&vec![1., 2.5], &"a"]));
        assert_ne!(fingerprint(&[&one, &two]), fingerprint(&[&vec![1., 2.6], &"a"]));
        assert_ne!(fingerprint(&[&"ab", &""]), fingerprint(&[&"a", &"b"]), "parts are kept apart");
        assert_eq!(fingerprint(&[]).len(), 16);
    }
}
