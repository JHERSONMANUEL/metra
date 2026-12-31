//! Plain text helpers more than one module uses: names folded and ranked while typing (the
//! budget's search, the catalogs, the fórmula's indices) and the cells and numbers of a line of
//! CSV (the budget's import, the unified indices).

/// `"  Peón   de Obra"` → `"peon de obra"`: lowercase, without accents, single spaces.
/// Uses a fast byte-level loop for ASCII and 2-byte UTF-8 Latin-1 Spanish diacritics (`0xC3 xx`),
/// falling back to full Unicode iteration only when multibyte characters outside Latin-1 appear.
pub fn fold(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut space = true;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if b.is_ascii_whitespace() {
                if !space {
                    out.push(b' ');
                    space = true;
                }
            } else {
                out.push(b.to_ascii_lowercase());
                space = false;
            }
            i += 1;
            continue;
        }
        // Two-byte UTF-8 block U+00C0..=U+00FF (`0xC3 0x80..=0xBF`), covering Spanish accents.
        if b == 0xC3 && i + 1 < bytes.len() {
            let mapped = match bytes[i + 1] {
                // À Á Â Ä / à á â ä
                0x80..=0x82 | 0x84 | 0xA0..=0xA2 | 0xA4 => Some(b'a'),
                // È É Ê Ë / è é ê ë
                0x88..=0x8B | 0xA8..=0xAB => Some(b'e'),
                // Ì Í Î Ï / ì í î ï
                0x8C..=0x8F | 0xAC..=0xAF => Some(b'i'),
                // Ñ / ñ
                0x91 | 0xB1 => Some(b'n'),
                // Ò Ó Ô Ö / ò ó ô ö
                0x92..=0x94 | 0x96 | 0xB2..=0xB4 | 0xB6 => Some(b'o'),
                // Ù ÚÛ Ü / ù ú û ü
                0x99..=0x9C | 0xB9..=0xBC => Some(b'u'),
                _ => None,
            };
            if let Some(ascii) = mapped {
                out.push(ascii);
                space = false;
                i += 2;
                continue;
            }
        }
        return fold_unicode(text);
    }
    if out.last() == Some(&b' ') {
        out.pop();
    }
    String::from_utf8(out).expect("ASCII output")
}

#[cold]
fn fold_unicode(text: &str) -> String {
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

/// What was typed, folded, with word byte-ranges into `text` (zero extra `String` allocations).
pub struct Query {
    text: String,
    words: Vec<(u32, u32)>,
}

impl Query {
    /// None while nothing is typed.
    pub fn new(typed: &str) -> Option<Self> {
        let text = fold(typed);
        if text.is_empty() {
            return None;
        }
        let words = if text.as_bytes().contains(&b' ') {
            let base = text.as_ptr() as usize;
            text.split(' ').map(|w| ((w.as_ptr() as usize - base) as u32, (w.as_ptr() as usize - base + w.len()) as u32)).collect()
        } else {
            Vec::new()
        };
        Some(Self { text, words })
    }

    /// The folded name is exactly what was typed.
    #[inline]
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
        if key.starts_with(self.text.as_str()) {
            return Some(1);
        }
        let mut contains = false;
        let mut from = 0;
        while let Some(found) = key[from..].find(self.text.as_str()) {
            let at = from + found;
            if at > 0 && key.as_bytes()[at - 1] == b' ' {
                return Some(2);
            }
            contains = true;
            from = at + key[at..].chars().next().map_or(1, char::len_utf8);
        }
        if contains {
            Some(3)
        } else if self.words.len() > 1 && self.words.iter().all(|&(s, e)| key.contains(&self.text[s as usize..e as usize])) {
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
    if limit == 0 {
        return Vec::new();
    }
    let mut best: Vec<((u8, usize, usize), T)> = Vec::with_capacity(limit + 1);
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
            c if c == delimiter && !quoted => fields.push(finish_field(std::mem::take(&mut field))),
            c => field.push(c),
        }
    }
    fields.push(finish_field(field));
    fields
}

/// Trims a parsed CSV field in place and removes the leading apostrophe `to_csv` puts before
/// Excel formula starters, avoiding a second allocation per cell.
fn finish_field(mut field: String) -> String {
    let trimmed_end = field.trim_end().len();
    field.truncate(trimmed_end);
    let leading = field.len() - field.trim_start().len();
    if leading > 0 {
        field.drain(..leading);
    }
    if field.strip_prefix('\'').is_some_and(|rest| rest.starts_with(['=', '@', '+', '-', '\t', '\r'])) {
        field.remove(0);
    }
    field
}

/// `1,234.50`, `1234,5` or `64`. The last separator is the decimal one, unless a comma
/// is the only one in a file separated by commas (then it groups thousands).
pub fn parse_number(text: &str, delimiter: char) -> Option<f64> {
    let mut clean = [0u8; 64];
    let mut len = 0usize;
    let mut last_comma = None;
    let mut last_dot = None;
    for b in text.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if !b.is_ascii() || len >= clean.len() {
            return parse_number_slow(text, delimiter);
        }
        if b == b',' {
            last_comma = Some(len);
        } else if b == b'.' {
            last_dot = Some(len);
        }
        clean[len] = b;
        len += 1;
    }
    if len == 0 {
        return None;
    }
    let out_len = match (last_comma, last_dot) {
        (Some(comma), Some(dot)) if comma > dot => {
            let mut w = 0;
            for i in 0..len {
                let b = clean[i];
                if b != b'.' {
                    clean[w] = if b == b',' { b'.' } else { b };
                    w += 1;
                }
            }
            w
        }
        (Some(_), Some(_)) | (Some(_), None) if last_dot.is_some() || delimiter == ',' => {
            let mut w = 0;
            for i in 0..len {
                let b = clean[i];
                if b != b',' {
                    clean[w] = b;
                    w += 1;
                }
            }
            w
        }
        (Some(_), None) => {
            for b in &mut clean[..len] {
                if *b == b',' {
                    *b = b'.';
                }
            }
            len
        }
        _ => len,
    };
    std::str::from_utf8(&clean[..out_len]).ok()?.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.)
}

fn parse_number_slow(text: &str, delimiter: char) -> Option<f64> {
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

/// A name as the catalogs key it: trimmed and lowercase (Unicode).
pub fn key(text: &str) -> String {
    text.trim().to_lowercase()
}
