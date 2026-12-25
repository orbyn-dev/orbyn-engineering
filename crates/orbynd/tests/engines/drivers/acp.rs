use serde_json::{Value, json};

use super::support::{FAKE, Options, Service, TempDir, setup, text_of, types_of};
use super::{assert_no_reply, custom_engine, wait_running};

#[tokio::test]
async fn an_acp_update_for_another_session_does_not_make_a_silent_prompt_a_reply() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service.admit(&thread, "[stray] [silent]").await;
    assert_no_reply(&service, &thread).await;
    assert!(!text_of(&service.all_events(&thread).await).contains("STRAY"));
}

#[tokio::test]
async fn acp_agent_runs_and_is_gated() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service
        .patch(&thread, json!({ "permission_mode": "supervised" }))
        .await;
    service.admit(&thread, "[approve]").await;
    let approval = service.pending().await;
    assert_eq!(approval["kind"], "command");
    service.decide(approval["id"].as_str().unwrap(), true).await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(text_of(&events), "option once");
    assert!(types_of(&events).iter().any(|t| t == "TOOL_CALL_RESULT"));
}

#[tokio::test]
async fn acp_cancel_reaches_the_agent() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    let run = service.admit(&thread, "[hang]").await;
    wait_running(&service, &thread).await;
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(service.finished(&thread).await, "cancelled");
}

#[tokio::test]
async fn an_acp_run_ignores_another_sessions_updates_and_unknown_replies() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service.admit(&thread, "[stray]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    // The run stayed open past the stray frames and kept only its own answer.
    assert_eq!(text_of(&events), "hello from acp");
}

#[tokio::test]
async fn an_acp_turn_that_stopped_early_or_unexplained_is_not_success() {
    for (tag, expected) in [
        (
            "refusal",
            "The provider refused this request due to content-filter or policy restrictions. \
             Modify your prompt or run /compact to clear earlier context, then try again.",
        ),
        ("max_tokens", "it ran out of tokens"),
        ("no-stop-reason", "it did not say why"),
    ] {
        let dir = TempDir::new();
        let (service, _) = setup(&dir, Options::default(), "codex").await;
        custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
        let projects = service.json("/api/projects").await;
        let thread = service
            .thread(projects[0]["id"].as_str().unwrap(), "custom")
            .await;
        service.admit(&thread, &format!("[{tag}]")).await;
        assert_eq!(service.finished(&thread).await, "failed", "{tag}");
        let events = service.all_events(&thread).await;
        assert!(
            events
                .iter()
                .any(|event| event.to_string().contains(expected)),
            "{tag}: {events:?}"
        );
    }
}

/// The `initialize` params the fake ACP agent recorded, one per handshake.
fn acp_initializes(file: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|entry| entry["mode"] == "acp-initialize")
        // The model preflight opens its own agent in a temporary probe directory.
        .filter(|entry| {
            !entry["cwd"]
                .as_str()
                .and_then(|path| std::path::Path::new(path).file_name())
                .is_some_and(|name| name.to_string_lossy().starts_with("orbyn-probe-"))
        })
        .map(|entry| serde_json::from_str(entry["args"][0].as_str().unwrap()).unwrap())
        .collect()
}

async fn acp_turn_with(env: Vec<(String, String)>, dir: &TempDir) -> Vec<Value> {
    let file = dir.path().join("launches");
    let mut env = env;
    env.push((
        "ORBYN_FAKE_LAUNCH_FILE".into(),
        file.to_string_lossy().into_owned(),
    ));
    let options = Options {
        env,
        ..Options::default()
    };
    let (service, _) = setup(dir, options, "codex").await;
    // Auto titles run a separate one-shot ACP session and a model probe (text_model_for), adding
    // initialize frames beside the turn under test. Auto titles default on; turn them off so these
    // handshake tests count only the turn's own handshakes.
    let titles_off = service
        .client
        .put(format!("{}/api/preferences", service.url))
        .bearer_auth(&service.token)
        .json(&json!({ "values": { "auto_thread_titles": false } }))
        .send()
        .await
        .unwrap();
    assert!(titles_off.status().is_success());
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    // A new thread would also initialize ACP for background title generation.
    let (status, _) = service
        .patch(&thread, json!({ "title": "ACP handshake" }))
        .await;
    assert_eq!(status, 200);
    service.admit(&thread, "hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "hello from acp"
    );
    acp_initializes(&file)
}

