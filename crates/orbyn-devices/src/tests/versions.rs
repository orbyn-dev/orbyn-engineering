use super::*;

#[tokio::test]
async fn installed_platform_tool_versions_are_read_from_their_own_output() {
    let fake = Fake::new();
    let tools = fake.devices().tools().await;

    for (id, expected) in [
        ("adb", "35.0.2-12147458"),
        ("emulator", "35.1.4.0"),
        ("xcrun", "66"),
    ] {
        let row = platform_row(&tools, id);
        assert_eq!(row.version.as_deref(), Some(expected), "{row:?}");
        assert_eq!(row.state, DeviceToolState::Ready, "{row:?}");
        assert_eq!(row.note, None, "{row:?}");
    }

    // Each row ran only its own fixed version argv.
    let calls = fake.calls();
    for (tool, argv) in [
        ("adb", vec!["version"]),
        ("emulator", vec!["-version"]),
        ("xcrun", vec!["--version"]),
    ] {
        assert!(
            calls.iter().any(|call| call_args(call) == argv),
            "{tool}: {calls:?}"
        );
    }
}

#[tokio::test]
async fn a_tool_that_prints_no_version_keeps_its_version_absent() {
    let fake = Fake::new();
    fake.set(
        "adb_version",
        "Android Debug Bridge\nInstalled as /fake/adb\n",
    );
    fake.set("emulator_version", "");
    fake.set("xcrun_version", "usage: xcrun [options] <tool>\n");
    let tools = fake.devices().tools().await;

    for id in ["adb", "emulator", "xcrun"] {
        let row = platform_row(&tools, id);
        assert_eq!(row.version, None, "{row:?}");
        assert_eq!(row.state, DeviceToolState::Ready, "{row:?}");
        assert_eq!(row.note, None, "{row:?}");
    }
}

#[tokio::test]
async fn a_version_read_failure_is_not_raw_output() {
    const CANARY: &str = "ORBYN_RAW_VERSION_CANARY_9";
    let fake = Fake::new();
    fake.set("adb_version", format!("Version {CANARY}\n"));
    fake.set("adb_version_stderr", CANARY);
    fake.set("adb_version_exit", 2);
    let tools = fake.devices().tools().await;

    let adb = platform_row(&tools, "adb");
    assert_eq!(adb.version, None, "{adb:?}");
    assert_eq!(adb.state, DeviceToolState::Ready, "{adb:?}");
    assert_eq!(adb.note, None, "{adb:?}");
    assert!(!format!("{adb:?}").contains(CANARY), "{adb:?}");
    assert!(!format!("{tools:?}").contains(CANARY), "{tools:?}");
}
