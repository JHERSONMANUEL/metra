//! Plain text helpers more than one module uses: names folded and ranked while typing (the
//! budget's search, the catalogs, the fórmula's indices) and the cells and numbers of a line of
//! CSV (the budget's import, the unified indices).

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

/// Splits one line, honoring quotes; `"` inside a quoted field is written `""`.
pub fn split_line(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    // The apostrophe `to_csv` puts before a text Excel would run as a formula is not data.
    fields
        .into_iter()
        .map(|f| {
            let f = f.trim();
            match f.strip_prefix('\'') {
                Some(rest) if rest.starts_with(['=', '@', '+', '-', '\t', '\r']) => rest.to_owned(),
                _ => f.to_owned(),
            }
        })
        .collect()
}

/// `1,234.50`, `1234,5` or `64`. The last separator is the decimal one, unless a comma
/// is the only one in a file separated by commas (then it groups thousands).
pub fn parse_number(text: &str, delimiter: char) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if text.is_empty() {
        return None;
    }
    let normalized = match (text.rfind(','), text.rfind('.')) {
        (Some(comma), Some(dot)) if comma > dot => text.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => text.replace(',', ""),
        (Some(_), None) if delimiter == ',' => text.replace(',', ""),
        (Some(_), None) => text.replace(',', "."),
        _ => text,
    };
    normalized.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.)
}
