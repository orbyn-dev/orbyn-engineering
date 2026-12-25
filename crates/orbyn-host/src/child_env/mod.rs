//! What a spawned program inherits. Orbyn can start from places that leave their own
//! markers behind: inside a coding agent's session, or from an AppImage. Those change
//! how a child behaves without any sign, so every spawn goes through this file. Only
//! variable names are ever reported; a value is compared, never kept or logged.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::process::Command;
#[cfg(unix)]
use std::time::Duration;

mod install;
mod plan;
#[cfg(test)]
mod tests;

pub use install::{Install, npm_prefix, tool_dirs};
pub use plan::{
    EnvPlan, for_engine, for_terminal, for_tool, inherited_login, is_account_name, lookup, plan,
    prefers_saved_login, set_prefer_saved_login, url_origin,
};

/// The sentinel the login shell prints around its `PATH`, so rc-file noise can be
/// told apart from the answer.
#[cfg(unix)]
const LOGIN_PATH_SENTINEL: &str = "__ORBYN_PATH__";

/// The child runs with only what a login shell needs to start; the service's own
/// variables (tokens, `ORBYN_*` settings, keys) must not reach a person's rc files.
#[cfg(unix)]
const LOGIN_SHELL_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// A login shell that takes longer than this is killed and the answer is refused.
#[cfg(all(unix, not(test)))]
const LOGIN_PATH_TIMEOUT: Duration = Duration::from_secs(3);

/// Non-blocking cache and completion signal for the person's login-shell `PATH`.
struct LoginPathCache {
    paths: RwLock<Option<Vec<PathBuf>>>,
    ready: OnceLock<tokio::sync::watch::Sender<bool>>,
}

impl LoginPathCache {
    const fn new() -> Self {
        Self {
            paths: RwLock::new(None),
            ready: OnceLock::new(),
        }
    }

    fn ready(&self) -> &tokio::sync::watch::Sender<bool> {
        self.ready
            .get_or_init(|| tokio::sync::watch::channel(false).0)
    }

    #[cfg(any(all(unix, not(test)), test))]
    fn get(&self) -> Option<Vec<PathBuf>> {
        self.paths
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn publish(&self, paths: Option<Vec<PathBuf>>) {
        if let Some(paths) = paths {
            *self
                .paths
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(paths);
        }
        let _ = self.ready().send_replace(true);
    }

    fn subscribe(&self) -> tokio::sync::watch::Receiver<bool> {
        self.ready().subscribe()
    }
}

/// The person's login-shell `PATH`, warmed once in the background and read without blocking.
static LOGIN_PATH: LoginPathCache = LoginPathCache::new();

/// Asks the person's login shell for its `PATH` now, in the calling thread, and publishes
/// the result for later spawns without blocking callers while warming is in flight.
pub fn warm_login_path() {
    #[cfg(all(unix, not(test)))]
    {
        static WARM_ONCE: std::sync::Once = std::sync::Once::new();
        WARM_ONCE.call_once(|| {
            let paths =
                login_shell().and_then(|shell| login_shell_path(&shell, LOGIN_PATH_TIMEOUT));
            LOGIN_PATH.publish(paths);
        });
    }
    #[cfg(not(all(unix, not(test))))]
    {
        LOGIN_PATH.publish(None);
    }
}

/// Subscribes to the completion signal for [`warm_login_path`]. Starts `false` and flips
/// to `true` once login-shell warming finishes (or is skipped on Windows / test / `ORBYN_NO_LOGIN_SHELL=1`).
pub fn subscribe_login_path_ready() -> tokio::sync::watch::Receiver<bool> {
    LOGIN_PATH.subscribe()
}

/// Waits until [`warm_login_path`] has finished publishing (or immediately if already done).
pub async fn wait_login_path_ready() {
    let _ = subscribe_login_path_ready().wait_for(|&ready| ready).await;
}

/// Whether login-shell `PATH` warming produced at least one entry.
pub fn has_login_path() -> bool {
    login_path().is_some()
}

/// The cached login-shell `PATH` if already warmed; never blocks waiting for warming.
fn login_path() -> Option<Vec<PathBuf>> {
    #[cfg(all(unix, not(test)))]
    {
        LOGIN_PATH.get()
    }
    #[cfg(not(all(unix, not(test))))]
    {
        None
    }
}

/// The shell to ask: `SHELL` when it names an existing absolute file, otherwise the
/// platform's login shell. `ORBYN_NO_LOGIN_SHELL=1` skips the question entirely.
#[cfg(all(unix, not(test)))]
fn login_shell() -> Option<PathBuf> {
    if std::env::var_os("ORBYN_NO_LOGIN_SHELL").as_deref() == Some(OsStr::new("1")) {
        return None;
    }
    let chosen = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file());
    chosen.or_else(|| {
        let fallback = PathBuf::from(if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/sh"
        });
        fallback.is_file().then_some(fallback)
    })
}

