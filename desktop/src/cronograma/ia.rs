//! The cronograma's assistant: a panel at the right of the views where the user asks in words
//! ("arma todo el cronograma", "la obra debe durar 90 días", "máximo 12 obreros por día").
//! It reads every partida with its metrado, rendimiento, the cuadrilla of its ACU and what the
//! schedule says of it, answers, and proposes each partida's days, crews and predecesoras;
//! nothing is saved until "Aplicar". An answer pasted from another AI lands here too, to be
//! reviewed the same way. The conversation is remembered with the project (scope `schedule`).

use bix_core::comun::RecordId;
use bix_core::cronograma::Plan;
use bix_ia::cronograma::{self, Request, ScheduleProposal};
use bix_ia::profile::Mode;
use bix_ia::memory::{self, ChatMessage, Outcome};
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{InputEvent, Textarea, TextareaState},
        text::TextView,
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use super::Schedule;
use crate::comun::on_tokio;
use crate::conexion::server::renewing;
use crate::ia::assistant_error::{ai_in_words, notes_in_words};
use crate::ia::{assistant_badge, profiles_folder};

/// Where the conversation is kept (`ai_message.scope`).
const SCOPE: &str = "schedule";
/// The panel's width.
const WIDTH: f32 = 380.;

/// Where an answer stands.
enum Reply {
    Waiting,
    Ready(ScheduleProposal),
    /// Saved: how many partidas, and what was proposed.
    Applied(usize, String),
    Discarded(String),
    /// Read back from memory, as it ended then.
    Past(String, Outcome),
    Failed(String),
}

impl Reply {
    fn remembered(&self) -> Option<(String, Outcome)> {
        Some(match self {
            Reply::Waiting => return None,
            Reply::Ready(proposal) if proposal.tasks.is_empty() => (proposal.summary(), Outcome::Answered),
            Reply::Ready(proposal) => (proposal.summary(), Outcome::Proposed),
            Reply::Applied(_, text) => (text.clone(), Outcome::Applied),
            Reply::Discarded(text) => (text.clone(), Outcome::Discarded),
            Reply::Past(text, outcome) => (text.clone(), *outcome),
            Reply::Failed(error) => (error.clone(), Outcome::Failed),
        })
    }
}

struct Turn {
    question: String,
    reply: Reply,
    memory: Option<RecordId>,
}

pub(super) struct ChatState {
    pub(super) open: bool,
    input: Option<(Entity<TextareaState>, Subscription)>,
    turns: Vec<Turn>,
    loaded: bool,
    scroll: ScrollHandle,
}

impl Default for ChatState {
    fn default() -> Self {
        Self { open: false, input: None, turns: Vec::new(), loaded: false, scroll: ScrollHandle::new() }
    }
}

impl ChatState {
    fn working(&self) -> bool {
        self.turns.iter().any(|turn| matches!(turn.reply, Reply::Waiting))
    }
}

