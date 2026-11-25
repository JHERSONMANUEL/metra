//! What the signed-in user may do (roles, table permissions) and the Metra key that lets another
//! computer in with the same access.

use super::{Session, users::roles};
use crate::conexion::{Connection, ConnectionError, Refusal, access_key::ConnectionKey};

/// The signed-in system user's definition (`INFO FOR DB/NS/ROOT`, which a viewer may read),
/// with its roles. None for a token, record or anonymous access: the database's own
/// permissions decide what those may do.
pub(super) async fn signed_in_definition(connection: &Connection) -> Option<String> {
    let token: serde_json::Value = connection.query("RETURN $token;").await.ok()?.take::<Option<_>>(0).ok()??;
    let me = token.get("ID")?.as_str()?.to_owned();
    // Chosen here: a query naming `INFO FOR DB` fails without a database selected, even in a
    // branch it does not take, and a root user starts with none.
    let level = if token.get("DB").is_some_and(|db| !db.is_null()) {
        "DB"
    } else if token.get("NS").is_some_and(|ns| !ns.is_null()) {
        "NS"
    } else {
        "ROOT"
    };
    let mut response = connection.query(format!("RETURN (INFO FOR {level}).users[$me];")).bind(("me", me)).await.ok()?;
    response.take(0).ok().flatten()
}

/// An Owner manages users: of this database when defined on it, of every one below when
/// defined on the namespace or the root.
pub(super) fn owner(definition: &str) -> bool {
    roles(definition).contains(&"OWNER")
}

/// Whether the signed-in user may write projects in this database, for users whose roles Metra
/// cannot read (RECORD access, a token, anonymous): what they may do is set by the tables'
/// `PERMISSIONS`, and SurrealDB skips a refused write without an error. A project is created
/// inside a transaction that always fails, so nothing is kept: whether it came back is the
/// answer. `None` when unknown (no schema yet, or the probe itself was refused).
pub(super) async fn may_write(connection: &Connection) -> Option<bool> {
    let probe = "BEGIN;
        LET $made = CREATE projects SET name = 'metra-probe-' + rand::string(16) RETURN id;
        IF array::len($made) > 0 { THROW 'bix:writes' } ELSE { THROW 'bix:reads' };
        COMMIT;";
    let mut response = connection.query(probe).await.ok()?;
    let errors = response.take_errors();
    let says = |word: &str| errors.values().any(|error| error.to_string().contains(word));
    if says("bix:writes") {
        Some(true)
    } else if says("bix:reads") {
        Some(false)
    } else {
        None
    }
}

/// `DEFINE USER … ROLES VIEWER DURATION …` → true; with EDITOR or OWNER → false.
pub(super) fn only_viewer(definition: &str) -> bool {
    let roles = roles(definition);
    roles.contains(&"VIEWER") && !roles.iter().any(|role| matches!(*role, "EDITOR" | "OWNER"))
}

impl Session {
    /// Refuses a change for a read-only user, before anything is sent.
    pub(crate) fn require_writer(&self) -> Result<(), Refusal> {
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

    /// A project user may change only the projects it edits.
    pub fn may_edit(&self, project: &str) -> bool {
        !self.read_only && self.member_edits.as_ref().is_none_or(|edits| edits.iter().any(|name| name == project))
    }

    /// What a project user may edit, read once signed in to its database.
    pub(super) async fn read_member_edits(&mut self) -> Result<(), ConnectionError> {
        let mut response = self.connection.query("RETURN $auth.edits.name;").await?;
        let edits: Vec<String> = response.take(0)?;
        self.member_edits = Some(edits);
        Ok(())
    }

    pub async fn create_connection_key(&self, username: &str) -> Result<String, ConnectionError> {
        // User identifiers cannot be bound as query parameters.
        let user = username.replace('\\', "\\\\").replace('`', "\\`");
        let mut response = self
            .connection
            .query(format!(
                "DEFINE ACCESS IF NOT EXISTS bix_connect ON ROOT TYPE BEARER FOR USER DURATION FOR GRANT NONE, FOR TOKEN 1h, FOR SESSION 12h; ACCESS bix_connect ON ROOT GRANT FOR USER `{user}`;"
            ))
            .await?
            .check()?;
        let grant: Option<serde_json::Value> = response.take(1)?;
        let key = grant.as_ref().and_then(|v| v.get("grant")).and_then(|v| v.get("key")).and_then(|v| v.as_str()).ok_or(Refusal::NoAccessKey)?;
        ConnectionKey { url: self.location().into(), access: "bix_connect".into(), key: key.into() }.encode()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_viewer_without_other_roles_is_read_only() {
        let user = |roles: &str| format!("DEFINE USER u ON DATABASE PASSHASH '[REDACTED]' ROLES {roles} DURATION FOR TOKEN 1h, FOR SESSION NONE");
        assert!(only_viewer(&user("VIEWER")));
        assert!(!only_viewer(&user("EDITOR")));
        assert!(!only_viewer(&user("OWNER")));
        assert!(!only_viewer(&user("EDITOR, VIEWER")));
        assert!(!only_viewer("DEFINE USER u ON ROOT PASSHASH '[REDACTED]'"), "no roles listed: not assumed");
    }
}
