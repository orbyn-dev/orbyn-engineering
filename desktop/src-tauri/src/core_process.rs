//! Owns the `orbynd` child. Its stdin is the lifetime link: `--parent-stdin`
//! makes the service exit when this process dies, even after a crash.
mod child_owner;
mod readiness;
use child_owner::{StartupGuard, reap_after_grace};
pub(crate) use readiness::phase as startup_phase;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager};
#[derive(Deserialize)]
struct Ready {
    url: String,
    token: String,
    /// This launch's person key (docs/worker-token-isolation.md). It arrives on this line and nowhere else, so the
    /// service's file, env, argv, URL and log never hold it. Absent from a service that predates it.
    #[serde(default)]
    person_key: Option<String>,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceMessage {
    CheckAppUpdate,
    DownloadAppUpdate {
        release_id: String,
        operation: u32,
    },
    InstallAppUpdate {
        release_id: String,
        operation: u32,
    },
    ShellAction {
        action: ShellAction,
    },
    PreviewWindow {
        thread_id: String,
        tab_id: String,
    },
    ComputerOverlayDispatch {
        request_id: String,
        command: crate::computer_overlay::DesktopOverlayCommand,
    },
    ComputerOverlaySetMode {
        request_id: String,
        mode: crate::computer_overlay::OverlayMode,
    },
    Activity(Activity),
    /// Show the native image dialog; the answer names this request.
    ChooseProjectImage {
        request_id: String,
    },
    /// The service's description of a held command, for the approval dialog.
    PresenceHold {
        request_id: String,
        hold_id: String,
        thread_id: String,
        task_id: String,
        command_shown: String,
        command_sha256: String,
        worker_name: String,
        task_title: String,
        /// Absent from a service that never cut the command.
        #[serde(default)]
        truncated: bool,
    },
    /// The service recorded the person's approval.
    PresenceReady {
        request_id: String,
    },
    /// The service will not describe or record it, with its reason.
    PresenceRefused {
        request_id: String,
        code: String,
    },
    /// A Crew page check: load one loopback page in a hidden window and answer with the status
    /// its document gave and, when asked, a PNG of it.
    PageCheck {
        request_id: String,
        url: String,
        viewport: (u32, u32),
        screenshot: bool,
        allowed_ms: u64,
        /// How long to listen for console errors after load; absent from a service that does not read it.
        #[serde(default)]
        console_ms: Option<u64>,
        /// Whether to measure the page.
        #[serde(default)]
        metrics: bool,
        /// The check's own script, evaluated in the loaded page.
        #[serde(default)]
        probe: Option<String>,
    },
}
/// Running work, and whether the machine should stay awake for it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct Activity {
    pub running: u32,
    pub waiting: u32,
    /// Absent from an older service, which counted no unread threads.
    #[serde(default)]
    pub unread: u32,
    pub keep_awake: bool,
    /// Absent from an older service, which only quit directly.
    #[serde(default)]
    pub quit_confirmation: QuitConfirmation,
}
/// How `Cmd+Q` quits. Only `Direct` keeps it on the menu; otherwise the page owns
/// the key so it can see it held or pressed twice.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum QuitConfirmation {
    #[default]
    Direct,
    Hold,
    DoublePress,
    /// A newer mode this shell doesn't know keeps the menu key, so Quit still works.
    #[serde(other)]
    Unknown,
}
impl QuitConfirmation {
    /// The menu's accelerator for Quit under this mode.
    pub fn accelerator(self) -> Option<&'static str> {
        match self {
            Self::Hold | Self::DoublePress => None,
            Self::Direct | Self::Unknown => Some("Cmd+Q"),
        }
    }
}
/// The closed list in `ShellAction` on the service's side. A newer one is ignored.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ShellAction {
    ZoomIn,
    ZoomOut,
    ZoomReset,
    InstallCli,
    RemoveCli,
    OpenAccessibilitySettings,
    OpenScreenRecordingSettings,
    Quit,
    RestartService,
    ShowLog,
}

pub struct CoreProcess {
    stdin: std::sync::Mutex<ChildStdin>,
    child: Arc<std::sync::Mutex<Child>>,
    stopping: Arc<AtomicBool>,
    app_url: url::Url,
    /// Held in this process's memory only; the page gets it through the `person_key` command.
    person_key: Option<String>,
}

fn sidecar_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| format!("Cannot find the app: {error}."))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "Cannot find the app folder.".to_string())?;
    let name = if cfg!(windows) {
        "orbynd.exe"
    } else {
        "orbynd"
    };
    Ok(dir.join(name))
}

fn has_app_files(folder: &Path) -> bool {
    folder.join("ui").is_dir() && folder.join("library").is_dir()
}

