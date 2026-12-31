//! Gastos generales: the project's term and its overhead rows, and the pure pass that turns
//! them into the sheet that is shown (codes, months, partials and totals). Nothing here is
//! stored or reads the database: like the costs, it is computed from the sources on every load.
//!
//! A row costs `quantity × months × share / 100 × price`. Its months are its own when typed;
//! left empty, a variable row takes the whole term (days / 30) and a fixed one has no time
//! factor. Every amount carries the decimals it is shown with, so a title is the sum of what
//! it shows (`format::rounded`).

use std::fmt::Write;

use serde::{Deserialize, Serialize};

use metra_comun::RecordId;

use crate::Amount;
use crate::format::{MONEY, rounded};

/// A gastos generales template of this database: its name and how many lines it copies. The rows
/// stay in the database until it is applied (`BudgetChange::ApplyOverheadTemplate`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverheadTemplate {
    pub id: RecordId,
    pub name: String,
    pub lines: i64,
}

/// Days in a month of the term: 180 calendar days are 6 months.
pub const DAYS_PER_MONTH: f64 = 30.;

/// The two fixed sections of the sheet, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverheadSection {
    /// Not tied to the term: bids, insurance, guarantees, legal costs.
    Fixed,
    /// Tied to the term: staff, offices, equipment outside the ACU.
    Variable,
}

impl OverheadSection {
    pub const ALL: [Self; 2] = [Self::Fixed, Self::Variable];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Variable => "variable",
        }
    }

    fn of(text: &str) -> Self {
        if text == "fixed" { Self::Fixed } else { Self::Variable }
    }

    /// `1` for the fixed section, `2` for the variable one: the first part of its codes.
    fn code(self) -> &'static str {
        match self {
            Self::Fixed => "1",
            Self::Variable => "2",
        }
    }
}

/// What a line of the sheet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverheadKind {
    Title,
    Subtitle,
    Row,
}

impl OverheadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Subtitle => "subtitle",
            Self::Row => "row",
        }
    }

    fn of(text: &str) -> Self {
        match text {
            "title" => Self::Title,
            "subtitle" => Self::Subtitle,
            _ => Self::Row,
        }
    }

    pub fn is_heading(self) -> bool {
        self != Self::Row
    }
}

/// One stored line of the sheet, as read.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverheadRow {
    pub id: RecordId,
    pub section: String,
    pub position: i64,
    pub kind: String,
    pub name: String,
    pub unit: String,
    pub quantity: Amount,
    pub months: Option<Amount>,
    pub share: Amount,
    pub price: Amount,
}

impl OverheadRow {
    pub fn section(&self) -> OverheadSection {
        OverheadSection::of(&self.section)
    }

    pub fn kind(&self) -> OverheadKind {
        OverheadKind::of(&self.kind)
    }

    /// Quantity, share and price as shown (2 decimals): the partial is computed with them, so
    /// the printed row reproduces it.
    pub fn quantity(&self) -> f64 {
        rounded(self.quantity.get(), MONEY)
    }

    /// Its own months, if typed.
    pub fn own_months(&self) -> Option<f64> {
        self.months.map(Amount::get)
    }

    pub fn share(&self) -> f64 {
        rounded(self.share.get(), MONEY)
    }

    pub fn price(&self) -> f64 {
        rounded(self.price.get(), MONEY)
    }
}

/// The project's term and overhead rows, by section and position.
#[derive(Clone, Debug, Default)]
pub struct Overhead {
    pub term_days: Option<i64>,
    pub rows: Vec<OverheadRow>,
}

/// Where a line goes: what a move writes (`BudgetChange::MoveOverheads`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverheadPlace {
    pub id: RecordId,
    pub position: i64,
}

/// A line of the sheet as shown. It owns its row, so a sheet can be built once per budget and
/// kept beside it (`IndexedSnapshot::overhead_sheet`).
#[derive(Clone, Debug)]
pub struct OverheadLine {
    pub row: OverheadRow,
    /// `1.2.3`: section, title, subtitle, row.
    pub code: String,
    /// 1 for a title, 2 for a subtitle under one, one more than its heading for a row.
    pub depth: usize,
    /// The months the row is costed with: its own, the term's, or none (no time factor).
    pub months: Option<f64>,
    /// The row takes the term's months (it has none of its own).
    pub follows_term: bool,
    /// A row's partial, or a heading's total.
    pub amount: f64,
}

