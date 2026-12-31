//! Pure search helpers: folding, ranking and catalog query threshold.

pub use metra_comun::texto::{Query, fold, top};

/// Letters (or digits) before the catalog of every project is asked.
pub const CATALOG_MIN_CHARS: usize = 4;

/// Whether what is typed (untrimmed) asks the catalog of every project: `CATALOG_MIN_CHARS`
/// letters, or a whole word of two or more ended with a space (`cal `, `muro `).
pub fn asks_catalog(typed: &str) -> bool {
    let letters = typed.chars().filter(|c| c.is_alphanumeric()).count();
    letters >= CATALOG_MIN_CHARS || (letters >= 2 && typed.ends_with(char::is_whitespace))
}

/// `"creto 175"` → `"cre ret eto 175"`: the trigrams of each typed word of 3 letters or more
/// (a shorter one has none, and its beginning is already searched), each as its own word:
/// The database requires them all only when they arrive apart.
pub fn trigrams(typed: &str) -> String {
    let mut grams: Vec<String> = Vec::new();
    for word in typed.split_whitespace() {
        let letters: Vec<char> = word.chars().collect();
        for gram in letters.windows(3).map(|gram| gram.iter().collect::<String>()) {
            if !grams.contains(&gram) {
                grams.push(gram);
            }
        }
    }
    grams.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_words_become_their_trigrams() {
        assert_eq!(trigrams("creto"), "cre ret eto");
        assert_eq!(trigrams("de rajeo 175"), "raj aje jeo 175", "short words have none");
        assert_eq!(trigrams("aaaa"), "aaa", "each once");
        assert_eq!(trigrams("acción"), "acc cci ció ión", "accents stay: the analyzer folds them");
        assert_eq!(trigrams("de"), "");
    }

    #[test]
    fn folding_ignores_case_accents_and_spaces() {
        assert_eq!(fold("  Peón   de OBRA "), "peon de obra");
        assert_eq!(fold("Concreto F'C 210"), "concreto f'c 210");
        assert_eq!(fold(""), "");
    }

    #[test]
    fn suggestions_rank_whole_then_prefix_then_word_then_any_order() {
        let names = ["Concreto f'c 210", "Encofrado de concreto", "concreto", "Losa de concreto f'c 210 kg/cm2", "Acero"];
        let keys: Vec<String> = names.iter().map(|name| fold(name)).collect();
        let found = |typed: &str| top(keys.iter().map(String::as_str).zip(names.iter()), &Query::new(typed).unwrap(), 3);
        assert_eq!(found("CONCRETO"), vec![&"concreto", &"Concreto f'c 210", &"Encofrado de concreto"]);
        assert_eq!(found("concreto 210"), vec![&"Concreto f'c 210", &"Losa de concreto f'c 210 kg/cm2"]);
        assert_eq!(found("acéro"), vec![&"Acero"]);
        assert!(found("ladrillo").is_empty());
        assert!(Query::new("   ").is_none());
        assert!(!asks_catalog("con") && asks_catalog("conc") && !asks_catalog("' - ;"), "the catalog waits for four letters");
        assert!(asks_catalog("cal ") && !asks_catalog("c ") && !asks_catalog("cal"), "or a whole word");
        let many = Vec::from_fn(50, |n| format!("concreto {n:02}"));
        let best = top(many.iter().map(String::as_str).zip(many.iter()), &Query::new("concreto").unwrap(), 3);
        assert_eq!(best, vec![&many[0], &many[1], &many[2]], "list order breaks ties, only the limit is kept");
    }
}
