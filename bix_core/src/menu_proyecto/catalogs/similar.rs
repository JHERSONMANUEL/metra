//! Optimizar BD: catalog entries that look like one written twice — «Concreto 210» and
//! «concrto  210», «und» and «UND.». Found here, off the UI thread, from one read of the list:
//! names compared without case, accents, punctuation or repeated spaces, then a letter more,
//! less, changed or swapped. Never across units or input types, and never when their numbers
//! differ (210 and 280 are two concretes) or their one-letter words («Tipo I», «Tipo V»). The user picks which stays (`replace.rs`).

use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use surrealdb::{Surreal, engine::any::Any};

use super::{CatalogEntry, CatalogList, Row, Use, count_uses};
use crate::comun::{DbError, error::checked, rule::Rule};
use crate::presupuesto::search::fold;

/// The most groups shown at once: more than anyone reviews in a sitting.
pub const SIMILAR_GROUPS: usize = 300;

/// Groups of entries of `list` that look like the same one, the most used first in each group
/// and the groups with the most used entries first.
pub async fn similar_catalog(connection: &Surreal<Any>, list: CatalogList) -> Result<Vec<Vec<CatalogEntry>>, DbError> {
    let Some(rows) = list.everything() else {
        return Err(Rule::NotReplaceable.into());
    };
    let query = format!("{rows}\nRETURN $rows;\n{}", list.uses());
    let mut response = checked(connection.query(query).await?)?;
    let rows: Vec<Row> = response.take(3)?;
    let mut rows: Vec<CatalogEntry> = rows.into_iter().map(CatalogEntry::from).collect();
    let uses: Vec<Use> = response.take(7)?;
    count_uses(list, &mut rows, &uses);
    let mut groups: Vec<Vec<CatalogEntry>> = groups(&rows, list)
        .into_iter()
        .map(|members| {
            let mut entries: Vec<CatalogEntry> = members.into_iter().map(|at| rows[at].clone()).collect();
            entries.sort_by(|a, b| b.uses.cmp(&a.uses).then_with(|| a.name.cmp(&b.name)));
            entries
        })
        .collect();
    groups.sort_by(|a, b| b[0].uses.cmp(&a[0].uses).then_with(|| a[0].name.cmp(&b[0].name)));
    groups.truncate(SIMILAR_GROUPS);
    Ok(groups)
}

/// A name as compared: folded, letters and digits only, one space between words.
fn compared(name: &str) -> String {
    let folded = fold(name);
    let mut out = String::with_capacity(folded.len());
    for c in folded.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') && !out.is_empty() {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// What must be equal for two entries to be the same: unit and type (inputs), unit (partidas).
fn bucket(row: &CatalogEntry, list: CatalogList) -> (&str, &str) {
    match list {
        CatalogList::Inputs => (row.a.as_str(), row.kind.as_str()),
        CatalogList::Items => (row.a.as_str(), ""),
        _ => ("", ""),
    }
}

/// The positions of `rows` that look like one entry, in groups of two or more.
fn groups(rows: &[CatalogEntry], list: CatalogList) -> Vec<Vec<usize>> {
    let names: Vec<Vec<char>> = rows.iter().map(|row| compared(&row.name).chars().collect()).collect();
    let digits: Vec<String> = names.iter().map(|name| marks(name)).collect();
    let mut parent: Vec<usize> = (0..rows.len()).collect();
    // Every name, and each name with one letter less (units: only the name, a letter more is
    // another unit: m, m2, m3), keyed with its bucket and numbers; a shared key is a candidate.
    // Pairs sorted by key, not a map of lists: 20 000 names × 30 letters stay a flat 10 MB.
    let mut keys: Vec<(u64, u32)> = Vec::with_capacity(rows.len() * 8);
    let key = |at: usize, variant: &[char]| {
        let mut hasher = FxHasher::default();
        (bucket(&rows[at], list), &digits[at], variant).hash(&mut hasher);
        hasher.finish()
    };
    for (at, name) in names.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        keys.push((key(at, name), at as u32));
        if list == CatalogList::Units || name.len() < 4 {
            continue;
        }
        let mut variant = Vec::with_capacity(name.len());
        for skip in 0..name.len() {
            // A run of the same letter gives the same variant once.
            if skip > 0 && name[skip] == name[skip - 1] {
                continue;
            }
            variant.clear();
            variant.extend(name.iter().enumerate().filter(|(i, _)| *i != skip).map(|(_, c)| *c));
            keys.push((key(at, &variant), at as u32));
        }
    }
    keys.sort_unstable();
    keys.dedup();
    // A key shared by very many names is a short common word, not a typo: skipped.
    for candidates in keys.chunk_by(|a, b| a.0 == b.0).filter(|candidates| (2..=64).contains(&candidates.len())) {
        for (i, &(_, a)) in candidates.iter().enumerate() {
            let a = a as usize;
            for &(_, b) in &candidates[i + 1..] {
                let b = b as usize;
                if a != b && find(&mut parent, a) != find(&mut parent, b) && alike(&names[a], &names[b], list) && bucket(&rows[a], list) == bucket(&rows[b], list) && digits[a] == digits[b] {
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    parent[rb] = ra;
                }
            }
        }
    }
    let mut groups: FxHashMap<usize, Vec<usize>> = FxHashMap::default();
    for at in 0..rows.len() {
        let root = find(&mut parent, at);
        groups.entry(root).or_default().push(at);
    }
    groups.into_values().filter(|group| group.len() > 1).collect()
}

