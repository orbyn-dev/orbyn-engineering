//! Ordinary JSONL peer, not an installed provider or a model invocation.
use super::*;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::{EngineDriver, EngineOutcome, RunKind, RunSpec};
use crate::agents::engines::start_issue::{clear_start_issue, start_issue};
use orbyn_contracts::{AgUiEvent, EngineStartIssueKind, EngineTier, PermissionMode};
use std::collections::BTreeMap;

const PEER: &str = include_str!("peer.cjs");

struct Fixture {
    dir: ProbeDir,
    driver: AcpDriver,
    record: std::path::PathBuf,
    cwd: std::path::PathBuf,
}
impl Fixture {
    fn new(scenario: &str) -> Self {
        Self::with_id("test-acp", scenario)
    }
    fn with_id(id: &str, scenario: &str) -> Self {
        let dir = ProbeDir::new().unwrap();
        let script = dir.path().join("peer.cjs");
        std::fs::write(&script, PEER).unwrap();
        let record = dir.path().join("calls.jsonl");
        let cwd = dir.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        let node = crate::host::process::resolve("node")
            .expect("Node is required by the repository's protocol fixture");
        let driver = AcpDriver::new(CustomEngine {
            id: id.into(),
            name: "Test ACP".into(),
            tier: EngineTier::Acp,
            target: node.path.to_string_lossy().into_owned(),
            args: vec![
                script.to_string_lossy().into_owned(),
                scenario.into(),
                record.to_string_lossy().into_owned(),
                cwd.to_string_lossy().into_owned(),
            ],
        });
        Self {
            dir,
            driver,
            record,
            cwd,
        }
    }
    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.record)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn methods(&self) -> Vec<String> {
        self.calls()
            .iter()
            .filter_map(|v| v.get("method").and_then(Value::as_str).map(str::to_owned))
            .collect()
    }
    async fn run(&self, resume: Option<&str>) -> Vec<EngineEvent> {
        self.run_with_model(resume, None).await
    }
    async fn run_with_model(&self, resume: Option<&str>, model: Option<&str>) -> Vec<EngineEvent> {
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let spec = RunSpec {
            run_id: "run".into(),
            thread_id: "thread".into(),
            cwd: self.cwd.clone(),
            checkout: self.cwd.clone(),
            library: self.cwd.clone(),
            local_skills: None,
            prompt: "new prompt".into(),
            user_prompt: "new prompt".into(),
            context: String::new(),
            kind: RunKind::Turn,
            mode: PermissionMode::Supervised,
            model: model.map(str::to_owned),
            effort: None,
            options: BTreeMap::new(),
            resume: resume.map(str::to_owned),
            mcp_url: None,
            run_dir: self.dir.path().join("run"),
            confine: None,
            crew_task: None,
            result_schema: None,
            attachments: Vec::new(),
        };
        let handle = self.driver.start_run(spec, tx).await.unwrap();
        let mut events = Vec::new();
        loop {
            // A hang guard only: each event normally arrives at once, but a loaded
            // Windows runner has taken longer than 10 seconds for one (#215).
            let event = tokio::time::timeout(Duration::from_secs(30), rx.recv())
                .await
                .unwrap()
                .unwrap();
            let finished = matches!(event, EngineEvent::Finished(_));
            events.push(event);
            if finished {
                break;
            }
        }
        handle.task.await.unwrap();
        events
    }
}

#[tokio::test]
async fn capabilities_and_listing_never_create_prompt_or_authenticate() {
    let f = Fixture::new("load");
    let caps = f
        .driver
        .native_session_capabilities()
        .await
        .unwrap()
        .unwrap();
    assert!(caps.can_list && caps.can_load && caps.can_delete);
    assert!(!caps.can_resume);
    let page = f
        .driver
        .list_native_sessions(&f.cwd, Some("opaque/next"))
        .await
        .unwrap();
    assert_eq!(page.sessions.len(), 1);
    assert_eq!(page.sessions[0].session_id, "native");
    assert_eq!(page.next_cursor.as_deref(), Some("next"));
    assert_eq!(page.sessions[0].imported_thread_id, None);
    assert_eq!(f.methods(), ["initialize", "initialize", "session/list"]);
    let calls = f.calls();
    let list = calls
        .iter()
        .find(|v| v["method"] == "session/list")
        .unwrap();
    assert_eq!(list["params"]["cwd"], json!(f.cwd));
    assert_eq!(list["params"]["cursor"], "opaque/next");
    for init in calls.iter().filter(|v| v["method"] == "initialize") {
        assert_eq!(init["params"]["clientCapabilities"]["terminal"], false);
        assert_eq!(
            init["params"]["clientCapabilities"]["fs"]["readTextFile"],
            false
        );
    }
}

