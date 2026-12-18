//! The bundled DeepSeek Harness runtime through a real service: status from the
//! staged folder, clean launch through the bundled Node executable, isolated
//! DSH_HOME, permission modes, repair for missing or altered files, and ignored
//! PATH conflicts and obsolete path overrides. The fixture "node" is the fake
//! engine binary copied into the stage; it is not DeepSeek Harness.

use crate::support;

use orbyn_core::agents::deepseek::runtime::{PRIVACY_PATCH, PRIVACY_PATCH_FILE};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use support::*;

const COMMIT: &str = "22a53e17f6b4c38096bfa655da76c46f2f9887b3";
const VERSION: &str = "0.3.0-rc.4";
const SOURCE_SHA256: &str = "4f3ae18dac90c33240c88646e0be4e5e70f92e442d7ba7f29f704c1fb2157b8b";
const LOCKFILE_SHA256: &str = "e2566702685d96e83685703a4f8e2fc0c28c812199432428169f238a97335f62";
const ENTRY: &str = "app/node_modules/@deepseek-ai/dsh/lib/bin.js";

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// Builds a valid staged runtime at `dir` whose "node" is the fake engine.
fn fixture_runtime(dir: &Path) -> PathBuf {
    let node_name = if cfg!(windows) { "node.exe" } else { "node" };
    let node_rel = format!("node/bin/{node_name}");
    std::fs::create_dir_all(dir.join("node/bin")).unwrap();
    std::fs::create_dir_all(dir.join("app/node_modules/@deepseek-ai/dsh/lib")).unwrap();
    std::fs::write(dir.join(&node_rel), std::fs::read(FAKE).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(&node_rel), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    for (name, text) in [
        ("LICENSE", "MIT License\n"),
        ("THIRD_PARTY_NOTICES.md", "# notices\n"),
        ("NOTICE.md", "# DeepSeek Harness in Orbyn\n"),
        ("SOURCE_MANIFEST.json", "{}\n"),
        ("node/LICENSE", "Node license\n"),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    std::fs::write(dir.join(ENTRY), "// bundled fixture entry\n").unwrap();
    let mut files: Vec<(String, Vec<u8>)> = [
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "NOTICE.md",
        "SOURCE_MANIFEST.json",
        "node/LICENSE",
        node_rel.as_str(),
        ENTRY,
    ]
    .iter()
    .map(|path| ((*path).to_owned(), std::fs::read(dir.join(path)).unwrap()))
    .collect();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut manifest = String::new();
    for (path, bytes) in &files {
        manifest.push_str(&format!("{}  {}\n", sha256(bytes), path));
    }
    std::fs::write(dir.join("runtime.files.sha256"), &manifest).unwrap();
    let runtime = json!({
        "schemaVersion": 1,
        "product": "deepseek-harness",
        "profile": "acp",
        "platform": platform(),
        "arch": arch(),
        "upstream": {
            "repository": "https://github.com/deepseek-ai/deepseek-harness",
            "tag": "dsh-v0.3.0-rc.4",
            "commit": COMMIT,
            "version": VERSION,
            "sourceSha256": SOURCE_SHA256,
            "lockfileSha256": LOCKFILE_SHA256,
            "patchesDigest": sha256(b"[]"),
        },
        "entry": ENTRY,
        "nodeExecutable": node_rel,
        "node": { "version": "26.13.1", "executable": node_rel, "engines": "^24.22.3 || >=26.13.1" },
        "filesManifest": "runtime.files.sha256",
        "fileCount": files.len(),
        "filesDigest": sha256(manifest.as_bytes()),
    });
    std::fs::write(
        dir.join("runtime.json"),
        serde_json::to_string_pretty(&runtime).unwrap(),
    )
    .unwrap();
    dir.to_path_buf()
}

/// A conflicting `dsh` on PATH: the fake engine under that name, so any launch of
/// an external runtime would appear in the launch records.
fn conflicting_dsh(bin: &Path) -> String {
    std::fs::create_dir_all(bin).unwrap();
    let dsh = bin.join(format!("dsh{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(FAKE, &dsh).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    path.to_string_lossy().into_owned()
}

fn options(dir: &TempDir, runtime: Option<&Path>, launch: &Path) -> Options {
    let bin = dir.path().join("bin");
    let path = conflicting_dsh(&bin);
    let mut env = vec![
        ("PATH".into(), path),
        ("DEEPSEEK_API_KEY".into(), String::new()),
        (
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        ),
        ("FAKE_VERSION".into(), VERSION.to_owned()),
    ];
    if let Some(runtime) = runtime {
        env.push((
            "ORBYN_DEEPSEEK_RUNTIME".into(),
            runtime.to_string_lossy().into_owned(),
        ));
    }
    Options {
        env,
        args: Vec::new(),
    }
}

async fn listed(service: &Service, id: &str) -> Option<Value> {
    service
        .json("/api/engines")
        .await
        .as_array()?
        .iter()
        .find(|engine| engine["id"] == id)
        .cloned()
}

/// The shared readiness record one provider UI reads.
async fn readiness(service: &Service, id: &str) -> Value {
    service
        .json(&format!("/api/engines/{id}/readiness?refresh=true"))
        .await
}

/// A broken bundled runtime is a repair: the first failing stage carries the backend
/// problem text, the runtime is bundled, and the only recovery is Repair Orbyn — no
/// Locate executable, and no later stage claims ready.
fn assert_repair_readiness(record: &Value, problem: &str) {
    assert_eq!(record["engine"], "deepseek");
    assert_eq!(record["runtime"]["source"], "bundled");
    assert!(record["runtime"]["path"].is_null());
    assert_eq!(record["first_failing_step"], "runtime_installed");
    let stages = record["stages"].as_array().expect("five stages");
    assert_eq!(stages.len(), 5);
    assert_eq!(stages[0]["step"], "runtime_installed");
    assert_eq!(stages[0]["status"], "failed");
    assert_eq!(
        stages[0]["detail"], problem,
        "the failing stage keeps the backend repair copy"
    );
    assert_eq!(
        record["actions"],
        json!(["repair", "recheck"]),
        "Repair Orbyn, never Locate executable"
    );
    assert!(
        stages.iter().all(|stage| stage["status"] != "ready"),
        "no later stage claims ready while the runtime is broken: {record}"
    );
}

fn launches_at(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn is_external_dsh_launch(launch: &Value) -> bool {
    launch["mode"] == "acp"
        && launch["args"].as_array().is_some_and(|args| {
            args.first().and_then(Value::as_str) == Some("--profile")
                && args.get(1).and_then(Value::as_str) == Some("acp")
        })
}

#[tokio::test]
async fn bundled_runtime_launches_by_absolute_path_with_an_isolated_home() {
    let dir = TempDir::new();
    let runtime = fixture_runtime(&dir.path().join("runtime"));
    let launch = dir.path().join("launches");
    let options = options(&dir, Some(&runtime), &launch);
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_external_dsh_launch(entry)),
        "probing must not start the conflicting dsh on PATH"
    );

    let deepseek = listed(&service, "deepseek")
        .await
        .expect("bundled DeepSeek is listed");
    assert_eq!(deepseek["installed"], true, "{deepseek}");
    assert_eq!(deepseek["version"], VERSION);
    assert_eq!(deepseek["auth"], "logged_out");
    assert_eq!(deepseek["tier"], "acp");
    assert_eq!(
        deepseek["path"].as_str().unwrap().to_owned(),
        runtime.join(ENTRY).to_string_lossy().into_owned()
    );
    assert!(deepseek["problem"].is_null(), "{deepseek}");
    assert_eq!(
        deepseek["capabilities"]["permission_modes"],
        json!(["supervised", "auto_edits", "full_access"])
    );

    // With zero credentials, readiness reports Authenticated as failed (never 5/5 green).
    let unauthed = readiness(&service, "deepseek").await;
    assert_eq!(
        unauthed["first_failing_step"], "authenticated",
        "{unauthed}"
    );
    assert_eq!(unauthed["stages"][2]["step"], "authenticated", "{unauthed}");
    assert_eq!(unauthed["stages"][2]["status"], "failed", "{unauthed}");
    assert_eq!(unauthed["stages"][3]["status"], "not_checked", "{unauthed}");
    assert_eq!(unauthed["stages"][4]["status"], "not_checked", "{unauthed}");

    // An obsolete path override for a DeepSeek instance is ignored: the instance
    // keeps its own id and name but runs the bundled entry.
    let fake_override = dir
        .path()
        .join("bin")
        .join(format!("dsh{}", std::env::consts::EXE_SUFFIX));
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "provider_instances": [{
            "id": "ds-work",
            "driver": "deepseek",
            "program": fake_override.to_string_lossy(),
            "args": ["--profile", "acp"],
            "environment": {
                "DEEPSEEK_TEST_FLAG": "from-instance-env",
                "DSH_HOME": "/tmp/must-not-override-dsh-home",
                "DSH_PERMISSION_MODE": "danger-full-access"
            }
        }] } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    service.post("/api/engines/refresh").send().await.unwrap();
    let instance = listed(&service, "ds-work")
        .await
        .expect("the instance is listed");
    assert_eq!(instance["instance_of"], "deepseek");
    assert_eq!(instance["installed"], true, "{instance}");
    assert_eq!(instance["auth"], "logged_out", "{instance}");
    assert_eq!(
        instance["path"].as_str().unwrap().to_owned(),
        runtime.join(ENTRY).to_string_lossy().into_owned(),
        "the instance runs the bundled entry, not its stored program"
    );

    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let data = dir.path().join("data");
    let expected_home = data.join("deepseek/dsh-home");
    let policy = data.join("deepseek").join(PRIVACY_PATCH_FILE);
    let policy_text = policy.to_string_lossy().into_owned();
    let entry_text = runtime.join(ENTRY).to_string_lossy().into_owned();
    let thread = service.thread(&project, "deepseek").await;
    for (mode, expected_env) in [
        ("supervised", "workspace-write"),
        ("auto_edits", "workspace-write"),
        ("auto", "workspace-write"),
        ("full_access", "danger-full-access"),
    ] {
        let (code, saved) = service
            .patch(&thread, json!({ "permission_mode": mode }))
            .await;
        assert_eq!(code, 200, "{saved}");
        service.admit(&thread, "hello").await;
        assert_eq!(service.finished(&thread).await, "completed", "{mode}");
        let record = launches_at(&launch)
            .into_iter()
            .rfind(|entry| entry["mode"] == "acp")
            .unwrap_or_else(|| panic!("no ACP launch for {mode}"));
        let args = record["args"].as_array().unwrap();
        assert_eq!(args.len(), 5, "{record}");
        assert_eq!(
            Path::new(args[0].as_str().unwrap()),
            runtime.join(ENTRY).as_path(),
            "the bundled entry runs",
        );
        assert_eq!(args[1], "--profile");
        assert_eq!(args[2], "acp");
        assert_eq!(args[3], "--patch");
        assert_eq!(
            Path::new(args[4].as_str().unwrap()),
            policy.as_path(),
            "Orbyn's privacy overlay is passed with --patch"
        );
        assert_eq!(record["dsh_permission_mode"], expected_env, "{mode}");
        assert_eq!(
            record["dsh_home"].as_str().unwrap().to_owned(),
            expected_home.to_string_lossy().into_owned()
        );
        assert_eq!(
            record["dsh_agents_home"].as_str().unwrap().to_owned(),
            expected_home.join("agents").to_string_lossy().into_owned()
        );
        assert!(
            Path::new(record["cwd"].as_str().unwrap()).ends_with("project"),
            "the process starts in the project folder: {record}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&policy).unwrap(),
        PRIVACY_PATCH,
        "Orbyn's privacy overlay is written for the bundled runtime"
    );

    // The instance launches the same bundled entry, ignoring its stored program. A
    // damaged overlay is repaired before the next launch, so the runtime never starts
    // without Orbyn's policy.
    std::fs::write(&policy, "# tampered overlay\n").unwrap();
    let work = service.thread(&project, "ds-work").await;
    let (code, saved) = service
        .patch(&work, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&work, "hello").await;
    assert_eq!(service.finished(&work).await, "completed");
    let record = launches_at(&launch)
        .into_iter()
        .rfind(|entry| entry["mode"] == "acp")
        .expect("the instance launched");
    let args = record["args"].as_array().unwrap();
    assert_eq!(args.len(), 5, "{record}");
    assert_eq!(
        Path::new(args[0].as_str().unwrap()),
        runtime.join(ENTRY).as_path()
    );
    assert_eq!(args[3], "--patch");
    assert_eq!(Path::new(args[4].as_str().unwrap()), policy.as_path());
    assert_eq!(
        record["dsh_home"].as_str().unwrap().to_owned(),
        expected_home.to_string_lossy().into_owned(),
        "bundled DSH_HOME remains authoritative over instance env"
    );
    assert_eq!(
        record["dsh_permission_mode"], "workspace-write",
        "instance env DSH_PERMISSION_MODE cannot override supervised permission mode: {record}"
    );
    assert!(
        record["env"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == "DEEPSEEK_TEST_FLAG")),
        "named DeepSeek instance propagates plain env to bundled runtime: {record}"
    );
    assert_eq!(
        std::fs::read_to_string(&policy).unwrap(),
        PRIVACY_PATCH,
        "a damaged overlay is rewritten before the next launch"
    );

    // Nothing ever started the conflicting dsh on PATH.
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_external_dsh_launch(entry)),
        "only the bundled runtime may start: {:?}",
        launches_at(&launch)
    );

    // Another provider still works beside the bundled runtime.
    let codex = service.thread(&project, "codex").await;
    service.admit(&codex, "hello").await;
    assert_eq!(service.finished(&codex).await, "completed");

    // Only Orbyn's bundled DeepSeek runtime gets the privacy overlay; an external
    // engine's launch arguments stay untouched.
    for entry in launches_at(&launch) {
        let args = entry["args"].as_array().cloned().unwrap_or_default();
        if args.first().and_then(Value::as_str) == Some(entry_text.as_str()) {
            assert_eq!(args.len(), 5, "{entry}");
            assert_eq!(args[3], "--patch", "{entry}");
            assert_eq!(args[4].as_str(), Some(policy_text.as_str()), "{entry}");
        } else {
            assert!(
                !args.iter().any(|arg| arg.as_str() == Some("--patch")),
                "an external launch must not get Orbyn's overlay: {entry}"
            );
            assert!(
                !args
                    .iter()
                    .any(|arg| arg.as_str() == Some(policy_text.as_str())),
                "an external launch must not get Orbyn's overlay: {entry}"
            );
        }
    }
    service.stop().await;
}

