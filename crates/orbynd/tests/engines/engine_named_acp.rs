//! Copilot, Devin and Droid found on PATH and driven through a real service. The real CLIs are not
//! installed here, so the fake ACP agent stands in under each program name: this proves Orbyn finds the
//! program, starts it with its own arguments and runs a turn, not what the vendor's agent does.

use crate::support;

use serde_json::{Value, json};
use support::*;

async fn named_service(dir: &TempDir, program: &str) -> (Service, String, String) {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(FAKE, bin.join(name)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let launch = dir.path().join("launches");
    let options = Options {
        env: vec![
            ("PATH".into(), path.to_string_lossy().into_owned()),
            (
                "ORBYN_FAKE_LAUNCH_FILE".into(),
                launch.to_string_lossy().into_owned(),
            ),
        ],
        ..Options::default()
    };
    let (service, _thread) = setup(dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = service.thread(&project, program).await;
    (service, project, thread)
}

async fn found(service: &Service, id: &str) -> Value {
    let engines = service.json("/api/engines").await;
    engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == id)
        .unwrap_or_else(|| panic!("{id} listed: {engines}"))
        .clone()
}

async fn run_to_completion(program: &str, args: Value, never_asks: bool) {
    let dir = TempDir::new();
    let (service, project, thread) = named_service(&dir, program).await;
    assert_eq!(found(&service, program).await["installed"], true);
    if never_asks {
        let notice = format!("/api/projects/{project}/engines/{program}/notice/acknowledge");
        let (code, body) = service.send(&notice, json!(null)).await;
        assert_eq!(code, 200, "{body}");
        let (code, saved) = service
            .patch(&thread, json!({ "permission_mode": "no_approvals" }))
            .await;
        assert_eq!(code, 200, "{saved}");
    }
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let launches = service.launches();
    let acp = launches
        .iter()
        .rfind(|entry| entry["mode"] == "acp")
        .expect("an ACP launch");
    assert_eq!(acp["args"], args, "{launches:?}");
    service.stop().await;
}

#[tokio::test]
async fn copilot_found_on_path_starts_with_its_acp_arguments_and_runs_a_turn() {
    run_to_completion(
        "copilot",
        json!(["--no-auto-update", "--acp", "--stdio"]),
        false,
    )
    .await;
}

#[tokio::test]
async fn devin_found_on_path_starts_with_its_acp_arguments_and_runs_a_turn() {
    run_to_completion("devin", json!(["acp"]), false).await;
}

#[tokio::test]
async fn droid_found_on_path_starts_with_its_acp_arguments_after_its_notice() {
    run_to_completion("droid", json!(["exec", "--output-format", "acp"]), true).await;
}