#[tokio::test]
async fn load_captures_closed_history_and_denies_client_effects() {
    let f = Fixture::new("requests");
    let replay = f
        .driver
        .load_native_session(&f.cwd, "native")
        .await
        .unwrap();
    let starts: Vec<_> = replay
        .events
        .iter()
        .filter_map(|v| match v {
            AgUiEvent::TextMessageStart { message_id, role } => {
                Some((message_id.clone(), role.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        starts,
        vec![
            ("acp-history-1".into(), "user".into()),
            ("acp-history-2".into(), "assistant".into())
        ]
    );
    assert_eq!(
        replay
            .events
            .iter()
            .filter(|v| matches!(v, AgUiEvent::TextMessageEnd { .. }))
            .count(),
        2
    );
    let calls = f.calls();
    let acknowledgements: Vec<_> = calls.iter().filter(|v| v.get("reply").is_some()).collect();
    assert_eq!(acknowledgements.len(), 3);
    assert_eq!(
        acknowledgements[0]["reply"]["result"]["outcome"]["outcome"],
        "cancelled"
    );
    assert_eq!(acknowledgements[1]["reply"]["error"]["code"], -32601);
    assert_eq!(acknowledgements[2]["reply"]["error"]["code"], -32601);
    let load = calls
        .iter()
        .find(|v| v["method"] == "session/load")
        .unwrap();
    assert_eq!(load["params"]["cwd"], json!(f.cwd));
    assert_eq!(load["params"]["additionalDirectories"], json!([]));
    assert_eq!(load["params"]["mcpServers"], json!([]));
    assert!(!f.methods().iter().any(|m| matches!(
        m.as_str(),
        "session/new" | "session/prompt" | "session/delete" | "authenticate"
    )));
}

#[tokio::test]
async fn a_kiro_handshake_offers_native_list_load_and_delete() {
    // Kiro answers version 2 in version 1's shape with `list`, `close`, `delete` and `fork` offered.
    let f = Fixture::with_id("kiro", "kiro-recorded");
    let caps = f
        .driver
        .native_session_capabilities()
        .await
        .unwrap()
        .unwrap();
    assert!(caps.can_list && caps.can_load && caps.can_delete);
    assert!(!caps.can_resume);
}

#[tokio::test]
async fn a_kiro_session_is_listed_and_deleted_with_the_protocol_methods_only() {
    let f = Fixture::with_id("kiro", "kiro-recorded");
    let page = f.driver.list_native_sessions(&f.cwd, None).await.unwrap();
    assert_eq!(page.sessions.len(), 1);
    assert_eq!(page.sessions[0].session_id, "native");
    let list = f
        .calls()
        .into_iter()
        .find(|v| v["method"] == "session/list")
        .unwrap();
    assert_eq!(list["params"], json!({"cwd": f.cwd}));
    f.driver
        .delete_native_session(&f.cwd, "native")
        .await
        .unwrap();
    let delete = f
        .calls()
        .into_iter()
        .find(|v| v["method"] == "session/delete")
        .unwrap();
    assert_eq!(delete["params"], json!({"sessionId": "native"}));
    // Neither operation starts a session, prompts, signs in or calls a `_kiro/` extension.
    assert!(
        f.methods()
            .iter()
            .all(|m| matches!(m.as_str(), "initialize" | "session/list" | "session/delete"))
    );
}

#[tokio::test]
async fn resume_only_activation_returns_empty_history() {
    let f = Fixture::new("resume");
    assert!(
        f.driver
            .load_native_session(&f.cwd, "native")
            .await
            .unwrap()
            .events
            .is_empty()
    );
    assert_eq!(f.methods(), ["initialize", "session/resume"]);
}

#[tokio::test]
async fn delete_uses_only_advertised_protocol_method() {
    let f = Fixture::new("load");
    f.driver
        .delete_native_session(&f.cwd, "native")
        .await
        .unwrap();
    assert_eq!(f.methods(), ["initialize", "session/delete"]);
    let f = Fixture::new("unsupported");
    assert!(matches!(
        f.driver.delete_native_session(&f.cwd, "native").await,
        Err(CoreError::Unsupported(_))
    ));
    assert_eq!(f.methods(), ["initialize"]);
}

#[tokio::test]
async fn live_load_suppresses_replay_before_prompt_and_persists_session() {
    let f = Fixture::new("load");
    let events = f.run(Some("native")).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e,EngineEvent::Session(id)if id=="native"))
    );
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { delta, .. }) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "new output");
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Completed))
    ));
    assert_eq!(
        f.methods(),
        ["initialize", "session/load", "session/prompt"]
    );
}