#[tokio::test]
async fn an_acp_agent_that_answers_version_two_in_its_own_shape_runs_a_turn() {
    let dir = TempDir::new();
    let inits = acp_turn_with(
        vec![
            ("ORBYN_ACP_V2".into(), "1".into()),
            ("ORBYN_FAKE_ACP_VERSION".into(), "2".into()),
        ],
        &dir,
    )
    .await;
    let params = &inits[0];
    assert_eq!(params["protocolVersion"], 2);
    assert_eq!(params["info"]["name"], "orbyn");
    assert_eq!(params["info"], params["clientInfo"]);
    // The elicitation form capability was added with the antigravity ACP work (4c0c4ef04): the
    // version 2 offer advertises it beside terminal auth.
    assert_eq!(
        params["capabilities"],
        json!({"auth": {"terminal": {}}, "elicitation": {"form": {}}})
    );
    assert_eq!(
        params["clientCapabilities"],
        json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false,
            "auth": {"terminal": true}, "elicitation": {"form": {}}})
    );
}

fn acp_v2_async_env() -> Vec<(String, String)> {
    vec![
        ("ORBYN_ACP_V2".into(), "1".into()),
        ("ORBYN_FAKE_ACP_VERSION".into(), "2".into()),
        ("ORBYN_FAKE_ACP_ASYNC_TURN".into(), "1".into()),
    ]
}

