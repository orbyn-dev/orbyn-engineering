//! `orbyn service` against a real systemd user manager. It registers a real user
//! unit, so it runs only on a Linux machine with a user manager and only when
//! `ORBYN_REAL_SYSTEMD=1`. The service runs on a throwaway data folder, and the unit
//! is removed again even when an assertion fails.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::Value;

use crate::cli_capture;

const ORBYN: &str = env!("CARGO_BIN_EXE_orbyn");
const UNIT_NAME: &str = "orbyn-engineering.service";
/// Above the CLI's own 20-second start wait, so a slow but healthy start is not cut short.
const CALL_LIMIT: Duration = Duration::from_secs(120);

/// One bounded call; a stalled child is killed and reported instead of hanging the test.
fn bounded(command: Command) -> Result<Output, String> {
    cli_capture::capture(command, CALL_LIMIT)
}

fn try_orbyn(data: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new(ORBYN);
    command.arg("--data-dir").arg(data).args(args);
    bounded(command)
}

pub(super) fn orbyn(data: &Path, args: &[&str]) -> Output {
    try_orbyn(data, args).unwrap_or_else(|error| panic!("{error}"))
}

/// Whether the user manager knows a unit of this name, wherever its file lives.
fn manager_knows_unit() -> Result<bool, String> {
    let mut command = Command::new("systemctl");
    command.args(["--user", "show", "-p", "LoadState", "--value", UNIT_NAME]);
    let output = bounded(command)?;
    if !output.status.success() {
        return Err(format!(
            "systemctl --user show failed: {}",
            text(&output.stderr)
        ));
    }
    Ok(text(&output.stdout).trim() != "not-found")
}

pub(super) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Removes the unit and the throwaway data folder, whatever the test did.
pub(super) struct Cleanup {
    pub(super) data: PathBuf,
    pub(super) unit: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        // Each step is bounded and its failure is ignored, so the rest still runs.
        let _ = try_orbyn(&self.data, &["service", "uninstall"]);
        let _ = std::fs::remove_file(&self.unit);
        let mut reload = Command::new("systemctl");
        reload.args(["--user", "daemon-reload"]);
        let _ = bounded(reload);
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn poll_sync<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(crate::support::poll_until(timeout, || {
            std::future::ready(check())
        }))
}

fn try_pid_when_up(data: &Path) -> Result<u64, String> {
    let output = orbyn(data, &["--json", "status"]);
    if output.status.success() {
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        return Ok(report["pid"].as_u64().expect("status reports a pid"));
    }
    Err(text(&output.stderr))
}

/// The running service's pid, once `orbyn status` can reach it.
pub(super) fn pid_when_up(data: &Path) -> u64 {
    let mut last_err = String::new();
    poll_sync(Duration::from_secs(60), || {
        try_pid_when_up(data).map_err(|e| last_err = e).ok()
    })
    .unwrap_or_else(|| panic!("the service never came up: {last_err}"))
}

pub(super) fn is_down(data: &Path) -> bool {
    poll_sync(Duration::from_secs(30), || {
        (!orbyn(data, &["status"]).status.success()).then_some(())
    })
    .is_some()
}

/// Acquires the real-systemd lock, checks no real unit exists, and sets up a throwaway data dir.
/// Returns `None` when `ORBYN_REAL_SYSTEMD` is not `"1"`.
pub(super) fn begin_real_systemd(prefix: &str) -> Option<(std::fs::File, Cleanup)> {
    if std::env::var("ORBYN_REAL_SYSTEMD").as_deref() != Ok("1") {
        eprintln!(
            "skipped: set ORBYN_REAL_SYSTEMD=1 on a Linux machine with a systemd user manager"
        );
        return None;
    }
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let unit = home.join(".config/systemd/user").join(UNIT_NAME);
    // One run at a time per user: the unit name is shared. Dropped after `Cleanup`.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.join(".orbyn-real-systemd-test.lock"))
        .unwrap();
    lock.try_lock()
        .expect("another ORBYN_REAL_SYSTEMD run holds the lock: wait for it to finish");
    assert!(
        !unit.exists(),
        "{} already exists: refusing to replace a real install",
        unit.display()
    );
    assert!(
        !manager_knows_unit().unwrap_or_else(|error| panic!("{error}")),
        "the systemd user manager already knows {UNIT_NAME}: refusing to replace a real install"
    );
    let data = std::env::temp_dir().join(format!("{prefix}{}", orbyn_core::util::new_id()));
    std::fs::create_dir_all(&data).unwrap();
    Some((lock, Cleanup { data, unit }))
}

#[test]
fn service_installs_updates_restarts_reports_and_uninstalls_under_systemd() {
    let Some((_lock, cleanup)) = begin_real_systemd("orbyn-systemd-") else {
        return;
    };
    let data = cleanup.data.clone();
    let unit = cleanup.unit.clone();

    // Nothing is installed yet.
    let output = orbyn(&data, &["service", "status"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(text(&output.stderr).contains("not installed"));

    // Install registers the unit and starts the service.
    let output = orbyn(&data, &["service", "install"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let written = std::fs::read_to_string(&unit).unwrap();
    assert!(written.contains("service\" \"run\""), "{written}");
    assert!(written.contains(data.to_str().unwrap()), "{written}");
    let first = pid_when_up(&data);
    let output = orbyn(&data, &["service", "status"]);
    assert!(output.status.success(), "{output:?}");
    assert!(text(&output.stdout).contains("active (running)"));

    // Installing again is the update: the unit is rewritten and the service keeps running.
    std::fs::write(&unit, "stale").unwrap();
    let output = orbyn(&data, &["service", "install"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(std::fs::read_to_string(&unit).unwrap(), written);
    pid_when_up(&data);

    // Restart replaces the process.
    let output = orbyn(&data, &["service", "restart"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let second = poll_sync(Duration::from_secs(60), || match try_pid_when_up(&data) {
        Ok(pid) if pid != first => Some(pid),
        _ => None,
    })
    .unwrap_or_else(|| panic!("restart left the same process running (pid {first})"));
    assert_ne!(first, second);

    // Uninstall stops it, removes the unit, and keeps the data folder.
    let output = orbyn(&data, &["service", "uninstall"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!unit.exists());
    assert!(is_down(&data), "the service still answers after uninstall");
    assert!(data.exists());
    let output = orbyn(&data, &["service", "status"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}
