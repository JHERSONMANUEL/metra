//! Updates without reinstalling. A channel is the address of a small JSON file that says which
//! version is the latest and where its program is:
//!
//! ```json
//! { "version": "0.2.0", "url": "https://…/metra-0.2.0.exe", "sha256": "…", "notes": "…" }
//! ```
//!
//! `check` reads it; `install` downloads the program, verifies its SHA-256 and puts it in place
//! of the running one (Windows lets a running program be renamed, not overwritten): the new
//! version starts with the next run, and `clean_previous` removes the old file then. The channel
//! is saved in `update.json` next to `config.json`, or comes built in from `METRA_UPDATE_URL`.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rust_i18n::t;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The version this program is.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Public GitHub repository and release endpoints.
pub const REPOSITORY_URL: &str = "https://github.com/JHERSONMANUEL/metra";
pub const RELEASES_URL: &str = "https://github.com/JHERSONMANUEL/metra/releases";
pub const ISSUES_URL: &str = "https://github.com/JHERSONMANUEL/metra/issues";
pub const DEFAULT_CHANNEL: &str = "https://github.com/JHERSONMANUEL/metra/releases/latest/download/latest.json";

/// What a channel says about the latest version.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Default, Deserialize, Serialize)]
struct Settings {
    channel: Option<String>,
}

fn settings_path() -> PathBuf {
    crate::comun::config::config_path().with_file_name("update.json")
}

/// The saved channel, else the one built in (`METRA_UPDATE_URL` when compiling), else the
/// official GitHub Releases manifest.
pub fn channel() -> Option<String> {
    std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Settings>(raw.trim_start_matches('\u{feff}')).ok())
        .and_then(|settings| settings.channel)
        .or_else(|| option_env!("METRA_UPDATE_URL").map(str::to_owned))
        .or_else(|| Some(DEFAULT_CHANNEL.to_owned()))
        .filter(|channel| !channel.trim().is_empty())
}

pub fn save_channel(channel: &str) -> Result<(), String> {
    let path = settings_path();
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        let settings = Settings { channel: Some(channel.trim().to_owned()) };
        crate::comun::write_whole(&path, serde_json::to_string_pretty(&settings).unwrap_or_default())
    });
    written.map_err(|error| t!("update.not_written", path = path.display(), error = error).to_string())
}

/// The latest release of `channel` when it is newer than this program; `None` when up to date.
pub async fn check(channel: &str) -> Result<Option<Release>, String> {
    let channel = channel.trim();
    secure(channel)?;
    let unreachable = |error: reqwest::Error| t!("update.unreachable", url = channel, error = error).to_string();
    let response = client(Duration::from_secs(30), is_local(channel))?.get(channel).send().await.and_then(reqwest::Response::error_for_status).map_err(unreachable)?;
    let body = limited(response, MANIFEST_LIMIT, channel).await?;
    let release = manifest(&body)?;
    Ok(newer(&release.version, CURRENT)?.then_some(release))
}

