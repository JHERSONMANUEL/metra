//! Fast expression lexer and depth-bounded recursive-descent evaluator for budget formulas
//! (pie de presupuesto and metrado row formulas): `+ - * /`, parentheses, trailing `%` (÷ 100),
//! numbers (dot or comma decimal) and variable/alias names.

use std::mem::MaybeUninit;

use metra_comun::rule::{Field, Rule};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    Number(f64),
    Name(&'a str),
    Symbol(char),
}

/// Inline token storage so normal formulas (<= 32 tokens) evaluate with zero heap allocations.
const INLINE_TOKENS: usize = 32;

struct TokenBuf<'a> {
    inline: [MaybeUninit<Token<'a>>; INLINE_TOKENS],
    len: usize,
    heap: Vec<Token<'a>>,
}

impl<'a> TokenBuf<'a> {
    #[inline]
    fn new() -> Self {
        Self { inline: [const { MaybeUninit::uninit() }; INLINE_TOKENS], len: 0, heap: Vec::new() }
    }

    #[inline]
    fn push(&mut self, token: Token<'a>) {
        if self.heap.is_empty() {
            if self.len < INLINE_TOKENS {
                self.inline[self.len].write(token);
                self.len += 1;
                return;
            }
            self.heap.reserve(INLINE_TOKENS * 2);
            for slot in &self.inline[..self.len] {
                // SAFETY: `0..self.len` were initialized before spilling to `heap`.
                self.heap.push(unsafe { slot.assume_init() });
            }
        }
        self.heap.push(token);
    }

    #[inline]
    fn as_slice(&self) -> &[Token<'a>] {
        if !self.heap.is_empty() {
            &self.heap
        } else {
            // SAFETY: `0..self.len` are initialized `Token<'a>` (`Copy`, no drop needed).
            unsafe { std::slice::from_raw_parts(self.inline.as_ptr().cast::<Token<'a>>(), self.len) }
        }
    }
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

fn tokens(text: &str) -> Result<TokenBuf<'_>, Rule> {
    let mut tokens = TokenBuf::new();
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
    let Ok(buf) = tokens(text) else {
        return Vec::new();
    };
    buf.as_slice()
        .iter()
        .filter_map(|token| match token {
            Token::Name(name) => Some(name.to_uppercase()),
            _ => None,
        })
        .collect()
}

/// The value of an expression: `+ - * /`, parentheses, a trailing `%` (÷ 100), numbers and
/// aliases, looked up with `lookup`.
pub(crate) fn evaluate(text: &str, lookup: &dyn Fn(&str) -> Result<f64, Rule>) -> Result<f64, Rule> {
    let buf = tokens(text)?;
    let slice = buf.as_slice();
    if slice.is_empty() {
        return Err(Rule::Empty(Field::Formula));
    }
    let mut parser = Parser { tokens: slice, at: 0, depth: 0, lookup };
    let value = parser.sum()?;
    match parser.tokens.get(parser.at) {
        None => Ok(value),
        Some(_) => Err(Rule::FormulaTrailing),
    }
}

/// Maximum nesting depth for parentheses and unary operators to prevent stack overflow on
/// untrusted/imported formulas.
const MAX_DEPTH: usize = 64;

struct Parser<'t> {
    tokens: &'t [Token<'t>],
    at: usize,
    depth: usize,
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
        if self.depth >= MAX_DEPTH {
            return Err(Rule::FormulaParen);
        }
        self.depth += 1;
        let result = self.factor_inner();
        self.depth -= 1;
        result
    }

    fn factor_inner(&mut self) -> Result<f64, Rule> {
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
