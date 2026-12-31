//! Turso Cloud Platform API client (`https://api.turso.tech/v1`): manages Organizations,
//! Groups (= Metra Namespaces), Databases (= Metra Databases), Database Branching, and
//! scoped per-database/per-group JWT auth tokens.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::conexion::{ConnectionError, Refusal};

const DEFAULT_BASE_URL: &str = "https://api.turso.tech/v1";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// A Turso Cloud Group (mapped to a Metra Namespace).
#[derive(Clone, Debug, Deserialize)]
pub struct TursoGroup {
    pub name: String,
    #[serde(default)]
    pub primary: String,
    #[serde(default)]
    pub locations: Vec<String>,
}

/// A Turso Cloud Database (mapped to a Metra Database).
/// Accepts both lowercase and PascalCase keys (`hostname`/`Hostname`, `name`/`Name`, `group`/`Group`)
/// even when Turso's Platform API emits both in the same JSON object.
#[derive(Clone, Debug, Deserialize)]
#[serde(from = "RawTursoDatabase")]
pub struct TursoDatabase {
    pub name: String,
    pub hostname: String,
    pub group: String,
}

#[derive(Deserialize)]
struct RawTursoDatabase {
    #[serde(default)]
    name: String,
    #[serde(default, rename = "Name")]
    name_pascal: String,
    #[serde(default)]
    hostname: String,
    #[serde(default, rename = "Hostname")]
    hostname_pascal: String,
    #[serde(default)]
    group: String,
    #[serde(default, rename = "Group")]
    group_pascal: String,
}

impl From<RawTursoDatabase> for TursoDatabase {
    fn from(raw: RawTursoDatabase) -> Self {
        Self {
            name: if raw.name.is_empty() { raw.name_pascal } else { raw.name },
            hostname: if raw.hostname.is_empty() { raw.hostname_pascal } else { raw.hostname },
            group: if raw.group.is_empty() { raw.group_pascal } else { raw.group },
        }
    }
}

impl TursoDatabase {
    /// Full `https://` sync URL for `turso::sync::Builder`.
    pub fn remote_url(&self, org: &str) -> String {
        if self.hostname.is_empty() {
            format!("https://{}-{}.turso.io", self.name, org)
        } else if self.hostname.starts_with("https://") || self.hostname.starts_with("http://") || self.hostname.starts_with("libsql://") {
            self.hostname.clone()
        } else {
            format!("https://{}", self.hostname)
        }
    }
}

/// Client for the Turso Cloud Platform REST API.
#[derive(Clone)]
pub struct TursoCloudClient {
    org: String,
    token: String,
    base_url: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for TursoCloudClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TursoCloudClient")
            .field("org", &self.org)
            .field("base_url", &self.base_url)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

/// Validates a Turso Cloud group/database slug (`1..=64` ASCII `[A-Za-z0-9_-]`), blocking path
/// traversal (`..`, `/`) and query injection (`?`, `#`, `&`) before URL interpolation.
fn validate_slug(value: &str) -> Result<&str, ConnectionError> {
    let trimmed = value.trim();
    let valid = !trimmed.is_empty() && trimmed.len() <= 64 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !valid {
        return Err(Refusal::ResourceName.into());
    }
    Ok(trimmed)
}

/// Validates a Turso Cloud token expiration string (e.g. `7d`, `24h`, `never`).
fn validate_expiration(value: &str) -> Result<&str, ConnectionError> {
    let trimmed = value.trim();
    let valid = !trimmed.is_empty() && trimmed.len() <= 16 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid {
        return Err(Refusal::ResourceName.into());
    }
    Ok(trimmed)
}

impl TursoCloudClient {
    pub fn new(org: impl Into<String>, token: impl Into<String>) -> Result<Self, ConnectionError> {
        let org = parse_org_slug(&org.into()).ok_or(Refusal::WsAddress)?;
        let token = token.into().trim().to_owned();
        if token.is_empty() {
            return Err(Refusal::TokenNeeded.into());
        }
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("metra/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| ConnectionError::CloudApi(error.to_string()))?;
        Ok(Self { org, token, base_url: DEFAULT_BASE_URL.to_owned(), http })
    }

    pub fn org(&self) -> &str {
        &self.org
    }

    fn url(&self, path: &str) -> String {
        format!("{}/organizations/{}{path}", self.base_url, self.org)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(&self, request: reqwest::RequestBuilder) -> Result<T, ConnectionError> {
        let response = request
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| ConnectionError::Unreachable(format!("Turso Cloud ({error})")))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(Refusal::TokenInvalid.into());
        }
        let body = response.text().await.map_err(|error| ConnectionError::CloudApi(error.to_string()))?;
        if !status.is_success() {
            let detail = serde_json::from_str::<ApiErrorBody>(&body).ok().and_then(|e| e.error).unwrap_or_else(|| body.trim().to_owned());
            return Err(ConnectionError::CloudApi(format!("HTTP {}: {detail}", status.as_u16())));
        }
        serde_json::from_str(&body).map_err(|error| ConnectionError::CloudApi(format!("invalid API response: {error}")))
    }