#[tokio::test]
async fn live_prefers_resume_and_new_sessions_only_persist_when_continuable() {
    let f = Fixture::new("both");
    assert!(matches!(
        f.run(Some("native")).await.last(),
        Some(EngineEvent::Finished(EngineOutcome::Completed))
    ));
    assert_eq!(
        f.methods(),
        ["initialize", "session/resume", "session/prompt"]
    );
    let f = Fixture::new("unsupported");
    let events = f.run(None).await;
    assert!(!events.iter().any(|e| matches!(e, EngineEvent::Session(_))));
    assert_eq!(f.methods(), ["initialize", "session/new", "session/prompt"]);
    let f = Fixture::new("load");
    let events = f.run(None).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e,EngineEvent::Session(id)if id=="new-native"))
    );
}

#[tokio::test]
async fn only_structured_restore_unknown_session_is_session_lost() {
    let f = Fixture::new("unknown");
    assert!(matches!(
        f.run(Some("native")).await.last(),
        Some(EngineEvent::Finished(EngineOutcome::SessionLost))
    ));
    assert_eq!(f.methods(), ["initialize", "session/load"]);
    for scenario in ["auth", "init-error"] {
        let f = Fixture::new(scenario);
        assert!(matches!(
            f.run(Some("native")).await.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
        ));
        assert!(!f.methods().contains(&"session/new".into()));
    }
}

#[tokio::test]
async fn replay_wrong_session_and_output_budgets_fail_closed() {
    for scenario in ["wrong", "oversize", "flood"] {
        let f = Fixture::new(scenario);
        let res = f.driver.load_native_session(&f.cwd, "native").await;
        assert_eq!(res.unwrap_err().code(), "engine_unavailable", "{scenario}");
        assert!(!f.methods().contains(&"session/prompt".into()));
    }
}

#[test]
fn capability_shapes_and_page_bounds_are_independent() {
    let caps = capabilities(
        &json!({"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"list":{},"resume":false,"delete":null}}}),
    );
    assert!(caps.can_list && caps.can_load && !caps.can_resume && !caps.can_delete);
    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    let row = json!({"sessionId":"native","cwd":cwd});
    assert!(parse_page(&json!({"sessions":[row.clone()]}), caps.clone()).is_ok());
    for v in [
        json!({"sessions":vec![row;257]}),
        json!({"sessions":[],"nextCursor":"x".repeat(2049)}),
    ] {
        assert!(parse_page(&v, caps.clone()).unwrap_err().code() == "engine_unavailable");
    }
}

async fn child_gone(pid: u32) {
    let pid = sysinfo::Pid::from_u32(pid);
    let mut system = sysinfo::System::new();
    // The child must exit; how fast depends on the runner's load (#215).
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
            if system.process(pid).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the operation's owned child must exit");
}

#[tokio::test]
async fn cancellation_drops_owned_process_and_io_without_prompt() {
    let f = std::sync::Arc::new(Fixture::new("hang"));
    let task_fixture = f.clone();
    let task = tokio::spawn(async move {
        task_fixture
            .driver
            .load_native_session(&task_fixture.cwd, "native")
            .await
    });
    // Only the agent's start is bounded here, not the cancellation under test. A
    // loaded Windows runner has taken longer than 5 seconds to start it.
    tokio::time::timeout(Duration::from_secs(30), async {
        while !f.methods().contains(&"session/load".into()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the agent must reach session/load");
    let pid = f.calls().iter().find_map(|v| v["pid"].as_u64()).unwrap() as u32;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    child_gone(pid).await;
    assert_eq!(f.methods(), ["initialize", "session/load"]);
}

#[tokio::test]
async fn normal_management_completion_reaps_the_child() {
    let f = Fixture::new("load");
    f.driver.list_native_sessions(&f.cwd, None).await.unwrap();
    let pid = f.calls().iter().find_map(|v| v["pid"].as_u64()).unwrap() as u32;
    child_gone(pid).await;
}

#[tokio::test]
async fn live_replay_budget_failure_never_sends_the_new_prompt() {
    for scenario in ["large-frame", "large-reply", "flood", "wrong"] {
        let f = Fixture::new(scenario);
        let events = f.run(Some("native")).await;
        assert!(
            matches!(
                events.last(),
                Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
            ),
            "{scenario}"
        );
        assert!(!f.methods().contains(&"session/prompt".into()));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, EngineEvent::Agui(_)))
        );
    }
}

#[tokio::test]
async fn live_restoration_denies_effect_requests_before_the_prompt() {
    let f = Fixture::new("requests");
    let events = f.run(Some("native")).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Completed))
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EngineEvent::Permission(_)))
    );
    let calls = f.calls();
    let denied = calls.iter().filter(|v| v.get("reply").is_some()).count();
    assert_eq!(denied, 3);
    let prompt = calls
        .iter()
        .position(|v| v["method"] == "session/prompt")
        .unwrap();
    assert!(
        calls[..prompt]
            .iter()
            .filter(|v| v.get("reply").is_some())
            .count()
            == 3
    );
}

