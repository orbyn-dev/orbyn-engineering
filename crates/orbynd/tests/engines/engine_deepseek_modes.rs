//! External DeepSeek Harness CLI through a real service: PATH discovery, passive auth
//! probe, external dsh launch args, permission modes, telemetry opt-out, named-instance
//! environment, missing-CLI install guidance, Locate executable, and SessionLost handoff.
//! The fixture "dsh" is the fake engine binary; it is not DeepSeek Harness.

use crate::support;

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::*;

fn fake_binary(dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let binary = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(FAKE, &binary).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    binary
}

fn base_env(
    dir: &TempDir,
    bin: &Path,
    dsh_home: &Path,
    launch: &Path,
    extra: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(dsh_home).unwrap();
    // Workspace validation needs Git even when the fixture has no dsh.
    #[cfg(unix)]
    {
        let path = std::env::var_os("PATH").expect("Git must be on PATH");
        let git = orbyn_core::host::process::resolve_in("git", &path).expect("Git must be on PATH");
        std::os::unix::fs::symlink(git.path, bin.join("git")).unwrap();
    }
    let mut env = vec![
        // No workstation PATH, including npm shims, and no login-shell discovery.
        (
            "PATH".into(),
            std::env::join_paths([bin])
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        ),
        ("ORBYN_NO_LOGIN_SHELL".into(), "1".into()),
        #[cfg(windows)]
        ("PATHEXT".into(), ".EXE".into()),
        ("HOME".into(), home.to_string_lossy().into_owned()),
        ("DSH_HOME".into(), dsh_home.to_string_lossy().into_owned()),
        ("DEEPSEEK_API_KEY".into(), String::new()),
        (
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        ),
        ("FAKE_VERSION".into(), "0.3.0-rc.4".into()),
    ];
    // Isolate user installs, retaining ProgramFiles for Git for Windows.
    for key in [
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "NVM_SYMLINK",
        "N_PREFIX",
        "NPM_CONFIG_PREFIX",
    ] {
        env.push((key.into(), home.to_string_lossy().into_owned()));
    }
    env.extend(extra);
    env
}

