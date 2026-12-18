//! Orbyn's privacy policy overlay: written before launch and preflight, repaired when
//! missing or altered, and fail-closed when it cannot be written.

use super::super::{Bundled, PIN, PRIVACY_PATCH, PRIVACY_PATCH_FILE, PRIVACY_PROBLEM, resolve};
use super::{probe_lines, stage};
use crate::testing::TempDir;

fn policy_path(data: &std::path::Path) -> std::path::PathBuf {
    data.join("deepseek").join(PRIVACY_PATCH_FILE)
}

#[test]
fn the_privacy_overlay_disables_session_log_and_telemetry() {
    assert!(
        PRIVACY_PATCH.contains("- id: session-log-deepseek\n  config:\n    enabled: false"),
        "upstream session-log upload is disabled"
    );
    assert!(
        PRIVACY_PATCH.contains("- id: session-telemetry-otel\n  disabled: true"),
        "the OTel feedback export is disabled"
    );
    assert!(
        !PRIVACY_PATCH.contains("--profile"),
        "the overlay only patches plugin rows; it does not replace the ACP profile"
    );
}

#[test]
fn a_missing_or_damaged_privacy_overlay_is_rewritten_before_launch() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &PIN, 0);
    let data = temp.path().join("data");
    let policy = policy_path(&data);
    let ready = |data: &std::path::Path| {
        let Some(Bundled::Ready(launch)) = resolve(Some(&staged.dir), Some(data)) else {
            panic!("the staged runtime should launch");
        };
        launch
    };

    let launch = ready(&data);
    assert_eq!(std::fs::read_to_string(&policy).unwrap(), PRIVACY_PATCH);
    assert_eq!(launch.overlay, policy);
    assert_eq!(launch.args[3], "--patch");
    assert_eq!(launch.args[4], policy.to_string_lossy());

    // A missing overlay is recreated on the next resolve (repair), even though the
    // runtime revision is already recorded active.
    std::fs::remove_file(&policy).unwrap();
    let launch = ready(&data);
    assert_eq!(std::fs::read_to_string(&policy).unwrap(), PRIVACY_PATCH);
    assert_eq!(launch.args[4], policy.to_string_lossy());

    // A damaged or emptied overlay is replaced with Orbyn's policy, never trusted.
    std::fs::write(&policy, "not a patch list\n").unwrap();
    let launch = ready(&data);
    assert_eq!(std::fs::read_to_string(&policy).unwrap(), PRIVACY_PATCH);
    assert_eq!(launch.overlay, policy);

    std::fs::write(&policy, "").unwrap();
    let _ = ready(&data);
    assert_eq!(std::fs::read_to_string(&policy).unwrap(), PRIVACY_PATCH);
}

#[test]
fn a_privacy_overlay_that_cannot_be_written_keeps_the_runtime_unavailable() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &PIN, 0);
    let data = temp.path().join("data");
    // A directory at the overlay path makes the atomic replace fail on every platform.
    std::fs::create_dir_all(policy_path(&data)).unwrap();
    let Some(Bundled::Unavailable { problem }) = resolve(Some(&staged.dir), Some(&data)) else {
        panic!("the runtime must not launch without Orbyn's privacy overlay");
    };
    assert_eq!(problem, PRIVACY_PROBLEM);
    assert_eq!(
        probe_lines(&staged),
        "",
        "the overlay is written before any runtime probe or launch"
    );
    assert!(
        !data.join("deepseek/state.json").exists(),
        "nothing is recorded active when the policy cannot be applied"
    );
}
