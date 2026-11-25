//! Search while typing: names are folded once (case, accents and spaces aside) and each
//! keystroke ranks the folded keys without allocating per row, keeping only the best few, so
//! a list of any size answers in one pass and a handful of bytes, from the first letter. The
//! database (every project's names) is asked only once the text says enough (`asks_catalog`):
//! a few letters would bring hundreds of names to rank for nothing.

/// Letters (or digits) before the catalog of every project is asked.
pub const CATALOG_MIN_CHARS: usize = 4;

/// Whether what is typed (untrimmed) asks the catalog of every project: `CATALOG_MIN_CHARS`
/// letters, or a whole word of two or more ended with a space (`cal `, `muro `).
pub fn asks_catalog(typed: &str) -> bool {
    let letters = typed.chars().filter(|c| c.is_alphanumeric()).count();
    letters >= CATALOG_MIN_CHARS || (letters >= 2 && typed.ends_with(char::is_whitespace))
}

/// `"  Peón   de Obra"` → `"peon de obra"`: lowercase, without accents, single spaces.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            c => c,
        };
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// What was typed, folded, with what each ranking step needs.
pub struct Query {
    text: String,
    words: Vec<String>,
}

impl Query {
    /// None while nothing is typed.
    pub fn new(typed: &str) -> Option<Self> {
        let text = fold(typed);
        if text.is_empty() {
            return None;
        }
        Some(Self { words: text.split(' ').map(str::to_owned).collect(), text })
    }

    /// The folded name is exactly what was typed.
    pub fn is_exact(&self, key: &str) -> bool {
        key == self.text
    }

    /// Lower is better: the same name, then names that start with the text, then a word that
    /// starts with it, then names that contain it, then names with every typed word in any
    /// order (`concreto 210` finds `concreto f'c 210`).
    pub fn rank(&self, key: &str) -> Option<u8> {
        if key == self.text {
            return Some(0);
        }
        // One walk over the places the text appears (each start, overlaps included): the
        // first says whether the name starts with it, any after a space whether a word does.
        let mut contains = false;
        let mut from = 0;
        while let Some(found) = key[from..].find(self.text.as_str()) {
            let at = from + found;
            if at == 0 {
                return Some(1);
            }
            if key.as_bytes()[at - 1] == b' ' {
                return Some(2);
            }
            contains = true;
            from = at + key[at..].chars().next().map_or(1, char::len_utf8);
        }
        if contains {
            Some(3)
        } else if self.words.len() > 1 && self.words.iter().all(|word| key.contains(word.as_str())) {
            Some(4)
        } else {
            None
        }
    }
}

/// The best `limit` rows by rank, shorter names first within a rank, then list order. Only
/// `limit` are ever kept (sorted as they come): memory stays the same however many match, and
/// a row that cannot beat the worst kept costs one comparison.
pub fn top<'a, T>(rows: impl IntoIterator<Item = (&'a str, T)>, query: &Query, limit: usize) -> Vec<T> {
    let mut best: Vec<((u8, usize, usize), T)> = Vec::with_capacity(limit + 1);
    if limit == 0 {
        return Vec::new();
    }
    for (at, (key, row)) in rows.into_iter().enumerate() {
        let Some(rank) = query.rank(key) else { continue };
        let order = (rank, key.len(), at);
        if best.len() == limit && best.last().is_some_and(|(worst, _)| order >= *worst) {
            continue;
        }
        let place = best.partition_point(|(kept, _)| *kept < order);
        best.insert(place, (order, row));
        best.truncate(limit);
    }
    best.into_iter().map(|(_, row)| row).collect()
}

/// `search_catalog`: when the searches by beginning find fewer names than this, it also looks
/// for the typed text inside words.
const FEW_NAMES: usize = 20;

/// `"creto 175"` → `"cre ret eto 175"`: the trigrams of each typed word of 3 letters or more
/// (a shorter one has none, and its beginning is already searched), each as its own word:
/// SurrealDB requires them all only when they arrive apart.
fn trigrams(typed: &str) -> String {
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

impl crate::presupuesto::BudgetRepository {
    /// Catalog names (every project's) for what is `typed`: those that start with it and those
    /// with a word starting with each typed word, through indexes, a few hundred at most.
    /// Nothing is read until a name is typed, and never the whole catalog.
    pub async fn search_catalog(&self, kind: crate::presupuesto::CatalogKind, typed: &str) -> Result<crate::presupuesto::Catalog, crate::comun::DbError> {
        use crate::presupuesto::{Catalog, CatalogKind};
        let key = typed.trim().to_lowercase();
        if key.is_empty() {
            return Ok(Catalog::default());
        }
        let query = match kind {
            CatalogKind::Items => include_str!("queries/catalog_items.surql"),
            CatalogKind::Inputs => include_str!("queries/catalog_inputs.surql"),
        };
        let grams = trigrams(&key);
        let mut response = self
            .connection
            .query(query)
            .bind(("upper", format!("{key}{}", char::MAX)))
            .bind(("key", key))
            .bind(("text", typed.trim().to_owned()))
            .bind(("grams", grams))
            .bind(("few", FEW_NAMES))
            .await?
            .check()?;
        // `LET` statements answer nothing: the names are the last answer.
        Ok(match kind {
            CatalogKind::Items => Catalog::new(Vec::new(), response.take(3)?),
            CatalogKind::Inputs => Catalog::new(response.take(3)?, Vec::new()),
        })
    }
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
