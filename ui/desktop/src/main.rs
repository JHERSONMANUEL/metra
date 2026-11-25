// Release builds are a window app on Windows: no console opens beside Metra. Debug keeps it for
// `cargo run`. Errors still reach the log file (infrastructure/log.rs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
extern crate rust_i18n;

i18n!("locales", fallback = "es");

// One folder per module, in the order the app is used.
mod comun;
mod conexion;
mod inicio;
mod proyecto;

use metra_app::ia;
use ui_cronograma as cronograma;
use ui_presupuesto as presupuesto;

use comun::{app_assets, i18n};

use gpui_kit::*;

fn main() {
    comun::log::init();
    inicio::update::clean_previous();
    comun::config::clean_leftovers();
    // Tokio only waits on the database and the network (GPUI has its own pool for the rest): a
    // few workers serve one user, and every idle one still holds a stack and allocator caches.
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(workers).max_blocking_threads(8).thread_stack_size(1024 * 1024).enable_all().build() {
        Ok(runtime) => std::sync::Arc::new(runtime),
        Err(error) => {
            tracing::error!("tokio runtime not started: {error}");
            eprintln!("No se pudo iniciar Metra: {error}");
            return;
        }
    };

    let config = comun::config::read_config();
    i18n::init(config.as_ref().and_then(|c| c.locale.as_deref()));
    comun::estilo::theme::remember_text_size(config.as_ref().and_then(|c| c.text_size));
    // The assistants' client, built while the window opens: the panels only read it.
    runtime.spawn_blocking(ia::warm_up);

    let exit_runtime = runtime.clone();
    application().with_assets(app_assets::app_assets()).run(move |cx| {
        init(cx);
        comun::estilo::theme::apply(gpui_kit::component::ThemeMode::Light, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let runtime = runtime;
        let window_title = rust_i18n::t!("app.title");
        let options = WindowOptions {
            // Metra draws its own title bar (the trail lives there); the title still names the
            // window on the taskbar.
            titlebar: Some(TitlebarOptions { title: Some(window_title.to_string().into()), ..gpui_kit::component::TitleBar::title_bar_options() }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(800.)), cx))),
            window_min_size: Some(size(px(960.), px(640.))),
            ..gpui_kit::component::TitleBar::window_options()
        };
        if let Err(error) = open_window(options, cx, |window, cx| cx.new(|cx| inicio::Home::new(runtime, window, cx))) {
            tracing::error!("main window not opened: {error}");
            eprintln!("No se pudo abrir Metra: {error}");
        }
    });
    // The windows are gone; the database closes the quit started finish before tokio stops.
    comun::wait_on_exit(&exit_runtime, std::time::Duration::from_secs(10));
}
