//! fx, an engine that never asks before it acts, found on PATH and driven through a real service:
//! the one mode it lists, the notice a project accepts first, and what a saved mode outside it does.

mod support;

use serde_json::{Value, json};
use support::*;

async fn fx_service(dir: &TempDir) -> (Service, String, String) {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let name = format!("fx{}", std::env::consts::EXE_SUFFIX);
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
    let (service, thread) = setup(dir, options, "codex").await;
    service.post("/api/engines/refresh").send().await.unwrap();
    let project = service.json("/api/projects").await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread_on_fx = service.thread(&project, "fx").await;
    let _ = thread;
    (service, project, thread_on_fx)
}

async fn run(service: &Service, thread: &str) -> (u16, Value) {
    service
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({ "prompt": "hello" }),
        )
        .await
}

#[tokio::test]
async fn fx_lists_only_no_approvals_and_needs_its_notice_before_its_mode() {
    let dir = TempDir::new();
    let (service, project, thread) = fx_service(&dir).await;

    let engines = service.json("/api/engines").await;
    let fx = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "fx")
        .expect("fx found on PATH");
    assert_eq!(fx["installed"], true);
    assert_eq!(
        fx["capabilities"]["permission_modes"],
        json!(["no_approvals"])
    );

    // The notice is unread, and the first run is refused with the engine and project beside the code.
    let notice_path = format!("/api/projects/{project}/engines/fx/notice");
    let notice = service.json(&notice_path).await;
    assert_eq!(notice["acknowledged"], false, "{notice}");
    let (code, body) = run(&service, &thread).await;
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["code"], "engine_notice_required", "{body}");
    assert_eq!(body["engine"], "fx", "{body}");
    assert_eq!(body["project_id"], json!(project), "{body}");
    assert_eq!(
        body["message"], "Read and accept the fx notice for this project before the first run.",
        "{body}"
    );

    // Accepting is idempotent and is what the next read reports.
    let (code, first) = service
        .send(&format!("{notice_path}/acknowledge"), json!(null))
        .await;
    assert_eq!(code, 200, "{first}");
    assert_eq!(first["acknowledged"], true);
    assert!(first["acknowledged_at"].is_string());
    let (code, again) = service
        .send(&format!("{notice_path}/acknowledge"), json!(null))
        .await;
    assert_eq!((code, &again), (200, &first));
    assert_eq!(service.json(&notice_path).await, first);

    // With the notice accepted, a thread saved Supervised or Auto-accept edits is refused: a never-asks engine does
    // not run those Supervised, it asks the person to choose No approvals.
    for mode in ["supervised", "auto_edits"] {
        let (code, saved) = service
            .patch(&thread, json!({ "permission_mode": mode }))
            .await;
        assert_eq!(code, 200, "{saved}");
        let (code, body) = run(&service, &thread).await;
        assert_eq!(code, 409, "{mode}: {body}");
        assert_eq!(body["code"], "engine_mode_refused", "{body}");
        assert_eq!(body["engine"], "fx", "{body}");
        assert_eq!(body["mode"], mode, "{body}");
        assert_eq!(body["allowed"], json!(["no_approvals"]), "{body}");
    }

    // Saved in the one mode fx lists, the run goes through the fake agent over ACP.
    let (code, saved) = service
        .patch(&thread, json!({ "permission_mode": "no_approvals" }))
        .await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let launches = service.launches();
    let acp = launches
        .iter()
        .rfind(|entry| entry["mode"] == "acp")
        .expect("an ACP launch");
    assert_eq!(acp["args"], json!(["acp"]));
    service.stop().await;
}
