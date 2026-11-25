//! The local `claude` program (Claude Code with the user's own login): found and run here, by the
//! app. The core only builds the request and reads the answer, so it builds for any platform.

use std::path::{Path, PathBuf};

use metra_ia::{ClaudeCode, ClaudeCodeCall, ClaudeCodeOutput, claude_code_drops};

/// Claude Code at `path` (Settings → IA) or, without one, where it is installed.
pub(crate) fn claude_code(path: Option<PathBuf>) -> Option<ClaudeCode> {
    let program = match path {
        Some(path) => path.is_file().then_some(path)?,
        None => find()?,
    };
    Some(ClaudeCode { program, run: start })
}

fn start(program: &Path, call: ClaudeCodeCall) -> std::pin::Pin<Box<dyn Future<Output = Result<ClaudeCodeOutput, String>> + Send>> {
    Box::pin(run(program.to_path_buf(), call))
}

/// `claude` as installed on this computer: `METRA_CLAUDE_PATH`, then the PATH (`claude.exe` or
/// the npm `claude.cmd`), then the native installer's folder.
fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("METRA_CLAUDE_PATH").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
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

/// One request: in an empty folder of its own, the system prompt in a file of its own (removed
/// after), the prompt on stdin, at most `call.limit`.
async fn run(program: PathBuf, call: ClaudeCodeCall) -> Result<ClaudeCodeOutput, String> {
    let folder = std::env::temp_dir().join("metra_claude");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let system_file = folder.join(format!("{}.system.txt", call.name));
    std::fs::write(&system_file, &call.system).map_err(|e| e.to_string())?;
    let output = spawn(&program, &folder, &system_file, call).await;
    let _ = std::fs::remove_file(&system_file);
    output
}

async fn spawn(program: &Path, folder: &Path, system_file: &Path, call: ClaudeCodeCall) -> Result<ClaudeCodeOutput, String> {
    use tokio::io::AsyncWriteExt;
    let mut command = tokio::process::Command::new(program);
    command.current_dir(folder).arg("--system-prompt-file").arg(system_file);
    for arg in &call.args {
        // A `claude.cmd` shim goes through cmd.exe, where `%` would be expanded.
        if cfg!(windows) && arg.contains('%') {
            command.arg(arg.replace('%', " por ciento"))
        } else {
            command.arg(arg)
        };
    }
    command.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    for (name, _) in std::env::vars_os() {
        if claude_code_drops(&name.to_string_lossy()) {
            command.env_remove(&name);
        }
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
