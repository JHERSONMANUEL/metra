use surrealdb_types::{AuthError, ConnectionError, ErrorDetails, NotAllowedError, QueryError, ValidationError};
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

    #[error("{0}")]
    Surreal(#[from] surrealdb::Error),
}

/// What the database answered, classified from its English message. The interface says each
/// case in the user's language; a `THROW` of Metra's queries comes back as its `Rule`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The server stopped answering; the driver reconnects when it is back.
    ConnectionLost,
    /// A rule of Metra's own queries (a `THROW` `rule:<key>|<data>`).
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
    /// A malformed query: a Metra bug, with SurrealDB's detail.
    Internal(String),
    NothingSaved,
    /// Anything else, with SurrealDB's text to report it.
    Other(String),
}

/// The response, or the error of the statement that broke it. In a failed transaction every
/// other statement also reports one ("not executed", "cannot commit"), which says nothing
/// about what to fix: the `THROW` message (or the index that refused a row) is the one kept.
pub fn checked(mut response: surrealdb::IndexedResults) -> Result<surrealdb::IndexedResults, DbError> {
    let mut errors: Vec<_> = response.take_errors().into_iter().collect();
    if errors.is_empty() {
        return Ok(response);
    }
    errors.sort_by_key(|(at, _)| *at);
    let follows = |error: &surrealdb::Error| matches!(error.details(), ErrorDetails::Query(Some(QueryError::NotExecuted)));
    let at = errors.iter().position(|(_, error)| !follows(error)).unwrap_or(0);
    let error = errors.swap_remove(at).1;
    Err(match Said::of(&error) {
        // A rule of Metra's queries: typed, so the caller matches it without reading any text.
        Said::Rule(rule) => DbError::Rule(rule),
        _ => DbError::Surreal(error),
    })
}

impl Said {
    /// By the kind SurrealDB 4 gives the error first; by its message where that kind carries no
    /// detail (a unique index, an `ASSERT` or a type are `Internal`/`Validation` with the names
    /// only in the text, seen in `kinds_of_real_answers`, `conexion/embedded.rs`).
    pub fn of(error: &surrealdb::Error) -> Self {
        match error.details() {
            ErrorDetails::Thrown => Self::thrown(error.message()),
            ErrorDetails::Query(Some(QueryError::NotExecuted)) => Self::NothingSaved,
            ErrorDetails::Query(Some(QueryError::TimedOut { .. } | QueryError::Cancelled)) => Self::TimedOut,
            ErrorDetails::Connection(Some(ConnectionError::ConnectionFailed)) => Self::ConnectionLost,
            ErrorDetails::NotAllowed(Some(NotAllowedError::Auth(auth))) => match auth {
                AuthError::SessionExpired | AuthError::TokenExpired => Self::SessionExpired,
                AuthError::NotAllowed { .. } => Self::NoPermission,
                // The message tells a wrong password from a wrong access or missing record.
                _ => match Self::read(error.message()) {
                    Self::Other(_) => Self::BadCredentials,
                    said => said,
                },
            },
            ErrorDetails::Validation(Some(ValidationError::Parse) | None) if error.message().contains("Parse error") => Self::Internal(error.message().to_owned()),
            _ => Self::read(error.message()),
        }
    }

    /// A `THROW`: Metra's own rule, or its text as it came.
    fn thrown(message: &str) -> Self {
        let thrown = message.trim_prefix("An error occurred: ").trim();
        match thrown.strip_prefix("rule:").and_then(Rule::from_code) {
            Some(rule) => Self::Rule(rule),
            None => Self::Other(thrown.to_owned()),
        }
    }

