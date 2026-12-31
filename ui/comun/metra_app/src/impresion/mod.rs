//! Native in-process report export and live preview powered by [`metra_impresion_core`]:
//! - **Vista previa directa**: clicking any report opens the real-time HTML5 preview immediately
//!   (capped to ~3–4 pages so large reports never bloat browser RAM), served from a zero-idle-CPU
//!   in-memory loopback bridge (`127.0.0.1:0`, zero temp files or `.json` files on disk).
//! - **Guardar PDF (`krilla`)**: any paper/orientation/margins/text tweaks made in the preview are
//!   ephemeral (used for that document only, never mutating defaults) and passed as JSON to Metra,
//!   which opens the native Save dialog, renders the 100% complete vector PDF via `krilla`, saves
//!   it, opens it automatically, and trims working-set memory.
//! - **Exportar Excel (`.xlsx`)**: shared `export_report_xlsx` & `export_table_xlsx` reuse the
//!   exact same [`PrintJob`] builders with zero duplicated code.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU16, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use gpui_kit::*;
use metra_documento::{Document, Margins, PageSetup, Paper, PrintSettings, ReportStyle};

/// Makes the report for the settings chosen. Owns what it shows (the data as it was when
/// Print/Export was clicked), so it builds off the UI thread.
pub type Builder = Arc<dyn Fn(&PrintSettings) -> Document + Send + Sync>;

/// Optional multi-sheet Excel tabs builder (used by multi-part reports like Metrados).
pub type TabsBuilder = Arc<dyn Fn(&PrintSettings) -> Vec<(String, Document)> + Send + Sync>;

/// Built report closures produced once the database read completes.
pub struct BuiltReport {
    pub doc: Builder,
    pub excel_tabs: Option<TabsBuilder>,
}

/// What Print/PDF and Excel export share — one single job definition for zero code duplication.
pub struct PrintJob {
    /// The report's name, shown in the preview title and Excel sheet name.
    pub name: String,
    /// Suggested file name without extension (e.g. `Presupuesto`).
    pub file: String,
    /// Wide report (Gastos Generales, Fórmula Polinómica, Acero, Cronograma): defaults to A4 landscape.
    pub wide: bool,
    /// The builder (and optional Excel tabs), once the database read finishes.
    pub build: Task<Result<BuiltReport, String>>,
}

/// Fixed clean default settings for a report: A4, normal margins, 9 pt text, vertical or horizontal.
fn default_settings(wide: bool) -> PrintSettings {
    PrintSettings {
        page: PageSetup {
            paper: Paper::A4,
            landscape: wide,
            margins: Margins::Normal,
            text_pt: PageSetup::TEXT_PT,
            scale: 100,
        },
        printer: None,
        copies: 1,
    }
}

/// Opens the live HTML preview directly (no intermediate config dialog), connected to Metra's
/// in-memory `krilla` PDF save bridge. If the local loopback bridge cannot bind or open, falls
/// back gracefully to saving the PDF directly with `krilla` using the default settings.
pub fn open_print(job: PrintJob, _window: &mut Window, cx: &mut App) {
    let PrintJob { file, wide, build, .. } = job;
    cx.spawn(async move |cx| {
        let built = match build.await {
            Ok(built) => Arc::new(built),
            Err(error) => {
                tracing::warn!("report build aborted: {error}");
                return;
            }
        };
        let settings = default_settings(wide);
        let (save_tx, mut save_rx) = tokio::sync::mpsc::unbounded_channel::<SaveRequest>();
        let server_report = built.clone();
        let server_settings = settings.clone();
        let res = cx
            .background_spawn(async move {
                let url = start_preview_server(server_report, server_settings, save_tx)?;
                if let Err(err) = open_url_in_os(&url) {
                    stop_preview_server();
                    return Err(err);
                }
                metra_ui::files::trim_working_set();
                Ok::<_, String>(url)
            })
            .await;
        if let Err(error) = res {
            tracing::warn!("preview unavailable ({error}); falling back to direct krilla PDF save");
            let _ = save_pdf_with_prompt(built, settings, file, cx).await;
            return;
        }
        // Serve save requests from the preview window on the GPUI foreground thread until the
        // preview closes or is replaced (dropping `save_tx` ends this loop with zero leaks).
        while let Some(req) = save_rx.recv().await {
            let outcome = save_pdf_with_prompt(built.clone(), req.settings, file.clone(), cx).await;
            let _ = req.reply.send(outcome);
        }
        drop(built);
        metra_ui::files::trim_working_set();
        metra_ui::files::trim_os_working_set();
    })
    .detach();
}