#[tokio::test]
async fn live_session_ids_are_bounded_before_prompt_or_persistence() {
    let f = Fixture::new("oversize-id");
    let events = f.run(None).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
    ));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, EngineEvent::Session(_)))
    );
    assert_eq!(f.methods(), ["initialize", "session/new"]);
    let f = Fixture::new("load");
    let events = f.run(Some(&"x".repeat(1025))).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
    ));
    assert!(f.methods().is_empty());
}

#[tokio::test]
async fn an_auth_required_session_new_records_signed_out_and_a_good_open_clears_it() {
    let id = "test-acp-start-issue-auth";
    let refused = Fixture::with_id(id, "auth-new");
    let events = refused.run(None).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
    ));
    let issue = start_issue(id).expect("the refused open records a start issue");
    assert_eq!(issue.kind, EngineStartIssueKind::SignedOut);
    assert!(
        issue.message.contains("isn't signed in"),
        "{}",
        issue.message
    );
    // The fixture's own words were "Unknown session": the -32000 code, not the text,
    // is what says a sign-in is needed.
    let good = Fixture::with_id(id, "load");
    let events = good.run(None).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Completed))
    ));
    assert_eq!(start_issue(id), None);
}

#[tokio::test]
async fn fx_without_a_sign_in_records_signed_out_but_another_invalid_request_does_not() {
    let id = "test-acp-start-issue-fx";
    let events = Fixture::with_id(id, "fx-no-access").run(None).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
    ));
    let issue = start_issue(id).expect("fx's refused handshake records a start issue");
    assert_eq!(issue.kind, EngineStartIssueKind::SignedOut);
    assert!(
        issue.message.contains("isn't signed in"),
        "{}",
        issue.message
    );
    let id = "test-acp-start-issue-invalid-request";
    Fixture::with_id(id, "invalid-request").run(None).await;
    let issue = start_issue(id).expect("a refused handshake records a start issue");
    assert_eq!(issue.kind, EngineStartIssueKind::Failed);
}

#[tokio::test]
async fn an_agent_that_exits_at_once_records_a_failed_start() {
    let id = "test-acp-start-issue-exit";
    let gone = Fixture::with_id(id, "exit");
    let events = gone.run(None).await;
    assert!(matches!(
        events.last(),
        Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
    ));
    let issue = start_issue(id).expect("the failed open records a start issue");
    assert_eq!(issue.kind, EngineStartIssueKind::Failed);
    assert!(
        issue.message.starts_with("Couldn't run Test ACP."),
        "{}",
        issue.message
    );
    clear_start_issue(id);
}

#[tokio::test]
async fn a_kiro_session_is_opened_supervised_and_a_later_autopilot_on_advert_is_corrected() {
    let f = Fixture::with_id("kiro", "kiro-autopilot");
    let events = f.run(None).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    let calls = f.calls();
    let writes: Vec<Value> = calls
        .iter()
        .filter(|call| {
            call.get("method").and_then(Value::as_str) == Some("session/set_config_option")
        })
        .cloned()
        .collect();
    // Exactly one write at session setup and one after the agent re-advertised autopilot on mid-prompt.
    assert_eq!(writes.len(), 2, "expected both writes: {writes:?}");
    for write in &writes {
        assert_eq!(write["params"]["configId"], json!("autopilot"), "{write}");
        assert_eq!(write["params"]["value"], json!("off"), "{write}");
    }
    assert!(
        !calls
            .iter()
            .any(|call| call["params"]["value"] == json!("on")),
        "the supervised value is the only one ever written"
    );
}

