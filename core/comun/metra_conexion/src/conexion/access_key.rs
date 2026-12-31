//! A connection key: the Turso Cloud URL and auth token, in one string the user can copy to
//! another computer (`metra-connect:{json}`). It is not a password: it is the same token the
//! remote login uses.

use serde::{Deserialize, Serialize};

use super::{ConnectionError, Refusal};

#[derive(Serialize, Deserialize)]
pub struct ConnectionKey {
    pub url: String,
    /// Kept for compatibility with keys written by older builds; Turso Cloud does not use it.
    #[serde(default)]
    pub access: String,
    /// The Turso Cloud auth token.
    pub key: String,
}

impl ConnectionKey {
    pub fn encode(&self) -> Result<String, ConnectionError> {
        serde_json::to_string(self).map(|json| format!("metra-connect:{json}")).map_err(|_| Refusal::KeyNotPrepared.into())
    }

    pub fn decode(value: &str) -> Result<Self, ConnectionError> {
        let trimmed = value.trim();
        let raw = trimmed.strip_prefix("metra-connect:").or_else(|| trimmed.strip_prefix("bix-connect:")).ok_or(Refusal::KeyIncomplete)?;
        let key: Self = serde_json::from_str(raw).map_err(|_| Refusal::KeyInvalid)?;
        if !is_remote_url(&key.url) || key.key.trim().is_empty() {
            return Err(Refusal::KeyInvalid.into());
        }
        Ok(key)
    }
}

/// Whether `url` addresses a Turso Cloud database (`https`, `http`, `libsql` or `turso`).
pub fn is_remote_url(url: &str) -> bool {
    ["https://", "http://", "libsql://", "turso://"].iter().any(|prefix| url.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_key_round_trip_and_invalid_input() {
        let key = ConnectionKey { url: "libsql://obra-org.turso.io".into(), access: String::new(), key: "turso-token".into() };
        let encoded = key.encode().unwrap();
        assert_eq!(ConnectionKey::decode(&encoded).unwrap().key, key.key);
        assert!(ConnectionKey::decode("invalid").is_err());
        assert!(ConnectionKey::decode("bix-connect:{}").is_err());
    }
}
