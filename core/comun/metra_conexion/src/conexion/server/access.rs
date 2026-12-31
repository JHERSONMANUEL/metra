//! What the user may do: Members and roles are checked by Metra itself (the engine has no
//! table permissions), and the Metra key that lets another computer in with the same access.

use super::Session;
use crate::conexion::{ConnectionError, Refusal, access_key::ConnectionKey};
use argon2::{Argon2, PasswordHash, PasswordVerifier};

impl Session {
    /// Refuses a change for a read-only user, before anything is sent.
    pub fn require_writer(&self) -> Result<(), Refusal> {
        if self.read_only {
            return Err(Refusal::ReadOnly);
        }
        Ok(())
    }

    /// The database holds Metra's tables (or is not known not to): its projects and catalogs.
    pub fn has_metra_tables(&self) -> bool {
        self.database.is_some() && self.metra_tables != Some(false)
    }

    /// The user may create, import and delete projects: not a Viewer, not a project user.
    pub fn may_manage_projects(&self) -> bool {
        !self.read_only && self.member_edits.is_none()
    }

    /// A project user sees only the projects listed for it.
    pub fn may_see(&self, project: &str) -> bool {
        self.member_sees.as_ref().is_none_or(|sees| sees.iter().any(|name| name == project))
    }

    /// A project user may change only the projects it edits.
    pub fn may_edit(&self, project: &str) -> bool {
        !self.read_only && self.member_edits.as_ref().is_none_or(|edits| edits.iter().any(|name| name == project))
    }

    /// Checks a project user's name and password and reads what it may see and edit.
    pub async fn read_member_edits(&mut self, name: &str, password: &str) -> Result<(), ConnectionError> {
        let row = {
            let conn = self.scoped().await?;
            conn.sql("SELECT pass, sees, edits FROM bix_member WHERE name = :name")
                .bind("name", name.trim())
                .one::<(String, String, String)>()
                .await?
        };
        let Some((hash, sees, edits)) = row else {
            return Err(Refusal::TokenInvalid.into());
        };
        let password_owned = password.to_owned();
        let verified = tokio::task::spawn_blocking(move || {
            let parsed = PasswordHash::new(&hash).ok()?;
            Argon2::default().verify_password(password_owned.as_bytes(), &parsed).ok()
        })
        .await
        .map_err(|_| Refusal::TokenInvalid)?;
        if verified.is_none() {
            return Err(Refusal::TokenInvalid.into());
        }
        let mut sees: Vec<String> = serde_json::from_str(&sees).unwrap_or_default();
        let edits: Vec<String> = serde_json::from_str(&edits).unwrap_or_default();
        for project in &edits {
            if !sees.contains(project) {
                sees.push(project.clone());
            }
        }
        self.member_sees = Some(sees);
        self.member_edits = Some(edits);
        self.can_initialize = false;
        self.can_manage_users = false;
        Ok(())
    }

    pub fn create_connection_key(&self, _username: &str) -> Result<String, ConnectionError> {
        let remote = self
            .current_scope()
            .and_then(|scope| self.shared.remote_for(&scope))
            .or_else(|| self.shared.remote().cloned())
            .ok_or(Refusal::NoAccessKey)?;
        let Some(token) = remote.token else {
            return Err(Refusal::NoAccessKey.into());
        };
        ConnectionKey { url: remote.url, access: String::new(), key: token }.encode()
    }
}

/// Checks one app-level password against its stored Argon2 hash.
#[cfg(test)]
pub(super) fn password_matches(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}
