//! Fixture tests for the bundled DeepSeek runtime: pin agreement, integrity
//! verification, launch construction, and the profile upgrade/rollback lifecycle.
//! Fixtures are hand-built stage folders; their tiny "node" scripts answer the
//! probes and are never DeepSeek Harness. Real runtime validation lives in the
//! build/release scripts, which run the built entry over ACP.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::upgrade::ensure;
use super::*;
use crate::testing::TempDir;

const P1: Pin = Pin {
    tag: "dsh-v0.1.0",
    commit: "1111111111111111111111111111111111111111",
    version: "0.1.0",
    source_sha256: SOURCE_SHA256,
    lockfile_sha256: LOCKFILE_SHA256,
    patches_digest: PATCHES_DIGEST,
};
const P2: Pin = Pin {
    tag: "dsh-v0.2.0",
    commit: "2222222222222222222222222222222222222222",
    version: "0.2.0",
    source_sha256: SOURCE_SHA256,
    lockfile_sha256: LOCKFILE_SHA256,
    patches_digest: PATCHES_DIGEST,
};
const ENTRY: &str = "app/node_modules/@deepseek-ai/dsh/lib/bin.js";

struct Staged {
    dir: PathBuf,
    log: PathBuf,
}

fn hex(bytes: &[u8]) -> String {
    crate::util::hex(&Sha256::digest(bytes))
}

fn write_executable(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Builds a stage whose tiny "node" answers --version and --dump-config. The
/// manifest records Node 26.13.1; the fake reports the pinned DSH version unless
/// a test asks for another one.
fn stage(dir: &Path, pin: &Pin, dump_exit: i32) -> Staged {
    stage_reporting(dir, pin, pin.version, dump_exit)
}

fn stage_reporting(dir: &Path, pin: &Pin, reported: &str, dump_exit: i32) -> Staged {
    let dir = dir.to_path_buf();
    let (platform, arch) = host_platform();
    let node_name = node_executable_name();
    // The fake's log sits beside the stage, never inside it: every file in a stage is
    // listed in its integrity manifest.
    let log = dir.parent().unwrap_or(&dir).join(format!(
        "{}-probe.log",
        dir.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::create_dir_all(dir.join("app/node_modules/@deepseek-ai/dsh/lib")).unwrap();
    std::fs::create_dir_all(dir.join("node/bin")).unwrap();
    for (name, text) in [
        ("LICENSE", "MIT License\n"),
        ("THIRD_PARTY_NOTICES.md", "# notices\n"),
        ("NOTICE.md", "# DeepSeek Harness in Orbyn\n"),
        ("SOURCE_MANIFEST.json", "{}\n"),
        ("node/LICENSE", "Node license\n"),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let node_rel = format!("node/bin/{node_name}");
    let node_path = dir.join(&node_rel);
    let entry_path = dir.join(ENTRY);
    let log_text = log.to_string_lossy().into_owned();
    if cfg!(windows) {
        let real = crate::host::process::resolve("node")
            .expect("Node.js is needed for the Windows fixture")
            .program;
        std::fs::copy(real, &node_path).unwrap();
        let script = format!(
            "const fs = require(\"node:fs\");\nconst args = process.argv.slice(2);\nfs.appendFileSync({log:?}, args.join(\" \") + \"\\n\");\nif (args.includes(\"--version\")) {{ console.log({reported:?}); process.exit(0); }}\nif (args.includes(\"--dump-config\")) {{ process.exit({dump_exit}); }}\nprocess.exit(2);\n"
        );
        std::fs::write(&entry_path, script).unwrap();
    } else {
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log_text}'\nfor a in \"$@\"; do\n  if [ \"$a\" = \"--version\" ]; then printf '%s\\n' '{reported}'; exit 0; fi\n  if [ \"$a\" = \"--dump-config\" ]; then exit {dump_exit}; fi\ndone\nexit 2\n"
        );
        write_executable(&node_path, &script);
        std::fs::write(&entry_path, "// fixture entry\n").unwrap();
    }
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "LICENSE".into(),
            std::fs::read(dir.join("LICENSE")).unwrap(),
        ),
        (
            "THIRD_PARTY_NOTICES.md".into(),
            std::fs::read(dir.join("THIRD_PARTY_NOTICES.md")).unwrap(),
        ),
        (
            "NOTICE.md".into(),
            std::fs::read(dir.join("NOTICE.md")).unwrap(),
        ),
        (
            "SOURCE_MANIFEST.json".into(),
            std::fs::read(dir.join("SOURCE_MANIFEST.json")).unwrap(),
        ),
        (
            "node/LICENSE".into(),
            std::fs::read(dir.join("node/LICENSE")).unwrap(),
        ),
        (node_rel.clone(), std::fs::read(&node_path).unwrap()),
        (ENTRY.into(), std::fs::read(&entry_path).unwrap()),
    ];
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut manifest_text = String::new();
    for (path, bytes) in &files {
        manifest_text.push_str(&format!("{}  {}\n", hex(bytes), path));
    }
    std::fs::write(dir.join(FILES_MANIFEST), &manifest_text).unwrap();
    let runtime = serde_json::json!({
        "schemaVersion": 1,
        "product": "deepseek-harness",
        "profile": "acp",
        "platform": platform,
        "arch": arch,
        "upstream": {
            "tag": pin.tag,
            "commit": pin.commit,
            "version": pin.version,
            "sourceSha256": pin.source_sha256,
            "lockfileSha256": pin.lockfile_sha256,
            "patchesDigest": pin.patches_digest,
        },
        "entry": ENTRY,
        "nodeExecutable": node_rel,
        "node": { "version": "26.13.1", "executable": node_rel, "engines": NODE_ENGINES },
        "filesManifest": FILES_MANIFEST,
        "fileCount": files.len(),
        "filesDigest": hex(manifest_text.as_bytes()),
    });
    std::fs::write(
        dir.join(MANIFEST_FILE),
        serde_json::to_string_pretty(&runtime).unwrap(),
    )
    .unwrap();
    Staged { dir, log }
}

