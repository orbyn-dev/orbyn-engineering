//! `orbyn service` against a real systemd user manager. It registers a real user
//! unit, so it runs only on a Linux machine with a user manager and only when
//! `ORBYN_REAL_SYSTEMD=1`. The service runs on a throwaway data folder, and the unit
//! is removed again even when an assertion fails.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use serde_json::Value;

const ORBYN: &str = env!("CARGO_BIN_EXE_orbyn");

fn orbyn(data: &Path, args: &[&str]) -> Output {
    Command::new(ORBYN)
        .arg("--data-dir")
        .arg(data)
        .args(args)
        .output()
        .unwrap()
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
        let _ = orbyn(&self.data, &["service", "uninstall"]);
        let _ = std::fs::remove_file(&self.unit);
        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

/// The running service's pid, once `orbyn status` can reach it.
fn pid_when_up(data: &Path) -> u64 {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let output = orbyn(data, &["--json", "status"]);
        if output.status.success() {
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            return report["pid"].as_u64().expect("status reports a pid");
        }
        assert!(
            Instant::now() < until,
            "the service never came up: {}",
            text(&output.stderr)
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn is_down(data: &Path) -> bool {
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        if !orbyn(data, &["status"]).status.success() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

#[test]
fn service_installs_updates_restarts_reports_and_uninstalls_under_systemd() {
    if std::env::var("ORBYN_REAL_SYSTEMD").as_deref() != Ok("1") {
        eprintln!("skipped: set ORBYN_REAL_SYSTEMD=1 on a Linux machine with a systemd user manager");
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let unit = home.join(".config/systemd/user/orbyn-engineering.service");
    assert!(
        !unit.exists(),
        "{} already exists: refusing to replace a real install",
        unit.display()
    );
    let data = std::env::temp_dir().join(format!("orbyn-systemd-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let _cleanup = Cleanup {
        data: data.clone(),
        unit: unit.clone(),
    };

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
    let second = loop {
        let pid = pid_when_up(&data);
        if pid != first {
            break pid;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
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