impl Schedule {
    /// The `IA` button of the top bar: opens or closes the panel.
    pub(super) fn chat_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let busy = self.chat.working();
        let ring = if busy { cx.theme().warning } else { cx.theme().foreground };
        assistant_badge()
            .id("schedule-ai")
            .cursor_pointer()
            .when(self.chat.open || busy, |chip| chip.border_2().border_color(ring))
            .hover(|chip| chip.opacity(0.85))
            .tooltip(crate::comun::tip(t!("schedule.ai_tip")))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_chat(window, cx)))
    }

    fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.open = !self.chat.open;
        if self.chat.open {
            self.load_chat(cx);
            self.chat.scroll.scroll_to_bottom();
            if let Some((input, _)) = &self.chat.input {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn ensure_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.input.is_some() || crate::ia::provider().is_none() || !self.chat.open {
            return;
        }
        let input = cx.new(|cx| TextareaState::new(window, cx).rows(3).submit_on_enter(true).placeholder(t!("schedule.ai_placeholder")));
        let sent = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.ask(window, cx);
            }
        });
        self.chat.input = Some((input, sent));
    }

    /// Reads the conversation back the first time the panel opens.
    fn load_chat(&mut self, cx: &mut Context<Self>) {
        if self.chat.loaded {
            return;
        }
        self.chat.loaded = true;
        let repository = self.repository.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let stored = on_tokio(&runtime, async move { memory::history(&repository, SCOPE).await }).await;
            let _ = this.update(cx, |this, cx| {
                let Ok(stored) = stored else {
                    this.chat.loaded = false;
                    return;
                };
                let mut turns: Vec<Turn> =
                    stored.into_iter().map(|message| Turn { question: message.question, reply: Reply::Past(message.answer, message.outcome), memory: Some(message.id) }).collect();
                turns.append(&mut this.chat.turns);
                this.chat.turns = turns;
                this.chat.scroll.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
    }

    /// Earlier turns, as the memory gives them to the next request.
    fn conversation(&self) -> Vec<ChatMessage> {
        self.chat
            .turns
            .iter()
            .filter_map(|turn| {
                let (answer, outcome) = turn.reply.remembered()?;
                Some(ChatMessage { id: turn.memory.clone().unwrap_or_else(|| RecordId::new("ai_message", 0i64)), about: String::new(), question: turn.question.clone(), answer, outcome })
            })
            .collect()
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(input)) = (crate::ia::client(), self.chat.input.as_ref().map(|(input, _)| input.clone())) else { return };
        let question = input.read(cx).value().trim().to_string();
        let (Some(plan), Some(data)) = (self.plan.clone(), self.data.clone()) else { return };
        if self.chat.working() || question.is_empty() {
            return;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let request = memory::with_history(&self.conversation(), &format!("{}\n\n{question}", Mode::Real.instruction()));
        let text = cronograma::data_text(&self.project_name, &self.snapshot, &data, &plan);
        // The plan goes to the AI's thread: a fin without an inicio counts from where it starts.
        let plan = Plan::clone(&plan);
        self.chat.turns.push(Turn { question: question.clone(), reply: Reply::Waiting, memory: None });
        self.chat.scroll.scroll_to_bottom();
        cx.notify();
        let (repository, snapshot, runtime) = (self.repository.clone(), self.snapshot.clone(), self.runtime.clone());
        let about = self.project_name.to_string();
        cx.spawn(async move |this, cx| {
            let (result, memory) = on_tokio(&runtime, async move {
                let result = cronograma::propose(&client, &profiles_folder(), &text, &snapshot, &data, &plan, &request).await.map_err(|error| ai_in_words(&error));
                let (answer, outcome) = match &result {
                    Ok(proposal) if proposal.tasks.is_empty() => (proposal.summary(), Outcome::Answered),
                    Ok(proposal) => (proposal.summary(), Outcome::Proposed),
                    Err(error) => (error.clone(), Outcome::Failed),
                };
                let memory = memory::remember(&repository, SCOPE, &about, &question, &answer, outcome).await.ok();
                (result, memory)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(turn) = this.chat.turns.iter_mut().rev().find(|turn| matches!(turn.reply, Reply::Waiting)) {
                    turn.memory = memory;
                    turn.reply = match result {
                        Ok(proposal) if proposal.tasks.is_empty() && proposal.answer.is_empty() => Reply::Failed(match notes_in_words(&proposal.notes, proposal.dropped) {
                            words if words.is_empty() => t!("budget.ai_empty").to_string(),
                            words => words,
                        }),
                        Ok(proposal) => Reply::Ready(proposal),
                        Err(error) => {
                            tracing::warn!("schedule assistant failed: {error}");
                            Reply::Failed(error)
                        }
                    };
                }
                this.chat.scroll.scroll_to_bottom();
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the settings of answer `index` in one transaction.
    fn apply_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.locked() {
            return;
        }
        let Some(turn) = self.chat.turns.get_mut(index).filter(|turn| matches!(turn.reply, Reply::Ready(_))) else { return };
        let Reply::Ready(proposal) = std::mem::replace(&mut turn.reply, Reply::Discarded(String::new())) else { return };
        let tasks = proposal.to_save(self.data.as_ref().map(|data| &data.tasks), cronograma::Parts::ALL);
        turn.reply = Reply::Applied(tasks.len(), proposal.summary());
        let memory = turn.memory.clone();
        self.remember_outcome(memory, Outcome::Applied);
        let repository = self.repository.clone();
        let credentials = self.credentials.clone();
        self.write(cx, async move {
            let (repository, tasks) = (&repository, &tasks);
            renewing(credentials.as_ref(), repository.connection(), move || repository.save_tasks(tasks)).await
        });
    }

    fn discard_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(turn) = self.chat.turns.get_mut(index) else { return };
        let Reply::Ready(proposal) = &turn.reply else { return };
        turn.reply = Reply::Discarded(proposal.summary());
        let memory = turn.memory.clone();
        self.remember_outcome(memory, Outcome::Discarded);
        cx.notify();
    }

    /// Records how a remembered turn ended; best effort.
    fn remember_outcome(&self, id: Option<RecordId>, outcome: Outcome) {
        let Some(id) = id else { return };
        let repository = self.repository.clone();
        self.runtime.spawn(async move {
            let _ = memory::set_outcome(&repository, id, outcome).await;
        });
    }

    /// Starts the conversation over, here and in the database.
    fn forget_chat(&mut self, cx: &mut Context<Self>) {
        if self.chat.working() {
            return;
        }
        self.chat.turns.clear();
        let repository = self.repository.clone();
        self.runtime.spawn(async move {
            let _ = memory::forget(&repository, SCOPE).await;
        });
        cx.notify();
    }

    /// The panel at the right of the views, when open.
    pub(super) fn chat_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.chat.open {
            return None;
        }
        let theme = cx.theme();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(assistant_badge())
            .child(div().flex_1().min_w_0().truncate().text_sm().font_semibold().child(t!("schedule.ai_title")))
            .child(
                Button::new("schedule-ai-forget")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Delete)
                    .tooltip(t!("schedule.ai_forget"))
                    .disabled(self.chat.working())
                    .on_click(cx.listener(|this, _, _, cx| this.forget_chat(cx))),
            )
            .child(Button::new("schedule-ai-close").ghost().xsmall().icon(IconName::Close).tooltip(t!("budget.close")).on_click(cx.listener(|this, _, window, cx| this.toggle_chat(window, cx))));
        let mut history = div().id("schedule-ai-history").flex_1().min_h_0().flex().flex_col().gap_3().p_3().overflow_y_scroll().track_scroll(&self.chat.scroll);
        if crate::ia::provider().is_none() {
            history = history.child(div().text_sm().text_color(theme.muted_foreground).child(t!("budget.ai_disabled")));
        }
        if self.chat.turns.is_empty() {
            history = history.child(div().text_sm().text_color(theme.muted_foreground).child(t!("schedule.ai_hint")));
            // The usual requests, one click each.
            if crate::ia::provider().is_some() && self.chat.input.is_some() {
                let quick = Request::ALL.into_iter().enumerate().map(|(at, request)| {
                    Button::new(("schedule-ai-quick", at)).outline().xsmall().label(super::exportar::request_label(request)).disabled(self.data.is_none()).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let profile = bix_ia::profile::AssistantProfile::load(&profiles_folder(), "cronograma");
                            if let (Some((input, _)), Ok(profile)) = (this.chat.input.as_ref(), &profile) {
                                let text = request.instruction(profile).to_owned();
                                input.update(cx, |state, cx| state.set_value(text, window, cx));
                            }
                            this.ask(window, cx);
                        },
                    ))
                });
                history = history.child(div().flex().flex_wrap().gap_1().children(quick));
            }
        }
        for index in 0..self.chat.turns.len() {
            history = history.child(self.chat_turn(index, cx));
        }
        let composer = self.chat.input.as_ref().map(|(input, _)| {
            let working = self.chat.working();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .p_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().flex_1().min_w_0().child(Textarea::new(input).h(px(76.)).disabled(working)))
                .child(
                    Button::new("schedule-ai-send")
                        .primary()
                        .small()
                        .label(if working { t!("budget.ai_working") } else { t!("budget.ai_ask") }.to_string())
                        .disabled(working || self.data.is_none())
                        .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
                )
        });
        Some(div().flex().flex_col().flex_none().w(px(WIDTH)).h_full().border_l_1().border_color(cx.theme().border).bg(cx.theme().background).child(header).child(history).children(composer))
    }

    fn chat_turn(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let turn = &self.chat.turns[index];
        let theme = cx.theme();
        let (muted, danger, success, warning, primary) = (theme.muted_foreground, theme.danger, theme.success, theme.warning, theme.primary);
        let question =
            div().flex().justify_end().child(div().max_w(px(WIDTH * 0.85)).px_2().py_1().rounded_md().bg(primary.opacity(0.12)).text_sm().child(selectable(("schedule-ai-q", index), &turn.question)));
        let answer = div().flex().flex_col().gap_1();
        let answer = match &turn.reply {
            Reply::Waiting => answer.child(div().text_sm().text_color(muted).child(t!("budget.ai_working"))),
            Reply::Failed(error) => answer.child(div().text_sm().text_color(danger).child(selectable(("schedule-ai-e", index), error))),
            Reply::Applied(count, text) => {
                answer.child(div().text_sm().child(selectable(("schedule-ai-a", index), text))).child(div().text_xs().text_color(success).child(t!("schedule.ai_applied", count = count)))
            }
            Reply::Discarded(text) => answer.child(div().text_sm().child(selectable(("schedule-ai-a", index), text))).child(div().text_xs().text_color(muted).child(t!("budget.ai_discarded"))),
            Reply::Past(text, outcome) => {
                let (label, color) = match outcome {
                    Outcome::Applied => (t!("budget.ai_past_applied"), success),
                    Outcome::Discarded => (t!("budget.ai_discarded"), muted),
                    Outcome::Proposed => (t!("budget.ai_past_pending"), warning),
                    Outcome::Failed => (t!("budget.ai_past_failed"), danger),
                    Outcome::Answered => ("".into(), muted),
                };
                answer.child(div().text_sm().child(selectable(("schedule-ai-a", index), text))).when(!label.is_empty(), |a| a.child(div().text_xs().text_color(color).child(label.to_string())))
            }
            Reply::Ready(proposal) => self.chat_proposal(index, proposal, answer, cx),
        };
        div().flex().flex_col().gap_1().child(question).child(answer)
    }

    fn chat_proposal(&self, index: usize, proposal: &ScheduleProposal, answer: Div, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let mut answer = answer;
        if !proposal.answer.is_empty() {
            answer = answer.child(div().text_sm().child(selectable(("schedule-ai-a", index), &proposal.answer)));
        }
        if !proposal.lines.is_empty() {
            let rows = proposal.lines.iter().map(|line| {
                div()
                    .flex()
                    .flex_col()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().font_semibold().text_color(theme.warning).truncate().child(line.label.clone()))
                    .child(div().text_color(theme.foreground).child(line.text.clone()))
            });
            answer = answer.child(div().flex().flex_col().rounded_md().border_1().border_color(theme.border).children(rows));
        }
        let notes = notes_in_words(&proposal.notes, proposal.dropped);
        if !notes.is_empty() {
            answer = answer.child(div().text_xs().text_color(theme.warning).child(selectable(("schedule-ai-n", index), &notes)));
        }
        let count = proposal.tasks.len();
        answer.when(count > 0, |answer| {
            answer.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new(("schedule-ai-discard", index)).ghost().xsmall().label(t!("budget.ai_discard")).on_click(cx.listener(move |this, _, _, cx| this.discard_turn(index, cx))))
                    .child(
                        Button::new(("schedule-ai-apply", index))
                            .primary()
                            .xsmall()
                            .label(t!("schedule.ai_accept", count = count))
                            .disabled(self.locked())
                            .on_click(cx.listener(move |this, _, _, cx| this.apply_turn(index, cx))),
                    ),
            )
        })
    }
}

/// Text the user can select and copy (Markdown).
fn selectable(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::markdown(id, text.to_string()).selectable(true)
}
