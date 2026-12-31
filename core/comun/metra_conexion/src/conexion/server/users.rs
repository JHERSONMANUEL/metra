//! Managing who may use a database: app-level accounts (`bix_user`, with a role and every
//! project) and project users (`bix_member`, who see or edit only the projects listed for
//! them). Metra checks them; the engine has no permissions.

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, SaltString, rand_core::OsRng},
};
use serde::Deserialize;

use super::Session;
use crate::conexion::{ConnectionError, Refusal};

/// A database user's role.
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

    /// The storage form (`owner`, `editor`, `viewer`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Editor => "editor",
            Self::Viewer => "viewer",
        }
    }

    fn of(key: &str) -> Self {
        match key {
            "owner" => Self::Owner,
            "editor" => Self::Editor,
            _ => Self::Viewer,
        }
    }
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

/// A user name Metra accepts: letters, digits, `_`, `-`, `.`, `@`.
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

async fn hash(password: &str) -> Result<String, ConnectionError> {
    let password = password.to_owned();
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default().hash_password(password.as_bytes(), &salt).map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| Refusal::PasswordNeeded)?
    .map_err(|_| Refusal::PasswordNeeded.into())
}

#[derive(Deserialize)]
struct MemberRow {
    name: String,
    sees: String,
    edits: String,
}

impl From<MemberRow> for ProjectMember {
    fn from(row: MemberRow) -> Self {
        Self { name: row.name, sees: serde_json::from_str(&row.sees).unwrap_or_default(), edits: serde_json::from_str(&row.edits).unwrap_or_default() }
    }
}

impl Session {
    fn require_manager(&self) -> Result<(), Refusal> {
        if !self.can_manage_users || self.database.is_none() {
            return Err(Refusal::NotOwner);
        }
        Ok(())
    }

    /// The users defined on this database, by name.
    pub async fn database_users(&self) -> Result<Vec<DatabaseUser>, ConnectionError> {
        self.require_manager()?;
        let conn = self.scoped().await?;
        let rows: Vec<(String, String)> = conn.sql("SELECT name, role FROM bix_user ORDER BY name").all().await?;
        Ok(rows.into_iter().map(|(name, role)| DatabaseUser { name, role: Role::of(&role) }).collect())
    }

