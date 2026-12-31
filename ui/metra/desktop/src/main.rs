// Release builds are a window app on Windows: no console opens beside Metra. Debug keeps it for
// `cargo run`. Errors still reach the log file (infrastructure/log.rs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
extern crate rust_i18n;

i18n!("../../comun/locales", fallback = "es");

// One folder per module, in the order the app is used.
mod comun;
mod conexion;
mod inicio;
mod proyecto;

use metra_app::ia;
use ui_presupuesto as presupuesto;

use comun::{app_assets, i18n};

use gpui_kit::*;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn reclaim_heap() {
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: `mimalloc` is linked as the global allocator; `mi_collect(true)` forces an
    // immediate sweep and OS decommit of abandoned/empty segments across arenas.
    unsafe {
        mi_collect(true);
    }
}

fn main() {
    // Metra's large tables are already virtualized via `uniform_list`; disabling GPUI Fast's
    // D3D11 scroll-layer tile cache saves 30-64 MiB per window and 5x overscan churn on scroll.
    // SAFETY: called at process entry before spawning any worker threads.
    if std::env::var_os("GPUI_SCROLL_LAYERS").is_none() {
        unsafe { std::env::set_var("GPUI_SCROLL_LAYERS", "0") };
    }
    metra_ui::files::register_heap_reclaimer(reclaim_heap);
    comun::log::init();
    inicio::update::clean_previous();
    comun::config::clean_leftovers();
    // Tokio only waits on the database and the network (GPUI has its own pool for the rest):
    // 2 workers serve a single desktop user with minimal idle threads and stack overhead.
    let worker_stack = if cfg!(debug_assertions) { 8 * 1024 * 1024 } else { 2 * 1024 * 1024 };
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(4).thread_stack_size(worker_stack).enable_all().build() {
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

    let exit_runtime = runtime.clone();
    application().with_assets(app_assets::app_assets()).run(move |cx| {
        init(cx);
        cx.set_global(gpui_kit::component::tooltip::TooltipDefaults::default().with_move_transition(false));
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
        open_window(options, cx, move |window, cx| cx.new(|cx| inicio::Home::new(runtime, window, cx))).detach_and_log_err(cx);
    });
    // The windows are gone; the database closes the quit started finish before tokio stops.
    comun::wait_on_exit(&exit_runtime, std::time::Duration::from_secs(10));
}