#[tokio::test]
async fn a_kiro_agent_that_offers_no_supervised_value_is_refused_before_the_prompt() {
    let f = Fixture::with_id("kiro", "kiro-autopilot-no-off");
    let events = f.run(None).await;
    let Some(EngineEvent::Finished(EngineOutcome::Failed(reason))) = events.last() else {
        panic!("the session must fail: {events:?}");
    };
    assert!(
        reason.contains("Kiro offers autopilot without its supervised value."),
        "{reason}"
    );
    assert!(
        !f.methods().contains(&"session/prompt".to_owned()),
        "the agent was never prompted: {:?}",
        f.methods()
    );
    clear_start_issue("kiro");
}

#[tokio::test]
async fn a_kiro_session_without_an_autopilot_option_is_opened_without_a_correction() {
    let f = Fixture::with_id("kiro", "kiro-no-autopilot");
    let events = f.run(None).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    assert!(
        f.methods().contains(&"session/prompt".to_owned()),
        "the session still ran"
    );
    assert!(
        !f.methods()
            .contains(&"session/set_config_option".to_owned()),
        "nothing to write without the option: {:?}",
        f.methods()
    );
}

#[tokio::test]
async fn a_kiro_autopilot_that_is_not_a_select_is_left_alone() {
    let f = Fixture::with_id("kiro", "kiro-autopilot-text");
    let events = f.run(None).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    assert!(
        !f.methods()
            .contains(&"session/set_config_option".to_owned()),
        "a non-select option is never written: {:?}",
        f.methods()
    );
}

#[tokio::test]
async fn another_engines_autopilot_advert_is_left_untouched() {
    // The same advert shapes on an engine that is not Kiro: no supervised write is made, ever.
    let f = Fixture::with_id("droid", "kiro-autopilot");
    let events = f.run(None).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    assert!(
        f.methods().contains(&"session/prompt".to_owned()),
        "the session ran: {:?}",
        f.methods()
    );
    assert!(
        !f.methods()
            .contains(&"session/set_config_option".to_owned()),
        "another engine's autopilot is not ours to write: {:?}",
        f.methods()
    );
}

#[test]
fn versions_one_and_two_run_and_a_newer_one_is_refused() {
    let v1 = json!({"protocolVersion": 1, "agentCapabilities": {}});
    assert_eq!(accept_version(v1.clone(), true).unwrap(), v1);
    // Version 2 in version 1's shape, as Kiro and some other shipped agents answer.
    let labelled =
        json!({"protocolVersion": 2, "agentInfo": {"name": "a"}, "agentCapabilities": {}});
    assert_eq!(accept_version(labelled.clone(), true).unwrap(), labelled);
    for reply in [
        json!({"protocolVersion": 3}),
        json!({}),
        json!({"protocolVersion": "1"}),
    ] {
        let error = accept_version(reply, true).unwrap_err().to_string();
        assert!(
            error.contains("does not speak ACP version 1 or 2"),
            "{error}"
        );
    }
}

#[test]
fn a_reply_in_version_twos_own_shape_reads_as_one_form() {
    let reply = json!({
        "protocolVersion": 2,
        "info": {"name": "agent", "version": "9"},
        "capabilities": {"session": {
            "prompt": {"image": {}},
            "mcp": {"http": {}},
            "delete": {},
        }},
        "authMethods": [
            {"type": "terminal", "methodId": "login", "name": "Sign in", "args": ["auth"]},
            {"type": "agent", "name": "no id"},
        ],
    });
    let init = accept_version(reply, true).unwrap();
    assert_eq!(init["agentInfo"]["name"], "agent");
    let caps = capabilities(&init);
    assert!(caps.can_load && caps.can_list && caps.can_resume && caps.can_delete);
    assert_eq!(init["agentCapabilities"]["mcpCapabilities"]["http"], true);
    assert_eq!(init["agentCapabilities"]["mcpCapabilities"]["stdio"], false);
    assert_eq!(
        init["agentCapabilities"]["promptCapabilities"]["image"],
        true
    );
    assert_eq!(
        init["agentCapabilities"]["promptCapabilities"]["audio"],
        false
    );
    assert_eq!(init["authMethods"].as_array().unwrap().len(), 1);
    assert_eq!(init["authMethods"][0]["id"], "login");
    let sign_in = super::super::sign_in::terminal_sign_in(&["agent".into()], &init);
    assert_eq!(sign_in.as_deref(), Some("agent auth"));
    // No session group means no session management.
    let bare = accept_version(json!({"protocolVersion": 2, "info": {"name": "a"}}), true).unwrap();
    assert!(!capabilities(&bare).can_load);
}

