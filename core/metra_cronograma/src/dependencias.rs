//! Predecesoras: what a partida waits for. Each link names the partida before, how they meet
//! (fin-comienzo, comienzo-comienzo, fin-fin, comienzo-fin) and a desfase in working days, or in
//! calendar days with `dc` (curing, drying: they go on through Sundays and feriados), negative
//! when they overlap. Written as in a spreadsheet: `1.2FC+2; 1.3CC; 1.4FC+7dc`, the code as typed
//! or stored, FC when no kind is given; FS, SS, FF and SF are read too.

use metra_comun::RecordId;
use rustc_hash::FxHashSet;
use std::fmt::Write as _;

use metra_comun::rule::Rule;
use metra_presupuesto::normalize_code;

/// How two partidas meet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LinkKind {
    /// Fin-comienzo: it starts when the one before ends.
    #[default]
    FinishStart,
    /// Comienzo-comienzo: it starts when the one before starts.
    StartStart,
    /// Fin-fin: it ends when the one before ends.
    FinishFinish,
    /// Comienzo-fin: it ends when the one before starts.
    StartFinish,
}

impl LinkKind {
    pub const ALL: [Self; 4] = [Self::FinishStart, Self::StartStart, Self::FinishFinish, Self::StartFinish];

    /// As stored: `fs`, `ss`, `ff`, `sf`.
    pub fn key(self) -> &'static str {
        match self {
            Self::FinishStart => "fs",
            Self::StartStart => "ss",
            Self::FinishFinish => "ff",
            Self::StartFinish => "sf",
        }
    }

    /// As written in Spanish: `FC`, `CC`, `FF`, `CF`.
    pub fn short(self) -> &'static str {
        match self {
            Self::FinishStart => "FC",
            Self::StartStart => "CC",
            Self::FinishFinish => "FF",
            Self::StartFinish => "CF",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// `FC` or `FS` (any case) and the rest of each pair.
    fn from_written(text: &str) -> Option<Self> {
        Some(match text.to_ascii_uppercase().as_str() {
            "FC" | "FS" => Self::FinishStart,
            "CC" | "SS" => Self::StartStart,
            "FF" => Self::FinishFinish,
            "CF" | "SF" => Self::StartFinish,
            _ => return None,
        })
    }
}

/// One predecessor of a partida.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub from: RecordId,
    pub kind: LinkKind,
    /// Days after (or, negative, before) the point the kind names.
    pub lag: i32,
    /// The desfase counts calendar days (`+7dc`), not working days. Never set with no desfase.
    pub calendar: bool,
}

/// The longest desfase accepted, either way: ten years of working days.
pub const MAX_LAG: i32 = 3_000;

/// Reads what was typed in the Predecesoras cell: links parted by `;`, `,` or spaces between
/// whole links. `resolve` gives the partida of a stored code (`01.02`); `own` is the partida
/// being edited, which cannot wait for itself. Empty text: no links.
pub fn parse_links(text: &str, own: &RecordId, resolve: impl Fn(&str) -> Option<RecordId>) -> Result<Vec<Link>, Rule> {
    let mut links: Vec<Link> = Vec::new();
    for part in text.split([';', ',']).flat_map(split_spaces).filter(|part| !part.is_empty()) {
        let bad = || Rule::BadLink(part.to_owned());
        // The code: digits and dots from the start.
        let code_end = part.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(part.len());
        let code = normalize_code(&part[..code_end]).ok_or_else(bad)?;
        let rest = part[code_end..].trim();
        let kind_end = rest.find(['+', '-']).unwrap_or(rest.len());
        let kind = match rest[..kind_end].trim() {
            "" => LinkKind::FinishStart,
            written => LinkKind::from_written(written).ok_or_else(bad)?,
        };
        let (lag, calendar) = match rest[kind_end..].trim() {
            "" => (0, false),
            // `+2`, `-1`, `+2d`, `+2dl`: working days; `+7dc` (also `cd`, `ed`): calendar days.
            written => {
                let written = written.replace(' ', "").to_ascii_lowercase();
                let (number, calendar) = match ["dc", "cd", "ed", "dl", "d"].into_iter().find_map(|unit| written.strip_suffix(unit).map(|number| (number, unit))) {
                    Some((number, unit)) => (number, matches!(unit, "dc" | "cd" | "ed")),
                    None => (written.as_str(), false),
                };
                let lag = number.parse::<i32>().map_err(|_| bad())?;
                (lag, calendar && lag != 0)
            }
        };
        if lag.abs() > MAX_LAG {
            return Err(bad());
        }
        let from = resolve(&code).ok_or_else(|| Rule::LinkTarget(code.clone()))?;
        if &from == own {
            return Err(Rule::ScheduleCycle(code));
        }
        // The same partida twice: the last one written stays.
        links.retain(|link| link.from != from);
        links.push(Link { from, kind, lag, calendar });
    }
    Ok(links)
}

