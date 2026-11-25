//! How the assistant looks: the floating chat window (title bar, modes, history with each
//! answer's proposal, composer), dragged by its title bar. Its state and requests live in
//! `assistant.rs`.

use bix_core::ia::profile::Mode;
use bix_core::ia::{Proposal, Tone};
use bix_core::presupuesto::memory::Outcome;
use gpui_kit::{
    assets::IconName,
    base::StyledExt,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::Textarea,
        text::TextView,
    },
    prelude::FluentBuilder,
    *,
};
use rust_i18n::t;

use crate::ia::{assistant_badge, assistant_error::notes_in_words, profiles_folder};

use crate::presupuesto::{
    Budget,
    ia::{HEIGHT, MARGIN, Reply, Scope, Turn, WIDTH},
    widgets::{colors, money},
};

impl Budget {
    /// Follows a drag of the title bar; the root listens so the window keeps up with the mouse.
    pub(in crate::presupuesto) fn drag_assistant(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((start, offset)) = self.assistant.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.assistant.drag = None;
                return;
            }
            self.assistant.offset = offset + (event.position - start);
            cx.notify();
        }
    }

    pub(in crate::presupuesto) fn end_assistant_drag(&mut self) {
        self.assistant.drag = None;
    }

    /// The floating button, or the chat window over the budget.
    pub(in crate::presupuesto) fn assistant_overlay(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(scope) = self.assistant.open else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        // Kept inside the window however far it is dragged.
        let size = window.viewport_size();
        let max_x = (size.width - px(WIDTH + MARGIN * 2.)).max(px(0.));
        let max_y = (size.height - px(HEIGHT + MARGIN * 2.)).max(px(0.));
        let right = (px(MARGIN) - self.assistant.offset.x).clamp(px(MARGIN), max_x + px(MARGIN));
        let bottom = (px(MARGIN) - self.assistant.offset.y).clamp(px(MARGIN), max_y + px(MARGIN));
        div()
            .id("ai-window")
            .absolute()
            .right(right)
            .bottom(bottom)
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_xl()
            .overflow_hidden()
            // Clicks inside the window stay inside it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.assistant_header(scope, cx))
            .child(self.assistant_modes(cx))
            .child(self.assistant_history(scope, cx))
            .child(self.assistant_composer(cx))
            .into_any_element()
    }

    fn assistant_header(&self, scope: Scope, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let about = self.about(scope).unwrap_or_else(|reason| reason);
        let provider = crate::ia::provider().map_or(t!("budget.ai_off"), std::borrow::Cow::Borrowed);
        div()
            .id("ai-title")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.5))
            .cursor_move()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, _| this.assistant.drag = Some((event.position, this.assistant.offset))))
            .child(assistant_badge())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_sm().font_semibold().child(scope.text("title")))
                    .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(about)),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(provider))
            .child(
                Button::new("ai-files")
                    .ghost()
                    .xsmall()
                    .label(t!("budget.ai_profile"))
                    .tooltip(t!("budget.ai_profile_hint"))
                    .on_click(cx.listener(|_, _, _, cx| cx.open_with_system(&profiles_folder()))),
            )
            .child(Button::new("ai-close").ghost().xsmall().icon(IconName::Close).tooltip(t!("budget.close")).on_click(cx.listener(move |this, _, window, cx| this.open_assistant(scope, window, cx))))
    }

    /// The mode chips and how to use the chosen one.
    fn assistant_modes(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let hint = self.assistant.modes.iter().find(|(mode, _)| *mode == self.assistant.mode).map(|(_, hint)| hint.clone()).unwrap_or_default();
        let mut chips = div().flex().items_center().gap_1();
        for (mode, _) in &self.assistant.modes {
            let mode = *mode;
            let selected = mode == self.assistant.mode;
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("ai-mode-{}", mode_label(mode))))
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .cursor_pointer()
                    .text_xs()
                    .font_semibold()
                    .when(selected, |chip| chip.bg(mode_color(mode)).text_color(rgb(0xffffff)))
                    .when(!selected, |chip| chip.border_1().border_color(mode_color(mode)).text_color(mode_color(mode)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.assistant.mode = mode;
                        cx.notify();
                    }))
                    .child(mode_label(mode)),
            );
        }
        let scope = self.assistant.open;
        let has_chat = scope.is_some_and(|scope| self.assistant.history.iter().any(|turn| turn.scope == scope));
        let row = chips.child(div().flex_1()).child(
            Button::new("ai-clear").ghost().xsmall().icon(IconName::Delete).label(t!("budget.ai_clear")).tooltip(t!("budget.ai_clear_hint")).disabled(!has_chat || self.assistant.working()).on_click(
                cx.listener(move |this, _, window, cx| {
                    if let Some(scope) = scope {
                        this.confirm_forget(scope, window, cx);
                    }
                }),
            ),
        );
        div().flex().flex_none().flex_col().gap_1().px_3().py_1p5().border_b_1().border_color(theme.border).child(row).child(div().text_xs().text_color(theme.muted_foreground).child(hint))
    }

    /// Asks before deleting this part's conversation from SurrealDB.
    fn confirm_forget(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::WindowExt;
        let weak = cx.entity().downgrade();
        let title = scope.text("title");
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let weak = weak.clone();
            dialog
                .title(t!("budget.ai_clear_title"))
                .description(t!("budget.ai_clear_warning", part = title.clone()).to_string())
                .confirm()
                .ok_text(t!("budget.ai_clear"))
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.forget_conversation(scope, cx));
                    true
                })
        });
    }

    fn assistant_history(&self, scope: Scope, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let mut list = div().id("ai-history").flex_1().min_h_0().flex().flex_col().gap_3().p_3().overflow_y_scroll().track_scroll(&self.assistant.scroll);
        if crate::ia::provider().is_none() {
            return list.child(div().text_sm().text_color(theme.muted_foreground).child(t!("budget.ai_disabled")));
        }
        if !self.assistant.history.iter().any(|turn| turn.scope == scope) {
            return list.child(div().text_sm().text_color(theme.muted_foreground).child(scope.text("hint")));
        }
        for (index, turn) in self.assistant.history.iter().enumerate().filter(|(_, turn)| turn.scope == scope) {
            list = list.child(self.assistant_turn(index, turn, cx));
        }
        list
    }

    fn assistant_turn(&self, index: usize, turn: &Turn, cx: &mut Context<Self>) -> Div {
        // Copied so the copy buttons can borrow `cx` while the colors are in use.
        let theme = colors(cx);
        let question = div()
            .flex()
            .flex_col()
            .items_end()
            .gap_0p5()
            .when(!turn.about.is_empty(), |q| q.child(div().text_xs().text_color(theme.muted_foreground).child(turn.about.clone())))
            .child(div().max_w(px(WIDTH * 0.85)).px_2().py_1().rounded_md().bg(theme.primary.opacity(0.12)).text_sm().child(selectable(("ai-q", index), &turn.question)))
            .child(copy_button(("ai-copy-q", index), turn.question.clone(), cx));
        let answer = div().flex().flex_col().gap_1();
        let copied = turn.reply.remembered().map(|(text, _)| text).filter(|text| !text.is_empty());
        let answer = match &turn.reply {
            Reply::Waiting => answer.child(div().text_sm().text_color(theme.muted_foreground).child(t!("budget.ai_working"))),
            Reply::Failed(error) => answer.child(div().text_sm().text_color(theme.danger).child(selectable(("ai-e", index), error))),
            Reply::Applied(count, text) => answer
                .when(!text.is_empty(), |a| a.child(div().text_sm().child(selectable(("ai-a", index), text))))
                .child(div().text_xs().text_color(theme.success).child(t!("budget.ai_applied", count = count))),
            Reply::Discarded(text) => answer
                .when(!text.is_empty(), |a| a.child(div().text_sm().child(selectable(("ai-a", index), text))))
                .child(div().text_xs().text_color(theme.muted_foreground).child(t!("budget.ai_discarded"))),
            Reply::Past(text, outcome) => {
                let (label, color) = match outcome {
                    Outcome::Applied => (t!("budget.ai_past_applied"), theme.success),
                    Outcome::Discarded => (t!("budget.ai_discarded"), theme.muted_foreground),
                    Outcome::Proposed => (t!("budget.ai_past_pending"), theme.warning),
                    Outcome::Failed => (t!("budget.ai_past_failed"), theme.danger),
                    Outcome::Answered => ("".into(), theme.muted_foreground),
                };
                answer.child(div().text_sm().child(selectable(("ai-a", index), text))).when(!label.is_empty(), |a| a.child(div().text_xs().text_color(color).child(label.to_string())))
            }
            Reply::Ready(proposal) => self.assistant_proposal(index, proposal, answer, cx),
        };
        let answer = answer.when_some(copied, |a, text| a.child(div().flex().child(copy_button(("ai-copy-a", index), text, cx))));
        div().flex().flex_col().gap_1().child(question).child(answer)
    }

    fn assistant_proposal(&self, index: usize, proposal: &Proposal, answer: Div, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let mut answer = answer;
        if !proposal.answer.is_empty() {
            answer = answer.child(div().text_sm().child(selectable(("ai-a", index), &proposal.answer)));
        }
        if !proposal.lines.is_empty() {
            let mut list = div().flex().flex_col().rounded_md().border_1().border_color(theme.border);
            for line in &proposal.lines {
                let color = match line.tone {
                    Tone::Add => theme.success,
                    Tone::Update => theme.warning,
                    Tone::Delete => theme.danger,
                };
                list = list.child(
                    div()
                        .flex()
                        .gap_2()
                        .px_2()
                        .py_0p5()
                        .text_xs()
                        .child(div().w_20().flex_none().font_semibold().text_color(color).child(line.label.clone()))
                        .child(div().flex_1().min_w_0().truncate().child(line.text.clone()))
                        .when_some(line.amount, |row, amount| row.child(div().flex_none().font_semibold().child(money(amount, 2)))),
                );
            }
            answer = answer.child(list);
        }
        let notes = notes_in_words(&proposal.notes, proposal.dropped);
        if !notes.is_empty() {
            answer = answer.child(div().text_xs().text_color(theme.warning).child(selectable(("ai-n", index), &notes)));
        }
        let count = proposal.changes.len();
        answer.when(count > 0, |answer| {
            answer.child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new(("ai-discard", index)).ghost().xsmall().label(t!("budget.ai_discard")).on_click(cx.listener(move |this, _, _, cx| this.discard_turn(index, cx))))
                    .child(
                        Button::new(("ai-apply", index))
                            .primary()
                            .xsmall()
                            .label(t!("budget.ai_accept", count = count))
                            .disabled(self.locked())
                            .on_click(cx.listener(move |this, _, _, cx| this.apply_turn(index, cx))),
                    ),
            )
        })
    }

    fn assistant_composer(&self, cx: &mut Context<Self>) -> Div {
        let bar = div().flex().flex_none().items_center().gap_2().p_2().border_t_1().border_color(cx.theme().border);
        let Some(input) = &self.assistant.input else {
            return bar;
        };
        let working = self.assistant.working();
        bar.child(div().flex_1().min_w_0().child(Textarea::new(input).h(px(76.)).disabled(working))).child(
            Button::new("ai-send")
                .primary()
                .small()
                .label(if working { t!("budget.ai_working") } else { t!("budget.ai_ask") }.to_string())
                .disabled(working || self.busy || self.stale)
                .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
        )
    }
}

/// A small "copy" link under a message.
fn copy_button(id: impl Into<ElementId>, text: String, cx: &mut Context<Budget>) -> Button {
    Button::new(id).ghost().xsmall().label(t!("budget.ai_copy")).on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))))
}

/// Text the user can select with the mouse and copy (Markdown: lists, bold, tables).
fn selectable(id: impl Into<ElementId>, text: &str) -> TextView {
    TextView::markdown(id, text.to_string()).selectable(true)
}

pub(in crate::presupuesto) fn mode_label(mode: Mode) -> String {
    t!(match mode {
        Mode::Real => "budget.ai_mode_real",
        Mode::Test => "budget.ai_mode_test",
        Mode::Web => "budget.ai_mode_web",
    })
    .to_string()
}

fn mode_color(mode: Mode) -> Rgba {
    rgb(match mode {
        Mode::Real => 0x16a34a,
        Mode::Test => 0xd97706,
        Mode::Web => 0x2563eb,
    })
}
