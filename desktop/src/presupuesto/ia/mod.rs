//! The AI assistants of the budget. Each part has a small `IA` button: the sheet (the whole
//! budget) and the ACU, measurements and specifications of the selected row. A button opens a
//! floating chat window, movable by its title bar and of fixed size (its history scrolls
//! inside), with that part's own context and conversation. Answers stay in the history with
//! their changes ready to apply or discard.

pub(in crate::presupuesto) mod view;

use crate::comun::on_tokio;
use crate::{
    conexion::error::explain,
    ia::assistant_error::{ai_in_words, notes_in_words, profile_in_words},
    ia::{assistant_badge, profiles_folder},
};

use bix_core::comun::RecordId;
use bix_ia::profile::{AssistantProfile, Mode};
use bix_ia::{AiClient, Proposal, acu, budget, inputs, measurements, specs};
use bix_core::presupuesto::format::display_code as shown;
use bix_ia::memory;
use bix_ia::memory::{ChatMessage, Outcome};
use gpui_kit::{
    component::{
        ActiveTheme,
        input::{InputEvent, TextareaState},
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use super::{Budget, Tab, ia::view::mode_label};

pub(super) const WIDTH: f32 = 420.;
pub(super) const HEIGHT: f32 = 520.;
pub(super) const MARGIN: f32 = 16.;

/// The part of the budget an assistant works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Budget,
    /// The project's inputs and prices.
    Inputs,
    Acu,
    Measurements,
    Specs,
}

impl Scope {
    /// The part of a detail tab.
    pub(super) fn of_tab(tab: Tab) -> Self {
        match tab {
            Tab::Acu => Scope::Acu,
            Tab::Measurements => Scope::Measurements,
            Tab::Specs => Scope::Specs,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Scope::Budget => "budget",
            Scope::Inputs => "inputs",
            Scope::Acu => "acu",
            Scope::Measurements => "measurements",
            Scope::Specs => "specs",
        }
    }

    /// Its YAML profile (`acu.yaml`...).
    pub(super) fn profile(self) -> &'static str {
        match self {
            Scope::Budget => budget::PROFILE,
            Scope::Inputs => inputs::PROFILE,
            Scope::Acu => acu::PROFILE,
            Scope::Measurements => measurements::PROFILE,
            Scope::Specs => specs::PROFILE,
        }
    }

    /// Text of this scope: `budget.ai_<scope>_<what>`.
    pub(super) fn text(self, what: &str) -> String {
        t!(format!("budget.ai_{}_{what}", self.key())).to_string()
    }
}

/// Where an answer stands. The text kept is what the memory stores: the answer and a summary
/// of what it proposed.
pub(super) enum Reply {
    Waiting,
    Ready(Proposal),
    /// Its changes were saved: how many, and what was proposed.
    Applied(usize, String),
    Discarded(String),
    /// A turn read back from memory, as it ended then.
    Past(String, Outcome),
    Failed(String),
}

impl Reply {
    /// The turn as the memory keeps it, `None` while waiting.
    pub(super) fn remembered(&self) -> Option<(String, Outcome)> {
        Some(match self {
            Reply::Waiting => return None,
            Reply::Ready(proposal) if proposal.changes.is_empty() => (proposal.summary(), Outcome::Answered),
            Reply::Ready(proposal) => (proposal.summary(), Outcome::Proposed),
            Reply::Applied(_, text) => (text.clone(), Outcome::Applied),
            Reply::Discarded(text) => (text.clone(), Outcome::Discarded),
            Reply::Past(text, outcome) => (text.clone(), *outcome),
            Reply::Failed(error) => (error.clone(), Outcome::Failed),
        })
    }
}

/// One question and its answer in the chat.
pub(super) struct Turn {
    /// The conversation it belongs to.
    pub(super) scope: Scope,
    /// "2.1.1 Muro de soga", what the question was about.
    pub(super) about: String,
    pub(super) question: String,
    pub(super) reply: Reply,
    /// Its `ai_message` record, once saved.
    pub(super) memory: Option<RecordId>,
}

