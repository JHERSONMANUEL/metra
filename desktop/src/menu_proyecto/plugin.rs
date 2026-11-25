//! BIX Conversiones as BIX's plugin (`bix_plugin`): BIX only starts it and trades
//! projects with it over a pipe. All the heavy part (Delphin, SQLite, converting, reading and
//! writing files) runs in the plugin's own process, which closes once its task is done and so
//! gives everything it used back. BIX keeps nothing of it: one thread that talks while it is
//! open, then waits for it to end (no process is left behind) and is gone.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};

use bix_plugin::{self as plugin, Tag, Task};
use bix_core::conexion::Expiry;
use gpui_kit::*;
use rust_i18n::t;

use crate::{
    comun::errores::SessionError,
    conexion::server::ServerSession,
    inicio::{Command, Home},
};

/// `bix_conversiones.exe` beside BIX's own program, looked for once: the side bar asks on
/// every frame.
pub(crate) fn converter() -> Option<&'static Path> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let path = std::env::current_exe().ok()?.with_file_name(format!("bix_conversiones{}", std::env::consts::EXE_SUFFIX));
        path.is_file().then_some(path)
    })
    .as_deref()
}

/// How a plugin's task ended.
enum Ended {
    /// Projects brought in, and why it stopped early, if it did.
    Imported(usize, Option<String>),
    /// What the plugin says it did (an export).
    Said(String),
    /// Closed before finishing: nothing happened.
    Closed,
}

impl Home {
    /// Starts BIX Conversiones for `task`; one at a time.
    pub(crate) fn open_plugin(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.plugin_open || self.busy {
            return;
        }
        let (Some(path), Some(session)) = (converter(), self.session.clone()) else {
            return;
        };
        // On a database; bringing projects in, only who may manage them.
        if session.database.is_none() || (task == Task::Import && !session.may_manage_projects()) {
            return;
        }
        let started = Process::new(path).args([plugin::ARG, task.as_str()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = match started {
            Ok(child) => child,
            Err(error) => {
                tracing::warn!("plugin not started: {error}");
                self.error = true;
                self.message = t!("plugin.failed", error = error.to_string()).into();
                cx.notify();
                return;
            }
        };
        self.plugin_open = true;
        self.error = false;
        self.message = t!("plugin.open").into();
        cx.notify();
        let runtime = self.runtime.clone();
        let mut session = session;
        let (send, receive) = tokio::sync::oneshot::channel();
        // Blocking pipe reads, on a thread of their own: neither the UI nor the runtime waits.
        std::thread::spawn(move || {
            let ended = match task {
                Task::Import => import(&mut child, &mut session, &runtime),
                Task::Export => export(&mut child, &session, &runtime),
            };
            // Its input closed, it ends if it has not; then it is waited for, never left behind.
            drop(child.stdin.take());
            let _ = child.wait();
            let _ = send.send(ended);
        });
        cx.spawn(async move |this, cx| {
            let ended = receive.await.unwrap_or(Ok(Ended::Closed));
            let _ = this.update(cx, |state, cx| {
                state.plugin_open = false;
                match ended {
                    Ok(Ended::Imported(0, None)) => {
                        state.message = t!("plugin.closed").into();
                        cx.notify();
                    }
                    Ok(Ended::Imported(count, stopped)) => state.execute(Command::Imported(count, stopped), cx),
                    Ok(Ended::Said(said)) => {
                        state.message = said.into();
                        cx.notify();
                    }
                    Ok(Ended::Closed) => {
                        state.message = t!("plugin.closed").into();
                        cx.notify();
                    }
                    Err(error) => {
                        tracing::warn!("plugin: {error}");
                        state.error = true;
                        state.message = t!("plugin.failed", error = error).into();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

/// Imports each project the plugin sends as it comes (one in memory at a time), until its
/// `Done`. A session the server ended signs in again and that one project is tried once more;
/// any other failure stops there, with the ones before it kept.
fn import(child: &mut Child, session: &mut ServerSession, runtime: &tokio::runtime::Runtime) -> Result<Ended, String> {
    let mut out = BufReader::new(child.stdout.take().ok_or("no output")?);
    let mut count = 0;
    loop {
        match plugin::read(&mut out) {
            Ok(Some((Tag::Project, bytes))) => {
                let done = runtime.block_on(async {
                    match session.import_project(&bytes).await {
                        Err(error) if error.expired() && session.renew().await => session.import_project(&bytes).await,
                        done => done,
                    }
                });
                match done {
                    Ok(_) => count += 1,
                    Err(error) => return Ok(Ended::Imported(count, Some(error.to_string()))),
                }
            }
            Ok(Some((Tag::Done, _))) => return Ok(Ended::Imported(count, None)),
            Ok(Some(_)) => {}
            // Closed by the user: what came in stays.
            Ok(None) if count > 0 => return Ok(Ended::Imported(count, None)),
            Ok(None) => return Ok(Ended::Closed),
            Err(error) => return Ok(Ended::Imported(count, Some(error.to_string()))),
        }
    }
}

/// Offers the projects this session sees, then sends the ones chosen, read one at a time.
fn export(child: &mut Child, session: &ServerSession, runtime: &tokio::runtime::Runtime) -> Result<Ended, String> {
    let mut input = child.stdin.take().ok_or("no input")?;
    let mut out = BufReader::new(child.stdout.take().ok_or("no output")?);
    let names = runtime.block_on(session.renewing(|| async { session.project_list().await.map_err(SessionError::from) })).map_err(|error| error.to_string())?;
    if !send(&mut input, Tag::Names, &plugin::names(&names))? {
        return Ok(Ended::Closed);
    }
    let wanted = loop {
        match plugin::read(&mut out).map_err(|error| error.to_string())? {
            Some((Tag::Wanted, payload)) => break plugin::parse_names(&payload),
            Some(_) => {}
            None => return Ok(Ended::Closed),
        }
    };
    for name in &wanted {
        let bytes = runtime.block_on(session.renewing(|| async { session.export_project(name).await.map_err(SessionError::from) })).map_err(|error| error.to_string())?;
        if !send(&mut input, Tag::Project, &bytes)? {
            return Ok(Ended::Closed);
        }
    }
    if !send(&mut input, Tag::Done, &[])? {
        return Ok(Ended::Closed);
    }
    loop {
        match plugin::read(&mut out).map_err(|error| error.to_string())? {
            Some((Tag::Done, said)) => return Ok(Ended::Said(String::from_utf8_lossy(&said).into_owned())),
            Some(_) => {}
            None => return Ok(Ended::Closed),
        }
    }
}

/// One frame to the plugin; false when it already closed.
fn send(input: &mut ChildStdin, tag: Tag, payload: &[u8]) -> Result<bool, String> {
    match plugin::write(input, tag, payload) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}
