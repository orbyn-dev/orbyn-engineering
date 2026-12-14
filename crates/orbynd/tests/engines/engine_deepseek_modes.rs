//! DeepSeek Harness (`dsh`) found on PATH and driven through a real service: version probe,
//! permission modes, per-run `DSH_PERMISSION_MODE` env, and install/vendor metadata when missing.

use crate::support;

use serde_json::{Value, json};
use support::*;

async fn deepseek_service_with(dir: &TempDir, extra: &[(&str, &str)]) -> (Service, String, String) {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let name = format!("dsh{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(FAKE, bin.join(name)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let launch = dir.path().join("launches");
    let mut env = vec![
        ("PATH".into(), path.to_string_lossy().into_owned()),
        (
            "ORBYN_FAKE_LAUNCH_FILE".into(),
            launch.to_string_lossy().into_owned(),
        ),
    ];
    env.extend(extra.iter().map(|(k, v)| ((*k).into(), (*v).into())));
    let options = Options {
        env,
        ..Options::default()
    };
    let (service, _) = setup(dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread_on_dsh = service.thread(&project, "deepseek").await;
    (service, project, thread_on_dsh)
}

#[tokio::test]
async fn deepseek_probes_version_asks_and_states_dsh_permission_mode_per_run() {
    let dir = TempDir::new();
    let (service, project, thread) = deepseek_service_with(
        &dir,
        &[
            ("FAKE_VERSION", "0.9.4"),
            ("DSH_PERMISSION_MODE", "danger-full-access"),
        ],
    )
    .await;

    let engines = service.json("/api/engines").await;
    let deepseek = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "deepseek")
        .expect("deepseek found on PATH");
    assert_eq!(deepseek["installed"], true);
    assert_eq!(deepseek["version"], "0.9.4");
    assert_eq!(deepseek["capabilities"]["approvals"], true);
    assert_eq!(deepseek["capabilities"]["managed"], true);
    assert_eq!(
        deepseek["capabilities"]["permission_modes"],
        json!(["supervised", "auto_edits", "full_access"])
    );

    // DeepSeek asks, so it has no never-asks notice to accept first.
    let notice = service
        .get(&format!("/api/projects/{project}/engines/deepseek/notice"))
        .send()
        .await
        .unwrap();
    assert_eq!(notice.status().as_u16(), 404);

    async fn launched_entry(service: &Service, thread: &str, mode: &str) -> Value {
        let (code, saved) = service
            .patch(thread, json!({ "permission_mode": mode }))
            .await;
        assert_eq!(code, 200, "{saved}");
        service.admit(thread, "hello").await;
        assert_eq!(service.finished(thread).await, "completed", "{mode}");
        service
            .launches()
            .into_iter()
            .rfind(|entry| entry["mode"] == "acp")
            .expect("an ACP launch")
    }

    for (mode, expected_env) in [
        ("supervised", "workspace-write"),
        ("auto_edits", "workspace-write"),
        ("auto", "workspace-write"),
        ("full_access", "danger-full-access"),
    ] {
        let launch = launched_entry(&service, &thread, mode).await;
        assert_eq!(launch["args"], json!(["--profile", "acp"]), "{mode}");
        assert_eq!(
            launch["dsh_permission_mode"], expected_env,
            "mode={mode}: {launch}"
        );
    }
    service.stop().await;
}

#[tokio::test]
async fn missing_deepseek_exposes_install_command_and_github_vendor_page() {
    let dir = TempDir::new();
    let empty_bin = dir.path().join("empty-bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    #[cfg(unix)]
    if let Some(path) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&path)
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
    {
        let _ = std::os::unix::fs::symlink(found, empty_bin.join("git"));
    }
    let options = Options {
        env: vec![
            ("ORBYN_NO_LOGIN_SHELL".into(), "1".into()),
            ("HOME".into(), dir.path().to_string_lossy().into_owned()),
            (
                "USERPROFILE".into(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".into(), empty_bin.to_string_lossy().into_owned()),
        ],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;

    let engines = service.json("/api/engines").await;
    assert!(
        engines
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["id"] != "deepseek" || entry["installed"] == false),
        "{engines}"
    );

    let providers = service.json("/api/providers").await;
    assert_eq!(
        providers["install_commands"]["deepseek"].as_str(),
        Some("npm install -g @deepseek-ai/dsh"),
        "{providers}"
    );

    let installs = service.json("/api/engines/deepseek/installs").await;
    assert_eq!(installs["vendor_page"]["domain"], "github.com");
    assert_eq!(
        installs["vendor_page"]["url"],
        "https://github.com/deepseek-ai/deepseek-harness"
    );
    assert_eq!(
        installs["install_command"],
        "npm install -g @deepseek-ai/dsh"
    );

    service.stop().await;
}