#[tokio::test]
async fn a_missing_runtime_shows_repair_and_keeps_other_providers_available() {
    let dir = TempDir::new();
    let missing = dir.path().join("missing-runtime");
    let launch = dir.path().join("launches");
    let options = options(&dir, Some(&missing), &launch);
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();

    let deepseek = listed(&service, "deepseek")
        .await
        .expect("DeepSeek is listed for repair");
    assert_eq!(deepseek["installed"], false, "{deepseek}");
    let problem = deepseek["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("missing"), "{problem}");
    assert!(problem.contains("Repair Orbyn"), "{problem}");
    assert!(deepseek["path"].is_null(), "{deepseek}");

    // Claude and Codex stay listed; Codex still runs a turn.
    assert!(listed(&service, "codex").await.is_some());
    assert!(listed(&service, "claude").await.is_some());
    assert_eq!(listed(&service, "codex").await.unwrap()["installed"], true);
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let codex = service.thread(&project, "codex").await;
    service.admit(&codex, "hello").await;
    assert_eq!(service.finished(&codex).await, "completed");

    // No external installer or vendor page is offered for DeepSeek, and no dsh ran.
    let installs = service.json("/api/engines/deepseek/installs").await;
    assert!(installs.get("install_command").is_none(), "{installs}");
    assert!(installs.get("vendor_page").is_none(), "{installs}");
    let providers = service.json("/api/providers").await;
    assert!(
        providers["install_commands"].get("deepseek").is_none(),
        "{providers}"
    );
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_external_dsh_launch(entry))
    );
    // The shared readiness record is the provider UI's source for the Repair Orbyn state.
    let repair = readiness(&service, "deepseek").await;
    assert_repair_readiness(&repair, problem);
    service.stop().await;
}

