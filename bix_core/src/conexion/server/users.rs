//! Managing who may use a database, for its Owner: database users (SurrealDB system users with
//! a role, who see every project) and project users (`members.surql`: RECORD users that see or
//! edit only the projects listed for them).

use serde::Deserialize;

use super::{AuthMode, Session};
use crate::comun::error::{Said, checked};
use crate::conexion::{ConnectionError, Refusal};

const MEMBERS: &str = include_str!("members.surql");

/// A database user's role, as SurrealDB names them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Owner,
    Editor,
    Viewer,
}

impl Role {
    pub const ALL: [Self; 3] = [Self::Owner, Self::Editor, Self::Viewer];

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Owner => "OWNER",
            Self::Editor => "EDITOR",
            Self::Viewer => "VIEWER",
        }
    }

    /// The strongest role in a `DEFINE USER … ROLES …` definition.
    fn of(definition: &str) -> Option<Self> {
        let roles = roles(definition);
        Self::ALL.into_iter().find(|role| roles.contains(&role.keyword()))
    }
}

/// The roles listed in a `DEFINE USER … ROLES A, B DURATION …` definition.
pub(super) fn roles(definition: &str) -> Vec<&str> {
    let Some((_, roles)) = definition.split_once(" ROLES ") else {
        return Vec::new();
    };
    let roles = roles.split(" DURATION").next().unwrap_or(roles);
    roles.split(',').map(str::trim).collect()
}

#[derive(Clone, Debug)]
pub struct DatabaseUser {
    pub name: String,
    pub role: Role,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProjectMember {
    pub name: String,
    /// Names of the projects it sees (those it edits included).
    #[serde(default)]
    pub sees: Vec<String>,
    #[serde(default)]
    pub edits: Vec<String>,
}

/// A user name SurrealDB accepts as an identifier: letters, digits, `_`, `-`, `.`, `@`.
fn user_name(name: &str) -> Result<String, Refusal> {
    let name = name.trim();
    let valid = !name.is_empty() && name.chars().count() <= 64 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '@'));
    if !valid {
        return Err(Refusal::BadUserName);
    }
    Ok(name.into())
}

fn check_password(password: &str) -> Result<(), Refusal> {
    if password.chars().count() < 8 {
        return Err(Refusal::ShortPassword);
    }
    Ok(())
}

impl Session {
    fn require_manager(&self) -> Result<(), Refusal> {
        if !self.can_manage_users || self.database.is_none() {
            return Err(Refusal::NotOwner);
        }
        Ok(())
    }

    /// The users defined on this database (`INFO FOR DB`), by name.
    pub async fn database_users(&self) -> Result<Vec<DatabaseUser>, ConnectionError> {
        self.require_manager()?;
        let mut users: Vec<DatabaseUser> = self.user_definitions().await?.into_iter().map(|(name, definition)| DatabaseUser { role: Role::of(&definition).unwrap_or(Role::Viewer), name }).collect();
        users.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(users)
    }

    async fn user_definitions(&self) -> Result<Vec<(String, String)>, ConnectionError> {
        let mut response = self.connection.query("RETURN (INFO FOR DB).users;").await?;
        let users: Option<std::collections::BTreeMap<String, String>> = response.take(0)?;
        Ok(users.unwrap_or_default().into_iter().collect())
    }

