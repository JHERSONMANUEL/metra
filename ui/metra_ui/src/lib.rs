//! Metra's look and the pieces every window of it builds with, shared by Metra and Metra Conversiones:
//! the theme and the sheet's look (`estilo`), marked rows (`marks`), the pieces of a form
//! (`form`), the app's icons over GPUI Kit's (`assets`), the files of a desktop app (`files`)
//! and what a screen says at the bottom (`status`). No words of its own: a screen hands it its
//! text, already in the user's language.

pub mod assets;
pub mod estilo;
pub mod files;
pub mod form;
pub mod marks;
pub mod status;

use gpui_kit::{
    AnyView, App, Context, Entity, SharedString, Subscription, Window,
    component::{
        input::{InputEvent, InputState},
        tooltip::Tooltip,
    },
};

/// Runs `then` when Enter is pressed in `input`; drop the subscription to stop.
pub fn on_enter<T: 'static>(input: &Entity<InputState>, cx: &mut Context<T>, then: impl Fn(&mut T, &mut Context<T>) + 'static) -> Subscription {
    cx.subscribe(input, move |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
            then(this, cx);
        }
    })
}

/// A hover text, for `.tooltip(tip(…))`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}