/// Prompts for destination, renders the 100% complete vector PDF with `krilla`, saves it, opens it
/// automatically, and trims working-set memory.
async fn save_pdf_with_prompt(report: Arc<BuiltReport>, settings: PrintSettings, file: String, cx: &mut AsyncApp) -> SaveOutcome {
    let suggested = format!("{file}.pdf");
    let prompt = cx.update(|cx| {
        // Bring Metra to the foreground so the native Save dialog appears in front of Edge.
        cx.activate(true);
        cx.prompt_for_new_path(&crate::documents_folder(), Some(&suggested))
    });
    let picked = prompt.await.ok().and_then(Result::ok).flatten();
    let Some(mut path) = picked else {
        return SaveOutcome::Cancelled;
    };
    if path.extension().is_none() {
        path.set_extension("pdf");
    }
    let res = cx
        .background_spawn(async move {
            let mut doc = (report.doc)(&settings);
            doc.style = ReportStyle::default();
            let bytes = metra_impresion_core::pdf::pdf(&doc).map_err(|e| e.to_string())?;
            crate::write_whole(&path, bytes).map_err(|e| e.to_string())?;
            open_in_os(&path)?;
            metra_ui::files::trim_working_set();
            Ok::<_, String>(())
        })
        .await;
    match res {
        Ok(()) => SaveOutcome::Saved,
        Err(err) => {
            tracing::warn!("krilla pdf save failed: {err}");
            SaveOutcome::Failed
        }
    }
}

/// Exports any [`PrintJob`] directly to a formatted Excel (`.xlsx`) file using the exact same
/// report builder (single-sheet or multi-tab), off the UI thread.
pub fn export_report_xlsx(job: PrintJob, cx: &mut App) {
    let PrintJob { name, file, wide, build } = job;
    let settings = default_settings(wide);
    let suggested = format!("{file}.xlsx");
    let prompt = cx.prompt_for_new_path(&crate::documents_folder(), Some(&suggested));
    cx.spawn(async move |cx| {
        let picked = prompt.await.ok().and_then(Result::ok).flatten();
        let Some(mut path) = picked else { return };
        if path.extension().is_none() {
            path.set_extension("xlsx");
        }
        let built = match build.await {
            Ok(built) => built,
            Err(error) => {
                tracing::warn!("excel export aborted: {error}");
                return;
            }
        };
        let res = cx
            .background_spawn(async move {
                let bytes = if let Some(tabs_fn) = &built.excel_tabs {
                    let tabs = tabs_fn(&settings);
                    let refs: Vec<(&str, &Document)> = tabs.iter().map(|(n, d)| (n.as_str(), d)).collect();
                    metra_impresion_core::excel::documents_xlsx(&refs).map_err(|e| e.to_string())?
                } else {
                    let doc = (built.doc)(&settings);
                    metra_impresion_core::excel::document_xlsx(&doc, &name).map_err(|e| e.to_string())?
                };
                crate::write_whole(&path, bytes).map_err(|e| e.to_string())?;
                metra_ui::files::trim_working_set();
                Ok::<_, String>(path)
            })
            .await;
        if let Err(error) = res {
            tracing::warn!("excel export failed: {error}");
        }
    })
    .detach();
}

/// Writes a plain `.xlsx` table (templates, catalogs) directly in-process via `rust_xlsxwriter`.
pub fn export_table_xlsx(sheet: &metra_documento::excel::Sheet, out: &Path) -> Result<(), String> {
    let bytes = metra_impresion_core::excel::to_xlsx(sheet).map_err(|e| e.to_string())?;
    crate::write_whole(out, bytes).map_err(|e| e.to_string())?;
    metra_ui::files::trim_working_set();
    Ok(())
}

