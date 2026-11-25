use serde::{Deserialize, Serialize};
use surrealdb::{
    opt::auth::{Credentials, Signin},
    types::SurrealValue,
};

use super::{ConnectionError, Refusal};

/// Root bearer signin omits ns/db so the user can choose them after connecting.
#[derive(SurrealValue)]
#[surreal(crate = "surrealdb::types")]
pub(crate) struct BearerLogin {
    pub ac: String,
    pub key: String,
}

impl Credentials<Signin> for BearerLogin {}

#[derive(Serialize, Deserialize)]
pub struct ConnectionKey {
    pub url: String,
    pub access: String,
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
        if !(key.url.starts_with("ws://") || key.url.starts_with("wss://")) || key.access != "bix_connect" || !key.key.starts_with("surreal-bearer-") {
            return Err(Refusal::KeyInvalid.into());
        }
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_key_round_trip_and_invalid_input() {
        let key = ConnectionKey { url: "ws://127.0.0.1:8000".into(), access: "bix_connect".into(), key: "surreal-bearer-test".into() };
        let encoded = key.encode().unwrap();
        assert_eq!(ConnectionKey::decode(&encoded).unwrap().key, key.key);
        assert!(ConnectionKey::decode("invalid").is_err());
        assert!(ConnectionKey::decode("bix-connect:{}").is_err());
    }
}
