//! `orbyn uninstall` against a real systemd user manager. It registers a real user
//! unit, so it runs only on a Linux machine with a user manager and only when
//! `ORBYN_REAL_SYSTEMD=1`. The service runs on a throwaway data folder, and the unit
//! is removed again even when an assertion fails.
#![cfg(target_os = "linux")]

use serde_json::Value;

use super::service_systemd::{begin_real_systemd, is_down, orbyn, pid_when_up, text};

#[test]
fn uninstall_removes_the_registered_service_and_keeps_the_data_under_systemd() {
    let Some((_lock, cleanup)) = begin_real_systemd("orbyn-uninstall-") else {
        return;
    };
    let data = cleanup.data.clone();
    let unit = cleanup.unit.clone();
    std::fs::write(data.join("keep.txt"), "x").unwrap();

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
