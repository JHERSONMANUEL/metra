//! Pie de presupuesto: the lines under the direct cost, each with its own name, a short alias
//! (`GG`, `UT`, `ST`, `IGV`…) and how it is computed: the gastos generales sheet, an amount
//! typed by hand, a percentage of an expression, or a formula over the lines above it
//! (`CD + GG + UT`). Nothing here is stored or reads the database: the amounts are computed on
//! every load from the direct cost, the overheads and the lines' definitions.
//!
//! An alias may repeat (an IGV for the works, another for the supervision): a formula uses the
//! nearest line above with it. The budget's total is the line called `TOTAL`, else the last.

use surrealdb::types::SurrealValue;

use crate::comun::RecordId;

use crate::comun::rule::{Field, Rule};
use crate::presupuesto::Amount;
use crate::presupuesto::format::{MONEY, rounded};

/// The alias of the direct cost: the first line of every footer, never stored.
pub const DIRECT: &str = "CD";

/// How a footer line gets its amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FooterMethod {
    /// The total of the gastos generales sheet.
    Overhead,
    /// An amount typed by hand.
    Manual,
    /// `value` percent of an expression (the direct cost when empty).
    Percent,
    /// An expression over the lines above: `CD + GG + UT`.
    Formula,
}

impl FooterMethod {
    pub const ALL: [Self; 4] = [Self::Overhead, Self::Manual, Self::Percent, Self::Formula];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Overhead => "overhead",
            Self::Manual => "manual",
            Self::Percent => "percent",
            Self::Formula => "formula",
        }
    }

    pub fn of(text: &str) -> Self {
        match text {
            "overhead" => Self::Overhead,
            "manual" => Self::Manual,
            "percent" => Self::Percent,
            _ => Self::Formula,
        }
    }

    /// Whether the line's `value` is used (an amount or a percentage).
    pub fn uses_value(self) -> bool {
        matches!(self, Self::Manual | Self::Percent)
    }

    /// Whether the line's formula is used (a percentage's base, or the formula itself).
    pub fn uses_formula(self) -> bool {
        matches!(self, Self::Percent | Self::Formula)
    }
}

/// One stored line of the footer, as read.
#[derive(Clone, Debug, SurrealValue)]
pub struct FooterRow {
    pub id: RecordId,
    pub position: i64,
    pub alias: String,
    pub name: String,
    pub method: String,
    pub value: Amount,
    pub formula: String,
    pub highlight: bool,
    /// The unified index its amount goes to in the fórmula polinómica (gastos generales and
    /// utilidad: usually 39); none keeps it out (subtotals, IGV, the total).
    pub index: Option<String>,
}

impl FooterRow {
    pub fn method(&self) -> FooterMethod {
        FooterMethod::of(&self.method)
    }

    pub fn value(&self) -> f64 {
        self.value.get()
    }

    /// The expression a percentage applies to: its formula, or the direct cost.
    pub fn base(&self) -> &str {
        match self.formula.trim() {
            "" => DIRECT,
            base => base,
        }
    }

    /// What the line computes with, as shown and printed: `10.00 % × (CD)`, its formula, or
    /// nothing for an amount typed or taken from the gastos generales.
    pub fn computed_with(&self) -> String {
        match self.method() {
            FooterMethod::Percent => format!("{} % × ({})", crate::presupuesto::format::up_to(self.value(), 4), self.base()),
            FooterMethod::Formula => self.formula.clone(),
            FooterMethod::Overhead | FooterMethod::Manual => String::new(),
        }
    }
}

/// A footer line with its amount, or why it has none.
#[derive(Clone, Debug)]
pub struct FooterLine {
    pub row: FooterRow,
    pub amount: f64,
    pub error: Option<Rule>,
}

/// The alias of the budget's total, when a line has it.
pub const TOTAL: &str = "TOTAL";

/// The direct cost and the lines under it.
#[derive(Clone, Debug)]
pub struct Footer {
    pub direct: f64,
    pub lines: Vec<FooterLine>,
}

