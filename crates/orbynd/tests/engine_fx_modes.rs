//! fx found on PATH and driven through a real service: the modes it lists, the mode flag every run launches with, and what a saved mode outside them does.

mod support;

use serde_json::{Value, json};
use support::*;

async fn fx_service(dir: &TempDir) -> (Service, String, String) {
    fx_service_with(dir, &[]).await
}

async fn fx_service_with(dir: &TempDir, extra: &[(&str, &str)]) -> (Service, String, String) {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let name = format!("fx{}", std::env::consts::EXE_SUFFIX);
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
async fn fx_lists_its_three_modes_and_states_the_run_mode_at_launch() {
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
    assert_eq!(fx["capabilities"]["approvals"], true);
    assert_eq!(fx["capabilities"]["managed"], true);
    assert_eq!(
        fx["capabilities"]["permission_modes"],
        json!(["supervised", "auto", "full_access"])
    );

    // fx asks, so it has no never-asks notice to accept first.
    let notice = service
        .get(&format!("/api/projects/{project}/engines/fx/notice"))
        .send()
        .await
        .unwrap();
    assert_eq!(notice.status().as_u16(), 404);

    // The args of the last ACP launch after a run in `mode`.
    async fn launched(service: &Service, thread: &str, mode: &str) -> Value {
        let (code, saved) = service
            .patch(thread, json!({ "permission_mode": mode }))
            .await;
        assert_eq!(code, 200, "{saved}");
        service.admit(thread, "hello").await;
        assert_eq!(service.finished(thread).await, "completed", "{mode}");
        service
            .launches()
            .iter()
            .rfind(|entry| entry["mode"] == "acp")
            .expect("an ACP launch")["args"]
            .clone()
    }
    // Every run states fx's mode, which outranks the mode fx saved for itself. Auto-accept edits is not
    // offered, so a thread saved with it runs Supervised.
    assert_eq!(
        launched(&service, &thread, "supervised").await,
        json!(["acp", "--ask"])
    );
    assert_eq!(
        launched(&service, &thread, "auto").await,
        json!(["acp", "--auto"])
    );
    assert_eq!(
        launched(&service, &thread, "full_access").await,
        json!(["acp", "--full-access"])
    );
    assert_eq!(
        launched(&service, &thread, "auto_edits").await,
        json!(["acp", "--ask"])
    );
    service.stop().await;
}

/// fx's effort rides the ACP session's own config option, as any ACP engine's does. The fake agent stands
/// in for it: the real `fx` is not installed here, so the option id and levels fx reports are unobserved.
#[tokio::test]
async fn fx_effort_is_the_sessions_config_option_chosen_per_model_and_sent_before_the_prompt() {
    let dir = TempDir::new();
    let (service, _project, thread) =
        fx_service_with(&dir, &[("ORBYN_FAKE_ACP_SESSIONS", "1")]).await;

    // The catalog reads each model's own options from a probe session; the large model reports effort.
    let catalog = service.json("/api/engines/fx/models").await;
    let models = catalog["models"].as_array().expect("models");
    assert_eq!(models[0]["options"], json!([]), "{catalog}");
    let effort = &models[1]["options"][0];
    assert_eq!(effort["id"], "config:effort", "{catalog}");
    assert_eq!(effort["values"][1]["id"], "max", "{catalog}");

    let (code, saved) = service
        .patch(
            &thread,
            json!({
                "permission_mode": "supervised",
                "model": "acp-large",
                "options": { "config:effort": "max" },
            }),
        )
        .await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "completed");

    let launches = service.launches();
    let position = |mode: &str, needle: &str| {
        launches.iter().rposition(|entry| {
            entry["mode"] == mode && entry["args"][0].to_string().contains(needle)
        })
    };
    let model = position("acp-model", "acp-large").expect("the chosen model reached fx");
    let effort = position("acp-config", "max").expect("the chosen effort reached fx");
    assert!(
        effort > model,
        "effort follows the model it belongs to: {launches:?}"
    );
    let prompt = position("acp-prompt", "session/prompt").expect("the prompt reached fx");
    assert!(
        effort < prompt,
        "effort is sent before the prompt, not after it: {launches:?}"
    );
    assert!(
        launches[effort]["args"][0]
            .as_str()
            .is_some_and(|line| line.contains("set_config_option") && line.contains("effort")),
        "{launches:?}"
    );
    service.stop().await;
}

/// fx with no sign-in refuses its handshake with -32600 and a sentence of its own. The run raises the same sign-in
/// event as any engine, and the engine's start issue reads signed out.
#[tokio::test]
async fn fx_without_a_sign_in_raises_the_sign_in_event_and_reads_signed_out() {
    let dir = TempDir::new();
    let (service, project, thread) =
        fx_service_with(&dir, &[("ORBYN_FAKE_ACP_FX_NO_SIGN_IN", "1")]).await;
    let notice_path = format!("/api/projects/{project}/engines/fx/notice");
    let (code, _) = service
        .send(&format!("{notice_path}/acknowledge"), json!(null))
        .await;
    assert_eq!(code, 200);
    let (code, saved) = service
        .patch(&thread, json!({ "permission_mode": "no_approvals" }))
        .await;
    assert_eq!(code, 200, "{saved}");
    service.admit(&thread, "hello").await;
    assert_eq!(service.finished(&thread).await, "failed");
    let events = service.all_events(&thread).await;
    let shown = serde_json::to_string(&events).unwrap();
    assert!(shown.contains("engine.sign_in_required"), "{shown}");
    assert!(
        shown
            .contains("This engine is not signed in. Sign in through its own CLI, then try again."),
        "{shown}"
    );

    let engines = service.json("/api/engines").await;
    let fx = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "fx")
        .expect("fx found on PATH");
    assert_eq!(fx["start_issue"]["kind"], "signed_out", "{fx}");
    service.stop().await;
}

/// fx lists its provider and its model as two config options in the model category. The catalog lists the
/// models of the `model` option and keeps the provider as a separate option, not as a model.
#[tokio::test]
async fn fx_models_are_its_model_option_and_the_provider_stays_a_setting() {
    let dir = TempDir::new();
    let (service, _project, _thread) =
        fx_service_with(&dir, &[("ORBYN_FAKE_ACP_FX_OPTIONS", "1")]).await;

    let catalog = service.json("/api/engines/fx/models").await;
    let ids: Vec<&str> = catalog["models"]
        .as_array()
        .expect("models")
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["qwen-small", "qwen-large"], "{catalog}");

    let options = catalog["options"].as_array().expect("options");
    let provider = options
        .iter()
        .find(|option| option["id"] == "config:provider")
        .unwrap_or_else(|| panic!("provider is a separate option: {catalog}"));
    assert_eq!(provider["values"].as_array().unwrap().len(), 4, "{catalog}");
    assert!(
        options.iter().any(|option| option["id"] == "config:effort"),
        "{catalog}"
    );
    assert!(
        options.iter().all(|option| option["id"] != "config:model"),
        "{catalog}"
    );
    service.stop().await;
}
