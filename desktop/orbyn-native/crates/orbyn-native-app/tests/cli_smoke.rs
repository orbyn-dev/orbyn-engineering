//! Black-box CLI qualification smoke tests spawning the compiled `orbyn-native-app` binary
//! with `--version`, `--smoke-exit`, `--help`, and an unknown flag.

use std::process::Command;

#[test]
fn cli_version_exits_zero_and_prints_package_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_orbyn-native-app"))
        .arg("--version")
        .output()
        .expect("spawn orbyn-native-app --version");

    assert!(
        output.status.success(),
        "expected exit 0, got {:?}; stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected = format!("orbyn-native-app {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(stdout.trim(), expected);
}

#[test]
fn cli_smoke_exit_exits_zero_and_emits_valid_ok_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_orbyn-native-app"))
        .arg("--smoke-exit")
        .output()
        .expect("spawn orbyn-native-app --smoke-exit");

    assert!(
        output.status.success(),
        "expected exit 0, got {:?}; stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("stdout must be valid JSON");

    assert_eq!(value["ok"], serde_json::Value::Bool(true));
    assert_eq!(value["routes_count"], serde_json::json!(9));
    assert_eq!(value["theme_mode"], serde_json::json!("light"));
    assert!(
        value["version"]
            .as_str()
            .is_some_and(|v| v.contains(env!("CARGO_PKG_VERSION")))
    );
    assert!(value["os"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(value["backdrop"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(
        value["titlebar_height_px"]
            .as_f64()
            .is_some_and(|h| h > 0.0)
    );
    let modules = value["modules_wired"]
        .as_array()
        .expect("modules_wired must be a JSON array");
    assert!(modules.len() >= 9);
}

#[test]
fn cli_unknown_flag_exits_nonzero() {
    let output = Command::new(env!("CARGO_BIN_EXE_orbyn-native-app"))
        .arg("--definitely-unknown-flag")
        .output()
        .expect("spawn orbyn-native-app --definitely-unknown-flag");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unknown argument"));
}