/// Downloads `release`, verifies it and puts it in place of the running program.
pub async fn install(release: &Release) -> Result<(), String> {
    secure(&release.url)?;
    let failed = |error: reqwest::Error| t!("update.download_failed", url = release.url, error = error).to_string();
    let response = client(Duration::from_secs(30 * 60), is_local(&release.url))?.get(&release.url).send().await.and_then(reqwest::Response::error_for_status).map_err(failed)?;
    let bytes = limited(response, PROGRAM_LIMIT, &release.url).await?;
    verify(&bytes, &release.sha256)?;
    let program = running_program()?;
    let fresh = sibling(&program, "new");
    // Flushed to disk before the swap: a power cut never leaves an empty program in its place.
    let written = match tokio::fs::write(&fresh, &bytes).await {
        Ok(()) => match tokio::fs::OpenOptions::new().write(true).open(&fresh).await {
            Ok(file) => file.sync_all().await,
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    if let Err(error) = written {
        // A half-written copy (a full disk) is not left behind.
        let _ = tokio::fs::remove_file(&fresh).await;
        return Err(t!("update.not_written", path = fresh.display(), error = error).to_string());
    }
    drop(bytes);
    replace(&program, &fresh)
}

/// The manifest is a few lines; the program, some tens of MB. A server sending more is not a
/// Metra channel, and is cut before it fills the memory.
const MANIFEST_LIMIT: usize = 1024 * 1024;
const PROGRAM_LIMIT: usize = 512 * 1024 * 1024;

/// The body of `response`, read in chunks up to `limit` bytes.
async fn limited(mut response: reqwest::Response, limit: usize, url: &str) -> Result<Vec<u8>, String> {
    let too_large = || t!("update.too_large", url = url, limit = limit / (1024 * 1024)).to_string();
    if response.content_length().is_some_and(|length| length > limit as u64) {
        return Err(too_large());
    }
    let mut body = Vec::with_capacity(response.content_length().map_or(0, |length| length as usize));
    while let Some(chunk) = response.chunk().await.map_err(|error| t!("update.unreachable", url = url, error = error).to_string())? {
        if body.len() + chunk.len() > limit {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Starts the program again (the new version, after `install`); the caller then quits.
pub fn restart() -> Result<(), String> {
    let program = running_program()?;
    std::process::Command::new(program).spawn().map(drop).map_err(|error| t!("update.restart_failed", error = error).to_string())
}

/// Removes the program an update left behind. Called when Metra starts.
pub fn clean_previous() {
    if let Ok(program) = running_program() {
        let _ = std::fs::remove_file(sibling(&program, "old"));
        // A `.new` another Metra open now may be writing is left alone: only a stale one goes.
        let fresh = sibling(&program, "new");
        let stale = std::fs::metadata(&fresh).and_then(|meta| meta.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > Duration::from_secs(60 * 60)));
        if stale {
            let _ = std::fs::remove_file(fresh);
        }
    }
}

fn client(timeout: Duration, local: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .user_agent(concat!("Metra/", env!("CARGO_PKG_VERSION")))
        // Every hop is held to what the first URL is: a redirect to plain http would hand both the
        // program and its hash to anyone on the way.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if secure(attempt.url().as_str()).is_err() {
                attempt.error("redirect to an insecure address")
            } else {
                attempt.follow()
            }
        }));
    if local {
        // Loopback traffic stays on this machine rather than going out through any system HTTP proxy.
        builder = builder.no_proxy();
    }
    builder.build().map_err(|error| t!("update.unreachable", url = "", error = error).to_string())
}

fn is_local(url: &str) -> bool {
    // The whole host must be local: after it only a numeric port, never `@` (in
    // `http://localhost:80@evil` the host is `evil`).
    ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|prefix| {
        url.strip_prefix(prefix).is_some_and(|rest| {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            authority.is_empty() || authority.strip_prefix(':').is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        })
    })
}

/// Plain `http` lets anyone on the way swap both the program and its hash: only this machine
/// (a test, a channel served locally) may use it.
fn secure(url: &str) -> Result<(), String> {
    match url.starts_with("https://") || is_local(url) {
        true => Ok(()),
        false => Err(t!("update.not_https").to_string()),
    }
}

fn manifest(body: &[u8]) -> Result<Release, String> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    let release: Release = serde_json::from_slice(body).map_err(|error| t!("update.bad_manifest", error = error).to_string())?;
    let hash = release.sha256.trim();
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(t!("update.bad_manifest", error = "sha256").to_string());
    }
    Ok(release)
}

/// `1.2.3` as numbers; a leading `v` and a `-beta`-like suffix are ignored.
fn parse_version(version: &str) -> Result<[u64; 3], String> {
    let bad = || t!("update.bad_version", version = version).to_string();
    let core = version.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or_default();
    let mut parts = [0; 3];
    let mut count = 0;
    for (slot, part) in parts.iter_mut().zip(core.split('.')) {
        *slot = part.parse().map_err(|_| bad())?;
        count += 1;
    }
    match count == core.split('.').count() && count > 0 {
        true => Ok(parts),
        false => Err(bad()),
    }
}

fn newer(candidate: &str, current: &str) -> Result<bool, String> {
    Ok(parse_version(candidate)? > parse_version(current)?)
}

fn verify(bytes: &[u8], expected: &str) -> Result<(), String> {
    let digest = Sha256::digest(bytes);
    let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    match actual.eq_ignore_ascii_case(expected.trim()) {
        true => Ok(()),
        false => Err(t!("update.hash_mismatch").to_string()),
    }
}