fn options(env: Vec<(String, String)>) -> Options {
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

async fn readiness(service: &Service, id: &str) -> Value {
    service
        .json(&format!("/api/engines/{id}/readiness?refresh=true"))
        .await
}

fn launches_at(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn is_dsh_launch(launch: &Value) -> bool {
    launch["mode"] == "acp"
        && launch["args"].as_array().is_some_and(|args| {
            args.first().and_then(Value::as_str) == Some("--profile")
                && args.get(1).and_then(Value::as_str) == Some("acp")
        })
}

#[tokio::test]
async fn external_dsh_is_discovered_and_passive_auth_reads_dsh_home_and_ambient_key() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    let dsh = fake_binary(&bin, "dsh");
    let dsh_home = dir.path().join("dsh-home");
    let launch = dir.path().join("launches");
    let env = base_env(&dir, &bin, &dsh_home, &launch, Vec::new());
    let (service, _) = setup(&dir, options(env), "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();

    let deepseek = listed(&service, "deepseek")
        .await
        .expect("external dsh is discovered on PATH");
    assert_eq!(deepseek["installed"], true, "{deepseek}");
    assert_eq!(deepseek["name"], "DeepSeek Harness");
    assert_eq!(deepseek["version"], "0.3.0-rc.4");
    assert_eq!(deepseek["auth"], "logged_out");
    assert_eq!(deepseek["tier"], "acp");
    assert_eq!(
        std::fs::canonicalize(deepseek["path"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&dsh).unwrap()
    );
    assert_eq!(
        deepseek["capabilities"]["permission_modes"],
        json!(["supervised", "auto_edits", "full_access"])
    );
    assert!(deepseek["problem"].is_null(), "{deepseek}");
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_dsh_launch(entry)),
        "passive probing must not start dsh: {:?}",
        launches_at(&launch)
    );

    // With no credential source, readiness fails at Authenticated (never green).
    let unauthed = readiness(&service, "deepseek").await;
    assert_eq!(
        unauthed["first_failing_step"], "authenticated",
        "{unauthed}"
    );
    assert_eq!(unauthed["runtime"]["source"], "external");
    assert_eq!(unauthed["stages"][2]["status"], "failed");
    assert_eq!(unauthed["stages"][3]["status"], "not_checked");
    assert_eq!(unauthed["stages"][4]["status"], "not_checked");

    // DSH_HOME .env credentials flip the passive probe to LoggedIn, and removing them back.
    std::fs::write(
        dsh_home.join(".env"),
        "DEEPSEEK_API_KEY=sk-ambient-dsh-file\n",
    )
    .unwrap();
    service.post("/api/engines/refresh").send().await.unwrap();
    assert_eq!(
        listed(&service, "deepseek").await.unwrap()["auth"],
        "logged_in"
    );
    std::fs::remove_file(dsh_home.join(".env")).unwrap();
    service.post("/api/engines/refresh").send().await.unwrap();
    assert_eq!(
        listed(&service, "deepseek").await.unwrap()["auth"],
        "logged_out"
    );

    // Ambient DEEPSEEK_API_KEY is a passive credential source too.
    let second = TempDir::new();
    let second_bin = second.path().join("bin");
    let second_launch = second.path().join("launches");
    let second_home = second.path().join("dsh-home");
    fake_binary(&second_bin, "dsh");
    let env = base_env(
        &second,
        &second_bin,
        &second_home,
        &second_launch,
        vec![("DEEPSEEK_API_KEY".into(), "sk-live-ambient".into())],
    );
    let (service2, _) = setup(&second, options(env), "codex").await;
    service2.post("/api/engines/refresh").send().await.unwrap();
    assert_eq!(
        listed(&service2, "deepseek").await.unwrap()["auth"],
        "logged_in"
    );
    service2.stop().await;
    service.stop().await;
}

#[tokio::test]
async fn deepseek_runs_external_dsh_with_modes_named_env_and_no_privacy_patch() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    let dsh = fake_binary(&bin, "dsh");
    let dsh_home = dir.path().join("dsh-home");
    let launch = dir.path().join("launches");
    let env = base_env(&dir, &bin, &dsh_home, &launch, Vec::new());
    let (service, _) = setup(&dir, options(env), "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "deepseek").await;

    for (mode, expected) in [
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
            .rfind(is_dsh_launch)
            .unwrap_or_else(|| panic!("no dsh launch for {mode}"));
        assert_eq!(record["args"], json!(["--profile", "acp"]));
        assert!(
            !record["args"]
                .as_array()
                .unwrap()
                .iter()
                .any(|arg| arg == "--patch")
        );
        assert_eq!(record["dsh_permission_mode"], expected, "{mode}");
        assert_eq!(record["dsh_telemetry_disabled"], "1", "{mode}");
        assert_eq!(
            record["dsh_home"].as_str().unwrap().to_owned(),
            dsh_home.to_string_lossy()
        );
        // No keychain secret is bound in this fixture, so the launched environment stays keyless.
        assert_eq!(record["deepseek_api_key_set"], false, "{mode}");
    }

    // A named instance keeps its plain env, DSH_HOME and permission mode authority.
    let instance_home = dir.path().join("instance-dsh-home");
    std::fs::create_dir_all(&instance_home).unwrap();
    std::fs::write(
        instance_home.join(".env"),
        "DEEPSEEK_API_KEY=sk-instance-file\n",
    )
    .unwrap();
    let response = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "provider_instances": [{
            "id": "ds-work",
            "driver": "deepseek",
            "name": "DeepSeek Work",
            "enabled": true,
            "environment": {
                "DEEPSEEK_TEST_FLAG": "from-instance-env",
                "DSH_HOME": instance_home.to_string_lossy(),
                "DSH_PERMISSION_MODE": "danger-full-access",
                "DSH_TELEMETRY_DISABLED": "0"
            }
        }] } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    service.post("/api/engines/refresh").send().await.unwrap();
    let instance = listed(&service, "ds-work")
        .await
        .expect("the named DeepSeek instance is listed");
    assert_eq!(instance["instance_of"], "deepseek");
    assert_eq!(instance["installed"], true, "{instance}");
    assert_eq!(instance["auth"], "logged_in", "{instance}");
    assert_eq!(
        std::fs::canonicalize(instance["path"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&dsh).unwrap()
    );

    let work = service.thread(&project, "ds-work").await;
    let (code, saved) = service
        .patch(&work, json!({ "permission_mode": "supervised" }))
        .await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&work, "hello").await;
    assert_eq!(service.finished(&work).await, "completed");
    let record = launches_at(&launch)
        .into_iter()
        .rfind(is_dsh_launch)
        .expect("the named instance launched dsh");
    assert_eq!(record["args"], json!(["--profile", "acp"]));
    assert_eq!(record["dsh_permission_mode"], "workspace-write");
    assert_eq!(record["dsh_telemetry_disabled"], "1");
    assert_eq!(
        record["dsh_home"].as_str().unwrap().to_owned(),
        instance_home.to_string_lossy()
    );
    assert!(
        record["env"]
            .as_array()
            .unwrap()
            .iter()
            .any(|name| name == "DEEPSEEK_TEST_FLAG"),
        "named instance plain env reaches dsh: {record}"
    );

    // Another provider still works beside external DeepSeek.
    let codex = service.thread(&project, "codex").await;
    service.admit(&codex, "hello").await;
    assert_eq!(service.finished(&codex).await, "completed");

    // No launch anywhere passes Orbyn's old privacy overlay.
    for entry in launches_at(&launch) {
        let args = entry["args"].as_array().cloned().unwrap_or_default();
        assert!(
            !args.iter().any(|arg| arg.as_str() == Some("--patch")),
            "external dsh must not get Orbyn's old overlay: {entry}"
        );
    }
    service.stop().await;
}