/// The sheet of one section.
#[derive(Clone, Debug)]
pub struct OverheadPart {
    pub section: OverheadSection,
    pub lines: Vec<OverheadLine>,
    pub total: f64,
}

/// Both sections and the total of the gastos generales.
#[derive(Clone, Debug)]
pub struct OverheadSheet {
    pub parts: [OverheadPart; 2],
    pub total: f64,
}

impl OverheadPart {
    /// The lines `index` stands for: a heading with everything up to the next heading of its
    /// level or above; a row alone.
    fn block_at(&self, index: usize) -> std::ops::Range<usize> {
        let line = &self.lines[index];
        if !line.row.kind().is_heading() {
            return index..index + 1;
        }
        let end = self.lines[index + 1..].iter().position(|other| other.row.kind().is_heading() && other.depth <= line.depth).map_or(self.lines.len(), |at| index + 1 + at);
        index..end
    }

    /// The block that trades places with the one at `index` (`block_at`) when it moves up or
    /// down: for a row, the line next to it (it may cross a heading and join that block); for
    /// a heading, the heading of its level next to it with what it holds. None at an edge, or
    /// when a heading would leave the heading that holds it.
    fn neighbour(&self, index: usize, up: bool) -> Option<std::ops::Range<usize>> {
        let line = self.lines.get(index)?;
        if !line.row.kind().is_heading() {
            let other = if up { index.checked_sub(1)? } else { index + 1 };
            self.lines.get(other)?;
            return Some(other..other + 1);
        }
        let other = if up {
            // Between a heading and the one before it of its level, only lines deeper than both.
            (0..index).rev().find(|&at| self.lines[at].depth <= line.depth)?
        } else {
            self.block_at(index).end
        };
        let neighbour = self.lines.get(other)?;
        (neighbour.row.kind().is_heading() && neighbour.depth == line.depth).then(|| self.block_at(other))
    }

    /// Whether the line at `index` can move up (or down).
    pub fn can_move(&self, index: usize, up: bool) -> bool {
        self.neighbour(index, up).is_some()
    }

    /// The new positions when the line at `index` (with what it holds) moves past its
    /// neighbour: both blocks keep the positions they used, in the other order, so only their
    /// lines are written.
    pub fn moved(&self, index: usize, up: bool) -> Option<Vec<OverheadPlace>> {
        let other = self.neighbour(index, up)?;
        let mine = self.block_at(index);
        let (first, second) = if up { (other, mine) } else { (mine, other) };
        let lines = &self.lines[first.start..second.end];
        let mut positions: Vec<i64> = lines.iter().map(|line| line.row.position).collect();
        positions.sort_unstable();
        let order = self.lines[second].iter().chain(&self.lines[first]);
        Some(order.zip(positions).filter(|(line, position)| line.row.position != *position).map(|(line, position)| OverheadPlace { id: line.row.id.clone(), position }).collect())
    }
}

impl OverheadSheet {
    /// The section's part.
    pub fn part(&self, section: OverheadSection) -> &OverheadPart {
        &self.parts[usize::from(section == OverheadSection::Variable)]
    }

    /// The section and place of a line.
    fn find(&self, id: &RecordId) -> Option<(&OverheadPart, usize)> {
        self.parts.iter().find_map(|part| part.lines.iter().position(|line| line.row.id == *id).map(|at| (part, at)))
    }

    pub fn line(&self, id: &RecordId) -> Option<&OverheadLine> {
        self.find(id).map(|(part, at)| &part.lines[at])
    }

    /// The lines a heading holds: from it to the next heading of its level or above. A row
    /// holds only itself.
    pub fn block(&self, id: &RecordId) -> Vec<RecordId> {
        self.find(id).map_or_else(Vec::new, |(part, at)| part.lines[part.block_at(at)].iter().map(|line| line.row.id.clone()).collect())
    }

    /// `OverheadPart::moved` for the line `id`.
    pub fn moved(&self, id: &RecordId, up: bool) -> Option<Vec<OverheadPlace>> {
        let (part, at) = self.find(id)?;
        part.moved(at, up)
    }