/// Opens a local file in the OS default viewer.
fn open_in_os(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn().map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn().map_err(|e| format!("No se pudo abrir el archivo: {e}"))?;
        Ok(())
    }
}

/// Opens a loopback preview URL (prefers Edge `--app` window on Windows).
fn open_url_in_os(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        for candidate in [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ] {
            if Path::new(candidate).is_file()
                && std::process::Command::new(candidate).arg(format!("--app={url}")).spawn().is_ok()
            {
                return Ok(());
            }
        }
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("No se pudo abrir la vista previa: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn().map_err(|e| format!("No se pudo abrir la vista previa: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn().map_err(|e| format!("No se pudo abrir la vista previa: {e}"))?;
        Ok(())
    }
}

static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
static PREVIEW_PORT: AtomicU16 = AtomicU16::new(0);

/// Wakes and terminates any active preview server thread immediately, releasing all report RAM.
pub fn stop_preview_server() {
    PREVIEW_GEN.fetch_add(1, Ordering::SeqCst);
    let prev = PREVIEW_PORT.swap(0, Ordering::SeqCst);
    if prev != 0 {
        let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], prev)), Duration::from_millis(80));
    }
}

/// Reads a bounded HTTP/1.1 request (headers + full Content-Length body up to 16 KiB) safely even
/// when headers and body arrive in separate TCP segments.
fn read_http_request(stream: &mut TcpStream) -> Option<String> {
    const MAX_REQ: usize = 16 * 1024;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let mut header_end = None;
    let mut content_len = 0usize;

    while buf.len() < MAX_REQ {
        let n = match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buf.extend_from_slice(&chunk[..n]);
        if header_end.is_none()
            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let head = String::from_utf8_lossy(&buf[..pos]);
            for line in head.lines() {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse::<usize>().unwrap_or(0).min(MAX_REQ);
                }
            }
        }
        if let Some(end) = header_end
            && buf.len() >= end + content_len
        {
            break;
        }
    }
    (!buf.is_empty()).then(|| String::from_utf8_lossy(&buf).into_owned())
}

#[derive(serde::Deserialize)]
struct PreviewConfigPayload {
    paper: Option<String>,
    orient: Option<String>,
    margins: Option<String>,
    text_pt: Option<u8>,
}

/// Builds ephemeral [`PrintSettings`] from the preview toolbar's JSON payload without persisting.
fn ephemeral_settings(base: &PrintSettings, payload: &PreviewConfigPayload) -> PrintSettings {
    let mut settings = base.clone();
    if let Some(p) = payload.paper.as_deref() {
        settings.page.paper = match p {
            "A3" => Paper::A3,
            "letter" => Paper::Letter,
            "A2" => Paper::A2,
            "A1" => Paper::A1,
            _ => Paper::A4,
        };
    }
    if let Some(o) = payload.orient.as_deref() {
        settings.page.landscape = o == "landscape";
    }
    if let Some(m) = payload.margins.as_deref() {
        settings.page.margins = match m {
            "narrow" => Margins::Narrow,
            "wide" => Margins::Wide,
            _ => Margins::Normal,
        };
    }
    if let Some(pt) = payload.text_pt {
        settings.page.text_pt = pt;
    }
    settings.page = settings.page.checked();
    settings
}

