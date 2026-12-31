//! Local AI CLIs (`claude`, `gemini`, `codex`) using the user's own account login (no API key):
//! found and executed here by the app. The core only builds the request and parses the answer.

use std::path::{Path, PathBuf};

use metra_ia::{ClaudeCode, ClaudeCodeCall, ClaudeCodeOutput, CliKind, cli_drops};

fn exe_names(kind: CliKind) -> &'static [&'static str] {
    match (kind, cfg!(windows)) {
        (CliKind::Claude, true) => &["claude.exe", "claude.cmd"],
        (CliKind::Claude, false) => &["claude"],
        (CliKind::Gemini, true) => &["gemini.exe", "gemini.cmd"],
        (CliKind::Gemini, false) => &["gemini"],
        (CliKind::Codex, true) => &["codex.exe", "codex.cmd"],
        (CliKind::Codex, false) => &["codex"],
    }
}

/// Local CLI for `kind` at `path` (Settings → IA) or auto-discovered on PATH / npm / `~/.local/bin`.
/// Accepts either an executable file or a directory containing it, falling back to auto-discovery.
pub(crate) fn local_cli(kind: CliKind, path: Option<PathBuf>) -> Option<ClaudeCode> {
    let program = path
        .and_then(|p| {
            if p.is_file() {
                Some(p)
            } else if p.is_dir() {
                let names = exe_names(kind);
                [p.clone(), p.join("bin")]
                    .into_iter()
                    .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
                    .find(|candidate| candidate.is_file())
            } else {
                None
            }
        })
        .or_else(|| find(kind))?;
    Some(ClaudeCode { program, run: start })
}

fn start(program: &Path, call: ClaudeCodeCall) -> std::pin::Pin<Box<dyn Future<Output = Result<ClaudeCodeOutput, String>> + Send>> {
    Box::pin(run(program.to_path_buf(), call))
}

/// Finds `claude`, `gemini`, or `codex` installed on this computer via env override, `PATH`,
/// `~/.local/bin`, or Windows `%APPDATA%\npm`.
pub(crate) fn find(kind: CliKind) -> Option<PathBuf> {
    let env_var = match kind {
        CliKind::Claude => "METRA_CLAUDE_PATH",
        CliKind::Gemini => "METRA_GEMINI_PATH",
        CliKind::Codex => "METRA_CODEX_PATH",
    };
    if let Some(path) = std::env::var_os(env_var).map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let names = exe_names(kind);
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        folders.push(PathBuf::from(home).join(".local").join("bin"));
    }
    // npm's global folder, in case Metra started before the PATH that includes it.
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        folders.push(PathBuf::from(appdata).join("npm"));
    }
    folders.iter().flat_map(|folder| names.iter().map(move |name| folder.join(name))).find(|path| path.is_file())
}

/// One request: runs in an isolated empty temp directory, cleans up any temporary prompt/schema/output files.
async fn run(program: PathBuf, call: ClaudeCodeCall) -> Result<ClaudeCodeOutput, String> {
    let folder = std::env::temp_dir().join("metra_ai_cli");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let system_file = (call.kind == CliKind::Claude).then(|| folder.join(format!("{}.system.txt", call.name)));
    if let Some(sf) = &system_file {
        std::fs::write(sf, &call.system).map_err(|e| e.to_string())?;
    }
    let schema_file = call.schema.as_deref().map(|json| {
        let p = folder.join(format!("{}.schema.json", call.name));
        (p, json.to_owned())
    });
    if let Some((sf, json)) = &schema_file {
        std::fs::write(sf, json).map_err(|e| e.to_string())?;
    }
    let output_file = (call.kind == CliKind::Codex).then(|| folder.join(format!("{}.out.txt", call.name)));

    let result = spawn(
        &program,
        &folder,
        system_file.as_deref(),
        schema_file.as_ref().map(|(p, _)| p.as_path()),
        output_file.as_deref(),
        call,
    )
    .await;

    let final_output = match (result, &output_file) {
        (Ok(mut out), Some(out_path)) => {
            if let Ok(bytes) = std::fs::read(out_path)
                && !bytes.is_empty()
            {
                out.stdout = bytes;
            }
            Ok(out)
        }
        (other, _) => other,
    };

    if let Some(sf) = system_file {
        let _ = std::fs::remove_file(sf);
    }
    if let Some((sf, _)) = schema_file {
        let _ = std::fs::remove_file(sf);
    }
    if let Some(of) = output_file {
        let _ = std::fs::remove_file(of);
    }
    final_output
}

async fn spawn(
    program: &Path,
    folder: &Path,
    system_file: Option<&Path>,
    schema_file: Option<&Path>,
    output_file: Option<&Path>,
    call: ClaudeCodeCall,
) -> Result<ClaudeCodeOutput, String> {
    use tokio::io::AsyncWriteExt;
    let mut command = tokio::process::Command::new(program);
    command.current_dir(folder);
    if let Some(sf) = system_file {
        command.arg("--system-prompt-file").arg(sf);
    }
    for arg in &call.args {
        // A `.cmd` shim goes through cmd.exe, where `%` would be expanded.
        if cfg!(windows) && arg.contains('%') {
            command.arg(arg.replace('%', " por ciento"))
        } else {
            command.arg(arg)
        };
    }
    if let Some(sf) = schema_file {
        command.arg("--output-schema").arg(sf);
    }
    if let Some(of) = output_file {
        command.arg("-o").arg(of).arg("-");
    }
    command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    for (name, _) in std::env::vars_os() {
        if cli_drops(call.kind, &name.to_string_lossy()) {
            command.env_remove(&name);
        }
    }
    command.env("NO_COLOR", "1");
    if call.kind == CliKind::Gemini {
        command.env("GEMINI_CLI_TRUST_WORKSPACE", "true");
    }
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();
    let stdin = child.stdin.take();
    // The prompt and the answer under one limit: a `claude` that never reads its input can't
    // hold the write forever. The child is killed when this gives up (`kill_on_drop`).
    let prompt = call.prompt;
    let answer = async move {
        if let Some(mut stdin) = stdin {
            // A `claude` that ends before reading (bad login, bad flag) closes the pipe: its own
            // message, on stderr, says why; the write's broken pipe would hide it.
            let _ = stdin.write_all(prompt.as_bytes()).await;
        }
        child.wait_with_output().await
    };
    match tokio::time::timeout(call.limit, answer).await {
        Ok(output) => output.map(|output| ClaudeCodeOutput { stdout: output.stdout, stderr: output.stderr }).map_err(|e| e.to_string()),
        Err(_) => {
            end_tree(pid).await;
            Err(format!("sin respuesta en {} s", call.limit.as_secs()))
        }
    }
}

/// No console window flashing over Metra.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A `claude` that gave no answer in time ends with what it started: through the npm shim the
/// child is `cmd.exe`, and `kill_on_drop` alone would leave `node` (and its searches) running.
async fn end_tree(pid: Option<u32>) {
    #[cfg(windows)]
    if let Some(pid) = pid {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
    }
    #[cfg(not(windows))]
    let _ = pid;
}