fn missing_text(repo_search: bool) -> String {
    if repo_search {
        "Orbyn's app files were not found. Run npm run prepare-bundle in the desktop folder, then start the app again."
    } else {
        "Orbyn's app files are missing from this copy of the app. Install Orbyn again."
    }
    .to_string()
}

/// The staged `build/` folder above the executable, looking at the executable's own folder
/// and then its first eight parents.
fn repo_build_above(exe: &Path, has: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut folder = exe.parent();
    for _ in 0..=8 {
        let dir = folder?;
        let build = dir.join("build");
        if has(&build) {
            return Some(build);
        }
        folder = dir.parent();
    }
    None
}

/// Finds the folder holding both `ui` and `library`: the bundled resources first, then the
/// folder beside the executable (a `tauri dev` build), and, only when `repo_search` is set, a
/// staged `build/` above the executable or at `built_here`.
///
/// `has` is the only filesystem check, so the search is pure and testable. The caller passes
/// `cfg!(debug_assertions)` as `repo_search`, so a release build never looks in a repo.
fn locate(
    bundled: Option<PathBuf>,
    exe: Option<PathBuf>,
    built_here: Option<PathBuf>,
    repo_search: bool,
    has: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    if let Some(folder) = bundled
        && has(&folder)
    {
        return Ok(folder);
    }
    if let Some(folder) = exe.as_deref().and_then(Path::parent)
        && has(folder)
    {
        return Ok(folder.to_path_buf());
    }
    if repo_search {
        if let Some(folder) = exe.as_deref().and_then(|exe| repo_build_above(exe, has)) {
            return Ok(folder);
        }
        if let Some(folder) = built_here
            && has(&folder)
        {
            return Ok(folder);
        }
    }
    Err(missing_text(repo_search))
}

pub(crate) fn service_log(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app
        .path()
        .app_log_dir()
        .map_err(|error| format!("Cannot find the log folder: {error}."))?;
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Cannot make the log folder: {error}."))?;
    Ok(folder.join("orbynd.log"))
}