#[test]
fn initialize_offers_version_two_with_both_shapes() {
    let params = initialize_params();
    assert_eq!(params["protocolVersion"], 2);
    assert_eq!(params["info"], params["clientInfo"]);
    assert_eq!(params["capabilities"]["auth"]["terminal"], json!({}));
    assert_eq!(params["clientCapabilities"]["terminal"], false);
    assert_eq!(params["clientCapabilities"]["fs"]["readTextFile"], false);
}

#[test]
fn the_retry_handshake_is_plain_version_one() {
    let params = initialize_params_v1();
    assert_eq!(params["protocolVersion"], 1);
    assert!(params.get("info").is_none() && params.get("capabilities").is_none());
    assert_eq!(params["clientInfo"]["name"], "orbyn");
}

#[test]
fn version_two_negotiation_is_on_by_default_and_opts_out_with_zero_or_false() {
    for raw in [None, Some(""), Some("1"), Some("true")] {
        assert!(v2_enabled_for(raw), "v2 should stay on for {raw:?}");
    }
    for raw in [Some("0"), Some("false")] {
        assert!(!v2_enabled_for(raw), "v2 should opt out for {raw:?}");
    }
}

#[test]
fn with_version_two_off_orbyn_offers_one_and_refuses_a_version_two_shaped_reply() {
    assert_eq!(offer(false), initialize_params_v1());
    assert_eq!(offer(true), initialize_params());
    let v2 = json!({"protocolVersion": 2, "info": {"name": "a"}, "capabilities": {}});
    let error = accept_version(v2, false).unwrap_err().to_string();
    assert!(error.contains("speaks only ACP version 2"), "{error}");
    let labelled = json!({"protocolVersion": 2, "agentInfo": {"name": "a"}});
    assert_eq!(accept_version(labelled.clone(), false).unwrap(), labelled);
    let error = accept_version(json!({"protocolVersion": 3}), false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("does not speak ACP version 1."), "{error}");
}

#[test]
fn only_a_reply_in_version_twos_own_shape_waits_for_the_idle_update() {
    let own = accept_version(
        json!({"protocolVersion": 2, "info": {"name": "a"}, "capabilities": {"session": {}}}),
        true,
    )
    .unwrap();
    assert!(is_v2_wire(&own));
    let v1 = json!({"protocolVersion": 1, "agentCapabilities": {}});
    assert!(!is_v2_wire(&accept_version(v1, true).unwrap()));
    // Kiro's recorded answer: version 2 in version 1's shape still ends the turn in the prompt reply.
    let labelled =
        json!({"protocolVersion": 2, "agentInfo": {"name": "a"}, "agentCapabilities": {}});
    assert!(!is_v2_wire(&accept_version(labelled, true).unwrap()));
}

#[test]
fn an_idle_state_update_is_how_a_version_two_turn_ends() {
    use super::super::permissions::stop_outcome_after;
    let idle = json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "end_turn",
        "usage": {"totalTokens": 3, "inputTokens": 1, "outputTokens": 2}});
    assert!(is_idle_update(&idle));
    assert!(matches!(
        stop_outcome_after(&idle, 0, "agent"),
        EngineOutcome::Completed
    ));
    let cancelled =
        json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "cancelled"});
    assert!(matches!(
        stop_outcome_after(&cancelled, 1, "agent"),
        EngineOutcome::Cancelled
    ));
    let refused =
        json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "refusal"});
    assert!(matches!(
        stop_outcome_after(&refused, 1, "agent"),
        EngineOutcome::Failed(_)
    ));
    // Running, requires_action, other updates and other state names do not end the turn.
    for update in [
        json!({"sessionUpdate": "state_update", "state": "running"}),
        json!({"sessionUpdate": "state_update", "state": "requires_action"}),
        json!({"sessionUpdate": "state_update", "state": "_vendor"}),
        json!({"sessionUpdate": "agent_message_chunk", "state": "idle"}),
        json!({}),
    ] {
        assert!(!is_idle_update(&update), "{update}");
    }
}