fn write_http(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

enum SaveOutcome {
    Saved,
    Cancelled,
    Failed,
}

struct SaveRequest {
    settings: PrintSettings,
    reply: mpsc::SyncSender<SaveOutcome>,
}

enum ConnAction {
    Handled,
    Close,
    Save(TcpStream, PreviewConfigPayload),
}

/// Parses and serves one loopback HTTP request, returning [`ConnAction::Save`] without holding
/// the accept thread across blocking interactive Save dialogs.
fn classify_preview_conn(
    mut stream: TcpStream,
    defaults: &PrintSettings,
    preview_html: &[u8],
    save_tx: &tokio::sync::mpsc::UnboundedSender<SaveRequest>,
) -> ConnAction {
    let _ = defaults;
    let Some(req) = read_http_request(&mut stream) else { return ConnAction::Handled };
    let Some(first) = req.lines().next() else { return ConnAction::Handled };
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    if method == "GET" && (target == "/" || target.starts_with("/?")) {
        write_http(&mut stream, "200 OK", "text/html; charset=utf-8", preview_html);
        return ConnAction::Handled;
    }

    if method == "POST" && target == "/close" {
        write_http(&mut stream, "204 No Content", "text/plain", b"");
        return ConnAction::Close;
    }

    if method == "POST" && target == "/save" {
        let payload = req
            .split_once("\r\n\r\n")
            .and_then(|(_, body)| serde_json::from_str::<PreviewConfigPayload>(body.trim()).ok())
            .unwrap_or(PreviewConfigPayload { paper: None, orient: None, margins: None, text_pt: None });
        if save_tx.is_closed() {
            write_http(&mut stream, "503 Service Unavailable", "application/json", br#"{"ok":false}"#);
            return ConnAction::Handled;
        }
        return ConnAction::Save(stream, payload);
    }

    write_http(&mut stream, "404 Not Found", "text/plain", b"Not found");
    ConnAction::Handled
}

/// Spawns a lightweight loopback-only preview server (`127.0.0.1:0`, 0% idle CPU, zero disk files).
/// Immediately wakes and terminates any previous preview server so at most one snapshot lives in
/// RAM, and exits immediately when the Edge preview window closes (`/close`).
fn start_preview_server(
    report: Arc<BuiltReport>,
    defaults: PrintSettings,
    save_tx: tokio::sync::mpsc::UnboundedSender<SaveRequest>,
) -> Result<String, String> {
    let preview_html = Arc::new({
        let mut doc = (report.doc)(&defaults);
        doc.style = ReportStyle::default();
        metra_impresion_core::html::render_live(&doc, true).into_bytes()
    });
    drop(report);
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("No se pudo iniciar vista previa local: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let epoch = PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let prev_port = PREVIEW_PORT.swap(port, Ordering::SeqCst);
    if prev_port != 0 {
        let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], prev_port)), Duration::from_millis(80));
    }
    std::thread::Builder::new()
        .name("metra-preview".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if PREVIEW_GEN.load(Ordering::SeqCst) != epoch {
                    break;
                }
                let Ok(stream) = conn else { continue };
                let (mut s, payload) = match classify_preview_conn(stream, &defaults, &preview_html, &save_tx) {
                    ConnAction::Close => break,
                    ConnAction::Handled => continue,
                    ConnAction::Save(stream, payload) => (stream, payload),
                };
                // Spawn slow interactive Save dialogs on a worker thread so `/close` and
                // `stop_preview_server()` are never blocked behind a 300s `recv_timeout`.
                let save_tx = save_tx.clone();
                let defaults_save = defaults.clone();
                std::thread::spawn(move || {
                    let settings = ephemeral_settings(&defaults_save, &payload);
                    let (tx, rx) = mpsc::sync_channel::<SaveOutcome>(1);
                    if save_tx.send(SaveRequest { settings, reply: tx }).is_err() {
                        write_http(&mut s, "503 Service Unavailable", "application/json", br#"{"ok":false}"#);
                        return;
                    }
                    match rx.recv_timeout(Duration::from_secs(300)) {
                        Ok(SaveOutcome::Saved) => write_http(&mut s, "200 OK", "application/json", br#"{"ok":true}"#),
                        Ok(SaveOutcome::Cancelled) => write_http(&mut s, "200 OK", "application/json", br#"{"cancelled":true}"#),
                        Ok(SaveOutcome::Failed) => write_http(&mut s, "500 Internal Server Error", "application/json", br#"{"ok":false}"#),
                        Err(_) => write_http(&mut s, "408 Request Timeout", "application/json", br#"{"cancelled":true}"#),
                    }
                });
            }
            drop(preview_html);
            drop(save_tx);
            let _ = PREVIEW_PORT.compare_exchange(port, 0, Ordering::SeqCst, Ordering::SeqCst);
            metra_ui::files::trim_working_set();
        })
        .map_err(|e| format!("No se pudo iniciar hilo de vista previa: {e}"))?;
    Ok(format!("http://127.0.0.1:{port}/"))
}