impl Footer {
    /// The budget's total: the line called `TOTAL`, else the last (none: the direct cost).
    pub fn total_line(&self) -> Option<&FooterLine> {
        self.lines.iter().rfind(|line| line.row.alias.eq_ignore_ascii_case(TOTAL)).or(self.lines.last())
    }

    pub fn total(&self) -> f64 {
        self.total_line().map_or(self.direct, |line| line.amount)
    }

    /// The incidence of `amount`: its part of the direct cost (1 is the whole of it).
    pub fn share(&self, amount: f64) -> f64 {
        if self.direct != 0. { rounded(amount / self.direct, 4) } else { 0. }
    }
}

/// The footer's amounts: each line in order, using the direct cost and the lines above it.
/// A line that cannot be computed is 0 with its reason, and the lines using it go on.
pub fn footer(rows: &[FooterRow], direct: f64, overhead: f64) -> Footer {
    let mut known: Vec<(String, f64)> = vec![(DIRECT.to_owned(), direct)];
    let mut lines = Vec::with_capacity(rows.len());
    for row in rows {
        let lookup = |name: &str| -> Result<f64, Rule> {
            // The nearest line above with that alias.
            if let Some((_, value)) = known.iter().rfind(|(alias, _)| alias.eq_ignore_ascii_case(name)) {
                return Ok(*value);
            }
            if rows.iter().any(|other| other.alias.eq_ignore_ascii_case(name)) { Err(Rule::AliasBelow(name.to_uppercase())) } else { Err(Rule::UnknownAlias(name.to_uppercase())) }
        };
        let result = match row.method() {
            FooterMethod::Overhead => Ok(overhead),
            FooterMethod::Manual => Ok(row.value()),
            FooterMethod::Percent => evaluate(row.base(), &lookup).map(|base| row.value() / 100. * base),
            FooterMethod::Formula => evaluate(&row.formula, &lookup),
        };
        let (amount, error) = match result {
            Ok(value) if value.is_finite() => (rounded(value, MONEY), None),
            Ok(_) => (0., Some(Rule::DivisionByZero)),
            Err(error) => (0., Some(error)),
        };
        known.push((row.alias.clone(), amount));
        lines.push(FooterLine { row: row.clone(), amount, error });
    }
    Footer { direct, lines }
}

/// An alias as stored: `ut` → `UT`. Letters, digits and `_`, starting with a letter; `CD` is
/// the direct cost's.
pub fn normalize_alias(text: &str) -> Result<String, Rule> {
    let alias = text.trim().to_uppercase();
    let valid = alias.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && alias.chars().count() <= 12 && alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        return Err(Rule::AliasFormat);
    }
    if alias == DIRECT {
        return Err(Rule::AliasDirectCost);
    }
    Ok(alias)
}

/// Whether `text` is a well-formed expression (the aliases are not looked up).
pub fn check_formula(text: &str) -> Result<(), Rule> {
    if text.chars().count() > 500 {
        return Err(Rule::TooLong { field: Field::Formula, max: 500 });
    }
    evaluate(text, &|_| Ok(1.)).map(|_| ())
}

/// The aliases an expression uses, upper case: what renaming or deleting a line would break.
pub fn references(text: &str) -> Vec<String> {
    tokens(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|token| match token {
            Token::Name(name) => Some(name.to_uppercase()),
            _ => None,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Symbol(char),
}

fn tokens(text: &str) -> Result<Vec<Token>, Rule> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit() || ((c == '.' || c == ',') && chars.get(at + 1).is_some_and(char::is_ascii_digit)) {
            let start = at;
            while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '.' || chars[at] == ',') {
                at += 1;
            }
            let number: String = chars[start..at].iter().collect::<String>().replace(',', ".");
            let value = number.parse::<f64>().map_err(|_| Rule::BadNumber(number.clone()))?;
            tokens.push(Token::Number(value));
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            tokens.push(Token::Name(chars[start..at].iter().collect()));
        } else if "+-*/()%×÷".contains(c) {
            tokens.push(Token::Symbol(match c {
                '×' => '*',
                '÷' => '/',
                c => c,
            }));
            at += 1;
        } else {
            return Err(Rule::FormulaChar(c));
        }
    }
    Ok(tokens)
}

