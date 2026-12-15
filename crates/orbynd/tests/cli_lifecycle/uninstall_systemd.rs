//! `orbyn uninstall` against a real systemd user manager. It registers a real user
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

fn orbyn(data: &Path, args: &[&str]) -> Output {
    try_orbyn(data, args).unwrap_or_else(|error| panic!("{error}"))
}

/// Whether the user manager knows a unit of this name, wherever its file lives.
fn manager_knows_unit() -> Result<bool, String> {
    let mut cmd = Command::new("systemctl");
    cmd.args(["--user", "show", "-p", "LoadState", "--value", UNIT_NAME]);
    let output = bounded(cmd)?;
    if !output.status.success() {
        return Err(format!(
            "systemctl --user show failed: {}",
            text(&output.stderr)
        ));
    }
    Ok(text(&output.stdout).trim() != "not-found")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Removes the unit and the throwaway data folder, whatever the test did.
struct Cleanup {
    data: PathBuf,
    unit: PathBuf,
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
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let fut = crate::support::poll_until(timeout, || std::future::ready(check()));
    rt.block_on(fut)
}

/// The running service's pid, once `orbyn status` can reach it.
fn pid_when_up(data: &Path) -> u64 {
    let mut last_err = String::new();
    poll_sync(Duration::from_secs(60), || {
        let out = orbyn(data, &["--json", "status"]);
        if out.status.success() {
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            return Some(v["pid"].as_u64().expect("status reports a pid"));
        }
        last_err = text(&out.stderr);
        None
    })
    .unwrap_or_else(|| panic!("the service never came up: {last_err}"))
}

fn is_down(data: &Path) -> bool {
    let down = || (!orbyn(data, &["status"]).status.success()).then_some(());
    poll_sync(Duration::from_secs(30), down).is_some()
}

#[test]
fn uninstall_removes_the_registered_service_and_keeps_the_data_under_systemd() {
    if std::env::var("ORBYN_REAL_SYSTEMD").as_deref() != Ok("1") {
        eprintln!(
            "skipped: set ORBYN_REAL_SYSTEMD=1 on a Linux machine with a systemd user manager"
        );
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let unit = home.join(".config/systemd/user").join(UNIT_NAME);
    // One run at a time per user: the unit name is shared. Dropped after `_cleanup`.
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
    let data = std::env::temp_dir().join(format!("orbyn-uninstall-{}", orbyn_core::util::new_id()));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("keep.txt"), "x").unwrap();
    let _cleanup = Cleanup {
        data: data.clone(),
        unit: unit.clone(),
    };

    let output = orbyn(&data, &["service", "install"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(unit.exists());
    pid_when_up(&data);

    // A plan changes nothing and names the running service.
    let output = orbyn(&data, &["--json", "uninstall", "--dry-run"]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["running"].is_string(), "{report}");
    assert!(unit.exists());

    // The real uninstall stops the service, removes its registration and leaves the data.
    let output = orbyn(&data, &["uninstall"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let said = text(&output.stdout);
    assert!(said.contains("Removed the background service"), "{said}");
    assert!(said.contains("stay in"), "{said}");
    assert!(!unit.exists());
    assert!(is_down(&data), "the service still answers after uninstall");
    assert!(data.join("keep.txt").exists());
    let output = orbyn(&data, &["service", "status"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");

    // Running it again with nothing registered is not an error.
    let output = orbyn(&data, &["uninstall"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
}