pub(super) struct Assistant {
    /// Several lines; Enter sends and Shift+Enter starts a new line, so pasted tables fit.
    pub(super) input: Option<Entity<TextareaState>>,
    /// How the next request is meant; every window opens in `Real`.
    pub(super) mode: Mode,
    /// The modes the open window's profile offers, with the hint of each.
    pub(super) modes: Vec<(Mode, String)>,
    /// The conversation shown in the floating window, if it is open.
    pub(super) open: Option<Scope>,
    /// Every conversation; the window shows the turns of its own part.
    pub(super) history: Vec<Turn>,
    /// Conversations already read back from SurrealDB.
    pub(super) loaded: Vec<Scope>,
    pub(super) scroll: ScrollHandle,
    /// How far the window was dragged from its corner.
    pub(super) offset: Point<Pixels>,
    /// Where a drag started: mouse position and the offset then.
    pub(super) drag: Option<(Point<Pixels>, Point<Pixels>)>,
    pub(super) _changes: Option<Subscription>,
}

impl Assistant {
    pub(super) fn new() -> Self {
        Self {
            input: None,
            mode: Mode::Real,
            modes: Vec::new(),
            open: None,
            history: Vec::new(),
            loaded: Vec::new(),
            scroll: ScrollHandle::new(),
            offset: point(px(0.), px(0.)),
            drag: None,
            _changes: None,
        }
    }

    pub(super) fn working(&self) -> bool {
        self.history.iter().any(|turn| matches!(turn.reply, Reply::Waiting))
    }
}