/// What must read the same for two names to be one: their numbers (any numeral: 210, ½, ²) and
/// their one-letter or roman-numeral words. «Tipo I» and «Tipo V», «Cable A» and «Cable B»,
/// «m²» and «m³» are two things, not a typo.
fn marks(name: &[char]) -> String {
    let mut out = String::new();
    for word in name.split(|c| *c == ' ') {
        let roman = word.iter().all(|c| matches!(c, 'i' | 'v' | 'x'));
        if word.len() == 1 || roman {
            out.extend(word);
        } else {
            out.extend(word.iter().filter(|c| c.is_numeric()));
        }
        out.push('|');
    }
    out
}

fn find(parent: &mut [usize], mut at: usize) -> usize {
    while parent[at] != at {
        parent[at] = parent[parent[at]];
        at = parent[at];
    }
    at
}

/// Equal once compared, or (not units) one letter more, less, changed or two swapped; long names
/// (12 letters or more) two.
fn alike(a: &[char], b: &[char], list: CatalogList) -> bool {
    if a == b {
        return true;
    }
    if list == CatalogList::Units {
        return false;
    }
    let most = if a.len().min(b.len()) >= 12 { 2 } else { 1 };
    a.len().abs_diff(b.len()) <= most && distance(a, b) <= most
}

/// Letters added, removed, changed or two neighbours swapped to make `b` from `a`.
fn distance(a: &[char], b: &[char]) -> usize {
    let width = b.len() + 1;
    let mut rows = vec![0usize; (a.len() + 1) * width];
    for (j, cell) in rows.iter_mut().take(width).enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        rows[i * width] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[(i - 1) * width + j] + 1).min(rows[i * width + j - 1] + 1).min(rows[(i - 1) * width + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[(i - 2) * width + j - 2] + 1);
            }
            rows[i * width + j] = best;
        }
    }
    rows[a.len() * width + b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comun::RecordId;

    fn entry(key: &str, name: &str, unit: &str, kind: &str) -> CatalogEntry {
        CatalogEntry { id: RecordId::new("input", key), name: name.into(), a: unit.into(), b: String::new(), c: String::new(), d: String::new(), kind: kind.into(), projects: 0, uses: 0 }
    }

    fn grouped(rows: &[CatalogEntry], list: CatalogList) -> Vec<Vec<&str>> {
        let mut groups: Vec<Vec<&str>> = groups(rows, list).into_iter().map(|group| group.into_iter().map(|at| rows[at].name.as_str()).collect()).collect();
        groups.iter_mut().for_each(|group| group.sort());
        groups.sort();
        groups
    }

    #[test]
    fn a_name_written_twice_is_found_and_another_strength_is_not() {
        let rows = [
            entry("a", "Concreto f'c=210 kg/cm2", "m3", "material"),
            entry("b", "concrto  f'c=210 kg/cm2", "m3", "material"),
            entry("c", "CONCRETO F'C=210 KG/CM2.", "m3", "material"),
            entry("d", "Concreto f'c=280 kg/cm2", "m3", "material"),
            entry("e", "Concreto f'c=210 kg/cm2", "m3", "labor"),
            entry("f", "Cemento", "bls", "material"),
            entry("g", "Cmento", "bls", "material"),
            entry("h", "Arena", "m3", "material"),
        ];
        assert_eq!(grouped(&rows, CatalogList::Inputs), vec![vec!["CONCRETO F'C=210 KG/CM2.", "Concreto f'c=210 kg/cm2", "concrto  f'c=210 kg/cm2"], vec!["Cemento", "Cmento"]]);
    }

    #[test]
    fn one_letter_numbers_and_roman_numerals_tell_entries_apart() {
        let rows = [
            entry("a", "Cemento Portland Tipo I", "bls", "material"),
            entry("b", "Cemento Portland Tipo V", "bls", "material"),
            entry("c", "Cable A", "m", "material"),
            entry("d", "Cable B", "m", "material"),
            entry("e", "Tubo ½ pulgada", "m", "material"),
            entry("f", "Tubo ¾ pulgada", "m", "material"),
        ];
        assert!(grouped(&rows, CatalogList::Inputs).is_empty());
    }

    #[test]
    fn units_only_join_when_they_read_the_same() {
        let rows = [entry("a", "und", "", ""), entry("b", "UND.", "", ""), entry("c", "m2", "", ""), entry("d", "m3", "", "")];
        assert_eq!(grouped(&rows, CatalogList::Units), vec![vec!["UND.", "und"]]);
    }

    #[test]
    fn a_swap_counts_as_one_letter() {
        let a: Vec<char> = "excavacion".chars().collect();
        let b: Vec<char> = "excavaicon".chars().collect();
        assert_eq!(distance(&a, &b), 1);
    }
}