/// Runs one interactive login shell with a cleared environment and reads its `PATH`
/// between the sentinels. The child is killed if it outlives `timeout`.
#[cfg(unix)]
fn login_shell_path(shell: &Path, timeout: Duration) -> Option<Vec<PathBuf>> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Instant;

    let script = format!("printf '{LOGIN_PATH_SENTINEL}%s{LOGIN_PATH_SENTINEL}' \"$PATH\"");
    let mut command = Command::new(shell);
    command
        .arg("-i")
        .arg("-l")
        .arg("-c")
        .arg(&script)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    for name in ["HOME", "USER", "LOGNAME"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.env("SHELL", shell).env("PATH", LOGIN_SHELL_PATH);
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    let bytes = receiver.recv_timeout(remaining).ok()?;
    parse_login_path(&String::from_utf8_lossy(&bytes))
}

/// The entries between the sentinel pair, without the relative ones a broken profile
/// can leave in `PATH`. No pair, or no absolute entry, means no answer.
#[cfg(unix)]
fn parse_login_path(output: &str) -> Option<Vec<PathBuf>> {
    let start = output.find(LOGIN_PATH_SENTINEL)? + LOGIN_PATH_SENTINEL.len();
    let end = output[start..].find(LOGIN_PATH_SENTINEL)? + start;
    let entries: Vec<PathBuf> = std::env::split_paths(OsStr::new(&output[start..end]))
        .filter(|entry| entry.is_absolute())
        .collect();
    (!entries.is_empty()).then_some(entries)
}

/// PATH with the person's login-shell entries and the usual install folders added
/// after what is already there. On Unix the service runs the person's login shell
/// once, interactive login (`$SHELL -ilc`), with one fixed command that contains no
/// user input; it reads back only `PATH`, runs with a cleared environment and a
/// 3 second limit, falls back silently on any failure, and can be switched off with
/// `ORBYN_NO_LOGIN_SHELL=1`. An app started from Finder, the Dock or the Start menu
/// gets a minimal PATH; the person's shell knows which of their installs comes first.
pub fn widened(path: Option<&OsStr>) -> OsString {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let dirs = DIRS.get_or_init(|| tool_dirs(&Install::from_process(), cfg!(windows)));
    let existing: Vec<PathBuf> = dirs.iter().filter(|dir| dir.is_dir()).cloned().collect();
    let login = login_path();
    widened_with(path, login.as_deref(), &existing)
}

/// The ordering rule on its own, so a test can inject the login and install folders.
fn widened_with(path: Option<&OsStr>, login: Option<&[PathBuf]>, dirs: &[PathBuf]) -> OsString {
    let mut entries: Vec<PathBuf> = path.map_or_else(Vec::new, |path| {
        std::env::split_paths(path).collect::<Vec<_>>()
    });
    for dir in login.unwrap_or_default().iter().chain(dirs) {
        if !entries.contains(dir) {
            entries.push(dir.clone());
        }
    }
    std::env::join_paths(entries).unwrap_or_else(|_| path.unwrap_or_default().to_owned())
}