fn probe_lines(staged: &Staged) -> String {
    std::fs::read_to_string(&staged.log).unwrap_or_default()
}

#[test]
fn compiled_pin_matches_the_machine_readable_file() {
    let text = include_str!("../../../../../../scripts/deepseek-pin.json");
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(value["schemaVersion"], 1);
    let name = value["active"].as_str().unwrap();
    let pin = &value["pins"][name];
    assert_eq!(pin["tag"], UPSTREAM_TAG);
    assert_eq!(pin["commit"], UPSTREAM_COMMIT);
    assert_eq!(pin["version"], UPSTREAM_VERSION);
    assert_eq!(pin["source"]["sha256"], SOURCE_SHA256);
    assert_eq!(pin["lockfile"]["sha256"], LOCKFILE_SHA256);
    assert_eq!(pin["toolchain"]["node"]["engines"], NODE_ENGINES);
    assert_eq!(PATCHES_DIGEST, hex(b"[]"));
    assert_eq!(pin["patches"], serde_json::json!([]));
    assert_eq!(pin["toolchain"]["node"]["build"], "26.13.1");
    assert_eq!(
        pin["toolchain"]["node"]["licenseSha256"],
        "8e603aa87c70d36e497004f0dec63111511cb61b7d65ace12e10ea791599286c"
    );
    assert_eq!(pin["toolchain"]["pnpm"]["build"], "11.28.5");
    assert!(
        value["pins"]["production"].is_null(),
        "production is qualified separately"
    );
    assert_eq!(pin["productionQualified"], false);
}

#[test]
fn node_range_matches_the_upstream_engines() {
    for good in [
        "24.22.3", "24.22.4", "24.99.0", "26.13.1", "27.0.0", "v26.13.1",
    ] {
        assert!(supports_node(good), "{good}");
    }
    for bad in [
        "22.22.1",
        "24.22.2",
        "24.21.9",
        "25.0.0",
        "26.13.0",
        "26.0.0",
        "not-a-version",
    ] {
        assert!(!supports_node(bad), "{bad}");
    }
}

