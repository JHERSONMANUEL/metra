//! The assistants' memory: each conversation (one per project and part of the budget) lives in
//! the `ai_message` table, read through its `(project, scope, created)` index. A request takes
//! the last turns as context, and the chat is still there after closing BIX.

use crate::comun::RecordId;
use crate::comun::Rule;
use std::fmt::Write as _;
use surrealdb::types::SurrealValue;

use crate::comun::DbError;
use crate::presupuesto::BudgetRepository;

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

#[derive(Clone, Debug, SurrealValue)]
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
    let earlier: Vec<_> = history.iter().rev().take(REMEMBERED).rev().collect();
    if earlier.is_empty() {
        return question.trim().to_string();
    }
    let mut text = String::from("Conversación anterior en esta sección (la más reciente al final):");
    for turn in earlier {
        let outcome = match turn.outcome {
            Outcome::Applied => " [el usuario lo aplicó]",
            Outcome::Discarded => " [el usuario lo descartó]",
            Outcome::Proposed => " [sin aplicar]",
            Outcome::Failed => " [falló]",
            Outcome::Answered => "",
        };
        let answer: String = turn.answer.chars().take(600).collect();
        let _ = write!(text, "\n- Usuario: {}\n  Asistente: {answer}{outcome}", turn.question.trim());
    }
    let _ = write!(text, "\n\nPedido actual:\n{}", question.trim());
    text
}

impl BudgetRepository {
    /// The last turns of one conversation, oldest first.
    pub async fn ai_history(&self, scope: &str) -> Result<Vec<ChatMessage>, DbError> {
        let mut stored: Vec<StoredMessage> = self
            .connection
            .query(
                "SELECT id, about, question, answer, outcome, created FROM ai_message
                 WHERE project = $project AND scope = $scope
                 ORDER BY created DESC LIMIT $limit;",
            )
            .bind(("project", self.project.clone()))
            .bind(("scope", scope.to_owned()))
            .bind(("limit", SHOWN as i64))
            .await?
            .check()?
            .take(0)?;
        stored.reverse();
        Ok(stored.into_iter().map(|m| ChatMessage { id: m.id, about: m.about, question: m.question, answer: m.answer, outcome: Outcome::parse(&m.outcome) }).collect())
    }

    pub async fn remember(&self, scope: &str, about: &str, question: &str, answer: &str, outcome: Outcome) -> Result<RecordId, DbError> {
        let id: Option<RecordId> = self
            .connection
            .query(
                "RETURN (CREATE ONLY ai_message SET project = $project, scope = $scope, about = $about,
                 question = $question, answer = $answer, outcome = $outcome).id;",
            )
            .bind(("project", self.project.clone()))
            .bind(("scope", scope.to_owned()))
            .bind(("about", about.to_owned()))
            .bind(("question", question.to_owned()))
            .bind(("answer", answer.to_owned()))
            .bind(("outcome", outcome.as_str()))
            .await?
            .check()?
            .take(0)?;
        id.ok_or(Rule::MessageNotSaved.into())
    }

    pub async fn set_outcome(&self, id: RecordId, outcome: Outcome) -> Result<(), DbError> {
        self.connection
            .query("UPDATE $id SET outcome = $outcome WHERE project = $project;")
            .bind(("id", id))
            .bind(("outcome", outcome.as_str()))
            .bind(("project", self.project.clone()))
            .await?
            .check()?;
        Ok(())
    }

    /// Empties one conversation.
    pub async fn forget(&self, scope: &str) -> Result<(), DbError> {
        self.connection.query("DELETE ai_message WHERE project = $project AND scope = $scope;").bind(("project", self.project.clone())).bind(("scope", scope.to_owned())).await?.check()?;
        Ok(())
    }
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
}