#[tokio::test]
async fn missing_dsh_offers_install_guidance_and_locate_executable_saves_an_override() {
    let dir = TempDir::new();
    // Refuse to probe a workstation dsh in the system directories added outside PATH.
    use orbyn_core::host::child_env::{Install, tool_dirs};
    let system = Install {
        program_files: std::env::var_os("ProgramFiles").map(PathBuf::from),
        system_root: std::env::var_os("SystemRoot").map(PathBuf::from),
        ..Install::default()
    };
    let roots = tool_dirs(&system, cfg!(windows));
    #[cfg(unix)]
    assert!(
        orbyn_core::host::process::resolve_in("dsh", &std::env::join_paths(roots).unwrap())
            .is_none(),
        "system dsh would invalidate the missing-CLI fixture"
    );
    #[cfg(windows)]
    for root in roots {
        for name in ["dsh.exe", "dsh.ps1"] {
            assert!(
                !root.join(name).is_file(),
                "system dsh would invalidate the missing-CLI fixture"
            );
        }
    }
    let empty = dir.path().join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    let dsh_home = dir.path().join("dsh-home");
    let launch = dir.path().join("launches");
    let env = base_env(&dir, &empty, &dsh_home, &launch, Vec::new());
    let (service, _) = setup(&dir, options(env), "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();

    let installs = service.json("/api/engines/deepseek/installs").await;
    // Uninstalled DeepSeek uses the shared external-CLI npm plan and upstream vendor page.
    assert_eq!(
        installs["install_command"], "npm install -g --ignore-scripts @deepseek-ai/dsh",
        "{installs}"
    );
    assert_eq!(
        installs["vendor_page"]["domain"], "github.com",
        "{installs}"
    );
    let providers = service.json("/api/providers").await;
    assert_eq!(
        providers["install_commands"]["deepseek"],
        "npm install -g --ignore-scripts @deepseek-ai/dsh",
        "{providers}"
    );
    let missing = readiness(&service, "deepseek").await;
    assert_eq!(missing["runtime"]["source"], "external");
    assert_eq!(missing["first_failing_step"], "runtime_installed");
    assert_eq!(missing["actions"], json!(["locate_executable", "recheck"]));
    assert!(
        launches_at(&launch)
            .iter()
            .all(|entry| !is_dsh_launch(entry)),
        "a missing dsh must not fall back to another launch"
    );

    // Locate executable saves an absolute path for DeepSeek like any external provider.
    let custom = fake_binary(dir.path(), "custom-dsh");
    let response = service
        .client
        .put(format!("{}/api/engines/deepseek/executable", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "path": custom.to_string_lossy() }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let view: Value = response.json().await.unwrap();
    assert_eq!(view["runtime"]["source"], "external", "{view}");
    assert_eq!(view["override_path"], custom.to_string_lossy().as_ref());
    assert_eq!(view["validation"], "ok", "{view}");

    service.post("/api/engines/refresh").send().await.unwrap();
    let deepseek = listed(&service, "deepseek")
        .await
        .expect("the override makes DeepSeek discoverable");
    assert_eq!(deepseek["installed"], true, "{deepseek}");
    assert_eq!(deepseek["path"], custom.to_string_lossy().as_ref());
    // Locating the program only finds it; the passive probe still sees no credential source.
    assert_eq!(deepseek["auth"], "logged_out");
    let found = readiness(&service, "deepseek").await;
    assert_eq!(found["first_failing_step"], "authenticated", "{found}");
    assert_eq!(found["runtime"]["source"], "external");
    service.stop().await;
}

#[tokio::test]
async fn old_deepseek_session_id_uses_session_lost_handoff_and_keeps_history_readable() {
    let dir = TempDir::new();
    let bin = dir.path().join("bin");
    fake_binary(&bin, "dsh");
    let dsh_home = dir.path().join("dsh-home");
    let launch = dir.path().join("launches");
    let sessions = dir.path().join("native-sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(sessions.join("sessions.json"), "[]\n").unwrap();
    let env = base_env(
        &dir,
        &bin,
        &dsh_home,
        &launch,
        vec![(
            "ORBYN_FAKE_ACP_NATIVE".into(),
            sessions.to_string_lossy().into_owned(),
        )],
    );
    let (service, _) = setup(&dir, options(env), "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, "deepseek").await;

    service.admit(&thread, "first").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let first_events = service.all_events(&thread).await;
    assert!(
        first_events
            .iter()
            .any(|event| event["event"].to_string().contains("hello from acp")),
        "first answer is recorded: {first_events:?}"
    );
    let after_first = first_events.last().and_then(|event| event["seq"].as_i64());

    // The fake native session list is empty, so the stored session id cannot resume.
    // DeepSeek's ACP driver maps that to SessionLost and the run retries with a handoff.
    service.admit(&thread, "second").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let launches = launches_at(&launch);
    assert!(
        launches.iter().any(|entry| entry["mode"] == "acp-load"),
        "the stored session was resumed first: {launches:?}"
    );
    let mut events = first_events.clone();
    events.extend(
        service
            .events_until(&thread, after_first, |event| {
                matches!(
                    event["event"]["type"].as_str(),
                    Some("RUN_FINISHED" | "RUN_ERROR")
                )
            })
            .await,
    );
    assert!(
        events
            .iter()
            .any(|event| event["event"]["name"] == "engine.session_lost"),
        "SessionLost handoff event is recorded: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event["event"].to_string().contains("hello from acp")),
        "existing thread history remains readable: {events:?}"
    );
    service.stop().await;
}