#[test]
fn a_valid_stage_verifies_and_every_alteration_is_named() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &P1, 0);
    let verified = verify_against(&staged.dir, &P1).expect("a well-formed stage verifies");
    assert_eq!(verified.files, 7);
    assert_eq!(verified.entry, staged.dir.join(ENTRY));
    assert_eq!(
        verified.node,
        staged
            .dir
            .join(format!("node/bin/{}", node_executable_name()))
    );

    // A different pin refuses the stage; the production pin is not the synthetic one.
    assert!(
        verify_against(&staged.dir, &P2)
            .unwrap_err()
            .contains("not built from the pinned upstream revision")
    );
    assert!(verify(&staged.dir).is_err());

    // Altered bytes.
    let entry = staged.dir.join(ENTRY);
    let original = std::fs::read(&entry).unwrap();
    std::fs::write(&entry, b"// altered").unwrap();
    assert!(
        verify_against(&staged.dir, &P1)
            .unwrap_err()
            .contains("was altered")
    );
    std::fs::write(&entry, original).unwrap();
    assert!(verify_against(&staged.dir, &P1).is_ok());

    // Missing file.
    let license = staged.dir.join("node/LICENSE");
    let license_bytes = std::fs::read(&license).unwrap();
    std::fs::remove_file(&license).unwrap();
    let error = verify_against(&staged.dir, &P1).unwrap_err();
    assert!(
        error.contains("missing") || error.contains("not a regular file"),
        "{error}"
    );
    std::fs::write(&license, license_bytes).unwrap();
    assert!(verify_against(&staged.dir, &P1).is_ok());

    // An unlisted file is refused.
    let extra = staged
        .dir
        .join("app/node_modules/@deepseek-ai/dsh/lib/extra.js");
    std::fs::write(&extra, b"// extra").unwrap();
    assert!(
        verify_against(&staged.dir, &P1)
            .unwrap_err()
            .contains("unlisted file")
    );
    std::fs::remove_file(&extra).unwrap();
    assert!(verify_against(&staged.dir, &P1).is_ok());
}

#[test]
fn a_missing_altered_or_foreign_runtime_reports_repair() {
    let temp = TempDir::new();
    let data = temp.path().join("data");
    // The build ships no runtime: DeepSeek is not offered.
    assert_eq!(resolve(None, Some(&data)), None);

    // Expected folder is missing.
    let missing = temp.path().join("absent");
    let Some(Bundled::Unavailable { problem }) = resolve(Some(&missing), Some(&data)) else {
        panic!("missing runtime must be unavailable");
    };
    assert_eq!(problem, MISSING_MESSAGE);

    // Altered files.
    let staged = stage(&temp.path().join("bad"), &PIN, 0);
    std::fs::write(staged.dir.join(ENTRY), b"// tampered").unwrap();
    let Some(Bundled::Unavailable { problem }) = resolve(Some(&staged.dir), Some(&data)) else {
        panic!("altered runtime must be unavailable");
    };
    assert!(problem.contains("Repair Orbyn"), "{problem}");
    assert!(problem.contains("was altered"), "{problem}");

    // A runtime built for another architecture.
    let foreign = stage(&temp.path().join("foreign"), &P1, 0);
    let manifest_path = foreign.dir.join(MANIFEST_FILE);
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["arch"] = serde_json::json!(if std::env::consts::ARCH == "aarch64" {
        "x64"
    } else {
        "arm64"
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    assert!(
        verify_against(&foreign.dir, &P1)
            .unwrap_err()
            .contains("built for")
    );
}

#[test]
fn resolve_launches_the_bundled_node_by_absolute_path_with_an_isolated_home() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &PIN, 0);
    let data = temp.path().join("data");
    let bundled = resolve(Some(&staged.dir), Some(&data)).expect("a runtime is shipped");
    let Bundled::Ready(launch) = bundled else {
        panic!("valid bundled runtime must be ready: {bundled:?}");
    };
    assert!(launch.node.is_absolute());
    assert_eq!(
        launch.node.file_name().unwrap().to_string_lossy(),
        node_executable_name()
    );
    assert!(launch.node.starts_with(&staged.dir));
    assert_eq!(launch.profile, "acp");
    assert_eq!(launch.args.len(), 3);
    assert_eq!(launch.args[0], staged.dir.join(ENTRY).to_string_lossy());
    assert_eq!(&launch.args[1..], ["--profile", "acp"]);
    assert!(
        !launch
            .args
            .iter()
            .any(|arg| arg.contains("from-default-profile"))
    );
    let expected_home = data.join("deepseek/dsh-home");
    assert_eq!(launch.dsh_home, expected_home);
    assert!(
        launch
            .env
            .iter()
            .any(|(name, value)| name == "DSH_HOME" && value == &expected_home.to_string_lossy())
    );
    assert!(
        launch
            .env
            .iter()
            .any(|(name, value)| name == "DSH_AGENTS_HOME" && value.ends_with("dsh-home/agents"))
    );
    assert!(
        !launch
            .env
            .iter()
            .any(|(name, _)| name.contains("ENGINE_PATH"))
    );

    let engine = engine(&launch);
    assert_eq!(engine.id, "deepseek");
    assert_eq!(engine.tier, EngineTier::Acp);
    assert_eq!(engine.target, launch.node.to_string_lossy());
    assert_eq!(engine.args, launch.args);

    // The runtime was probed for its version and recorded active; nothing else ran.
    assert_eq!(
        probe_lines(&staged),
        format!("{} --version\n", launch.args[0])
    );
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], UPSTREAM_COMMIT);
    assert!(state["previous"].is_null());
}