    async fn send_empty(&self, request: reqwest::RequestBuilder) -> Result<(), ConnectionError> {
        let response = request
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| ConnectionError::Unreachable(format!("Turso Cloud ({error})")))?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(Refusal::TokenInvalid.into());
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            let detail = serde_json::from_str::<ApiErrorBody>(&body).ok().and_then(|e| e.error).unwrap_or_else(|| body.trim().to_owned());
            return Err(ConnectionError::CloudApi(format!("HTTP {}: {detail}", status.as_u16())));
        }
        Ok(())
    }

    /// Lists every Group in this organization (mapped to Metra Namespaces).
    pub async fn list_groups(&self) -> Result<Vec<TursoGroup>, ConnectionError> {
        let answer: GroupsResponse = self.send_json(self.http.get(self.url("/groups"))).await?;
        Ok(answer.groups)
    }

    /// Creates a new Group in `location` (e.g. `gru`, `iad`, `mia`).
    pub async fn create_group(&self, name: &str, location: &str) -> Result<TursoGroup, ConnectionError> {
        let name = validate_slug(name)?;
        let location = validate_slug(location)?;
        #[derive(Serialize)]
        struct Body<'a> {
            name: &'a str,
            location: &'a str,
        }
        let answer: GroupResponse = self.send_json(self.http.post(self.url("/groups")).json(&Body { name, location })).await?;
        Ok(answer.group)
    }

    /// Deletes a Group and all databases in it.
    pub async fn delete_group(&self, name: &str) -> Result<(), ConnectionError> {
        let name = validate_slug(name)?;
        self.send_empty(self.http.delete(self.url(&format!("/groups/{name}")))).await
    }

    /// Lists databases in this organization, optionally filtered by `group`.
    pub async fn list_databases(&self, group: Option<&str>) -> Result<Vec<TursoDatabase>, ConnectionError> {
        let path = match group {
            Some(group) => format!("/databases?group={}", validate_slug(group)?),
            None => "/databases".into(),
        };
        let answer: DatabasesResponse = self.send_json(self.http.get(self.url(&path))).await?;
        Ok(answer.databases)
    }

    /// Creates a fresh empty SQLite/Turso database inside `group`.
    pub async fn create_database(&self, name: &str, group: &str) -> Result<TursoDatabase, ConnectionError> {
        let name = validate_slug(name)?;
        let group = validate_slug(group)?;
        #[derive(Serialize)]
        struct Body<'a> {
            name: &'a str,
            group: &'a str,
        }
        let answer: DatabaseResponse = self.send_json(self.http.post(self.url("/databases")).json(&Body { name, group })).await?;
        Ok(answer.database)
    }

    /// Creates a branch (instant clone) of `source` database as `new_name` in `group`.
    pub async fn branch_database(&self, source: &str, new_name: &str, group: &str) -> Result<TursoDatabase, ConnectionError> {
        let source = validate_slug(source)?;
        let new_name = validate_slug(new_name)?;
        let group = validate_slug(group)?;
        #[derive(Serialize)]
        struct Seed<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            name: &'a str,
        }
        #[derive(Serialize)]
        struct Body<'a> {
            name: &'a str,
            group: &'a str,
            seed: Seed<'a>,
        }
        let body = Body { name: new_name, group, seed: Seed { kind: "database", name: source } };
        let answer: DatabaseResponse = self.send_json(self.http.post(self.url("/databases")).json(&body)).await?;
        Ok(answer.database)
    }

    /// Permanently deletes `name` from Turso Cloud.
    pub async fn delete_database(&self, name: &str) -> Result<(), ConnectionError> {
        let name = validate_slug(name)?;
        self.send_empty(self.http.delete(self.url(&format!("/databases/{name}")))).await
    }

    /// Issues a scoped JWT token for one database (`read_only` = true enforces server-side read-only).
    pub async fn create_database_token(&self, name: &str, read_only: bool, expiration: Option<&str>) -> Result<String, ConnectionError> {
        let name = validate_slug(name)?;
        let auth = if read_only { "read-only" } else { "full-access" };
        let path = match expiration {
            Some(exp) => format!("/databases/{name}/auth/tokens?authorization={auth}&expiration={}", validate_expiration(exp)?),
            None => format!("/databases/{name}/auth/tokens?authorization={auth}"),
        };
        let answer: TokenResponse = self.send_json(self.http.post(self.url(&path))).await?;
        Ok(answer.jwt)
    }

    /// Issues a JWT token valid across all databases in `group`.
    pub async fn create_group_token(&self, group: &str, read_only: bool, expiration: Option<&str>) -> Result<String, ConnectionError> {
        let group = validate_slug(group)?;
        let auth = if read_only { "read-only" } else { "full-access" };
        let path = match expiration {
            Some(exp) => format!("/groups/{group}/auth/tokens?authorization={auth}&expiration={}", validate_expiration(exp)?),
            None => format!("/groups/{group}/auth/tokens?authorization={auth}"),
        };
        let answer: TokenResponse = self.send_json(self.http.post(self.url(&path))).await?;
        Ok(answer.jwt)
    }
}