fn last_line(log: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const LIMIT: u64 = 64 * 1024;
    let Ok(mut file) = std::fs::File::open(log) else {
        return String::new();
    };
    if file.metadata().is_ok_and(|meta| meta.len() > LIMIT) {
        let _ = file.seek(SeekFrom::End(-(LIMIT as i64)));
    }
    let mut bytes = Vec::new();
    if file.take(LIMIT).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// What a person is told, with the service's last words if it had any. Its log lines
/// carry a timestamp and level, which mean nothing here.
fn failure_text(status: &str, said: &str) -> String {
    let said = said.rsplit("  ").next().unwrap_or(said).trim();
    if said.is_empty() {
        format!("It ended with {status}.")
    } else {
        format!("{said} ({status})")
    }
}

impl CoreProcess {
    pub fn start(
        app: &AppHandle,
        on_message: impl Fn(ServiceMessage) + Send + 'static,
        on_exit: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self, String> {
        let built_here = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../build");
        let resources = locate(
            app.path().resource_dir().ok(),
            std::env::current_exe().ok(),
            Some(built_here),
            cfg!(debug_assertions),
            &has_app_files,
        )?;
        // A file, not a pipe: the service must be able to log its own shutdown after
        // this process is gone, and a write to a dead pipe would stop it halfway.
        let log = service_log(app)?;
        let stderr = std::fs::File::create(&log)
            .map_err(|error| format!("Cannot write the service log: {error}."))?;
        let mut command = Command::new(sidecar_path()?);
        crate::child_env::for_engine(&mut command);
        command
            .args(["serve", "--parent-stdin", "--ui-dir"])
            .arg(resources.join("ui"))
            .arg("--library-bundle")
            .arg(resources.join("library"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .env("NO_COLOR", "1")
            .env("ORBYN_APP_RESOURCES_DIR", &resources);
        // The service starts its engine host from this path. With none, it keeps the Rust drivers.
        if let Some(host) = sidecar_path()?
            .parent()
            .and_then(crate::engine_host::beside)
        {
            command.env(crate::engine_host::ENV, host);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("Cannot start the local service: {error}."))?;
        let child = Arc::new(std::sync::Mutex::new(child));
        let stopping = Arc::new(AtomicBool::new(false));
        // Declared before stdin: every early return closes the parent pipe before
        // the guard starts bounded cleanup, including timeout and malformed ready.
        let mut startup = StartupGuard::new(child.clone(), stopping.clone());
        startup_phase("service-spawned");
        let stdin = child
            .lock()
            .expect("core child")
            .stdin
            .take()
            .ok_or("The service has no input pipe.")?;
        let stdout = child
            .lock()
            .expect("core child")
            .stdout
            .take()
            .ok_or("The service has no output pipe.")?;

        let (sender, receiver) = std::sync::mpsc::channel();
        let watched = child.clone();
        let stop_flag = stopping.clone();
        let watched_log = log.clone();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            let first = lines.next().and_then(Result::ok).unwrap_or_default();
            let _ = sender.send(first);
            for line in lines.by_ref().map_while(Result::ok) {
                // Unknown lines are ignored so newer services can add messages.
                if let Ok(message) = serde_json::from_str::<ServiceMessage>(&line) {
                    on_message(message);
                }
            }
            // Poll so `stop` can still take the lock and force a kill.
            let status = loop {
                match watched.lock().expect("core child").try_wait() {
                    Ok(Some(status)) => break status.to_string(),
                    Ok(None) => {}
                    Err(_) => break "unknown".to_string(),
                }
                std::thread::sleep(Duration::from_millis(200));
            };
            if !stop_flag.load(Ordering::SeqCst) {
                on_exit(failure_text(&status, &last_line(&watched_log)));
            }
        });

        let line = readiness::wait_for_ready(&receiver)
            .map_err(|_| "The local service did not start in time.".to_string())?;
        let ready: Ready = serde_json::from_str(&line)
            .map_err(|_| failure_text("no start message", &last_line(&log)))?;
        let mut app_url = url::Url::parse(&ready.url)
            .map_err(|_| "The local service sent an invalid address.".to_string())?;
        app_url.query_pairs_mut().append_pair("token", &ready.token);
        startup.disarm();
        Ok(Self {
            stdin: std::sync::Mutex::new(stdin),
            child,
            stopping,
            app_url,
            person_key: ready.person_key,
        })
    }

    /// This launch's person key, for the bundled page's `person_key` command and nothing else.
    pub fn person_key(&self) -> Option<String> {
        self.person_key.clone()
    }

    pub fn app_url(&self) -> url::Url {
        self.app_url.clone()
    }

    /// Sends one newline-delimited JSON message to the service.
    pub fn send(&self, message: &serde_json::Value) {
        if let Ok(mut stdin) = self.stdin.lock() {
            let _ = writeln!(stdin, "{message}");
            let _ = stdin.flush();
        }
    }

    /// Closing stdin asks the service to shut down cleanly and stop its engines.
    pub fn stop(self) {
        self.stopping.store(true, Ordering::SeqCst);
        drop(self.stdin);
        reap_after_grace(self.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn stage(folder: &Path) {
        std::fs::create_dir_all(folder.join("ui")).expect("the ui folder");
        std::fs::create_dir_all(folder.join("library")).expect("the library folder");
    }

    fn locate_debug(
        bundled: Option<&Path>,
        exe: Option<PathBuf>,
        built: Option<&Path>,
    ) -> Result<PathBuf, String> {
        locate(
            bundled.map(Path::to_path_buf),
            exe,
            built.map(Path::to_path_buf),
            true,
            &has_app_files,
        )
    }

    #[test]
    fn a_bundled_folder_with_both_folders_wins() {
        let bundled = TempDir::new("bundled");
        let beside = TempDir::new("beside");
        stage(bundled.path());
        stage(beside.path());
        let found = locate_debug(
            Some(bundled.path()),
            Some(beside.path().join("orbyn-engineering")),
            None,
        )
        .expect("the bundled folder");
        assert_eq!(found.as_path(), bundled.path());
    }

    #[test]
    fn a_bundled_folder_missing_library_is_skipped() {
        let bundled = TempDir::new("bundled-missing-library");
        std::fs::create_dir_all(bundled.path().join("ui")).expect("the ui folder");
        let beside = TempDir::new("beside");
        stage(beside.path());
        let found = locate_debug(
            Some(bundled.path()),
            Some(beside.path().join("orbyn-engineering")),
            None,
        )
        .expect("the folder beside the executable");
        assert_eq!(found.as_path(), beside.path());
    }

    #[test]
    fn the_folder_beside_the_executable_is_used() {
        let beside = TempDir::new("beside");
        stage(beside.path());
        let found = locate_debug(None, Some(beside.path().join("orbyn-engineering")), None)
            .expect("the folder beside the executable");
        assert_eq!(found.as_path(), beside.path());
    }

    #[test]
    fn a_staged_build_is_found_above_a_nested_target_debug() {
        let repo = TempDir::new("walk-up");
        let build = repo.path().join("build");
        stage(&build);
        let found = locate_debug(
            None,
            Some(repo.path().join("target/debug/orbyn-engineering")),
            None,
        )
        .expect("the staged build");
        assert_eq!(found.as_path(), build.as_path());
    }

    #[test]
    fn the_staged_build_search_stops_after_eight_folders_up() {
        let repo = TempDir::new("eight-levels");
        let build = repo.path().join("build");
        stage(&build);
        let eight_up = repo.path().join("a/b/c/d/e/f/g/h/orbyn-engineering");
        assert_eq!(
            locate_debug(None, Some(eight_up), None)
                .expect("a build eight folders up")
                .as_path(),
            build.as_path()
        );
        let nine_up = repo.path().join("a/b/c/d/e/f/g/h/i/orbyn-engineering");
        assert!(
            locate_debug(None, Some(nine_up), None).is_err(),
            "a build nine folders up is out of reach"
        );
    }

    #[test]
    fn a_release_build_never_uses_a_repo_folder() {
        let repo = TempDir::new("release");
        let build = repo.path().join("build");
        stage(&build);
        let exe = repo.path().join("target/debug/orbyn-engineering");
        let error = locate(None, Some(exe), Some(build), false, &has_app_files)
            .expect_err("no bundled resources");
        assert_eq!(
            error,
            "Orbyn's app files are missing from this copy of the app. Install Orbyn again."
        );
    }

    #[test]
    fn the_compiled_here_build_is_the_last_debug_candidate() {
        let elsewhere = TempDir::new("built-here-exe");
        let built_here = TempDir::new("built-here");
        stage(built_here.path());
        let found = locate_debug(
            None,
            Some(elsewhere.path().join("orbyn-engineering")),
            Some(built_here.path()),
        )
        .expect("the compiled-here build");
        assert_eq!(found.as_path(), built_here.path());
    }

    #[test]
    fn both_missing_messages_are_plain_sentences() {
        assert_eq!(
            locate(None, None, None, true, &has_app_files).expect_err("no app files"),
            "Orbyn's app files were not found. Run npm run prepare-bundle in the desktop folder, then start the app again."
        );
        assert_eq!(
            locate(None, None, None, false, &has_app_files).expect_err("no app files"),
            "Orbyn's app files are missing from this copy of the app. Install Orbyn again."
        );
    }

    #[test]
    fn a_page_check_is_read_exactly_as_the_service_writes_it() {
        // The service's line (`crates/orbyn-core/src/crew/browser.rs`, `request_line`). This
        // crate cannot import it, so the shape is pinned here.
        let line = r#"{"type":"page_check","request_id":"r1","url":"http://127.0.0.1:5173/","viewport":[1280,800],"screenshot":true,"allowed_ms":120000}"#;
        let message: ServiceMessage = serde_json::from_str(line).expect("a page check");
        assert!(matches!(
            message,
            ServiceMessage::PageCheck {
                ref request_id,
                ref url,
                viewport,
                screenshot,
                allowed_ms,
                console_ms: None,
                metrics: false,
                probe: None,
            } if request_id == "r1"
                && url == "http://127.0.0.1:5173/"
                && viewport == (1280, 800)
                && screenshot
                && allowed_ms == 120_000
        ));
    }

    #[test]
    fn a_page_check_carries_the_console_measure_and_probe_fields_when_asked() {
        let line = r#"{"type":"page_check","request_id":"r2","url":"http://127.0.0.1:5173/","viewport":[1280,800],"screenshot":false,"allowed_ms":9000,"console_ms":5000,"metrics":true,"probe":"1+1"}"#;
        let message: ServiceMessage = serde_json::from_str(line).expect("a page check");
        assert!(matches!(
            message,
            ServiceMessage::PageCheck {
                console_ms: Some(5000),
                metrics: true,
                ref probe,
                ..
            } if probe.as_deref() == Some("1+1")
        ));
    }

    #[test]
    fn the_ready_line_carries_the_person_key_only_for_a_shell() {
        let ready: Ready =
            serde_json::from_str(r#"{"url":"http://127.0.0.1:1","token":"t","person_key":"k"}"#)
                .unwrap();
        assert_eq!(ready.person_key.as_deref(), Some("k"));
        // A service that predates the key still starts the shell; the page then has no key to send.
        let older: Ready =
            serde_json::from_str(r#"{"url":"http://127.0.0.1:1","token":"t"}"#).unwrap();
        assert_eq!(older.person_key, None);
    }

    #[test]
    fn a_failure_says_what_the_service_said() {
        assert_eq!(failure_text("exit 1", ""), "It ended with exit 1.");
        assert_eq!(
            failure_text("exit 1", "Another service holds this folder."),
            "Another service holds this folder. (exit 1)"
        );
        assert_eq!(
            failure_text("exit 1", "2026-10-31T20:06:16Z  INFO orbynd: stopping"),
            "INFO orbynd: stopping (exit 1)"
        );
    }

    #[test]
    fn last_line_reads_tail_of_large_logs() {
        let dir = TempDir::new("log-tail");
        let log = dir.path().join("orbynd.log");
        let body = format!("{}\nfinal log line\n\n", "x".repeat(70 * 1024));
        std::fs::write(&log, body).expect("write log");
        assert_eq!(last_line(&log), "final log line");
    }
}