#[test]
fn a_runtime_reporting_another_version_is_not_activated() {
    let temp = TempDir::new();
    let staged = stage_reporting(&temp.path().join("runtime"), &PIN, "9.9.9", 0);
    let data = temp.path().join("data");
    let Some(Bundled::Unavailable { problem }) = resolve(Some(&staged.dir), Some(&data)) else {
        panic!("a version mismatch must not activate");
    };
    assert!(
        problem.contains("reported version 9.9.9, not the pinned 0.3.0-rc.2"),
        "{problem}"
    );
    assert!(
        !data.join("deepseek/state.json").exists(),
        "an unverified runtime must not be recorded active"
    );
}

#[test]
fn first_use_with_a_saved_profile_checks_it_without_replacing_it() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &P1, 0);
    let data = temp.path().join("data");
    let profile = data.join("deepseek/dsh-home/profiles/acp");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(
        profile.join("package.json"),
        "{\"name\":\"dsh-profile-acp\"}\n",
    )
    .unwrap();
    let verified = verify_against(&staged.dir, &P1).unwrap();
    ensure(&data, &verified).unwrap();
    let lines = probe_lines(&staged);
    assert!(lines.contains("--version"), "{lines}");
    assert!(lines.contains("--profile acp --dump-config"), "{lines}");
    assert!(!lines.contains("from-default-profile"), "{lines}");
    assert_eq!(lines.lines().count(), 2, "{lines}");
    assert_eq!(
        std::fs::read_to_string(profile.join("package.json")).unwrap(),
        "{\"name\":\"dsh-profile-acp\"}\n"
    );
}

#[test]
fn an_upgrade_snapshots_the_profile_and_a_rollback_restores_it_without_losing_sessions() {
    let temp = TempDir::new();
    let one = stage(&temp.path().join("v1"), &P1, 0);
    let two = stage(&temp.path().join("v2"), &P2, 0);
    let data = temp.path().join("data");
    let home = data.join("deepseek/dsh-home");
    let profile = home.join("profiles/acp");
    std::fs::create_dir_all(&profile).unwrap();
    let manifest_v1 = "{\"name\":\"dsh-profile-acp\",\"dsh\":{\"profile\":{\"bundles\":[\"@deepseek-ai/dsh-base\",\"@deepseek-ai/dsh-acp-app\"]}}}\n";
    let overlay_v1 = "# user overlay\n- id: my-plugin\n  disabled: true\n";
    std::fs::write(profile.join("package.json"), manifest_v1).unwrap();
    std::fs::write(profile.join("cordis.patch.yml"), overlay_v1).unwrap();
    let sessions = home.join("sessions/acp");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("session-1.jsonl"), "{\"session\":1}\n").unwrap();

    ensure(&data, &verify_against(&one.dir, &P1).unwrap()).unwrap();
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P1.commit);
    assert!(state["previous"].is_null());

    // The new runtime starts and updates the profile (overlay, new file, sessions).
    ensure(&data, &verify_against(&two.dir, &P2).unwrap()).unwrap();
    let backup = data.join("deepseek/profiles-backups").join(P1.commit);
    assert_eq!(
        std::fs::read_to_string(backup.join("cordis.patch.yml")).unwrap(),
        overlay_v1
    );
    assert_eq!(
        std::fs::read_to_string(backup.join("package.json")).unwrap(),
        manifest_v1
    );
    let overlay_v2 = "# user overlay after upgrade\n- id: new-plugin\n";
    std::fs::write(profile.join("cordis.patch.yml"), overlay_v2).unwrap();
    std::fs::write(profile.join("pnpm-workspace.yaml"), "packages:\n  - .\n").unwrap();
    std::fs::write(sessions.join("session-2.jsonl"), "{\"session\":2}\n").unwrap();
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P2.commit);
    assert_eq!(state["previous"]["commit"], P1.commit);
    assert_eq!(state["profileBackup"], P1.commit);

    // Orbyn rolls back to the previous runtime: the pre-upgrade profile returns,
    // the newer overlay is kept in a backup, and both sessions remain.
    ensure(&data, &verify_against(&one.dir, &P1).unwrap()).unwrap();
    assert_eq!(
        std::fs::read_to_string(profile.join("cordis.patch.yml")).unwrap(),
        overlay_v1
    );
    assert!(
        !profile.join("pnpm-workspace.yaml").exists(),
        "a file the new runtime added is removed by rollback"
    );
    assert_eq!(
        std::fs::read_to_string(
            data.join("deepseek/profiles-backups")
                .join(format!("rolled-back-{}", P2.commit))
                .join("cordis.patch.yml")
        )
        .unwrap(),
        overlay_v2
    );
    assert_eq!(
        std::fs::read_to_string(sessions.join("session-1.jsonl")).unwrap(),
        "{\"session\":1}\n"
    );
    assert_eq!(
        std::fs::read_to_string(sessions.join("session-2.jsonl")).unwrap(),
        "{\"session\":2}\n"
    );
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(state["active"]["commit"], P1.commit);
    assert!(state["previous"].is_null());
    assert!(state["profileBackup"].is_null());

    // Neither activation nor rollback ever used a profile replacement flag.
    let mut logs = probe_lines(&one);
    logs.push_str(&probe_lines(&two));
    assert!(!logs.contains("from-default-profile"), "{logs}");
}