/// The value of an expression: `+ - * /`, parentheses, a trailing `%` (÷ 100), numbers and
/// aliases, looked up with `lookup`.
pub(crate) fn evaluate(text: &str, lookup: &dyn Fn(&str) -> Result<f64, Rule>) -> Result<f64, Rule> {
    let tokens = tokens(text)?;
    if tokens.is_empty() {
        return Err(Rule::Empty(Field::Formula));
    }
    let mut parser = Parser { tokens: &tokens, at: 0, lookup };
    let value = parser.sum()?;
    match parser.tokens.get(parser.at) {
        None => Ok(value),
        Some(_) => Err(Rule::FormulaTrailing),
    }
}

struct Parser<'t> {
    tokens: &'t [Token],
    at: usize,
    lookup: &'t dyn Fn(&str) -> Result<f64, Rule>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn symbol(&mut self, symbols: &str) -> Option<char> {
        match self.peek() {
            Some(Token::Symbol(c)) if symbols.contains(*c) => {
                let c = *c;
                self.at += 1;
                Some(c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Result<f64, Rule> {
        let mut value = self.product()?;
        while let Some(op) = self.symbol("+-") {
            let right = self.product()?;
            value = if op == '+' { value + right } else { value - right };
        }
        Ok(value)
    }

    fn product(&mut self) -> Result<f64, Rule> {
        let mut value = self.factor()?;
        while let Some(op) = self.symbol("*/") {
            let right = self.factor()?;
            value = if op == '/' { value / right } else { value * right };
        }
        Ok(value)
    }

    fn factor(&mut self) -> Result<f64, Rule> {
        if let Some(sign) = self.symbol("+-") {
            let value = self.factor()?;
            return Ok(if sign == '-' { -value } else { value });
        }
        let mut value = match self.peek().cloned() {
            Some(Token::Number(number)) => {
                self.at += 1;
                number
            }
            Some(Token::Name(name)) => {
                self.at += 1;
                (self.lookup)(&name)?
            }
            Some(Token::Symbol('(')) => {
                self.at += 1;
                let value = self.sum()?;
                if self.symbol(")").is_none() {
                    return Err(Rule::FormulaParen);
                }
                value
            }
            _ => return Err(Rule::FormulaMissingValue),
        };
        while self.symbol("%").is_some() {
            value /= 100.;
        }
        Ok(value)
    }
}

/// A pie template of this database: its name and how many lines it copies. The lines stay in
/// the database until it is applied (`BudgetChange::ApplyFooterTemplate`).
#[derive(Clone, Debug, SurrealValue)]
pub struct FooterTemplate {
    pub id: RecordId,
    pub name: String,
    pub lines: i64,
    /// The variables of its lines, in order: what it holds, before applying it.
    pub aliases: Vec<String>,
}

impl FooterTemplate {
    /// `CD → GG · UT · ST · IGV · TOTAL`: the template at a glance.
    pub fn preview(&self) -> String {
        std::iter::once(DIRECT).chain(self.aliases.iter().map(String::as_str)).collect::<Vec<_>>().join(" · ")
    }
}

/// `1234.5` → `SON: MIL DOSCIENTOS TREINTA Y CUATRO CON 50/100 SOLES`, as budgets end.
pub fn in_words(amount: f64) -> String {
    let cents_total = (amount.abs() * 100.).round() as u64;
    let (whole, cents) = (cents_total / 100, cents_total % 100);
    let sign = if amount < 0. && cents_total > 0 { "MENOS " } else { "" };
    format!("SON: {sign}{} CON {cents:02}/100 SOLES", words(whole).to_uppercase())
}

const UNITS: [&str; 30] = [
    "cero",
    "uno",
    "dos",
    "tres",
    "cuatro",
    "cinco",
    "seis",
    "siete",
    "ocho",
    "nueve",
    "diez",
    "once",
    "doce",
    "trece",
    "catorce",
    "quince",
    "dieciséis",
    "diecisiete",
    "dieciocho",
    "diecinueve",
    "veinte",
    "veintiuno",
    "veintidós",
    "veintitrés",
    "veinticuatro",
    "veinticinco",
    "veintiséis",
    "veintisiete",
    "veintiocho",
    "veintinueve",
];
const TENS: [&str; 10] = ["", "", "", "treinta", "cuarenta", "cincuenta", "sesenta", "setenta", "ochenta", "noventa"];
const HUNDREDS: [&str; 10] = ["", "ciento", "doscientos", "trescientos", "cuatrocientos", "quinientos", "seiscientos", "setecientos", "ochocientos", "novecientos"];

/// A number in Spanish words, lower case.
fn words(n: u64) -> String {
    // Before "mil" or "millones", "uno" is "un": veintiún mil, un millón.
    let shortened = |n: u64| {
        let text = words(n);
        if let Some(stem) = text.strip_suffix("veintiuno") {
            format!("{stem}veintiún")
        } else if let Some(stem) = text.strip_suffix("uno") {
            format!("{stem}un")
        } else {
            text
        }
    };
    let join = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", words(rest)) };
    match n {
        0..=29 => UNITS[n as usize].to_owned(),
        30..=99 => match n % 10 {
            0 => TENS[(n / 10) as usize].to_owned(),
            unit => format!("{} y {}", TENS[(n / 10) as usize], UNITS[unit as usize]),
        },
        100 => "cien".to_owned(),
        101..=999 => join(HUNDREDS[(n / 100) as usize].to_owned(), n % 100),
        1_000..=999_999 => {
            let head = match n / 1_000 {
                1 => "mil".to_owned(),
                thousands => format!("{} mil", shortened(thousands)),
            };
            join(head, n % 1_000)
        }
        1_000_000..=999_999_999_999 => {
            let head = match n / 1_000_000 {
                1 => "un millón".to_owned(),
                millions => format!("{} millones", shortened(millions)),
            };
            join(head, n % 1_000_000)
        }
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(alias: &str, method: FooterMethod, value: f64, formula: &str) -> FooterRow {
        FooterRow {
            id: RecordId::new("project_footer", alias),
            position: 0,
            alias: alias.into(),
            name: alias.into(),
            method: method.as_str().into(),
            value: Amount::new(value),
            formula: formula.into(),
            highlight: false,
            index: None,
        }
    }

    #[test]
    fn a_usual_footer_adds_up_from_the_direct_cost() {
        let rows = vec![
            line("GG", FooterMethod::Overhead, 0., ""),
            line("UT", FooterMethod::Percent, 10., "CD"),
            line("ST", FooterMethod::Formula, 0., "CD + GG + UT"),
            line("IGV", FooterMethod::Percent, 18., "ST"),
            line("TOTAL", FooterMethod::Formula, 0., "ST + IGV"),
        ];
        let footer = footer(&rows, 100_000., 8_123.45);
        let amounts: Vec<f64> = footer.lines.iter().map(|line| line.amount).collect();
        assert_eq!(amounts, [8_123.45, 10_000., 118_123.45, 21_262.22, 139_385.67]);
        assert!(footer.lines.iter().all(|line| line.error.is_none()));
        assert_eq!(footer.total(), 139_385.67);
        assert_eq!(footer.share(8_123.45), 0.0812);
    }

    #[test]
    fn every_method_and_its_mistakes() {
        let rows = vec![
            line("SUP", FooterMethod::Manual, 2_500., ""),
            line("EXP", FooterMethod::Percent, 2.5, "CD + SUP"),
            line("A", FooterMethod::Formula, 0., "(cd - sup) / 2 + 10%"),
            line("B", FooterMethod::Formula, 0., "C + 1"),
            line("C", FooterMethod::Formula, 0., "X + 1"),
            line("D", FooterMethod::Formula, 0., "CD / 0"),
            line("E", FooterMethod::Formula, 0., "CD +"),
            line("F", FooterMethod::Formula, 0., "ST × 18%"),
        ];
        let footer = footer(&rows, 10_000., 0.);
        let line = |alias: &str| footer.lines.iter().find(|line| line.row.alias == alias).unwrap();
        assert_eq!(line("SUP").amount, 2_500.);
        assert_eq!(line("EXP").amount, 312.5, "2.5 % of CD + SUP");
        assert_eq!(line("A").amount, 3_750.1, "aliases in any case, % divides by 100");
        assert!(matches!(line("B").error, Some(Rule::AliasBelow(_))));
        assert!(matches!(line("C").error, Some(Rule::UnknownAlias(_))));
        assert!(line("D").error == Some(Rule::DivisionByZero));
        assert!(line("E").error == Some(Rule::FormulaMissingValue));
        assert!(line("F").error.is_some(), "× is a times sign");
        assert_eq!(line("B").amount, 0.);
    }

    /// The user's own footer: supervision after the total, with its own IGV.
    #[test]
    fn a_repeated_alias_is_the_nearest_above_and_the_total_is_called_total() {
        let rows = vec![
            line("GG", FooterMethod::Formula, 0., "CD * 0.10069368700"),
            line("UTI", FooterMethod::Formula, 0., "CD * 0.07"),
            line("ST", FooterMethod::Formula, 0., "CD + GG + UTI"),
            line("IGV", FooterMethod::Formula, 0., "ST * 0.00"),
            line("TOTAL", FooterMethod::Formula, 0., "ST+IGV"),
            line("CSUP", FooterMethod::Manual, 205_486.86, ""),
            line("IGV", FooterMethod::Percent, 18., "CSUP"),
            line("CP", FooterMethod::Formula, 0., "CSUP+IGV"),
        ];
        let footer = footer(&rows, 346_843.17, 0.);
        let amounts: Vec<f64> = footer.lines.iter().map(|line| line.amount).collect();
        assert_eq!(amounts, [34_924.92, 24_279.02, 406_047.11, 0., 406_047.11, 205_486.86, 36_987.63, 242_474.49]);
        assert_eq!(footer.total(), 406_047.11, "the line called TOTAL, not the last");
    }

    #[test]
    fn formulas_are_checked_and_their_aliases_found() {
        assert!(check_formula("CD + GG * 10%").is_ok());
        assert_eq!(check_formula("(CD + GG").unwrap_err(), Rule::FormulaParen);
        assert_eq!(check_formula("CD $ 2").unwrap_err(), Rule::FormulaChar('$'));
        assert!(check_formula("").is_err());
        assert_eq!(references("cd + gg - Ut*2"), ["CD", "GG", "UT"]);
        assert_eq!(normalize_alias(" igv ").as_deref(), Ok("IGV"));
        for bad in ["", "1A", "CD", "cd", "G G", "ABCDEFGHIJKLM"] {
            assert!(normalize_alias(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_template_shows_what_it_holds() {
        let template = FooterTemplate { id: RecordId::new("footer_template", "t"), name: "Contrata".into(), lines: 3, aliases: vec!["GG".into(), "UT".into(), "TOTAL".into()] };
        assert_eq!(template.preview(), "CD · GG · UT · TOTAL");
    }

    #[test]
    fn totals_are_said_in_words_as_budgets_end() {
        let said = |n: u64| words(n);
        assert_eq!(said(0), "cero");
        assert_eq!(said(21), "veintiuno");
        assert_eq!(said(100), "cien");
        assert_eq!(said(101), "ciento uno");
        assert_eq!(said(1_000), "mil");
        assert_eq!(said(1_001), "mil uno");
        assert_eq!(said(21_000), "veintiún mil");
        assert_eq!(said(121_000), "ciento veintiún mil");
        assert_eq!(said(31_000), "treinta y un mil");
        assert_eq!(said(1_000_000), "un millón");
        assert_eq!(said(2_500_000), "dos millones quinientos mil");
        assert_eq!(said(21_000_000), "veintiún millones");
        assert_eq!(in_words(345_678.9), "SON: TRESCIENTOS CUARENTA Y CINCO MIL SEISCIENTOS SETENTA Y OCHO CON 90/100 SOLES");
        assert_eq!(in_words(139_385.67), "SON: CIENTO TREINTA Y NUEVE MIL TRESCIENTOS OCHENTA Y CINCO CON 67/100 SOLES");
        assert_eq!(in_words(0.999), "SON: UNO CON 00/100 SOLES");
    }
}
