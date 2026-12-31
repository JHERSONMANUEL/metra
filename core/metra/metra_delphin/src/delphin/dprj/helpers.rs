//! Pure conversion helpers for `.dprj` encoding (cost type IDs, .NET ticks, footer formulas).

use rustc_hash::FxHashMap;

use metra_backup::metra_files::{FooterInfo, FormulaInfo, ItemInfo};

use super::{TICKS_PER_DAY, UNIX_EPOCH_DAYS};
use crate::costos;
use crate::fechas::{days, from_days};


pub(super) fn tipo_costo_id(kind: &str) -> &'static str {
    match kind {
        "labor" => "TC0000000001",
        "material" => "TC0000000002",
        "equipment" => "TC0000000003",
        "subcontract" => "TC0000000004",
        _ => "TC0000000005",
    }
}

pub(super) fn metra_kind_of(tc: &str) -> &'static str {
    match tc {
        "TC0000000001" => "labor",
        "TC0000000002" => "material",
        "TC0000000003" => "equipment",
        "TC0000000004" => "subcontract",
        _ => "subitem",
    }
}

pub(super) fn parent_code(code: &str) -> Option<&str> {
    let dot = code.rfind('.')?;
    Some(&code[..dot])
}

pub(super) fn metrado_total(item: &ItemInfo) -> f64 {
    costos::quantity(item).0
}

pub(super) fn iso_to_dotnet_ticks(iso: &str) -> u64 {
    let d = days(iso) + UNIX_EPOCH_DAYS;
    (d.max(0) * TICKS_PER_DAY) as u64
}

pub(super) fn dotnet_ticks_to_iso(raw: u64) -> Option<String> {
    // Lower 62 bits are ticks since 0001-01-01.
    let ticks = (raw & 0x3FFF_FFFF_FFFF_FFFF) as i64;
    if ticks <= 0 {
        return None;
    }
    let unix_days = (ticks / TICKS_PER_DAY) - UNIX_EPOCH_DAYS;
    Some(from_days(unix_days))
}

pub(super) fn parse_formula_month(f: Option<&FormulaInfo>) -> (i32, i32) {
    let Some(month) = f.and_then(|f| f.month.as_deref()) else { return (0, 0) };
    let Some((y, m)) = month.split_once('-') else { return (0, 0) };
    (y.parse().unwrap_or(0), m.parse().unwrap_or(0))
}

pub(super) fn slug_clave(alias: &str, name: &str, pos: usize) -> String {
    let src = if !alias.trim().is_empty() { alias } else { name };
    let slug: String = src.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_lowercase();
    if slug.is_empty() { format!("linea_{}", pos + 1) } else { slug }
}

pub(super) fn to_delphin_formula(formula: &str, footer: &[FooterInfo]) -> String {
    // Replace whole identifier tokens in a single pass so shorter aliases (e.g. "ST") never
    // corrupt longer ones ("ST1") or already-substituted bracket tokens ("[costo_directo]").
    let mut out = String::with_capacity(formula.len() + 32);
    let mut chars = formula.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        if ch.is_alphabetic() || ch == '_' {
            let mut end = start + ch.len_utf8();
            while let Some(&(i, next)) = chars.peek() {
                if next.is_alphanumeric() || next == '_' {
                    end = i + next.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let ident = &formula[start..end];
            if ident.eq_ignore_ascii_case("cd") {
                out.push_str("[costo_directo]");
            } else if let Some((pos, line)) = footer.iter().enumerate().find(|(_, line)| !line.alias.trim().is_empty() && line.alias.trim() == ident) {
                out.push_str("[user_");
                out.push_str(&slug_clave(&line.alias, &line.name, pos));
                out.push(']');
            } else {
                out.push_str(ident);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(super) fn eval_simple_formula(formula: &str, vals: &FxHashMap<String, f64>, fallback: f64) -> f64 {
    let trimmed = formula.trim();
    if trimmed.is_empty() {
        return fallback;
    }
    struct Eval<'a> {
        src: &'a [u8],
        pos: usize,
        vals: &'a FxHashMap<String, f64>,
    }
    impl<'a> Eval<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }
        fn expr(&mut self) -> Option<f64> {
            let mut acc = self.term()?;
            loop {
                self.skip_ws();
                match self.src.get(self.pos).copied() {
                    Some(b'+') => {
                        self.pos += 1;
                        acc += self.term()?;
                    }
                    Some(b'-') => {
                        self.pos += 1;
                        acc -= self.term()?;
                    }
                    _ => return Some(acc),
                }
            }
        }
        fn term(&mut self) -> Option<f64> {
            let mut acc = self.factor()?;
            loop {
                self.skip_ws();
                match self.src.get(self.pos).copied() {
                    Some(b'*') => {
                        self.pos += 1;
                        acc *= self.factor()?;
                    }
                    Some(b'/') => {
                        self.pos += 1;
                        let rhs = self.factor()?;
                        if rhs == 0.0 {
                            return None;
                        }
                        acc /= rhs;
                    }
                    _ => return Some(acc),
                }
            }
        }
        fn factor(&mut self) -> Option<f64> {
            self.skip_ws();
            match self.src.get(self.pos).copied()? {
                b'-' => {
                    self.pos += 1;
                    Some(-self.factor()?)
                }
                b'+' => {
                    self.pos += 1;
                    self.factor()
                }
                b'(' => {
                    self.pos += 1;
                    let v = self.expr()?;
                    self.skip_ws();
                    if self.src.get(self.pos).copied() != Some(b')') {
                        return None;
                    }
                    self.pos += 1;
                    Some(v)
                }
                b'[' => {
                    self.pos += 1;
                    let start = self.pos;
                    while self.pos < self.src.len() && self.src[self.pos] != b']' {
                        self.pos += 1;
                    }
                    if self.pos >= self.src.len() {
                        return None;
                    }
                    let key = std::str::from_utf8(&self.src[start..self.pos]).ok()?.trim().to_lowercase();
                    self.pos += 1;
                    let val = self.vals.get(&key).copied()?;
                    self.maybe_percent(val)
                }
                c if c.is_ascii_digit() || c == b'.' => {
                    let start = self.pos;
                    while self.pos < self.src.len() && (self.src[self.pos].is_ascii_digit() || self.src[self.pos] == b'.') {
                        self.pos += 1;
                    }
                    let val = std::str::from_utf8(&self.src[start..self.pos]).ok()?.parse::<f64>().ok()?;
                    self.maybe_percent(val)
                }
                c if c.is_ascii_alphanumeric() || c == b'_' => {
                    let start = self.pos;
                    while self.pos < self.src.len() && (self.src[self.pos].is_ascii_alphanumeric() || self.src[self.pos] == b'_') {
                        self.pos += 1;
                    }
                    let key = std::str::from_utf8(&self.src[start..self.pos]).ok()?.to_lowercase();
                    let val = self.vals.get(&key).copied()?;
                    self.maybe_percent(val)
                }
                _ => None,
            }
        }
        fn maybe_percent(&mut self, val: f64) -> Option<f64> {
            self.skip_ws();
            if self.src.get(self.pos).copied() == Some(b'%') {
                self.pos += 1;
                Some(val / 100.0)
            } else {
                Some(val)
            }
        }
    }
    let mut parser = Eval { src: trimmed.as_bytes(), pos: 0, vals };
    let val = parser.expr().filter(|v| v.is_finite());
    parser.skip_ws();
    if parser.pos == parser.src.len() {
        val.unwrap_or(fallback)
    } else {
        fallback
    }
}