    /// The same, from the message alone (a server or driver that gives no kind).
    pub fn read(text: &str) -> Self {
        let has = |sign: &str| text.contains(sign);
        let lost = ["WebSocket error", "ConnectionReset", "ConnectionRefused", "ConnectionAborted", "Connection reset", "connection closed"];
        if lost.iter().any(|sign| has(sign)) {
            return Self::ConnectionLost;
        }
        if let Some(at) = text.find("An error occurred: ") {
            return Self::thrown(&text[at..]);
        }
        if has("There was a problem with authentication") {
            return Self::BadCredentials;
        }
        if has("No record was returned") {
            return Self::BadAccessData;
        }
        if has("The access method does not exist") {
            return Self::NoSuchAccess;
        }
        if has("Anonymous access not allowed") {
            return Self::AnonymousRefused;
        }
        if has("expired") && (has("token") || has("session")) {
            return Self::SessionExpired;
        }
        if has("Not enough permissions") {
            return Self::NoPermission;
        }
        if let Some(index) = quoted(text, "Database index") {
            return Self::Repeated(index.to_owned());
        }
        if has("Couldn't coerce value for field") {
            return Self::BadFormat(quoted(text, "for field").map(str::to_owned));
        }
        if has("but field must conform to") {
            return Self::OutOfRange(quoted(text, "for field").map(str::to_owned));
        }
        if has("timed out") || has("Timeout") {
            return Self::TimedOut;
        }
        if has("Parse error") {
            return Self::Internal(text.to_owned());
        }
        if has("not executed due to a failed transaction") || has("Cannot COMMIT") {
            return Self::NothingSaved;
        }
        Self::Other(text.to_owned())
    }
}

/// The text between the first pair of backticks after `after`: `field `price` of` → price.
fn quoted<'a>(text: &'a str, after: &str) -> Option<&'a str> {
    let rest = &text[text.find(after)? + after.len()..];
    let start = rest.find('`')? + 1;
    let len = rest[start..].find('`')?;
    Some(&rest[start..start + len])
}

impl DbError {
    /// What the database answered, when it was the database.
    pub fn said(&self) -> Option<Said> {
        match self {
            Self::Surreal(error) => Some(Said::of(error)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_answers_are_classified() {
        // Texts SurrealDB 4.0 gives (embedded and server), for answers that come without a kind.
        let cases = [
            ("Database index `idx_projects_name` already contains 'Casa', with record `projects:pk`", Said::Repeated("idx_projects_name".into())),
            ("Couldn't coerce value for field `price` of `project_input:x`: Expected `number`", Said::BadFormat(Some("price".into()))),
            ("Found -1 for field `quantity`, with record `project_acu:x`, but field must conform to: $value >= 0", Said::OutOfRange(Some("quantity".into()))),
            ("There was a problem with authentication", Said::BadCredentials),
            ("No record was returned", Said::BadAccessData),
            ("The access method does not exist", Said::NoSuchAccess),
            ("Anonymous access not allowed: Not enough permissions to perform this action", Said::AnonymousRefused),
            ("IAM error: Not enough permissions to perform this action", Said::NoPermission),
            ("The token has expired", Said::SessionExpired),
            ("WebSocket error: IO error: connection refused (os error 10061)", Said::ConnectionLost),
            ("The query was not executed due to a failed transaction", Said::NothingSaved),
            ("An error occurred: rule:acu_ownership", Said::Rule(Rule::AcuOwnership)),
            ("An error occurred: rule:gone:project", Said::Rule(Rule::Gone(super::super::rule::Thing::Project))),
            ("An error occurred: Something new", Said::Other("Something new".into())),
        ];
        for (text, said) in cases {
            assert_eq!(Said::read(text), said, "{text}");
        }
    }

    /// Every `THROW "rule:…"` in the queries and schema must read back as a rule, so a typo in a
    /// query shows up here and not as an unexplained database error.
    #[test]
    fn every_thrown_rule_reads_back() {
        fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().is_some_and(|ext| ext == "surql") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.extend(text.match_indices("rule:").map(|(at, _)| {
                        let rest = &text[at + "rule:".len()..];
                        let end = rest.find(['"', '\'', ')', ',', ';']).unwrap_or(rest.len());
                        rest[..end].to_owned()
                    }));
                }
            }
        }
        let mut codes = Vec::new();
        // Every crate of the core: the queries live beside the budget and the schedule.
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), &mut codes);
        assert!(codes.len() > 40, "the queries throw their rules: {}", codes.len());
        for code in codes {
            // A dynamic code (`rule:cycle|` followed by a name) is checked by its key alone.
            let key = code.trim_end_matches('|');
            let rule = Rule::from_code(key).or_else(|| Rule::from_code(&format!("{key}|x|x")));
            assert!(rule.is_some(), "rule:{code} is not a Rule");
        }
    }
}
