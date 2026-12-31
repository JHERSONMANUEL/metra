use thiserror::Error;

use super::rule::Rule;

/// Errors of the core. Messages are data (`Rule`, `Said`): the interface words them, so the app
/// in English never shows Spanish. The `Display` texts are for the log, in English.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("no database is chosen: connect to a server and choose its database")]
    NoConfig,

    /// A rule Metra checks, with its data.
    #[error("{0:?}")]
    Rule(Rule),

    /// A save of several changes: the first `done` of `total` applied, then `error` failed.
    #[error("{done} of {total} changes applied; the next one failed: {error}")]
    Partial { done: usize, total: usize, error: Box<DbError> },

    /// What the engine answered (its own message).
    #[error("{0}")]
    Db(String),

    /// A row that did not read as the type asked for.
    #[error("a row did not read as expected: {0}")]
    Decode(String),
}

impl From<turso::Error> for DbError {
    /// A rule Metra's own triggers and queries raise (`RAISE(ABORT, 'rule:<key>|<data>')`) comes
    /// back as its `Rule`; anything else as the engine's text.
    fn from(error: turso::Error) -> Self {
        let text = error.to_string();
        match Said::read(&text) {
            Said::Rule(rule) => Self::Rule(rule),
            _ => Self::Db(text),
        }
    }
}

impl From<serde_json::Error> for DbError {
    fn from(error: serde_json::Error) -> Self {
        Self::Decode(error.to_string())
    }
}

/// What the database answered, classified from its English message. The interface says each
/// case in the user's language; a `RAISE` of Metra's triggers comes back as its `Rule`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The server stopped answering; the driver reconnects when it is back.
    ConnectionLost,
    /// A rule of Metra's own queries (`rule:<key>|<data>`).
    Rule(Rule),
    BadCredentials,
    BadAccessData,
    NoSuchAccess,
    AnonymousRefused,
    /// The server ended the session: signing in again lets the same call through.
    SessionExpired,
    NoPermission,
    /// A unique index refused a row: its name.
    Repeated(String),
    /// A value of the wrong type, for this field (the schema's name).
    BadFormat(Option<String>),
    /// A value its field does not allow.
    OutOfRange(Option<String>),
    TimedOut,
    /// A malformed query: a Metra bug, with the engine's detail.
    Internal(String),
    NothingSaved,
    /// Anything else, with the engine's text to report it.
    Other(String),
}

impl Said {
    /// What the engine answered, from its message.
    pub fn read(text: &str) -> Self {
        let has = |sign: &str| text.contains(sign);
        let lost = ["ConnectionReset", "ConnectionRefused", "ConnectionAborted", "Connection reset", "connection closed", "error sending request", "dns error"];
        if lost.iter().any(|sign| has(sign)) {
            return Self::ConnectionLost;
        }
        if let Some(at) = text.find("rule:") {
            return Self::thrown(&text[at..]);
        }
        if has("Unauthorized") || has("401") && has("auth") || has("authentication") {
            return Self::BadCredentials;
        }
        if has("expired") && (has("token") || has("session")) {
            return Self::SessionExpired;
        }
        if has("permission") || has("readonly") || has("read-only") {
            return Self::NoPermission;
        }
        if has("UNIQUE constraint failed") {
            let what = text.split("UNIQUE constraint failed:").nth(1).unwrap_or_default().trim();
            let name = what.strip_prefix("index ").unwrap_or(what);
            return Self::Repeated(name.trim_matches(|c: char| c == '\'' || c == '`' || c == '"' || c.is_whitespace()).to_owned());
        }
        if has("NOT NULL constraint failed") {
            let what = text.split("NOT NULL constraint failed:").nth(1).unwrap_or_default().trim();
            return Self::BadFormat(what.rsplit('.').next().filter(|name| !name.is_empty()).map(str::to_owned));
        }
        if has("CHECK constraint failed") {
            let what = text.split("CHECK constraint failed:").nth(1).unwrap_or_default().trim();
            let field = what.split(|c: char| !(c.is_alphanumeric() || c == '_')).find(|word| !word.is_empty() && !matches!(*word, "NOT" | "length" | "typeof" | "json_valid"));
            return Self::OutOfRange(field.map(str::to_owned));
        }
        if has("timed out") || has("Timeout") || has("interrupt") {
            return Self::TimedOut;
        }
        if has("syntax error") || has("Parse error") || has("no such table") || has("no such column") || has("no such function") {
            return Self::Internal(text.to_owned());
        }
        Self::Other(text.to_owned())
    }

    /// A `RAISE`: Metra's own rule (`rule:<key>|<data>`), or its text as it came.
    fn thrown(message: &str) -> Self {
        let thrown = message.trim();
        let code = thrown.strip_prefix("rule:").unwrap_or(thrown);
        // The engine may append its own text after the message: the code ends at the first space
        // that follows the data only when the data has none.
        match Rule::from_code(code).or_else(|| Rule::from_code(code.split(['\n', '\r']).next().unwrap_or(code).trim())) {
            Some(rule) => Self::Rule(rule),
            None => Self::Other(thrown.to_owned()),
        }
    }
}

impl DbError {
    /// What the database answered, when it was the database.
    pub fn said(&self) -> Option<Said> {
        match self {
            Self::Db(text) => Some(Said::read(text)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_answers_are_classified() {
        let cases = [
            ("UNIQUE constraint failed: index 'idx_projects_name'", Said::Repeated("idx_projects_name".into())),
            ("UNIQUE constraint failed: projects.name", Said::Repeated("projects.name".into())),
            ("CHECK constraint failed: price >= 0", Said::OutOfRange(Some("price".into()))),
            ("NOT NULL constraint failed: projects.name", Said::BadFormat(Some("name".into()))),
            ("error sending request for url", Said::ConnectionLost),
            ("rule:acu_ownership", Said::Rule(Rule::AcuOwnership)),
            ("rule:gone:project", Said::Rule(Rule::Gone(super::super::rule::Thing::Project))),
            ("rule:something_new", Said::Other("rule:something_new".into())),
            ("something new", Said::Other("something new".into())),
        ];
        for (text, said) in cases {
            assert_eq!(Said::read(text), said, "{text}");
        }
    }

    /// Every `RAISE(…, 'rule:…')` in the SQL and the Rust of the core must read back as a rule, so a
    /// typo shows up here and not as an unexplained database error.
    #[test]
    fn every_raised_rule_reads_back() {
        fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|name| name == "target") {
                        continue;
                    }
                    walk(&path, found);
                } else if path.extension().is_some_and(|ext| ext == "sql" || ext == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.extend(text.match_indices("RAISE(ABORT, 'rule:").map(|(at, _)| {
                        let rest = &text[at + "RAISE(ABORT, 'rule:".len()..];
                        let end = rest.find(['\'', ')', ',', ';']).unwrap_or(rest.len());
                        rest[..end].to_owned()
                    }));
                }
            }
        }
        let mut codes = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), &mut codes);
        // The pattern itself lives in this file (`"RAISE(ABORT, 'rule:"`) and in the doc examples
        // (`rule:<key>|<data>`): neither is a real rule.
        for code in codes.into_iter().filter(|code| !code.starts_with('<') && !code.starts_with('"')) {
            let key = code.trim_end_matches('|');
            let rule = Rule::from_code(key).or_else(|| Rule::from_code(&format!("{key}|x|x")));
            assert!(rule.is_some(), "rule:{code} is not a Rule");
        }
    }
}