/// Checks that `item` may wait for `links` given what the other partidas wait for: none of
/// them may already wait, however far back, for `item`. The error names the link that closes
/// the cycle by its code. Each partida is looked at once at most.
pub fn check_cycle<'a>(item: &RecordId, links: &[Link], waits_for: impl Fn(&RecordId) -> &'a [Link], code: impl Fn(&RecordId) -> String) -> Result<(), Rule> {
    // What one link's search saw does not reach `item`: the next ones skip it.
    let mut seen: FxHashSet<&RecordId> = FxHashSet::default();
    for link in links {
        let mut stack: Vec<&RecordId> = vec![&link.from];
        while let Some(at) = stack.pop() {
            if at == item {
                return Err(Rule::ScheduleCycle(code(&link.from)));
            }
            if seen.insert(at) {
                stack.extend(waits_for(at).iter().map(|before| &before.from));
            }
        }
    }
    Ok(())
}

/// Spaces part links only between whole ones: `1.2 FC + 2` is one link, `1.2 1.3` two.
fn split_spaces(text: &str) -> impl Iterator<Item = &str> {
    let text = text.trim();
    let mut starts = Vec::new();
    let mut previous: Option<char> = None;
    let mut gap = false;
    for (at, c) in text.char_indices() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        // A new code after a gap begins a new link, unless the gap followed a sign (`+ 2`).
        if gap && c.is_ascii_digit() && previous.is_some_and(|p| p != '+' && p != '-') {
            starts.push(at);
        }
        gap = false;
        previous = Some(c);
    }
    let mut cuts = Vec::with_capacity(starts.len() + 1);
    let mut from = 0;
    for start in starts {
        cuts.push(text[from..start].trim());
        from = start;
    }
    cuts.push(text[from..].trim());
    cuts.into_iter()
}