impl Budget {
    /// Builds the chat field once a window is at hand.
    pub(super) fn ensure_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant.input.is_some() || crate::ia::provider().is_none() {
            return;
        }
        let input = cx.new(|cx| TextareaState::new(window, cx).rows(3).submit_on_enter(true).placeholder(t!("budget.ai_placeholder")));
        self.assistant._changes = Some(cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.ask(window, cx);
            }
        }));
        self.assistant.input = Some(input);
    }

    /// "2.1.1 Muro de soga" (or the project for the whole budget), or why that part cannot be
    /// asked about now.
    pub(super) fn about(&self, scope: Scope) -> Result<String, String> {
        if matches!(scope, Scope::Budget | Scope::Inputs) {
            return Ok(self.project_name.to_string());
        }
        let item = self.current_item().ok_or_else(|| t!("budget.ai_pick_row").to_string())?;
        if item.is_title() && scope != Scope::Specs {
            return Err(t!("budget.ai_pick_item").to_string());
        }
        Ok(format!("{} {}", shown(&item.code), item.item))
    }

    /// The small `IA` button of a part: opens its chat, or closes it if it is the one open.
    pub(super) fn assistant_button(&self, scope: Scope, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.assistant.open == Some(scope);
        let busy = self.assistant.history.iter().any(|turn| turn.scope == scope && matches!(turn.reply, Reply::Waiting));
        let provider = crate::ia::provider().map_or(t!("budget.ai_off"), std::borrow::Cow::Borrowed);
        let tip = format!("{} · {provider}", scope.text("title"));
        let ring = if busy { cx.theme().warning } else { cx.theme().foreground };
        assistant_badge()
            .id(SharedString::from(format!("ai-button-{}", scope.key())))
            .cursor_pointer()
            .when(open || busy, |chip| chip.border_2().border_color(ring))
            .hover(|chip| chip.opacity(0.85))
            .tooltip(crate::comun::tip(tip))
            .on_click(cx.listener(move |this, _, window, cx| this.open_assistant(scope, window, cx)))
    }

    /// Earlier turns of a conversation, as the memory gives them to the next request.
    pub(super) fn conversation(&self, scope: Scope) -> Vec<ChatMessage> {
        self.assistant
            .history
            .iter()
            .filter(|turn| turn.scope == scope)
            .filter_map(|turn| {
                let (answer, outcome) = turn.reply.remembered()?;
                Some(ChatMessage { id: turn.memory.clone().unwrap_or_else(|| RecordId::new("ai_message", 0i64)), about: turn.about.clone(), question: turn.question.clone(), answer, outcome })
            })
            .collect()
    }

    /// Records how a remembered turn ended; best effort, the chat goes on if it fails.
    pub(super) fn remember_outcome(&self, id: Option<RecordId>, outcome: Outcome) {
        let Some(id) = id else {
            return;
        };
        let repository = self.repository.clone();
        let runtime = self.runtime.clone();
        runtime.spawn(async move {
            let _ = memory::set_outcome(&repository, id, outcome).await;
        });
    }

    /// Reads a conversation back from SurrealDB the first time its window opens.
    pub(super) fn load_conversation(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.assistant.loaded.contains(&scope) {
            return;
        }
        self.assistant.loaded.push(scope);
        let repository = self.repository.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let stored = on_tokio(&runtime, async move { memory::history(&repository, scope.key()).await }).await;
            let Ok(stored) = stored else {
                // Not marked as read: the next time the section is opened it is tried again.
                let _ = this.update(cx, |state, _| state.assistant.loaded.retain(|known| *known != scope));
                return;
            };
            let _ = this.update(cx, |state, cx| {
                let past = stored.into_iter().map(|m| Turn { scope, about: m.about, question: m.question, reply: Reply::Past(m.answer, m.outcome), memory: Some(m.id) });
                // Read before what was asked meanwhile in this session.
                let mut history: Vec<Turn> = past.collect();
                history.append(&mut state.assistant.history);
                state.assistant.history = history;
                state.assistant.scroll.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts this part's conversation over, here and in SurrealDB.
    pub(super) fn forget_conversation(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.assistant.working() {
            return;
        }
        self.assistant.history.retain(|turn| turn.scope != scope);
        let repository = self.repository.clone();
        let runtime = self.runtime.clone();
        runtime.spawn(async move {
            let _ = memory::forget(&repository, scope.key()).await;
        });
        cx.notify();
    }
    pub(super) fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(input)) = (crate::ia::client(), self.assistant.input.clone()) else {
            return;
        };
        let question = input.read(cx).value().trim().to_string();
        if self.assistant.working() || question.is_empty() {
            return;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let Some(scope) = self.assistant.open else {
            return;
        };
        let about = match self.about(scope) {
            Ok(about) => about,
            Err(reason) => {
                self.assistant.history.push(Turn { scope, about: String::new(), question, reply: Reply::Failed(reason), memory: None });
                self.assistant.scroll.scroll_to_bottom();
                cx.notify();
                return;
            }
        };
        let item: Option<RecordId> = self.current_item().map(|i| i.id.clone()).filter(|_| !matches!(scope, Scope::Budget | Scope::Inputs));
        // The request says its mode and carries the earlier turns of this conversation
        // (memory in SurrealDB).
        let mode = self.assistant.mode;
        let request = memory::with_history(&self.conversation(scope), &format!("{}\n\n{question}", mode.instruction()));
        let about = format!("{about} · {}", mode_label(mode));
        self.assistant.history.push(Turn { scope, about: about.clone(), question: question.clone(), reply: Reply::Waiting, memory: None });
        self.assistant.scroll.scroll_to_bottom();
        cx.notify();
        let repository = self.repository.clone();
        let snapshot = self.snapshot.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let (result, memory) = on_tokio(&runtime, async move {
                let result = ask_part(&repository, &client, scope, item, &snapshot, &request).await;
                let (answer, outcome) = match &result {
                    Ok(proposal) if proposal.changes.is_empty() => (proposal.summary(), Outcome::Answered),
                    Ok(proposal) => (proposal.summary(), Outcome::Proposed),
                    Err(error) => (error.clone(), Outcome::Failed),
                };
                let memory = memory::remember(&repository, scope.key(), &about, &question, &answer, outcome).await.ok();
                (result, memory)
            })
            .await;
            let _ = this.update(cx, |state, cx| {
                if let Some(turn) = state.assistant.history.iter_mut().rev().find(|turn| matches!(turn.reply, Reply::Waiting)) {
                    turn.memory = memory;
                    turn.reply = match result {
                        Ok(proposal) if proposal.changes.is_empty() && proposal.answer.is_empty() => Reply::Failed(match notes_in_words(&proposal.notes, proposal.dropped) {
                            words if words.is_empty() => t!("budget.ai_empty").to_string(),
                            words => words,
                        }),
                        Ok(proposal) => Reply::Ready(proposal),
                        Err(error) => {
                            tracing::warn!("assistant failed: {error}");
                            Reply::Failed(error)
                        }
                    };
                }
                state.assistant.scroll.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the changes of answer `index` like any edit; they reach the database at once.
    pub(super) fn apply_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(turn) = self.assistant.history.get_mut(index) else {
            return;
        };
        let Reply::Ready(proposal) = std::mem::replace(&mut turn.reply, Reply::Discarded(String::new())) else {
            return;
        };
        let count = proposal.changes.len();
        turn.reply = Reply::Applied(count, proposal.summary());
        let memory = turn.memory.clone();
        // The specifications form shows the stored text; it is rebuilt from the new one.
        self.specs.form = None;
        self.run_all(proposal.changes, cx);
        self.remember_outcome(memory, Outcome::Applied);
    }

    pub(super) fn discard_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut memory = None;
        if let Some(turn) = self.assistant.history.get_mut(index)
            && let Reply::Ready(proposal) = std::mem::replace(&mut turn.reply, Reply::Discarded(String::new()))
        {
            turn.reply = Reply::Discarded(proposal.summary());
            memory = turn.memory.clone();
        }
        self.remember_outcome(memory, Outcome::Discarded);
        cx.notify();
    }

    pub(super) fn open_assistant(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.assistant.open == Some(scope) {
            self.assistant.open = None;
        } else {
            self.assistant.open = Some(scope);
            // Every window starts with real data; its modes and their hints come from its YAML.
            self.assistant.mode = Mode::Real;
            self.assistant.modes = match AssistantProfile::load(&profiles_folder(), scope.profile()) {
                Ok(profile) => profile.modes.into_iter().collect(),
                Err(error) => vec![(Mode::Real, profile_in_words(&error))],
            };
            self.load_conversation(scope, cx);
            self.assistant.scroll.scroll_to_bottom();
            if let Some(input) = &self.assistant.input {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        cx.notify();
    }
}

/// Asks the assistant of `scope`, with the context SurrealDB gives for it.
async fn ask_part(
    repository: &bix_core::presupuesto::BudgetRepository,
    client: &AiClient,
    scope: Scope,
    item: Option<RecordId>,
    snapshot: &bix_core::presupuesto::BudgetSnapshot,
    request: &str,
) -> Result<Proposal, String> {
    let folder = profiles_folder();
    if scope == Scope::Inputs {
        let context = bix_ia::context::inputs_context(repository, snapshot).await.map_err(|e| explain(&e))?;
        return inputs::propose(client, &folder, &context, request).await.map_err(|e| ai_in_words(&e));
    }
    let Some(id) = item else {
        let context = bix_ia::context::budget_context(repository, snapshot).await.map_err(|e| explain(&e))?;
        return budget::propose(client, &folder, &context, snapshot, request).await.map_err(|e| ai_in_words(&e));
    };
    let context = bix_ia::context::item_context(repository, snapshot, &id).await.map_err(|e| explain(&e))?;
    match scope {
        Scope::Acu => acu::propose(client, &folder, &context, snapshot, request).await,
        Scope::Measurements => measurements::propose(client, &folder, &context, request).await,
        _ => specs::propose(client, &folder, &context, request).await,
    }
    .map_err(|e| ai_in_words(&e))
}