fn running_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|error| t!("update.no_program", error = error).to_string())
}

/// `metra.exe` → `metra.exe.new` / `metra.exe.old`: next to it, so a rename never crosses drives.
fn sibling(program: &Path, extension: &str) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(".");
    name.push(extension);
    PathBuf::from(name)
}

/// Moves `program` aside and `fresh` into its place; if the second step fails, the first is undone.
fn replace(program: &Path, fresh: &Path) -> Result<(), String> {
    let old = sibling(program, "old");
    let not_written = |error: std::io::Error| t!("update.not_written", path = program.display(), error = error).to_string();
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old).map_err(not_written)?;
    if let Err(error) = std::fs::rename(fresh, program) {
        let _ = std::fs::rename(&old, program);
        let _ = std::fs::remove_file(fresh);
        return Err(not_written(error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.10.0", "0.9.9").unwrap());
        assert!(newer("v1.0.0", "0.99.0").unwrap());
        assert!(newer("0.1.1", "0.1").unwrap());
        assert!(!newer("0.1.0", "0.1.0").unwrap());
        assert!(!newer("0.1.0-beta", "0.1.0").unwrap());
        assert!(!newer("0.0.9", "0.1.0").unwrap());
        assert!(newer("0.1.x", "0.1.0").is_err());
        assert!(newer("", "0.1.0").is_err());
        assert!(newer("1.2.3.4", "0.1.0").is_err());
    }

    #[test]
    fn only_https_or_this_machine() {
        assert!(secure("https://metra.example/latest.json").is_ok());
        assert!(secure("http://127.0.0.1:8080/latest.json").is_ok());
        assert!(secure("http://localhost/latest.json").is_ok());
        assert!(secure("http://metra.example/latest.json").is_err());
        assert!(secure("http://localhost.attacker.example/x").is_err());
        assert!(secure("http://localhost:80@attacker.example/x").is_err());
        assert!(secure("ftp://metra.example/x").is_err());
    }

    #[test]
    fn a_manifest_needs_a_real_hash() {
        let good = format!(r#"{{"version":"0.2.0","url":"https://x/metra.exe","sha256":"{HELLO_SHA}"}}"#);
        let release = manifest(good.as_bytes()).unwrap();
        assert_eq!((release.version.as_str(), release.notes.as_str()), ("0.2.0", ""));
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(good.as_bytes());
        assert_eq!(manifest(&with_bom).unwrap().version, "0.2.0");
        assert!(manifest(br#"{"version":"0.2.0","url":"https://x/metra.exe","sha256":"abc"}"#).is_err());
        assert!(manifest(b"<html>not found</html>").is_err());
    }

    #[test]
    fn the_download_must_match_its_hash() {
        assert!(verify(b"hello", HELLO_SHA).is_ok());
        assert!(verify(b"hello", &HELLO_SHA.to_uppercase()).is_ok());
        assert!(verify(b"hellO", HELLO_SHA).is_err());
    }

    #[test]
    fn replacing_keeps_the_old_program_aside() {
        let folder = crate::comun::test_path("update_replace");
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("metra.exe");
        let fresh = sibling(&program, "new");
        std::fs::write(&program, "v1").unwrap();
        std::fs::write(&fresh, "v2").unwrap();
        replace(&program, &fresh).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(sibling(&program, "old")).unwrap(), "v1");
        assert!(!fresh.exists());
        // Without a new file nothing changes: the program is put back.
        assert!(replace(&program, &fresh).is_err());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "v2");
    }

    /// Serves `body` once over HTTP on this machine and gives back its address.
    async fn serve_once(body: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        format!("http://{address}/latest.json")
    }

    #[tokio::test]
    async fn the_channel_says_when_there_is_something_newer() {
        let release = |version: &str| format!(r#"{{"version":"{version}","url":"https://x/metra.exe","sha256":"{HELLO_SHA}","notes":"Más rápido"}}"#);
        let found = check(&serve_once(release("9999.0.0")).await).await.unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("9999.0.0", "Más rápido"));
        assert_eq!(check(&serve_once(release(CURRENT)).await).await.unwrap(), None);
        assert!(check("http://metra.example/latest.json").await.is_err());
    }
}