    /// Creates a database user (`new`) or changes one; an empty password keeps the current one.
    pub async fn save_database_user(&self, name: &str, password: &str, role: Role, new: bool) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        if password.is_empty() && new {
            return Err(Refusal::PasswordNeeded.into());
        }
        // Compute Argon2 hash off-lock so concurrent DB operations are never blocked for 50–200 ms.
        let hashed_pass = if password.is_empty() {
            None
        } else {
            check_password(password)?;
            Some(hash(password).await?)
        };
        let conn = self.scoped().await?;
        let current: Option<String> = conn.sql("SELECT id FROM bix_user WHERE name = :name").bind("name", &name).one().await?;
        if new && current.is_some() {
            return Err(Refusal::UserExists.into());
        }
        if !new && current.is_none() {
            return Err(Refusal::UserGone.into());
        }
        if let Some(pass) = hashed_pass {
            conn.sql(
                "INSERT INTO bix_user(id, name, pass, role) VALUES (:id, :name, :pass, :role) \
                 ON CONFLICT(name) DO UPDATE SET pass = excluded.pass, role = excluded.role",
            )
            .bind("id", metra_comun::RecordId::new("bix_user", metra_comun::Uuid::new_v4()))
            .bind("name", &name)
            .bind("pass", &pass)
            .bind("role", role.key())
            .run()
            .await?;
        } else {
            conn.sql("UPDATE bix_user SET role = :role WHERE name = :name").bind("name", &name).bind("role", role.key()).run().await?;
        }
        Ok(())
    }

    /// Removes a database user; not the one signed in, which would lock itself out.
    pub async fn remove_database_user(&self, name: &str) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        if self.username.as_deref() == Some(name.as_str()) {
            return Err(Refusal::NotYourself.into());
        }
        let conn = self.scoped().await?;
        conn.sql("DELETE FROM bix_user WHERE name = :name").bind("name", &name).run().await?;
        Ok(())
    }

    /// Loads database users, project members and project names in one transaction.
    pub async fn users_overview(&self) -> Result<(Vec<DatabaseUser>, Vec<ProjectMember>, Vec<String>), ConnectionError> {
        self.require_manager()?;
        let conn = self.scoped().await?;
        let (database, members, projects) = conn
            .tx(async |conn| {
                let users: Vec<(String, String)> = conn.sql("SELECT name, role FROM bix_user ORDER BY name").all().await?;
                let members: Vec<MemberRow> = conn.sql("SELECT name, sees, edits FROM bix_member ORDER BY name").all().await?;
                let projects: Vec<String> = conn.sql("SELECT reference_name FROM projects ORDER BY reference_name").all().await?;
                Ok((users, members, projects))
            })
            .await?;
        Ok((
            database.into_iter().map(|(name, role)| DatabaseUser { name, role: Role::of(&role) }).collect(),
            members.into_iter().map(ProjectMember::from).collect(),
            projects,
        ))
    }

    /// Every project's name, for choosing what a project user sees.
    pub async fn project_names(&self) -> Result<Vec<String>, ConnectionError> {
        self.require_manager()?;
        let conn = self.scoped().await?;
        Ok(conn.sql("SELECT reference_name FROM projects ORDER BY reference_name").all().await?)
    }

    /// The project users, by name.
    pub async fn project_members(&self) -> Result<Vec<ProjectMember>, ConnectionError> {
        self.require_manager()?;
        let conn = self.scoped().await?;
        let rows: Vec<MemberRow> = conn.sql("SELECT name, sees, edits FROM bix_member ORDER BY name").all().await?;
        Ok(rows.into_iter().map(ProjectMember::from).collect())
    }

    /// Creates a project user (`new`) or changes one; an empty password keeps the current one.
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
        // Compute Argon2 hash off-lock before acquiring the exclusive DB connection.
        let hashed_pass = if password.is_empty() && !new { None } else { Some(hash(password).await?) };
        let conn = self.scoped().await?;
        let current: Option<String> = conn.sql("SELECT id FROM bix_member WHERE name = :name").bind("name", &name).one().await?;
        if new && current.is_some() {
            return Err(Refusal::UserExists.into());
        }
        if !new && current.is_none() {
            return Err(Refusal::UserGone.into());
        }
        let sees = serde_json::to_string(&sees)?;
        let edits = serde_json::to_string(edits)?;
        if let Some(pass) = hashed_pass {
            conn.sql(
                "INSERT INTO bix_member(id, name, pass, sees, edits) VALUES (:id, :name, :pass, :sees, :edits) \
                 ON CONFLICT(name) DO UPDATE SET pass = excluded.pass, sees = excluded.sees, edits = excluded.edits",
            )
            .bind("id", metra_comun::RecordId::new("bix_member", metra_comun::Uuid::new_v4()))
            .bind("name", &name)
            .bind("pass", &pass)
            .bind("sees", &sees)
            .bind("edits", &edits)
            .run()
            .await?;
        } else {
            conn.sql("UPDATE bix_member SET sees = :sees, edits = :edits WHERE name = :name")
                .bind("name", &name)
                .bind("sees", &sees)
                .bind("edits", &edits)
                .run()
                .await?;
        }
        Ok(())
    }

    pub async fn remove_project_member(&self, name: &str) -> Result<(), ConnectionError> {
        self.require_manager()?;
        let name = user_name(name)?;
        let conn = self.scoped().await?;
        conn.sql("DELETE FROM bix_member WHERE name = :name").bind("name", name).run().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_passwords_are_checked_before_anything_is_sent() {
        assert_eq!(user_name("  ana.perez@obra ").unwrap(), "ana.perez@obra");
        for bad in ["", "ana perez", "ana`; REMOVE", "o'neil"] {
            assert!(user_name(bad).is_err(), "{bad}");
        }
        assert!(check_password("corta").is_err() && check_password("bastante-larga").is_ok());
    }

    #[tokio::test]
    async fn a_password_reads_back_only_with_itself() {
        let stored = hash("bastante-larga").await.unwrap();
        assert!(super::super::access::password_matches(&stored, "bastante-larga"));
        assert!(!super::super::access::password_matches(&stored, "otra"));
    }
}