/// Writes links as `parse_links` reads them: `01.02FC+2; 01.03CC`. `code` gives each one's code.
pub fn write_links<'a>(links: &[Link], code: impl Fn(&RecordId) -> Option<&'a str>) -> String {
    let mut text = String::new();
    for link in links {
        let Some(code) = code(&link.from) else { continue };
        if !text.is_empty() {
            text.push_str("; ");
        }
        text.push_str(code);
        text.push_str(link.kind.short());
        if link.lag != 0 {
            let _ = write!(text, "{:+}", link.lag);
            if link.calendar {
                text.push_str("dc");
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashMap;

    fn id(key: &str) -> RecordId {
        RecordId::new("project_item", key)
    }

    fn resolve(code: &str) -> Option<RecordId> {
        ["01.01", "01.02", "02"].contains(&code).then(|| id(code))
    }

    #[test]
    fn a_link_that_closes_a_cycle_is_refused() {
        // 02 waits for 01.02, which waits for 01.01.
        let waits: FxHashMap<RecordId, Vec<Link>> = [
            (id("02"), vec![Link { from: id("01.02"), kind: LinkKind::FinishStart, lag: 0, calendar: false }]),
            (id("01.02"), vec![Link { from: id("01.01"), kind: LinkKind::StartStart, lag: 1, calendar: false }]),
        ]
        .into_iter()
        .collect();
        let waits_for = |at: &RecordId| waits.get(at).map_or(&[][..], Vec::as_slice);
        let code = |at: &RecordId| format!("{:?}", at.key);
        let back = [Link { from: id("02"), kind: LinkKind::FinishStart, lag: 0, calendar: false }];
        assert!(matches!(check_cycle(&id("01.01"), &back, waits_for, code), Err(Rule::ScheduleCycle(_))), "01.01 → 02 → 01.02 → 01.01");
        assert_eq!(check_cycle(&id("03"), &back, waits_for, code), Ok(()), "a new partida after 02");
        assert_eq!(check_cycle(&id("01.01"), &[], waits_for, code), Ok(()));
    }

    #[test]
    fn links_are_read_as_typed_and_written_back() {
        let own = id("own");
        let links = parse_links("1.1; 01.02CC+3, 2 ff -1", &own, resolve).unwrap();
        assert_eq!(
            links,
            [
                Link { from: id("01.01"), kind: LinkKind::FinishStart, lag: 0, calendar: false },
                Link { from: id("01.02"), kind: LinkKind::StartStart, lag: 3, calendar: false },
                Link { from: id("02"), kind: LinkKind::FinishFinish, lag: -1, calendar: false },
            ]
        );
        let code = |from: &RecordId| ["01.01", "01.02", "02"].into_iter().find(|code| id(code) == *from);
        assert_eq!(write_links(&links, code), "01.01FC; 01.02CC+3; 02FF-1");
        assert_eq!(parse_links("1.1 1.2", &own, resolve).unwrap().len(), 2, "spaces between whole links");
        assert_eq!(parse_links("1.2 FS + 2d", &own, resolve).unwrap()[0].lag, 2, "spaces inside one");
        assert_eq!(parse_links("1.1sf", &own, resolve).unwrap()[0].kind, LinkKind::StartFinish, "English, any case");
        assert_eq!(parse_links("1.1; 1.1CC", &own, resolve).unwrap(), [Link { from: id("01.01"), kind: LinkKind::StartStart, lag: 0, calendar: false }], "the last one stays");
        assert!(parse_links("  ", &own, resolve).unwrap().is_empty());
        // Calendar days, any number either way.
        let cured = parse_links("1.1FC+7dc; 1.2 CC - 3 DC; 2FF+0dc", &own, resolve).unwrap();
        assert_eq!(cured.iter().map(|link| (link.lag, link.calendar)).collect::<Vec<_>>(), [(7, true), (-3, true), (0, false)]);
        assert_eq!(write_links(&cured, code), "01.01FC+7dc; 01.02CC-3dc; 02FF");
        assert!(!parse_links("1.1FC+4dl", &own, resolve).unwrap()[0].calendar);
        assert_eq!(parse_links("1.1FC+7dx", &own, resolve), Err(Rule::BadLink("1.1FC+7dx".into())));
    }

    #[test]
    fn wrong_links_say_which() {
        let own = id("01.01");
        assert_eq!(parse_links("1.1", &own, resolve), Err(Rule::ScheduleCycle("01.01".into())), "not itself");
        assert_eq!(parse_links("9", &id("x"), resolve), Err(Rule::LinkTarget("09".into())));
        assert_eq!(parse_links("1.2XX", &id("x"), resolve), Err(Rule::BadLink("1.2XX".into())));
        assert_eq!(parse_links("1.2FC+a", &id("x"), resolve), Err(Rule::BadLink("1.2FC+a".into())));
        assert_eq!(parse_links("1.2FC+9999", &id("x"), resolve), Err(Rule::BadLink("1.2FC+9999".into())));
        assert_eq!(parse_links("FC", &id("x"), resolve), Err(Rule::BadLink("FC".into())));
    }

    #[test]
    fn kinds_are_stored_by_key() {
        for kind in LinkKind::ALL {
            assert_eq!(LinkKind::from_key(kind.key()), Some(kind));
        }
        assert_eq!(LinkKind::from_key("xx"), None);
    }
}