    /// The total as a percentage of `direct`, the direct cost; 0 without one.
    pub fn share_of(&self, direct: f64) -> f64 {
        if direct > 0. { rounded(self.total / direct * 100., MONEY) } else { 0. }
    }
}

impl Overhead {
    /// The term in months (days / 30), as shown.
    pub fn term_months(&self) -> Option<f64> {
        self.term_days.map(|days| rounded(days as f64 / DAYS_PER_MONTH, MONEY))
    }

    /// The rows of a section, in order.
    pub fn section(&self, section: OverheadSection) -> impl Iterator<Item = &OverheadRow> {
        self.rows.iter().filter(move |row| row.section() == section)
    }

    pub fn row(&self, id: &RecordId) -> Option<&OverheadRow> {
        self.rows.iter().find(|row| row.id == *id)
    }

    /// The months a row is costed with, and whether they are the term's.
    fn months_of(&self, row: &OverheadRow) -> (Option<f64>, bool) {
        match (row.own_months(), row.section()) {
            (Some(months), _) => (Some(rounded(months, MONEY)), false),
            // Without a term, a variable row has no months yet: it costs nothing until one is set.
            (None, OverheadSection::Variable) => (Some(self.term_months().unwrap_or(0.)), true),
            (None, OverheadSection::Fixed) => (None, false),
        }
    }

    /// The total alone, without building the sheet (no codes, no lines): what the pie and the
    /// summary need. Equal to `sheet().total`.
    pub fn total(&self) -> f64 {
        let term = self.term_months().unwrap_or(0.);
        let mut total = 0.;
        for row in self.rows.iter().filter(|row| !row.kind().is_heading()) {
            let months = match (row.own_months(), row.section()) {
                (Some(months), _) => rounded(months, MONEY),
                (None, OverheadSection::Variable) => term,
                (None, OverheadSection::Fixed) => 1.,
            };
            total += rounded(row.quantity() * months * row.share() / 100. * row.price(), MONEY);
        }
        rounded(total, MONEY)
    }

    /// The sheet as shown: codes, months, partials and the totals of every heading.
    pub fn sheet(&self) -> OverheadSheet {
        let parts = OverheadSection::ALL.map(|section| self.part(section));
        let total = rounded(parts.iter().map(|part| part.total).sum(), MONEY);
        OverheadSheet { parts, total }
    }

    fn part(&self, section: OverheadSection) -> OverheadPart {
        let mut lines: Vec<OverheadLine> = Vec::new();
        // Number of each open level (title, subtitle, row) and the headings still open, by
        // the line they are and their depth.
        let mut counters: Vec<usize> = Vec::new();
        let mut open: Vec<(usize, usize)> = Vec::new();
        let mut total = 0.;
        for row in self.section(section) {
            let kind = row.kind();
            let heading_depth = open.last().map_or(0, |&(_, depth)| depth);
            let depth = match kind {
                OverheadKind::Title => 1,
                // A subtitle before any title stands at the first level.
                OverheadKind::Subtitle => 2.min(heading_depth + 1),
                OverheadKind::Row => heading_depth + 1,
            };
            if kind.is_heading() {
                open.retain(|&(_, open_depth)| open_depth < depth);
            }
            counters.truncate(depth);
            counters.resize(depth, 0);
            counters[depth - 1] += 1;
            // As shown, `2.1.3` (section, title, subtitle, row), written once into one string.
            let mut code = String::with_capacity(2 + 4 * depth);
            code.push_str(section.code());
            for number in &counters {
                let _ = write!(code, ".{number}");
            }
            let (months, follows_term) = if kind.is_heading() { (None, false) } else { self.months_of(row) };
            let amount = match kind {
                OverheadKind::Row => {
                    let partial = rounded(row.quantity() * months.unwrap_or(1.) * row.share() / 100. * row.price(), MONEY);
                    total += partial;
                    for &(line, _) in &open {
                        lines[line].amount += partial;
                    }
                    partial
                }
                _ => 0.,
            };
            if kind.is_heading() {
                open.push((lines.len(), depth));
            }
            lines.push(OverheadLine { row: row.clone(), code, depth, months, follows_term, amount });
        }
        // Sums of cents: rounding only drops the float noise.
        for line in lines.iter_mut().filter(|line| line.row.kind().is_heading()) {
            line.amount = rounded(line.amount, MONEY);
        }
        OverheadPart { section, lines, total: rounded(total, MONEY) }
    }

