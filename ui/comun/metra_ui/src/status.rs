//! What a screen says at the bottom: whether it works, its last message and whether that is an
//! error. One value with the same verbs everywhere, instead of three fields set by hand.

use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};

#[derive(Clone, Default)]
pub struct Status {
    /// Work is running: the screen does not start another.
    pub busy: bool,
    pub message: SharedString,
    /// The message is an error (drawn in the danger colour).
    pub error: bool,
}

impl Status {
    /// Idle, saying `message`.
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self { busy: false, message: message.into(), error: false }
    }

    /// Work begins, saying what it does.
    pub fn begin(&mut self, message: impl Into<SharedString>) {
        *self = Self { busy: true, message: message.into(), error: false };
    }

    /// Work ended well, saying how.
    pub fn done(&mut self, message: impl Into<SharedString>) {
        *self = Self::new(message);
    }

    /// Work ended badly, saying why.
    pub fn fail(&mut self, message: impl Into<SharedString>) {
        *self = Self { busy: false, message: message.into(), error: true };
    }

    /// Says `message`, not an error; running work goes on.
    pub fn say(&mut self, message: impl Into<SharedString>) {
        self.message = message.into();
        self.error = false;
    }

    /// Says an error; running work goes on.
    pub fn say_error(&mut self, message: impl Into<SharedString>) {
        self.message = message.into();
        self.error = true;
    }

    /// Says what work gave: its words when it went well, the error's when not. Running work
    /// goes on.
    pub fn show<T: Into<SharedString>>(&mut self, said: Result<T, T>) {
        self.error = said.is_err();
        self.message = match said {
            Ok(said) | Err(said) => said.into(),
        };
    }

    /// Says nothing; running work goes on.
    pub fn clear(&mut self) {
        self.message = SharedString::default();
        self.error = false;
    }
}

/// Renders a `Status` message with its semantic color (danger on error, muted otherwise).
pub fn status_label(status: &Status, cx: &App) -> Div {
    let theme = cx.theme();
    div().truncate().text_xs().text_color(if status.error { theme.danger } else { theme.muted_foreground }).child(status.message.clone())
}

/// Renders a truncated `Status` message with semantic color and hover tooltip (for toolbars).
pub fn status_badge(id: impl Into<ElementId>, status: &Status, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let message = status.message.clone();
    div()
        .id(id)
        .max_w(px(320.))
        .truncate()
        .text_xs()
        .text_color(if status.error { theme.danger } else { theme.muted_foreground })
        .child(message.clone())
        .when(!message.is_empty(), |el| el.tooltip(crate::tip(message)))
}

#[cfg(test)]
mod tests {
    use super::Status;

    #[test]
    fn verbs_set_the_three_together() {
        let mut status = Status::new("hola");
        status.begin("saving");
        assert!(status.busy && !status.error);
        status.say_error("bad");
        assert!(status.busy && status.error, "a message alone keeps the work running");
        status.fail("failed");
        assert!(!status.busy && status.error && status.message == "failed");
        status.done("saved");
        assert!(!status.busy && !status.error);
        status.clear();
        assert!(status.message.is_empty());
    }
}