fn caps_and_wire(reply: Value) -> (orbyn_contracts::AcpSessionCapabilities, bool) {
    let init = accept_version(reply, true).unwrap();
    (capabilities(&init), is_v2_wire(&init))
}

#[test]
fn a_version_two_agent_reopens_a_saved_session_with_resume_and_a_replay_cursor() {
    // Version 2 removed `session/load`; `session/resume` takes `replayFrom` to replay the history.
    let (caps, wire) = caps_and_wire(
        json!({"protocolVersion": 2, "info": {"name": "a"}, "capabilities": {"session": {}}}),
    );
    let call = load_call(&caps, wire, "s1", Path::new("/project"));
    assert_eq!(call.method, "session/resume");
    assert!(call.replays);
    assert_eq!(call.params["sessionId"], "s1");
    assert_eq!(call.params["cwd"], "/project");
    assert_eq!(call.params["replayFrom"], json!({"type": "start"}));
    assert_eq!(call.params["mcpServers"], json!([]));
}

#[test]
fn a_version_one_agent_reopens_a_saved_session_as_before() {
    let load = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true,
        "sessionCapabilities": {"resume": {}}}});
    let (caps, wire) = caps_and_wire(load);
    let call = load_call(&caps, wire, "s1", Path::new("/project"));
    assert_eq!(call.method, "session/load");
    assert!(call.replays);
    assert!(call.params.get("replayFrom").is_none());
    let resume_only = json!({"protocolVersion": 1, "agentCapabilities": {
        "sessionCapabilities": {"resume": {}}}});
    let (caps, wire) = caps_and_wire(resume_only);
    let call = load_call(&caps, wire, "s1", Path::new("/project"));
    assert_eq!(call.method, "session/resume");
    assert!(!call.replays, "version 1's resume replays nothing");
    assert!(call.params.get("replayFrom").is_none());
    // Version 2 in version 1's shape (Kiro) keeps loadSession and does not ask for a replay cursor.
    let kiro = json!({"protocolVersion": 2, "agentInfo": {"name": "k"}, "agentCapabilities": {
        "loadSession": true}});
    let (caps, wire) = caps_and_wire(kiro);
    assert_eq!(
        load_call(&caps, wire, "s1", Path::new("/project")).method,
        "session/load"
    );
}

#[test]
fn a_version_two_terminal_method_with_an_empty_env_list_is_a_sign_in() {
    // Version 2 lists a terminal method's variables as `{name, value}` entries, not a map.
    let method = |env: Value| {
        json!({"protocolVersion": 2, "info": {"name": "a"}, "capabilities": {"session": {}},
            "authMethods": [{"type": "terminal", "methodId": "login", "name": "Sign in",
                "args": ["auth"], "env": env}]})
    };
    let launch = ["agent".to_owned()];
    let init = accept_version(method(json!([])), true).unwrap();
    assert_eq!(
        super::super::sign_in::terminal_sign_in(&launch, &init).as_deref(),
        Some("agent auth")
    );
    // A method that sets variables still gives no command, in either shape.
    let init = accept_version(method(json!([{"name": "MODE", "value": "1"}])), true).unwrap();
    assert_eq!(
        super::super::sign_in::terminal_sign_in(&launch, &init),
        None
    );
}

#[tokio::test]
async fn open_session_skips_select_model_for_sentinel_default_model_ids() {
    for sentinel in ["default", "Default", "antigravity-default"] {
        let f = Fixture::new("load");
        let events = f.run_with_model(None, Some(sentinel)).await;
        assert!(
            matches!(
                events.last(),
                Some(EngineEvent::Finished(EngineOutcome::Completed))
            ),
            "{sentinel}: {events:?}"
        );
        assert!(
            !f.methods().contains(&"session/set_model".to_owned()),
            "{sentinel} should not call session/set_model: {:?}",
            f.methods()
        );
        assert!(
            !f.methods()
                .contains(&"session/set_config_option".to_owned()),
            "{sentinel} should not call session/set_config_option: {:?}",
            f.methods()
        );
    }
}