    /// The lines a heading holds (`OverheadSheet::block`).
    pub fn block(&self, id: &RecordId) -> Vec<RecordId> {
        self.sheet().block(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(clippy::too_many_arguments)]
    fn row(at: i64, section: OverheadSection, kind: OverheadKind, name: &str, quantity: f64, months: Option<f64>, share: f64, price: f64) -> OverheadRow {
        OverheadRow {
            id: RecordId::new("project_overhead", name),
            section: section.as_str().into(),
            position: at,
            kind: kind.as_str().into(),
            name: name.into(),
            unit: String::new(),
            quantity: Amount::new(quantity),
            months: months.map(Amount::new),
            share: Amount::new(share),
            price: Amount::new(price),
        }
    }

    fn sample(term_days: Option<i64>) -> Overhead {
        use OverheadKind::*;
        use OverheadSection::*;
        Overhead {
            term_days,
            rows: vec![
                row(0, Fixed, Row, "Licitación", 1., None, 100., 1500.),
                row(1, Fixed, Title, "Seguros", 0., None, 100., 0.),
                row(2, Fixed, Row, "SCTR", 2., None, 50., 300.),
                row(0, Variable, Title, "Personal", 0., None, 100., 0.),
                row(1, Variable, Subtitle, "Personal clave", 0., None, 100., 0.),
                row(2, Variable, Row, "Residente", 1., None, 100., 9000.),
                row(3, Variable, Row, "Asistente", 1., Some(3.5), 50., 4000.),
                row(4, Variable, Subtitle, "Apoyo", 0., None, 100., 0.),
                row(5, Variable, Row, "Guardián", 2., None, 100., 1200.),
                row(6, Variable, Title, "Oficina", 0., None, 100., 0.),
                row(7, Variable, Row, "Alquiler", 1., Some(2.), 100., 800.),
            ],
        }
    }

    #[test]
    fn rows_cost_quantity_by_months_share_and_price() {
        let overhead = sample(Some(180));
        assert_eq!(overhead.term_months(), Some(6.));
        let sheet = overhead.sheet();
        let amount = |name: &str| sheet.parts.iter().flat_map(|part| &part.lines).find(|line| line.row.name == name).unwrap().amount;
        assert_eq!(amount("Licitación"), 1500., "a fixed row without months has no time factor");
        assert_eq!(amount("SCTR"), 300., "2 × 50 % × 300");
        assert_eq!(amount("Residente"), 54000., "the whole term: 6 months");
        assert_eq!(amount("Asistente"), 7000., "its own months: 3.5 × 50 % × 4 000");
        assert_eq!(amount("Guardián"), 14400.);
        assert_eq!(amount("Personal clave"), 61000.);
        assert_eq!(amount("Apoyo"), 14400.);
        assert_eq!(amount("Personal"), 75400., "a title holds its subtitles");
        assert_eq!(amount("Oficina"), 1600.);
        assert_eq!(sheet.parts[0].total, 1800.);
        assert_eq!(sheet.parts[1].total, 77000.);
        assert_eq!(sheet.total, 78800.);
        assert_eq!(overhead.total(), sheet.total, "the quick total is the sheet's");
        assert_eq!(sample(None).total(), sample(None).sheet().total);
        assert_eq!(sheet.share_of(1_000_000.), 7.88);
        assert_eq!(sheet.share_of(0.), 0.);
    }

    #[test]
    fn codes_follow_titles_subtitles_and_rows() {
        let overhead = sample(Some(100));
        assert_eq!(overhead.term_months(), Some(3.33), "100 days: the last month is a third");
        let sheet = overhead.sheet();
        let codes: Vec<(&str, &str, usize)> = sheet.parts.iter().flat_map(|part| &part.lines).map(|line| (line.row.name.as_str(), line.code.as_str(), line.depth)).collect();
        assert_eq!(
            codes,
            [
                ("Licitación", "1.1", 1),
                ("Seguros", "1.2", 1),
                ("SCTR", "1.2.1", 2),
                ("Personal", "2.1", 1),
                ("Personal clave", "2.1.1", 2),
                ("Residente", "2.1.1.1", 3),
                ("Asistente", "2.1.1.2", 3),
                ("Apoyo", "2.1.2", 2),
                ("Guardián", "2.1.2.1", 3),
                ("Oficina", "2.2", 1),
                ("Alquiler", "2.2.1", 2),
            ]
        );
        let residente = sheet.parts[1].lines.iter().find(|line| line.row.name == "Residente").unwrap();
        assert_eq!((residente.months, residente.follows_term), (Some(3.33), true));
        assert_eq!(residente.amount, 29970.);
    }

    #[test]
    fn without_a_term_variable_rows_wait_for_one() {
        let overhead = sample(None);
        let sheet = overhead.sheet();
        let residente = sheet.parts[1].lines.iter().find(|line| line.row.name == "Residente").unwrap();
        assert_eq!((residente.months, residente.amount), (Some(0.), 0.));
        assert_eq!(sheet.parts[0].total, 1800., "fixed rows do not need it");
    }

    #[test]
    fn a_heading_moves_with_what_it_holds_and_a_row_alone() {
        let overhead = sample(Some(180));
        let sheet = overhead.sheet();
        let id = |name: &str| RecordId::new("project_overhead", name);
        // The order of a section after a move, applied as the database would.
        let after = |name: &str, up: bool| -> Option<Vec<String>> {
            let places = sheet.moved(&id(name), up)?;
            let mut rows: Vec<OverheadRow> = overhead.rows.clone();
            for place in &places {
                rows.iter_mut().find(|row| row.id == place.id).unwrap().position = place.position;
            }
            let section = overhead.row(&id(name)).unwrap().section();
            let mut rows: Vec<OverheadRow> = rows.into_iter().filter(|row| row.section() == section).collect();
            rows.sort_by_key(|row| row.position);
            Some(rows.into_iter().map(|row| row.name).collect())
        };
        assert_eq!(
            after("Oficina", true).unwrap(),
            ["Oficina", "Alquiler", "Personal", "Personal clave", "Residente", "Asistente", "Apoyo", "Guardián"],
            "a title goes up with its rows, past the whole title before it"
        );
        assert_eq!(after("Personal", false), after("Oficina", true), "down is the same trade");
        assert_eq!(
            after("Apoyo", true).unwrap(),
            ["Personal", "Apoyo", "Guardián", "Personal clave", "Residente", "Asistente", "Oficina", "Alquiler"],
            "a subtitle trades with the subtitle before it, inside its title"
        );
        assert_eq!(after("Personal clave", true), None, "the first subtitle does not leave its title");
        assert_eq!(after("Apoyo", false), None, "nor the last one");
        assert_eq!(after("Personal", true), None, "the first title");
        assert_eq!(
            after("Residente", true).unwrap(),
            ["Personal", "Residente", "Personal clave", "Asistente", "Apoyo", "Guardián", "Oficina", "Alquiler"],
            "a row moves line by line, across headings"
        );
        assert_eq!(after("Seguros", true), None, "a title after a row at the top of its section");
        assert_eq!(sheet.moved(&id("Oficina"), true).unwrap().len(), 8, "only the lines of both blocks are written");
        let part = sheet.part(OverheadSection::Variable);
        assert!(!part.can_move(0, true) && part.can_move(0, false));
    }

    #[test]
    fn a_heading_holds_what_follows_up_to_the_next_one_of_its_level() {
        let overhead = sample(Some(180));
        let names = |id: &str| -> Vec<String> { overhead.block(&RecordId::new("project_overhead", id)).iter().map(|id| overhead.row(id).unwrap().name.clone()).collect() };
        assert_eq!(names("Personal"), ["Personal", "Personal clave", "Residente", "Asistente", "Apoyo", "Guardián"]);
        assert_eq!(names("Personal clave"), ["Personal clave", "Residente", "Asistente"]);
        assert_eq!(names("Oficina"), ["Oficina", "Alquiler"]);
        assert_eq!(names("Residente"), ["Residente"]);
    }
}
