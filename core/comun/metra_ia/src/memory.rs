//! The assistants' memory: each conversation (one per project and part of the budget) lives in
//! the `ai_message` table, read through its `(project, scope, created)` index. A request takes
//! the last turns as context, and the chat is still there after closing Metra.

use std::fmt::Write as _;

use metra_comun::{DbError, RecordId, Uuid};
use metra_datos::BudgetRepository;
use serde::Deserialize;

/// How many earlier turns a request remembers, and how many the chat window shows.
pub const REMEMBERED: usize = 6;
pub const SHOWN: usize = 40;

/// Where a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Changes proposed and not applied yet.
    Proposed,
    /// An answer without changes.
    Answered,
    Applied,
    Discarded,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Answered => "answered",
            Self::Applied => "applied",
            Self::Discarded => "discarded",
            Self::Failed => "failed",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "proposed" => Self::Proposed,
            "applied" => Self::Applied,
            "discarded" => Self::Discarded,
            "failed" => Self::Failed,
            _ => Self::Answered,
        }
    }
}

#[derive(Deserialize)]
struct StoredMessage {
    id: RecordId,
    about: String,
    question: String,
    answer: String,
    outcome: String,
}

/// One remembered turn.
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub id: RecordId,
    pub about: String,
    pub question: String,
    pub answer: String,
    pub outcome: Outcome,
}

/// The question with the conversation before it, oldest first, for the assistant to read.
pub fn with_history(history: &[ChatMessage], question: &str) -> String {
    let earlier = &history[history.len().saturating_sub(REMEMBERED)..];
    if earlier.is_empty() {
        return question.trim().to_string();
    }
    let mut text = String::with_capacity(256 + earlier.len() * 256 + question.len());
    text.push_str("Conversación anterior en esta sección (la más reciente al final):");
    for turn in earlier {
        let outcome = match turn.outcome {
            Outcome::Applied => " [el usuario lo aplicó]",
            Outcome::Discarded => " [el usuario lo descartó]",
            Outcome::Proposed => " [sin aplicar]",
            Outcome::Failed => " [falló]",
            Outcome::Answered => "",
        };
        let asked_raw = turn.question.trim();
        let asked_end = asked_raw.char_indices().nth(600).map_or(asked_raw.len(), |(i, _)| i);
        let asked = &asked_raw[..asked_end];
        let ans_end = turn.answer.char_indices().nth(600).map_or(turn.answer.len(), |(i, _)| i);
        let answer = &turn.answer[..ans_end];
        let _ = write!(text, "\n- Usuario: {asked}\n  Asistente: {answer}{outcome}");
    }
    let _ = write!(text, "\n\nPedido actual:\n{}", question.trim());
    text
}

/// The last turns of one conversation, oldest first.
pub async fn history(repo: &BudgetRepository, scope: &str) -> Result<Vec<ChatMessage>, DbError> {
    let conn = repo.scoped().await?;
    let mut stored: Vec<StoredMessage> = conn
        .sql(
            "SELECT id, about, question, answer, outcome FROM ai_message \
             WHERE project = :project AND scope = :scope ORDER BY created DESC, rowid DESC LIMIT :limit",
        )
        .bind("project", repo.project_id())
        .bind("scope", scope)
        .bind("limit", SHOWN as i64)
        .all()
        .await?;
    stored.reverse();
    Ok(stored.into_iter().map(|m| ChatMessage { id: m.id, about: m.about, question: m.question, answer: m.answer, outcome: Outcome::parse(&m.outcome) }).collect())
}

/// Stores a turn; its id marks how it ends later (`set_outcome`).
pub async fn remember(repo: &BudgetRepository, scope: &str, about: &str, question: &str, answer: &str, outcome: Outcome) -> Result<RecordId, DbError> {
    let conn = repo.scoped().await?;
    let id = RecordId::new("ai_message", Uuid::new_v4());
    conn.sql(
        "INSERT INTO ai_message (id, project, scope, about, question, answer, outcome) \
         VALUES (:id, :project, :scope, :about, :question, :answer, :outcome)",
    )
    .bind("id", &id)
    .bind("project", repo.project_id())
    .bind("scope", scope)
    .bind("about", about)
    .bind("question", question)
    .bind("answer", answer)
    .bind("outcome", outcome.as_str())
    .run()
    .await?;
    Ok(id)
}

/// How a stored turn ended.
pub async fn set_outcome(repo: &BudgetRepository, id: RecordId, outcome: Outcome) -> Result<(), DbError> {
    let conn = repo.scoped().await?;
    conn.sql("UPDATE ai_message SET outcome = :outcome WHERE id = :id AND project = :project")
        .bind("id", &id)
        .bind("outcome", outcome.as_str())
        .bind("project", repo.project_id())
        .run()
        .await?;
    Ok(())
}

/// Empties one conversation.
pub async fn forget(repo: &BudgetRepository, scope: &str) -> Result<(), DbError> {
    let conn = repo.scoped().await?;
    conn.sql("DELETE FROM ai_message WHERE project = :project AND scope = :scope")
        .bind("project", repo.project_id())
        .bind("scope", scope)
        .run()
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_carries_the_last_turns_with_their_outcome() {
        let turn = |n: usize, outcome| ChatMessage { id: RecordId::new("ai_message", n as i64), about: String::new(), question: format!("pedido {n}"), answer: format!("respuesta {n}"), outcome };
        assert_eq!(with_history(&[], " súbelos 5 % "), "súbelos 5 %");
        let history: Vec<_> = (1..=8).map(|n| turn(n, if n == 8 { Outcome::Applied } else { Outcome::Answered })).collect();
        let text = with_history(&history, "ahora súbelos 5 %");
        assert!(!text.contains("pedido 2\n") && text.contains("pedido 3"), "only the last {REMEMBERED}");
        assert!(text.contains("respuesta 8 [el usuario lo aplicó]"));
        assert!(text.ends_with("Pedido actual:\nahora súbelos 5 %"));
    }

    #[tokio::test]
    async fn remembers_updates_and_forgets_conversations_by_scope() {
        let path = metra_comun::test_path("ai_memory");
        let (db, conn) = metra_comun::db::Conn::open_file(path.to_str().unwrap()).await.unwrap();
        std::mem::forget(db);
        metra_comun::schema::initialize_fresh(&conn).await.unwrap();
        let project = RecordId::new("projects", "p1");
        conn.sql("INSERT INTO projects (id, reference_name) VALUES (:id, :name)").bind("id", &project).bind("name", "Obra A").run().await.unwrap();
        let repo = BudgetRepository::open(conn, "Obra A").await.unwrap();

        let first = remember(&repo, "acu", "1.1 Muro", "arma el acu", "propuesta 1", Outcome::Proposed).await.unwrap();
        let second = remember(&repo, "acu", "1.1 Muro", "sube cuadrilla", "propuesta 2", Outcome::Answered).await.unwrap();
        let _other = remember(&repo, "budget", "", "resume", "ok", Outcome::Answered).await.unwrap();

        set_outcome(&repo, first.clone(), Outcome::Applied).await.unwrap();

        let acu = history(&repo, "acu").await.unwrap();
        assert_eq!(acu.len(), 2);
        assert_eq!(acu[0].id, first);
        assert_eq!(acu[0].outcome, Outcome::Applied);
        assert_eq!(acu[1].id, second);
        assert_eq!(acu[1].outcome, Outcome::Answered);

        forget(&repo, "acu").await.unwrap();
        assert!(history(&repo, "acu").await.unwrap().is_empty());
        assert_eq!(history(&repo, "budget").await.unwrap().len(), 1);
    }
}
