//! Zero-allocation expression lexer and recursive-descent evaluator for budget formulas
//! (pie de presupuesto and metrado row formulas): `+ - * /`, parentheses, trailing `%` (÷ 100),
//! numbers (dot or comma decimal) and variable/alias names.

use metra_comun::rule::{Field, Rule};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    Number(f64),
    Name(&'a str),
    Symbol(char),
}

fn parse_number(slice: &str) -> Result<f64, Rule> {
    if !slice.contains(',') {
        return slice.parse::<f64>().map_err(|_| Rule::BadNumber(slice.to_owned()));
    }
    let mut buf = [0u8; 48];
    if slice.len() <= buf.len() {
        for (dst, &b) in buf.iter_mut().zip(slice.as_bytes()) {
            *dst = if b == b',' { b'.' } else { b };
        }
        let text = std::str::from_utf8(&buf[..slice.len()]).map_err(|_| Rule::BadNumber(slice.to_owned()))?;
        text.parse::<f64>().map_err(|_| Rule::BadNumber(text.to_owned()))
    } else {
        let number = slice.replace(',', ".");
        number.parse::<f64>().map_err(|_| Rule::BadNumber(number))
    }
}

fn tokens(text: &str) -> Result<Vec<Token<'_>>, Rule> {
    let mut tokens = Vec::with_capacity(text.len() / 2 + 1);
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        if b.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let rest = &text[at..];
        let c = rest.chars().next().unwrap();
        if c.is_whitespace() {
            at += c.len_utf8();
        } else if c.is_ascii_digit() || ((c == '.' || c == ',') && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)) {
            let start = at;
            while at < bytes.len() && (bytes[at].is_ascii_digit() || bytes[at] == b'.' || bytes[at] == b',') {
                at += 1;
            }
            tokens.push(Token::Number(parse_number(&text[start..at])?));
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            for ch in rest.chars() {
                if ch.is_alphanumeric() || ch == '_' {
                    at += ch.len_utf8();
                } else {
                    break;
                }
            }
            tokens.push(Token::Name(&text[start..at]));
        } else if matches!(c, '+' | '-' | '*' | '/' | '(' | ')' | '%' | '×' | '÷') {
            tokens.push(Token::Symbol(match c {
                '×' => '*',
                '÷' => '/',
                c => c,
            }));
            at += c.len_utf8();
        } else {
            return Err(Rule::FormulaChar(c));
        }
    }
    Ok(tokens)
}

/// Every variable/alias name referenced in `text`, uppercased.
pub(crate) fn aliases(text: &str) -> Vec<String> {
    tokens(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|token| match token {
            Token::Name(name) => Some(name.to_uppercase()),
            _ => None,
        })
        .collect()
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
    tokens: &'t [Token<'t>],
    at: usize,
    lookup: &'t dyn Fn(&str) -> Result<f64, Rule>,
}

impl<'t> Parser<'t> {
    #[inline]
    fn peek(&self) -> Option<Token<'t>> {
        self.tokens.get(self.at).copied()
    }

    #[inline]
    fn symbol(&mut self, symbols: &str) -> Option<char> {
        match self.peek() {
            Some(Token::Symbol(c)) if symbols.contains(c) => {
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
        let mut value = match self.peek() {
            Some(Token::Number(number)) => {
                self.at += 1;
                number
            }
            Some(Token::Name(name)) => {
                self.at += 1;
                (self.lookup)(name)?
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