async fn acp_v2_async_thread(dir: &TempDir) -> (Service, String) {
    let options = Options {
        env: acp_v2_async_env(),
        ..Options::default()
    };
    let (service, _) = setup(dir, options, "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    (service, thread)
}

#[tokio::test]
async fn an_acp_version_two_turn_ends_on_the_idle_state_update_not_on_the_accepted_prompt() {
    let dir = TempDir::new();
    let (service, thread) = acp_v2_async_thread(&dir).await;
    service.admit(&thread, "hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    // The answer came after the prompt was accepted; the run kept listening until idle.
    assert_eq!(
        text_of(&service.all_events(&thread).await),
        "hello from acp"
    );
}

#[tokio::test]
async fn an_acp_version_two_idle_with_a_bad_stop_reason_fails_the_run() {
    let dir = TempDir::new();
    let (service, thread) = acp_v2_async_thread(&dir).await;
    service.admit(&thread, "[refusal]").await;
    assert_eq!(service.finished(&thread).await, "failed");
}

#[tokio::test]
async fn an_acp_version_two_cancel_ends_with_the_cancelled_idle_state() {
    let dir = TempDir::new();
    let (service, thread) = acp_v2_async_thread(&dir).await;
    let run = service.admit(&thread, "[hang]").await;
    wait_running(&service, &thread).await;
    service
        .send(&format!("/api/runs/{run}/cancel"), json!({}))
        .await;
    assert_eq!(service.finished(&thread).await, "cancelled");
}

#[tokio::test]
async fn an_acp_version_two_terminal_sign_in_with_an_empty_env_list_is_offered_to_copy() {
    let dir = TempDir::new();
    let mut env = vec![
        ("ORBYN_ACP_V2".to_owned(), "1".to_owned()),
        ("ORBYN_FAKE_ACP_VERSION".to_owned(), "2".to_owned()),
        ("ORBYN_FAKE_ACP_TERMINAL_AUTH".to_owned(), "1".to_owned()),
    ];
    env.push((
        "ORBYN_FAKE_LAUNCH_FILE".into(),
        dir.path().join("l").to_string_lossy().into_owned(),
    ));
    let options = Options {
        env,
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service.admit(&thread, "hi").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let engines = service.json("/api/engines").await;
    let custom = engines
        .as_array()
        .unwrap()
        .iter()
        .find(|engine| engine["id"] == "custom")
        .unwrap();
    // The launch command and the method's arguments; Orbyn only shows it, and never runs it.
    let command = custom["sign_in_command"].as_str().unwrap_or_default();
    assert!(command.ends_with(" acp login"), "{custom}");
}

/// Version 2 negotiation is the default since `01d4c6cf7`; an agent that answers 1 still runs
/// (below), so the default offer is what the contract says: version 2 beside version 1's fields.
#[tokio::test]
async fn the_default_acp_handshake_is_version_two() {
    let dir = TempDir::new();
    let inits = acp_turn_with(
        vec![("ORBYN_FAKE_ACP_RECORD_INIT".into(), "1".into())],
        &dir,
    )
    .await;
    assert_eq!(inits.len(), 1);
    assert_eq!(inits[0]["protocolVersion"], 2);
    assert_eq!(inits[0]["info"]["name"], "orbyn");
    assert_eq!(inits[0]["info"], inits[0]["clientInfo"]);
}

/// The escape hatch from version 2 is still there: `ORBYN_ACP_V2=0` offers plain version 1.
#[tokio::test]
async fn the_acp_version_two_opt_out_still_negotiates_plain_version_one() {
    let dir = TempDir::new();
    let inits = acp_turn_with(
        vec![
            ("ORBYN_ACP_V2".into(), "0".into()),
            ("ORBYN_FAKE_ACP_RECORD_INIT".into(), "1".into()),
        ],
        &dir,
    )
    .await;
    assert_eq!(inits.len(), 1);
    assert_eq!(inits[0]["protocolVersion"], 1);
    assert!(inits[0].get("info").is_none() && inits[0].get("capabilities").is_none());
}

#[tokio::test]
async fn an_acp_agent_that_answers_version_one_still_runs_unchanged() {
    let dir = TempDir::new();
    let inits = acp_turn_with(
        vec![
            ("ORBYN_ACP_V2".into(), "1".into()),
            ("ORBYN_FAKE_ACP_RECORD_INIT".into(), "1".into()),
        ],
        &dir,
    )
    .await;
    // With version 2 on, Orbyn offers the same fields to every agent; this one answered 1 and ran.
    assert_eq!(inits[0]["protocolVersion"], 2);
    assert_eq!(inits[0]["clientInfo"]["name"], "orbyn");
}

#[tokio::test]
async fn an_acp_agent_that_rejects_version_two_is_started_again_with_version_one() {
    let dir = TempDir::new();
    let inits = acp_turn_with(
        vec![
            ("ORBYN_ACP_V2".into(), "1".into()),
            ("ORBYN_FAKE_ACP_REJECT_V2".into(), "1".into()),
        ],
        &dir,
    )
    .await;
    assert_eq!(inits[0]["protocolVersion"], 2);
    assert_eq!(inits[1]["protocolVersion"], 1);
    assert!(
        inits[1].get("info").is_none(),
        "the retry is plain version 1"
    );
    assert_eq!(inits[1]["clientInfo"]["name"], "orbyn");
}

#[tokio::test]
async fn an_acp_agent_without_http_mcp_reaches_tools_through_the_stdio_bridge() {
    let dir = TempDir::new();
    let options = Options {
        env: vec![("ORBYN_FAKE_ACP_STDIO_MCP".into(), "1".into())],
        ..Options::default()
    };
    let (service, _) = setup(&dir, options, "codex").await;
    custom_engine(&service, "acp", FAKE, json!(["acp"])).await;
    let projects = service.json("/api/projects").await;
    let thread = service
        .thread(projects[0]["id"].as_str().unwrap(), "custom")
        .await;
    service.admit(&thread, "[bridge]").await;
    assert_eq!(service.finished(&thread).await, "completed");
    let events = service.all_events(&thread).await;
    assert_eq!(
        text_of(&events),
        "bridge true listed tools; call ok; token in argv or env no; endpoint file private; live read ok"
    );
    // The endpoint file lives in the run's folder, which goes with the run.
    let runs = dir.path().join("data").join("runs");
    let left: Vec<_> = std::fs::read_dir(&runs)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    assert!(left.is_empty(), "run folders left behind: {left:?}");
}
