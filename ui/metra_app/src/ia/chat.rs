//! What the assistants' chats share (the budget's, `presupuesto::ia`, and the cronograma's,
//! `cronograma::ia`): where an answer stands (`Reply`), how the memory keeps it, and how an
//! answer that waits on nobody is drawn. Each panel draws its own proposals.

use gpui_kit::{
    component::{ActiveTheme, text::TextView},
    prelude::FluentBuilder,
    *,
};
use metra_ia::memory::Outcome;
use rust_i18n::t;

/// What an assistant proposes: what the memory keeps of it and whether it changes anything.
pub trait Answer {
    /// The answer and a summary of what it proposes, as the memory stores it.
    fn summary(&self) -> String;
    /// It proposes changes (else it only answers).
    fn proposes(&self) -> bool;
}

impl Answer for metra_ia::Proposal {
    fn summary(&self) -> String {
        metra_ia::Proposal::summary(self)
    }

    fn proposes(&self) -> bool {
        !self.changes.is_empty()
    }
}

impl Answer for metra_ia::cronograma::ScheduleProposal {
    fn summary(&self) -> String {
        metra_ia::cronograma::ScheduleProposal::summary(self)
    }

    fn proposes(&self) -> bool {
        !self.tasks.is_empty()
    }
}

/// Where an answer stands. The text kept is what the memory stores: the answer and a summary
/// of what it proposed.
pub enum Reply<P> {
    Waiting,
    Ready(P),
    /// Its changes were saved: how many, and what was proposed.
    Applied(usize, String),
    Discarded(String),
    /// A turn read back from memory, as it ended then.
    Past(String, Outcome),
    Failed(String),
}

impl<P: Answer> Reply<P> {
    /// The turn as the memory keeps it, `None` while waiting.
    pub fn remembered(&self) -> Option<(String, Outcome)> {
        Some(match self {
            Reply::Waiting => return None,
            Reply::Ready(proposal) => (proposal.summary(), if proposal.proposes() { Outcome::Proposed } else { Outcome::Answered }),
            Reply::Applied(_, text) => (text.clone(), Outcome::Applied),
            Reply::Discarded(text) => (text.clone(), Outcome::Discarded),
            Reply::Past(text, outcome) => (text.clone(), *outcome),
            Reply::Failed(error) => (error.clone(), Outcome::Failed),
        })
    }

    /// Takes the proposal out to apply or discard it, leaving it discarded until the caller
    /// says how it ended; `None` when there was none.
    pub fn take_proposal(&mut self) -> Option<P> {
        match std::mem::replace(self, Reply::Discarded(String::new())) {
            Reply::Ready(proposal) => Some(proposal),
            other => {
                *self = other;
                None
            }
        }
    }
}

/// What the memory keeps of an answer as it arrives: its words and how it stands.
pub fn arrived<P: Answer>(answer: &Result<P, String>) -> (String, Outcome) {
    match answer {
        Ok(proposal) => (proposal.summary(), if proposal.proposes() { Outcome::Proposed } else { Outcome::Answered }),
        Err(error) => (error.clone(), Outcome::Failed),
    }
}

/// Text the user can select with the mouse and copy (Markdown: lists, bold, tables).
pub fn selectable(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::markdown(id, text.to_string()).selectable(true)
}

/// `answer` with what `reply` says, for every reply but a proposal (`Ready`), which each panel
/// draws. `id` names the answer's text (one per turn); `applied` says how many were saved.
pub fn settled<P>(answer: Div, reply: &Reply<P>, id: &'static str, index: usize, applied: impl FnOnce(usize) -> String, cx: &App) -> Div {
    let theme = cx.theme();
    let text = |text: &str| div().text_sm().child(selectable((id, index), text));
    let tag = |label: String, color: Hsla| div().text_xs().text_color(color).child(label);
    match reply {
        Reply::Waiting => answer.child(div().text_sm().text_color(theme.muted_foreground).child(t!("ai.working"))),
        Reply::Failed(error) => answer.child(div().text_sm().text_color(theme.danger).child(selectable((id, index), error))),
        Reply::Applied(count, said) => answer.when(!said.is_empty(), |a| a.child(text(said))).child(tag(applied(*count), theme.success)),
        Reply::Discarded(said) => answer.when(!said.is_empty(), |a| a.child(text(said))).child(tag(t!("ai.discarded").into(), theme.muted_foreground)),
        Reply::Past(said, outcome) => {
            let past = match outcome {
                Outcome::Applied => Some((t!("ai.past_applied"), theme.success)),
                Outcome::Discarded => Some((t!("ai.discarded"), theme.muted_foreground)),
                Outcome::Proposed => Some((t!("ai.past_pending"), theme.warning)),
                Outcome::Failed => Some((t!("ai.past_failed"), theme.danger)),
                Outcome::Answered => None,
            };
            answer.child(text(said)).when_some(past, |a, (label, color)| a.child(tag(label.into(), color)))
        }
        Reply::Ready(_) => answer,
    }
}
