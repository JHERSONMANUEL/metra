//! «Verificar antes de imprimir», one rule for the budget and the cronograma: printing reads
//! the fingerprint of the last clean verification (`metra_core::comun::verificado`) and the one
//! of what is on screen; when they differ (never verified, or edited since), it asks to verify
//! first instead of printing. Advertencias never stop it: only errors keep a verification
//! from being clean.

use std::sync::Arc;

use gpui_kit::{component::WindowExt, *};
use metra_core::comun::verificado::Verified;
use metra_core::presupuesto::BudgetRepository;
use rust_i18n::t;

use crate::on_tokio;

/// Whether the data with fingerprint `now` was verified clean: what is stored for `what` is it.
pub async fn is_verified(repository: Arc<BudgetRepository>, runtime: Arc<tokio::runtime::Runtime>, what: Verified, now: String) -> bool {
    let stored = on_tokio(&runtime, async move { repository.verified(what).await }).await;
    stored.ok().flatten().is_some_and(|stored| stored == now)
}

/// Remembers the verification just done: `fingerprint` when it found no error, else none.
pub fn remember(repository: Arc<BudgetRepository>, runtime: &Arc<tokio::runtime::Runtime>, what: Verified, fingerprint: Option<String>, cx: &mut App) {
    let task = on_tokio(runtime, async move { repository.save_verified(what, fingerprint).await });
    cx.spawn(async move |_| {
        if let Err(error) = task.await {
            tracing::warn!("verificar: {error}");
        }
    })
    .detach();
}

/// Says printing waits for a verification, and offers to verify now.
pub fn ask_to_verify(window: &mut Window, cx: &mut App, verify: impl Fn(&mut Window, &mut App) + 'static) {
    let verify = std::rc::Rc::new(verify);
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let verify = verify.clone();
        dialog.title(t!("verify.before_print")).description(t!("verify.before_print_hint")).confirm().ok_text(t!("verify.now")).on_ok(move |_, window, cx| {
            // The dialog closes first; the verification opens its own.
            let verify = verify.clone();
            window.defer(cx, move |window, cx| verify(window, cx));
            true
        })
    });
}

/// Runs `print` once what is on screen was verified clean: its `fingerprint` (made off the UI
/// thread) is the one stored for `what`. Else asks to verify first, and `verify` opens it.
#[allow(clippy::too_many_arguments)]
pub fn print_verified<V: 'static>(
    repository: Arc<BudgetRepository>,
    runtime: Arc<tokio::runtime::Runtime>,
    what: Verified,
    fingerprint: impl FnOnce() -> String + Send + 'static,
    print: impl FnOnce(&mut V, &mut Window, &mut Context<V>) + 'static,
    verify: fn(&mut V, &mut Window, &mut Context<V>),
    window: &mut Window,
    cx: &mut Context<V>,
) {
    cx.spawn_in(window, async move |this, cx| {
        let now = cx.background_spawn(async move { fingerprint() }).await;
        let verified = is_verified(repository, runtime, what, now).await;
        let _ = this.update_in(cx, |view, window, cx| {
            if verified {
                return print(view, window, cx);
            }
            let weak = cx.entity().downgrade();
            ask_to_verify(window, cx, move |window, cx| {
                let _ = weak.update(cx, |view, cx| verify(view, window, cx));
            });
        });
    })
    .detach();
}