    /// Creates a database user (`new`) or changes one; an empty password keeps the current one.
    pub async fn save_database_user(&self, name: &str, password: &str, role: Role, new: bool) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        let current = self.user_definitions().await?.into_iter().find(|(user, _)| *user == name).map(|(_, definition)| definition);
        if new && current.is_some() {
            return Err(Refusal::UserExists.into());
        }
        if !new && current.is_none() {
            return Err(Refusal::UserGone.into());
        }
        let role = role.keyword();
        let statement = if password.is_empty() {
            if new {
                return Err(Refusal::PasswordNeeded.into());
            }
            format!("ALTER USER `{name}` ON DATABASE ROLES {role};")
        } else {
            check_password(password)?;
            let hash = self.password_hash(password).await?;
            match new {
                true => format!("DEFINE USER `{name}` ON DATABASE PASSHASH '{hash}' ROLES {role};"),
                false => format!("ALTER USER `{name}` ON DATABASE PASSHASH '{hash}' ROLES {role};"),
            }
        };
        self.connection.query(statement).await?.check()?;
        Ok(())
    }

    /// The password hashed by the server: `DEFINE USER` takes no parameters, and a hash has no
    /// quotes to escape, unlike what the user typed.
    async fn password_hash(&self, password: &str) -> Result<String, ConnectionError> {
        let mut response = self.connection.query("RETURN crypto::argon2::generate($password);").bind(("password", password.to_owned())).await?;
        let hash: Option<String> = response.take(0)?;
        hash.filter(|hash| !hash.contains('\'') && !hash.contains('\\')).ok_or_else(|| Refusal::PasswordNeeded.into())
    }

    /// Removes a database user; not the one signed in, which would lock itself out.
    pub async fn remove_database_user(&self, name: &str) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        if self.mode == AuthMode::Database && self.username.as_deref() == Some(name.as_str()) {
            return Err(Refusal::NotYourself.into());
        }
        self.connection.query(format!("REMOVE USER IF EXISTS `{name}` ON DATABASE;")).await?.check()?;
        Ok(())
    }

    /// Every project's name, for choosing what a project user sees.
    pub async fn project_names(&self) -> Result<Vec<String>, ConnectionError> {
        self.require_manager()?;
        let mut response = self.connection.query("SELECT VALUE name FROM projects ORDER BY name;").await?;
        Ok(response.take(0)?)
    }

    /// The project users, by name; none before the first is saved.
    pub async fn project_members(&self) -> Result<Vec<ProjectMember>, ConnectionError> {
        self.require_manager()?;
        let query = "IF (INFO FOR DB).tables.bix_member = NONE { [] }
            ELSE { SELECT name, sees.name AS sees, edits.name AS edits FROM bix_member ORDER BY name };";
        let mut response = self.connection.query(query).await?;
        let rows: Vec<serde_json::Value> = response.take(0)?;
        Ok(serde_json::from_value(serde_json::Value::Array(rows))?)
    }

    /// Creates a project user (`new`) or changes one; an empty password keeps the current one.
    /// The first one turns project permissions on (`members.surql`).
    pub async fn save_project_member(&self, name: &str, password: &str, sees: &[String], edits: &[String], new: bool) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        if new || !password.is_empty() {
            check_password(password)?;
        }
        // What it edits, it sees.
        let mut sees = sees.to_vec();
        for project in edits {
            if !sees.contains(project) {
                sees.push(project.clone());
            }
        }
        let save = "LET $sees = (SELECT VALUE id FROM projects WHERE name IN $see_names);
            LET $edits = (SELECT VALUE id FROM projects WHERE name IN $edit_names);
            LET $found = (SELECT VALUE id FROM bix_member WHERE name = $name);
            IF $new AND array::len($found) > 0 { THROW 'bix:exists' };
            IF !$new AND array::len($found) = 0 { THROW 'bix:gone' };
            IF $new {
                CREATE bix_member SET name = $name, pass = crypto::argon2::generate($password), sees = $sees, edits = $edits;
            } ELSE IF $password = '' {
                UPDATE $found SET sees = $sees, edits = $edits;
            } ELSE {
                UPDATE $found SET sees = $sees, edits = $edits, pass = crypto::argon2::generate($password);
            };";
        let response = self
            .connection
            .query("BEGIN TRANSACTION;")
            .query(MEMBERS)
            .query(save)
            .query("COMMIT TRANSACTION;")
            .bind(("name", name))
            .bind(("password", password.to_owned()))
            .bind(("see_names", sees))
            .bind(("edit_names", edits.to_vec()))
            .bind(("new", new))
            .await?;
        checked(response).map(drop).map_err(|error| match error.said() {
            Some(Said::Other(text)) if text == "bix:exists" => Refusal::UserExists.into(),
            Some(Said::Other(text)) if text == "bix:gone" => Refusal::UserGone.into(),
            _ => error.into(),
        })
    }

    /// After «Preparar»: a database with project users gets their permissions again, so a table
    /// the new schema added reaches them too. Without project users nothing changes.
    pub(super) async fn refresh_member_permissions(&self) -> Result<(), ConnectionError> {
        // Accesses are an Owner's: an Editor prepares the tables, and an Owner saving any
        // project user later gives them their permissions.
        if !self.can_manage_users {
            return Ok(());
        }
        let mut response = self.connection.query("RETURN (INFO FOR DB).tables.bix_member != NONE;").await?;
        let has_members: Option<bool> = response.take(0)?;
        if has_members != Some(true) {
            return Ok(());
        }
        let response = self.connection.query("BEGIN TRANSACTION;").query(MEMBERS).query("COMMIT TRANSACTION;").await?;
        Ok(checked(response).map(drop)?)
    }

    pub async fn remove_project_member(&self, name: &str) -> Result<(), ConnectionError> {
        self.require_manager()?;
        self.connection.query("IF (INFO FOR DB).tables.bix_member != NONE { DELETE bix_member WHERE name = $name };").bind(("name", name.to_owned())).await?.check()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_definition_gives_its_strongest_role() {
        // As SurrealDB 4 lists them: the hashes hidden.
        let user = |roles: &str| format!("DEFINE USER ana ON DATABASE PASSHASH '[REDACTED]' PASSSCRAM '[REDACTED]' ROLES {roles} DURATION FOR TOKEN 1h, FOR SESSION NONE");
        assert_eq!(Role::of(&user("VIEWER")), Some(Role::Viewer));
        assert_eq!(Role::of(&user("EDITOR, VIEWER")), Some(Role::Editor));
        assert_eq!(Role::of(&user("OWNER")), Some(Role::Owner));
        assert_eq!(Role::of("DEFINE USER x ON ROOT PASSHASH 'h'"), None);
    }

    #[test]
    fn names_and_passwords_are_checked_before_anything_is_sent() {
        assert_eq!(user_name("  ana.perez@obra ").unwrap(), "ana.perez@obra");
        for bad in ["", "ana perez", "ana`; REMOVE", "o'neil"] {
            assert!(user_name(bad).is_err(), "{bad}");
        }
        assert!(check_password("corta").is_err() && check_password("bastante-larga").is_ok());
    }
}