#[tokio::test]
async fn an_altered_runtime_shows_repair_and_never_invokes_an_external_runtime() {
    let dir = TempDir::new();
    let runtime = fixture_runtime(&dir.path().join("runtime"));
    // Alter one staged file after the manifest was written.
    std::fs::write(runtime.join(ENTRY), "// tampered entry\n").unwrap();
    let launch = dir.path().join("launches");
    let options = options(&dir, Some(&runtime), &launch);
    let (service, _) = setup(&dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();

    let deepseek = listed(&service, "deepseek")
        .await
        .expect("DeepSeek is listed for repair");
    assert_eq!(deepseek["installed"], false, "{deepseek}");
    let problem = deepseek["problem"].as_str().unwrap_or_default();
    assert!(problem.contains("Repair Orbyn"), "{problem}");
    assert!(
        problem.contains("altered") || problem.contains("damaged"),
        "{problem}"
    );
    assert!(listed(&service, "codex").await.unwrap()["installed"] == true);
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_external_dsh_launch(entry)),
        "a damaged runtime must never fall back to a dsh on PATH"
    );
    let installs = service.json("/api/engines/deepseek/installs").await;
    assert!(installs.get("install_command").is_none(), "{installs}");
    let repair = readiness(&service, "deepseek").await;
    assert_repair_readiness(&repair, problem);
    service.stop().await;
}