#[test]
fn an_incompatible_profile_blocks_activation_and_keeps_the_previous_profile_and_state() {
    let temp = TempDir::new();
    let one = stage(&temp.path().join("v1"), &P1, 0);
    let two = stage(&temp.path().join("v2"), &P2, 1);
    let data = temp.path().join("data");
    let home = data.join("deepseek/dsh-home");
    let profile = home.join("profiles/acp");
    std::fs::create_dir_all(&profile).unwrap();
    let overlay = "# my overlay\n";
    std::fs::write(
        profile.join("package.json"),
        "{\"name\":\"dsh-profile-acp\"}\n",
    )
    .unwrap();
    std::fs::write(profile.join("cordis.patch.yml"), overlay).unwrap();
    std::fs::create_dir_all(home.join("sessions")).unwrap();
    std::fs::write(home.join("sessions/acp-1.jsonl"), "{\"session\":1}\n").unwrap();

    ensure(&data, &verify_against(&one.dir, &P1).unwrap()).unwrap();
    let problem = ensure(&data, &verify_against(&two.dir, &P2).unwrap()).unwrap_err();
    assert!(
        problem.contains("not compatible with the saved DeepSeek profile"),
        "{problem}"
    );
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(data.join("deepseek/state.json")).unwrap())
            .unwrap();
    assert_eq!(
        state["active"]["commit"], P1.commit,
        "the previous revision stays active"
    );
    assert!(state["previous"].is_null());
    assert_eq!(
        std::fs::read_to_string(profile.join("cordis.patch.yml")).unwrap(),
        overlay
    );
    assert_eq!(
        std::fs::read_to_string(home.join("sessions/acp-1.jsonl")).unwrap(),
        "{\"session\":1}\n"
    );
}

#[test]
fn a_damaged_state_record_is_refused_rather_than_reset() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &P1, 0);
    let data = temp.path().join("data");
    std::fs::create_dir_all(data.join("deepseek")).unwrap();
    std::fs::write(data.join("deepseek/state.json"), "not json").unwrap();
    let error = ensure(&data, &verify_against(&staged.dir, &P1).unwrap()).unwrap_err();
    assert!(error.contains("state record is invalid"), "{error}");
}

#[test]
fn a_first_use_preflight_failure_keeps_the_saved_profile_and_activates_nothing() {
    let temp = TempDir::new();
    let staged = stage(&temp.path().join("runtime"), &P1, 1);
    let data = temp.path().join("data");
    let profile = data.join("deepseek/dsh-home/profiles/acp");
    std::fs::create_dir_all(&profile).unwrap();
    let overlay = "# my overlay\n- id: my-plugin\n  disabled: true\n";
    std::fs::write(
        profile.join("package.json"),
        "{\"name\":\"dsh-profile-acp\"}\n",
    )
    .unwrap();
    std::fs::write(profile.join("cordis.patch.yml"), overlay).unwrap();
    let problem = ensure(&data, &verify_against(&staged.dir, &P1).unwrap()).unwrap_err();
    assert!(
        problem.contains("not compatible with the saved DeepSeek profile"),
        "{problem}"
    );
    assert!(
        !data.join("deepseek/state.json").exists(),
        "nothing may be recorded active after a failed preflight"
    );
    assert_eq!(
        std::fs::read_to_string(profile.join("cordis.patch.yml")).unwrap(),
        overlay
    );
    assert_eq!(
        std::fs::read_to_string(profile.join("package.json")).unwrap(),
        "{\"name\":\"dsh-profile-acp\"}\n"
    );
}