/// Accepts either an org slug (`Jherson`, `jherson`) or a Turso dashboard URL
/// (`https://app.turso.tech/jherson/...`) and returns the normalized lowercase slug.
pub fn parse_org_slug(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let slug = if let Some(rest) = trimmed.strip_prefix("https://app.turso.tech/").or_else(|| trimmed.strip_prefix("http://app.turso.tech/")) {
        rest.split(['/', '?', '#']).next().unwrap_or_default()
    } else if trimmed.contains("://") {
        return None;
    } else {
        trimmed
    };
    let lower = slug.to_ascii_lowercase();
    let valid = !lower.is_empty() && lower.len() <= 64 && lower.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then_some(lower)
}

#[derive(Deserialize)]
struct ApiErrorBody {
    error: Option<String>,
}

#[derive(Deserialize)]
struct GroupsResponse {
    groups: Vec<TursoGroup>,
}

#[derive(Deserialize)]
struct GroupResponse {
    group: TursoGroup,
}

#[derive(Deserialize)]
struct DatabasesResponse {
    databases: Vec<TursoDatabase>,
}

#[derive(Deserialize)]
struct DatabaseResponse {
    database: TursoDatabase,
}

#[derive(Deserialize)]
struct TokenResponse {
    jwt: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_org_slug_from_name_or_dashboard_url() {
        assert_eq!(parse_org_slug("Jherson").as_deref(), Some("jherson"));
        assert_eq!(parse_org_slug("https://app.turso.tech/jherson").as_deref(), Some("jherson"));
        assert_eq!(parse_org_slug("https://app.turso.tech/Jherson/databases").as_deref(), Some("jherson"));
        assert_eq!(parse_org_slug("libsql://obra-jherson.turso.io"), None);
        assert_eq!(parse_org_slug("   "), None);
    }

    #[test]
    fn database_remote_url_uses_hostname_or_org_fallback() {
        let with_host = TursoDatabase { name: "obra".into(), hostname: "obra-jherson.turso.io".into(), group: "default".into() };
        assert_eq!(with_host.remote_url("jherson"), "https://obra-jherson.turso.io");
        let fallback = TursoDatabase { name: "obra".into(), hostname: String::new(), group: "default".into() };
        assert_eq!(fallback.remote_url("jherson"), "https://obra-jherson.turso.io");

        // Turso Platform API emits both `Hostname` and `hostname` in the same JSON object.
        let both: TursoDatabase = serde_json::from_str(
            r#"{"Name":"viales","name":"viales","Hostname":"viales-jherson.aws-sa-east-1.turso.io","hostname":"viales-jherson.aws-sa-east-1.turso.io","group":"default"}"#,
        )
        .unwrap();
        assert_eq!(both.name, "viales");
        assert_eq!(both.hostname, "viales-jherson.aws-sa-east-1.turso.io");
        assert_eq!(both.group, "default");
    }

    #[test]
    fn slug_and_expiration_validation_block_url_injection() {
        assert_eq!(validate_slug("obra-2026_v1").unwrap(), "obra-2026_v1");
        assert!(validate_slug("../other").is_err());
        assert!(validate_slug("db?a=1").is_err());
        assert!(validate_slug("db/sub").is_err());
        assert!(validate_slug("   ").is_err());
        assert_eq!(validate_expiration("7d").unwrap(), "7d");
        assert!(validate_expiration("7d&admin=true").is_err());
    }

    #[test]
    fn client_debug_redacts_token() {
        let client = TursoCloudClient::new("jherson", "super-secret-platform-token").unwrap();
        let formatted = format!("{client:?}");
        assert!(!formatted.contains("super-secret-platform-token"));
        assert!(formatted.contains("[REDACTED]"));
    }
}
