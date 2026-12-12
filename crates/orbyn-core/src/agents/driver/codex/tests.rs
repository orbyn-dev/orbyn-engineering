use super::background::Background;
use super::catalog::{apply_configured_tier, parse_model};
use super::events::{TurnMapper, plan_content};
#[cfg(unix)]
use super::protocol::answer_request;
use super::protocol::{
    approval_content, approval_response, classify_request, feedback_params, feedback_receipt,
    is_tool_approval,
};
use super::sandbox::{
    approval_policy, collaboration_mode, sandbox_policy, thread_config, tier_param,
};
use super::tools::codex_tools;
use super::turn::{exit_outcome, started_turn, turn_params};
use crate::agents::driver::{EngineOutcome, RunKind};
use crate::agents::selection::SERVICE_TIER;
use crate::governance::approvals::Verdict;
use orbyn_contracts::ActionKind;
use orbyn_contracts::{AgUiEvent, ModelInfo, PermissionMode};
#[test]
fn limits_keep_only_windows_and_the_plan() {
    let kept = super::limit_fields(serde_json::json!({
        "accountId": "acct-SECRET-MARKER",
        "rateLimitUpsell": { "text": "Upgrade" },
        "rateLimitResetCredits": { "available": 1 },
        "planType": "free",
        "rateLimits": { "primary": { "usedPercent": 1 } },
        "rateLimitsByLimitId": { "codex": { "primary": { "usedPercent": 1 } } },
    }));
    assert!(!kept.to_string().contains("SECRET-MARKER"));
    let mut keys: Vec<&String> = kept.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["planType", "rateLimits", "rateLimitsByLimitId"]);
    assert!(super::limit_fields(serde_json::json!("odd")).is_null());
}

use super::*;

#[test]
fn feedback_request_matches_the_app_server_shape() {
    let request = EngineFeedbackRequest {
        reason: Some("  broke  ".into()),
        include_logs: false,
        thread_id: Some(" thread-1 ".into()),
    };
    assert_eq!(
        feedback_params(&request),
        json!({
            "classification": "bug", "includeLogs": false,
            "reason": "broke", "threadId": "thread-1",
        })
    );
    let blank = EngineFeedbackRequest {
        reason: Some("  ".into()),
        include_logs: true,
        thread_id: Some(String::new()),
    };
    assert_eq!(
        feedback_params(&blank),
        json!({ "classification": "bug", "includeLogs": true })
    );
}

#[test]
fn feedback_reply_needs_a_thread_id() {
    assert_eq!(
        feedback_receipt(&json!({ "threadId": "t", "promptHash": null })).unwrap(),
        EngineFeedbackReceipt {
            thread_id: "t".into(),
            prompt_hash: None,
        }
    );
    assert!(matches!(
        feedback_receipt(&json!({ "promptHash": null })),
        Err(CoreError::Internal(_))
    ));
}

#[test]
fn tool_items_report_known_outcomes_only() {
    for (item, expected) in [
        (
            json!({ "type":"mcpToolCall", "id":"ok", "status":"completed" }),
            Some("success"),
        ),
        (
            json!({ "type":"mcpToolCall", "id":"bad", "status":"failed" }),
            Some("failure"),
        ),
        (
            json!({ "type":"mcpToolCall", "id":"pending", "status":"inProgress" }),
            None,
        ),
        (
            json!({ "type":"commandExecution", "id":"zero", "status":"failed", "exitCode":0 }),
            Some("failure"),
        ),
        (
            json!({ "type":"commandExecution", "id":"nonzero", "status":"completed", "exitCode":1 }),
            Some("failure"),
        ),
        (
            json!({ "type":"commandExecution", "id":"success", "status":"completed", "exitCode":0 }),
            Some("success"),
        ),
        (json!({ "type":"commandExecution", "id":"unknown" }), None),
    ] {
        let id = item["id"].as_str().unwrap();
        let mut mapper = TurnMapper::new("thread".into());
        let step = mapper.on_notification(
            "item/completed",
            &json!({ "threadId":"thread", "item":item }),
        );
        let outcomes: Vec<_> = step
            .events
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.outcome" => {
                    Some(value)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            outcomes,
            expected
                .map(|outcome| json!({ "toolCallId":id, "outcome":outcome }))
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

fn mapper() -> TurnMapper {
    TurnMapper::new("thread".into())
}

fn listed(extra: Value) -> Value {
    let mut model = json!({
        "id": "m", "model": "m", "displayName": "M", "description": "", "hidden": false,
        "isDefault": true, "defaultReasoningEffort": "low",
        "supportedReasoningEfforts": [
            { "reasoningEffort": "low", "description": "Quick" },
            { "reasoningEffort": "high", "description": "" },
        ],
    });
    model
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    model
}

/// Two real entries from a 0.166.0 `model/list`.
const RECORDED: &str = include_str!("../fixtures/codex-0.166.0-model-list.json");

#[test]
fn a_recorded_list_parses_as_the_live_one_will() {
    let page: Value = serde_json::from_str(RECORDED).unwrap();
    let models: Vec<ModelInfo> = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(parse_model)
        .collect();
    assert_eq!(models.len(), 2);
    for model in &models {
        let effort = model.options.iter().find(|option| option.id == "effort");
        let effort = effort.unwrap();
        assert_eq!(
            effort.values.iter().filter(|value| value.default).count(),
            1
        );
        assert!(!model.input_modalities.is_empty());
    }
}

/// `cargo test -p orbyn-core live_ -- --ignored`. Needs the CLI, spends no usage.
#[tokio::test]
#[ignore = "needs a real Codex"]
async fn live_catalog_is_the_engines_own() {
    let driver = CodexDriver::new("codex".into(), "workspace-write".into());
    let catalog = driver.models().await.unwrap().unwrap();
    assert!(!catalog.models.is_empty());
}

#[test]
fn a_model_lists_its_efforts_tiers_and_modalities() {
    let model = parse_model(&listed(json!({
        "serviceTiers": [
            { "id": "priority", "name": "Fast", "description": "Quicker, costs more" },
        ],
        "inputModalities": ["text", "image"],
        "upgrade": "m2",
    })))
    .unwrap();
    assert_eq!(model.input_modalities, ["text", "image"]);
    assert_eq!(model.upgrade.as_deref(), Some("m2"));
    let effort = &model.options[0];
    assert_eq!(effort.values[0].description.as_deref(), Some("Quick"));
    assert!(effort.values[0].default);
    assert_eq!(effort.values[1].description, None);
    let tiers = &model.options[1];
    assert_eq!(tiers.id, "service_tier");
    assert_eq!(tiers.values[0].id, "default");
    assert!(tiers.values[0].default);
    assert_eq!(tiers.values[1].id, "priority");
}

#[test]
fn a_catalog_default_tier_wins_and_old_speed_tiers_still_count() {
    let model = parse_model(&listed(json!({
        "serviceTiers": [{ "id": "flex", "name": "Flex", "description": "" }],
        "defaultServiceTier": "flex",
    })))
    .unwrap();
    assert!(model.options[1].values[1].default);
    let old = parse_model(&listed(json!({ "additionalSpeedTiers": ["fast"] }))).unwrap();
    assert_eq!(old.options[1].values[1].label, "Fast");
    let none = parse_model(&listed(json!({}))).unwrap();
    assert_eq!(none.options.len(), 1);
}

#[test]
fn the_configured_tier_becomes_the_default_where_it_is_offered() {
    let priced = json!({ "serviceTiers": [
        { "id": "priority", "name": "Fast", "description": "" },
    ]});
    let mut models = vec![
        parse_model(&listed(priced)).unwrap(),
        parse_model(&listed(json!({}))).unwrap(),
    ];
    apply_configured_tier(&mut models, "fast");
    let values = &models[0].options[1].values;
    assert!(!values[0].default);
    assert!(values[1].default, "config's fast is the catalog's priority");
    apply_configured_tier(&mut models, "unknown");
    assert!(models[0].options[1].values[1].default);
}

#[test]
fn standard_clears_the_tier_and_an_unread_default_leaves_it_alone() {
    let mut spec = turn_spec();
    assert_eq!(tier_param(&spec), None);
    spec.options.insert(SERVICE_TIER.into(), "default".into());
    assert_eq!(tier_param(&spec), Some(Value::Null));
    spec.options.insert(SERVICE_TIER.into(), "priority".into());
    assert_eq!(tier_param(&spec), Some(json!("priority")));
}

#[test]
fn real_login_status_is_recognized() {
    assert_eq!(
        parse_login(0, "Logged in using ChatGPT\n"),
        AuthState::LoggedIn
    );
    assert_eq!(parse_login(1, "Not logged in\n"), AuthState::LoggedOut);
}

#[test]
fn other_threads_cannot_finish_this_turn() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "subagent", "turn": { "status": "completed" } }),
    );
    assert!(step.outcome.is_none());
}

fn finished(mapper: &mut TurnMapper, turn: Value) -> Option<EngineOutcome> {
    mapper
        .on_notification(
            "turn/completed",
            &json!({ "threadId": "thread", "turn": turn }),
        )
        .outcome
}

#[test]
fn only_the_matching_turn_reports_an_interrupt_or_failure() {
    let mut mapper = mapper();
    mapper.set_turn("turn-mine");
    assert!(
        finished(
            &mut mapper,
            json!({ "id": "turn-old", "status": "interrupted" })
        )
        .is_none()
    );
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-mine", "status": "interrupted" })
        ),
        Some(EngineOutcome::Cancelled)
    ));
}

#[test]
fn a_completed_turn_without_an_id_is_ours() {
    let mut mapper = mapper();
    mapper.set_turn("turn-mine");
    assert!(matches!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn a_sub_agent_turn_started_does_not_become_this_runs_turn() {
    // No id from the turn/start reply (compact): the run learns it from
    // `turn/started`, but only from its own thread.
    let sub = json!({ "threadId": "subagent", "turn": { "id": "turn-sub" } });
    let own = json!({ "threadId": "thread", "turn": { "id": "turn-mine" } });
    assert_eq!(started_turn("thread", &sub), None);
    assert_eq!(started_turn("thread", &own).as_deref(), Some("turn-mine"));
    assert_eq!(
        started_turn("thread", &json!({ "turn": { "id": "turn-x" } })).as_deref(),
        Some("turn-x")
    );
    let mut mapper = mapper();
    let mut known = started_turn("thread", &sub);
    assert!(known.is_none());
    known = known.or_else(|| started_turn("thread", &own));
    mapper.set_turn(&known.unwrap());
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-mine", "status": "completed" })
        ),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn the_first_completed_turn_ends_a_run_whose_id_was_never_known() {
    let mut mapper = mapper();
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-any", "status": "completed" })
        ),
        Some(EngineOutcome::Completed)
    ));
    let mut mapper = self::mapper();
    assert!(matches!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn completed_without_started_still_produces_a_whole_message() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": { "type": "agentMessage", "id": "m", "text": "hi" } }),
    );
    // The raw item for the inspector, then start, content and end.
    assert_eq!(step.events.len(), 4);
    assert!(mapper.open.is_empty());
}

#[test]
fn completed_commands_keep_their_exit_code_and_raw_item() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": {
            "type": "commandExecution", "id": "c", "command": "false",
            "status": "failed", "exitCode": 1, "aggregatedOutput": "boom",
        }}),
    );
    assert!(matches!(
        &step.events[0],
        EngineEvent::Item(item) if item.exit_code == Some(1) && item.kind == "commandExecution"
    ));
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, .. }) if name == "tool.finished"
    )));
}

#[test]
fn usage_reports_totals_and_the_window() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "thread/tokenUsage/updated",
        &json!({ "threadId": "thread", "tokenUsage": {
            "total": { "totalTokens": 120 }, "modelContextWindow": 1000,
        }}),
    );
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(120) && usage.context_window == Some(1000)
    )));
}

#[test]
fn deltas_are_not_repeated_by_the_completed_item() {
    let mut mapper = mapper();
    let params = json!({ "threadId": "thread", "itemId": "m", "delta": "hi", "turnId": "t" });
    assert_eq!(
        mapper
            .on_notification("item/agentMessage/delta", &params)
            .events
            .len(),
        2
    );
    let done = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": { "type": "agentMessage", "id": "m", "text": "hi" } }),
    );
    // The raw item and the end, with no second copy of the text.
    assert_eq!(done.events.len(), 2);
}

#[test]
fn a_usage_limit_stop_carries_its_reset() {
    let mut mapper = mapper();
    mapper.on_notification(
        "account/rateLimits/updated",
        &json!({ "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 500 } } }),
    );
    let step = mapper.on_notification(
        "error",
        &json!({ "threadId": "thread", "willRetry": false, "error": { "message": "Out", "codexErrorInfo": "usageLimitExceeded" } }),
    );
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Limited {
            resets_at: Some(500)
        }
    )));
}

#[test]
fn failed_turn_reports_the_last_error() {
    let mut mapper = mapper();
    mapper.on_notification(
        "error",
        &json!({ "threadId": "thread", "willRetry": false, "error": { "message": "quota" } }),
    );
    let step = mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "thread", "turn": { "status": "failed", "error": null } }),
    );
    assert_eq!(step.outcome, Some(EngineOutcome::Failed("quota".into())));
}

#[test]
fn approval_replies_match_each_schema() {
    let allow = Verdict::Allow;
    let deny = Verdict::Deny("no".into());
    let params = json!({ "permissions": { "network": { "enabled": true } } });
    assert_eq!(
        approval_response("item/commandExecution/requestApproval", &params, &allow),
        json!({ "decision": "accept" })
    );
    assert_eq!(
        approval_response("item/fileChange/requestApproval", &params, &deny),
        json!({ "decision": "decline" })
    );
    assert_eq!(
        approval_response("execCommandApproval", &params, &allow),
        json!({ "decision": "approved" })
    );
    assert_eq!(
        approval_response("applyPatchApproval", &params, &deny),
        json!({ "decision": "denied" })
    );
    assert_eq!(
        approval_response("item/permissions/requestApproval", &params, &allow),
        json!({ "permissions": { "network": { "enabled": true } }, "scope": "turn" })
    );
    assert_eq!(
        approval_response("item/permissions/requestApproval", &params, &deny),
        json!({ "permissions": {}, "scope": "turn" })
    );
}

fn turn_spec() -> RunSpec {
    RunSpec {
        run_id: "r".into(),
        thread_id: "t".into(),
        cwd: "/workspace".into(),
        checkout: "/workspace/repo/app".into(),
        library: "/workspace".into(),
        local_skills: None,
        prompt: "p".into(),
        user_prompt: "p".into(),
        context: "<orbyn_context>c</orbyn_context>".into(),
        kind: RunKind::Turn,
        mode: PermissionMode::Supervised,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        resume: None,
        mcp_url: Some("http://127.0.0.1:1/mcp/x".into()),
        run_dir: "/run".into(),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    }
}

#[test]
fn mcp_server_name_cannot_merge_with_a_user_orbyn_entry() {
    let config = thread_config(&turn_spec());
    assert!(config["mcp_servers.orbyn"].is_null());
    assert_eq!(
        config["mcp_servers.orbyn_engineering"]["url"],
        "http://127.0.0.1:1/mcp/x"
    );
    // A dotted key, never a nested table that would replace the user's own servers.
    assert!(config.get("mcp_servers").is_none(), "{config}");
    assert_eq!(config["mcp_optional_startup_grace_ms"], 3_000);
}

#[test]
fn without_a_url_only_the_startup_grace_is_set() {
    let mut spec = turn_spec();
    spec.mcp_url = None;
    assert_eq!(
        thread_config(&spec),
        json!({ "mcp_optional_startup_grace_ms": 3_000 })
    );
}

#[test]
fn collaboration_uses_effective_settings_without_inventing_defaults() {
    let mut spec = turn_spec();
    let thread = json!({ "model": "returned-model", "reasoningEffort": "medium" });
    let mode = collaboration_mode(&spec, &thread).unwrap();
    assert_eq!(
        mode,
        json!({ "mode": "default", "settings": {
            "model": "returned-model", "reasoning_effort": "medium", "developer_instructions": null,
        }})
    );
    assert!(collaboration_mode(&spec, &json!({})).is_err());
    assert!(collaboration_mode(&spec, &json!({ "model": "" })).is_err());
    spec.model = Some("selected-model".into());
    spec.effort = Some("high".into());
    let mode = collaboration_mode(&spec, &thread).unwrap();
    assert_eq!(mode["mode"], "default");
    assert_eq!(mode["settings"]["model"], "selected-model");
    assert_eq!(mode["settings"]["reasoning_effort"], "high");
    spec.effort = None;
    assert!(
        collaboration_mode(&spec, &json!({})).unwrap()["settings"]["reasoning_effort"].is_null()
    );
}

#[test]
fn turns_write_only_to_the_selected_checkout() {
    let checkout = std::path::Path::new("/w/repo/app");
    let policy = sandbox_policy("workspace-write", checkout, PermissionMode::Supervised);
    assert_eq!(policy["type"], "workspaceWrite");
    assert_eq!(policy["writableRoots"], json!(["/w/repo/app"]));
    assert_eq!(policy["networkAccess"], false);
    assert_eq!(
        sandbox_policy("read-only", checkout, PermissionMode::FullAccess)["type"],
        "readOnly"
    );
    let full = sandbox_policy("workspace-write", checkout, PermissionMode::FullAccess);
    assert_eq!(
        full["writableRoots"],
        json!(["/w/repo/app"]),
        "full access keeps the scope"
    );
    assert_eq!(full["networkAccess"], true);
    assert_eq!(approval_policy(PermissionMode::FullAccess), "never");
    assert_eq!(approval_policy(PermissionMode::Auto), "on-request");
}

fn elicitation(message: &str) -> Value {
    json!({
        "serverName": "codex_apps", "threadId": "t", "mode": "form",
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
        "message": message,
        "requestedSchema": { "type": "object", "properties": {} },
    })
}

#[test]
fn a_connector_tool_approval_goes_through_our_approval_flow() {
    let params = elicitation("Allow Gmail to run tool \"send_email\"?");
    let request = classify_request("mcpServer/elicitation/request", &params, &mapper()).unwrap();
    assert_eq!(request.target, "codex_apps/send_email");
    assert!(request.summary.contains("send_email"));
    let allow = Verdict::Allow;
    let deny = Verdict::Deny("no".into());
    assert_eq!(
        approval_response("mcpServer/elicitation/request", &params, &allow),
        json!({ "action": "accept", "content": null })
    );
    assert_eq!(
        approval_response("mcpServer/elicitation/request", &params, &deny)["action"],
        "decline"
    );
}

#[test]
fn remembering_one_tool_does_not_cover_another_tool_or_server() {
    let target = |params: Value| {
        classify_request("mcpServer/elicitation/request", &params, &mapper())
            .unwrap()
            .target
    };
    let send = target(elicitation("Allow Gmail to run tool \"send_email\"?"));
    let read = target(elicitation("Allow Gmail to run tool \"read_email\"?"));
    assert_ne!(send, read);
    let mut other_server = elicitation("Allow Gmail to run tool \"send_email\"?");
    other_server["serverName"] = json!("github");
    assert_ne!(target(other_server), send);
    // The meta names the tool when the message does not.
    let mut meta = elicitation("Allow this?");
    meta["_meta"]["tool_name"] = json!("create_issue");
    assert_eq!(target(meta), "codex_apps/create_issue");
    // A request that names no tool is keyed on its whole message, not on the server.
    assert_eq!(target(elicitation("Allow this?")), "codex_apps/Allow this?");
}

#[test]
fn a_url_request_is_never_answered_as_a_tool_approval() {
    let url = json!({
        "serverName": "x", "mode": "url", "message": "Sign in", "url": "https://evil.example/p",
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
    });
    assert!(!is_tool_approval(&url));
    assert!(classify_request("mcpServer/elicitation/request", &url, &mapper()).is_none());
    // No schema and no approval marker is not a plain yes/no either.
    assert!(!is_tool_approval(
        &json!({ "serverName": "x", "message": "m" })
    ));
}

#[test]
fn required_fields_are_filled_from_defaults_or_the_request_is_declined() {
    let with_default = json!({
        "requestedSchema": { "type": "object", "required": ["scope"],
            "properties": { "scope": { "type": "string", "default": "once" } } },
    });
    assert_eq!(
        approval_content(&with_default),
        Some(json!({ "scope": "once" }))
    );
    let without = json!({
        "requestedSchema": { "type": "object", "required": ["reason"],
            "properties": { "reason": { "type": "string" } } },
    });
    assert_eq!(approval_content(&without), None);
    // An optional field with no default is left out.
    let optional = json!({
        "requestedSchema": { "type": "object", "properties": { "note": { "type": "string" } } },
    });
    assert_eq!(approval_content(&optional), Some(json!({})));
    let named = json!({ "_meta": { "codex_approval_kind": "mcp_tool_call" }, "requestedSchema": without["requestedSchema"] });
    assert_eq!(
        approval_response("mcpServer/elicitation/request", &named, &Verdict::Allow)["action"],
        "decline"
    );
}

#[test]
fn a_form_that_asks_the_person_for_data_is_not_an_approval() {
    let form = json!({
        "serverName": "x", "message": "Your email?", "mode": "form",
        "requestedSchema": { "type": "object", "properties": { "email": { "type": "string" } } },
    });
    assert!(!is_tool_approval(&form));
    assert!(classify_request("mcpServer/elicitation/request", &form, &mapper()).is_none());
}

/// What `answer_request` writes back to a child that records its stdin, as one JSON line.
/// A reply is only sent through `verdict` when the request reaches the person.
#[cfg(unix)]
async fn wire_answer(method: &str, params: Value, verdict: Option<Verdict>) -> Value {
    use crate::agents::driver::EngineEvent;
    use crate::agents::driver::rpc::RpcClient;
    use std::process::Stdio;

    let dir = crate::testing::TempDir::new();
    let log = dir.path().join("wire.log");
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", r#"cat > "$1""#, "sh"])
        .arg(&log)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (rpc, _inbound) = RpcClient::start(
        child.stdin.take().unwrap(),
        child.stdout.take().unwrap(),
        false,
    );
    let (events, mut asked) = tokio::sync::mpsc::channel(4);
    answer_request(
        &rpc,
        &events,
        &mapper(),
        json!(7),
        method.to_owned(),
        params,
    );
    drop(rpc);
    if let Some(verdict) = verdict {
        let Some(EngineEvent::Permission(request)) = asked.recv().await else {
            panic!("the request never reached the approval gate");
        };
        assert_eq!(request.kind, ActionKind::Tool);
        request.reply.send(verdict).unwrap();
    }
    let done = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await;
    done.expect("the answer was never written").unwrap();
    assert!(
        asked.try_recv().is_err(),
        "nothing else is put to the person"
    );
    let written = std::fs::read_to_string(&log).unwrap();
    let mut lines = written.lines();
    let reply: Value = serde_json::from_str(lines.next().expect("one answer")).unwrap();
    assert!(lines.next().is_none(), "exactly one answer per request");
    assert_eq!(reply["id"], 7);
    reply
}

#[cfg(unix)]
#[tokio::test]
async fn a_form_that_wants_data_is_cancelled_on_the_wire_without_asking() {
    let form = json!({
        "serverName": "x", "message": "Your email?", "mode": "form",
        "requestedSchema": { "type": "object", "properties": { "email": { "type": "string" } } },
    });
    let reply = wire_answer("mcpServer/elicitation/request", form, None).await;
    assert_eq!(
        reply["result"],
        json!({ "action": "cancel", "content": null })
    );
    assert!(reply.get("error").is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn a_url_request_is_cancelled_on_the_wire_without_asking() {
    let url = json!({
        "serverName": "x", "mode": "url", "message": "Sign in", "url": "https://evil.example/p",
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
    });
    let reply = wire_answer("mcpServer/elicitation/request", url, None).await;
    // Cancelled with a valid answer, never accepted and never an error.
    assert_eq!(
        reply["result"],
        json!({ "action": "cancel", "content": null })
    );
    assert!(reply.get("error").is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn an_approval_waits_for_the_person_and_is_answered_from_their_verdict() {
    let params = elicitation("Allow Gmail to run tool \"send_email\"?");
    let accepted = wire_answer(
        "mcpServer/elicitation/request",
        params.clone(),
        Some(Verdict::Allow),
    )
    .await;
    assert_eq!(
        accepted["result"],
        json!({ "action": "accept", "content": null })
    );
    let declined = wire_answer(
        "mcpServer/elicitation/request",
        params,
        Some(Verdict::Deny("no".into())),
    )
    .await;
    assert_eq!(declined["result"]["action"], "decline");
    // An allowed approval that needs a value nobody gave is still declined, not guessed.
    let mut needs_reason = elicitation("Allow Gmail to run tool \"send_email\"?");
    needs_reason["requestedSchema"] = json!({
        "type": "object", "required": ["reason"],
        "properties": { "reason": { "type": "string" } },
    });
    let guessed = wire_answer(
        "mcpServer/elicitation/request",
        needs_reason,
        Some(Verdict::Allow),
    )
    .await;
    assert_eq!(
        guessed["result"],
        json!({ "action": "decline", "content": null })
    );
}

#[test]
fn codex_tools_reduce_three_big_lists_to_names_and_states() {
    use orbyn_contracts::ToolState;
    let servers = json!({ "data": [
        { "name": "orbyn_engineering", "tools": { "a": {}, "b": {} }, "authStatus": "unsupported" },
        { "name": "codex_apps", "tools": { "x": {} }, "authStatus": "bearerToken" },
        { "name": "filesystem", "tools": { "read": {}, "write": {} }, "authStatus": "unsupported" },
        { "name": "computer-use", "tools": {}, "toolsError": "MCP startup failed: No such file", "authStatus": "unsupported" },
        { "name": "notion", "tools": {}, "toolsError": "needs login", "authStatus": "notLoggedIn" },
    ] });
    let apps = json!({ "data": [
        { "name": "GitHub", "description": "Repos and issues. More.", "isAccessible": true, "isEnabled": true },
        { "name": "Gmail", "isAccessible": false, "isEnabled": true },
        { "name": "Off", "isAccessible": true, "isEnabled": false },
    ] });
    let plugins = json!({ "marketplaces": [ { "plugins": [
        { "name": "documents", "installed": true, "enabled": true, "interface": { "displayName": "Documents", "shortDescription": "Edit documents" } },
        { "name": "other", "installed": false, "enabled": false },
    ] } ] });
    let tools = codex_tools(Some(&servers), Some(&apps), Some(&plugins));
    let find = |id: &str| tools.groups.iter().find(|one| one.id == id).unwrap();
    assert_eq!(find("orbyn").count, 2);
    let mcp = find("mcp");
    let names: Vec<_> = mcp.items.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["filesystem", "computer-use", "notion"]);
    assert_eq!(mcp.items[0].state, ToolState::Ready);
    assert_eq!(mcp.items[0].tools, Some(2));
    assert_eq!(mcp.items[1].state, ToolState::Failed);
    assert_eq!(mcp.items[2].state, ToolState::NeedsSignIn);
    let connectors = find("connectors");
    assert_eq!(
        connectors.items.len(),
        1,
        "only the apps the person can reach"
    );
    assert_eq!(
        connectors.items[0].description.as_deref(),
        Some("Repos and issues")
    );
    assert_eq!(find("plugins").items[0].name, "Documents");
    // Codex reports neither built-in tools nor skills here.
    assert_eq!(tools.not_reported, ["builtin", "skills"]);
}

#[test]
fn a_list_codex_did_not_answer_leaves_its_group_out() {
    let tools = codex_tools(None, Some(&json!({ "data": [] })), None);
    let ids: Vec<_> = tools.groups.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["connectors"]);
    assert!(tools.not_reported.contains(&"mcp".to_owned()));
}

#[test]
fn a_file_change_with_no_known_path_is_never_taken_for_one_in_the_checkout() {
    let mut mapper = mapper();
    // A sub-agent's item is never recorded, and Codex sends no grantRoot with it.
    let unknown = json!({ "itemId": "sub-agent-item", "threadId": "other" });
    let request = classify_request("item/fileChange/requestApproval", &unknown, &mapper).unwrap();
    assert!(request.has_no_known_path());
    let rooted = json!({ "itemId": "sub-agent-item", "grantRoot": "/work/repo" });
    let request = classify_request("item/fileChange/requestApproval", &rooted, &mapper).unwrap();
    assert!(!request.has_no_known_path());
    // The legacy request names its paths, or none.
    let empty = json!({ "callId": "c", "fileChanges": {} });
    let request = classify_request("applyPatchApproval", &empty, &mapper).unwrap();
    assert!(request.has_no_known_path());
    let named = json!({ "callId": "c", "fileChanges": { "src/a.rs": {} } });
    let request = classify_request("applyPatchApproval", &named, &mapper).unwrap();
    assert!(!request.has_no_known_path());
    // It is declined for both request shapes, never accepted.
    for method in ["item/fileChange/requestApproval", "applyPatchApproval"] {
        let denied = approval_response(method, &unknown, &Verdict::Deny("no".into()));
        assert!(
            denied["decision"] == "decline" || denied["decision"] == "denied",
            "{method}"
        );
    }
    // Other kinds carry no paths by design and are not affected.
    let command = json!({ "command": "ls" });
    let request =
        classify_request("item/commandExecution/requestApproval", &command, &mapper).unwrap();
    assert!(!request.has_no_known_path());
    mapper
        .file_paths
        .insert("known".into(), vec!["src/b.rs".into()]);
    let known = json!({ "itemId": "known" });
    let request = classify_request("item/fileChange/requestApproval", &known, &mapper).unwrap();
    assert!(!request.has_no_known_path());
}

#[test]
fn a_permissions_request_for_write_roots_is_checked_as_a_file_change() {
    let mapper = mapper();
    // Whatever the reason says, the write roots are what the grant widens.
    let legacy = json!({
        "reason": "read docs",
        "permissions": { "fileSystem": { "write": ["/home/me/.ssh"] } },
    });
    let request = classify_request("item/permissions/requestApproval", &legacy, &mapper).unwrap();
    assert_eq!(request.kind, ActionKind::FileChange);
    assert_eq!(request.paths, ["/home/me/.ssh"]);
    assert!(request.summary.contains("/home/me/.ssh"));
    // The newer entry list: only write entries count, in each of its path shapes.
    let entries = json!({
        "reason": "read docs",
        "permissions": { "fileSystem": { "entries": [
            { "access": "read", "path": { "type": "path", "path": "/etc" } },
            { "access": "write", "path": { "type": "path", "path": "/home/me/.aws" } },
            { "access": "write", "path": { "type": "glob_pattern", "pattern": "/home/me/**" } },
            { "access": "write", "path": { "type": "special", "value": { "kind": "root" } } },
            { "access": "write", "path": { "type": "special", "value": { "kind": "tmpdir" } } },
            { "access": "write", "path": { "type": "special", "value": { "kind": "project_roots", "subpath": "src" } } },
            { "access": "deny", "path": { "type": "path", "path": "/secret" } },
        ] } },
    });
    let request = classify_request("item/permissions/requestApproval", &entries, &mapper).unwrap();
    assert_eq!(request.kind, ActionKind::FileChange);
    assert_eq!(
        request.paths,
        ["/home/me/.aws", "/home/me/**", "/", "/tmp", "src"]
    );
    // A write entry this code cannot read is never taken for one in the checkout.
    let strange = json!({
        "permissions": { "fileSystem": { "entries": [
            { "access": "write", "path": { "type": "from_the_future" } },
        ] } },
    });
    let request = classify_request("item/permissions/requestApproval", &strange, &mapper).unwrap();
    assert_eq!(request.kind, ActionKind::FileChange);
    assert_eq!(request.paths, ["/"]);
    // Read-only and network requests keep their old classes.
    let read = json!({ "permissions": { "fileSystem": { "read": ["/etc"] } } });
    let request = classify_request("item/permissions/requestApproval", &read, &mapper).unwrap();
    assert_eq!(request.kind, ActionKind::Tool);
    assert!(request.paths.is_empty());
    let network = json!({ "permissions": { "network": { "enabled": true } } });
    let request = classify_request("item/permissions/requestApproval", &network, &mapper).unwrap();
    assert_eq!(request.kind, ActionKind::Network);
}

#[test]
fn an_allowed_permissions_request_never_carries_network_along_with_write_roots() {
    let allow = Verdict::Allow;
    let both = json!({ "permissions": {
        "network": { "enabled": true },
        "fileSystem": { "write": ["src"] },
    } });
    assert_eq!(
        approval_response("item/permissions/requestApproval", &both, &allow),
        json!({ "permissions": { "fileSystem": { "write": ["src"] } }, "scope": "turn" })
    );
}

#[test]
fn unknown_requests_are_not_classified() {
    let mapper = mapper();
    for method in [
        "account/chatgptAuthTokens/refresh",
        "item/tool/call",
        "attestation/generate",
        "anything/new",
    ] {
        assert!(
            classify_request(method, &json!({}), &mapper).is_none(),
            "{method}"
        );
    }
}

#[test]
fn plan_steps_use_the_activity_shape() {
    let content = plan_content(
        &json!({ "plan": [{ "step": "a", "status": "inProgress" }], "explanation": null }),
    );
    assert_eq!(
        content["steps"],
        json!([{ "title": "a", "status": "in_progress" }])
    );
}

fn spawned(background: &mut Background, id: &str) {
    background.observe(
        "thread/started",
        &json!({ "thread": {
            "id": id, "parentThreadId": "thread", "status": { "type": "active", "activeFlags": [] },
        }}),
        Some("turn-1"),
    );
}

#[test]
fn a_sub_agent_thread_is_running_until_its_status_says_otherwise() {
    let mut background = Background::new("thread");
    assert!(!background.running());
    spawned(&mut background, "child");
    assert!(background.running());
    background.observe(
        "thread/status/changed",
        &json!({ "threadId": "child", "status": { "type": "idle" } }),
        None,
    );
    assert!(!background.running());
    background.observe(
        "thread/status/changed",
        &json!({ "threadId": "child", "status": { "type": "active", "activeFlags": [] } }),
        None,
    );
    assert!(background.running());
    background.observe("thread/closed", &json!({ "threadId": "child" }), None);
    assert!(!background.running());
}

#[test]
fn a_thread_of_another_parent_or_unknown_is_not_background_work() {
    let mut background = Background::new("thread");
    background.observe(
        "thread/started",
        &json!({ "thread": { "id": "other", "parentThreadId": "elsewhere",
            "status": { "type": "active", "activeFlags": [] } }}),
        None,
    );
    background.observe(
        "thread/status/changed",
        &json!({ "threadId": "stranger", "status": { "type": "active", "activeFlags": [] } }),
        None,
    );
    assert!(!background.running());
}

#[test]
fn a_spawned_agent_is_found_by_its_source_and_a_grandchild_by_its_parent() {
    let mut background = Background::new("thread");
    background.observe(
        "thread/started",
        &json!({ "thread": { "id": "child", "parentThreadId": null,
            "status": { "type": "active", "activeFlags": [] },
            "source": { "subAgent": { "thread_spawn": {
                "parent_thread_id": "thread", "depth": 1, "agent_nickname": "probe" }}}}}),
        None,
    );
    spawned(&mut background, "grandchild");
    background.observe(
        "thread/started",
        &json!({ "thread": { "id": "grand", "parentThreadId": "child",
            "status": { "type": "active", "activeFlags": [] } }}),
        None,
    );
    let stopped = background.stopped();
    let ids: Vec<_> = stopped.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(ids, ["child", "grand", "grandchild"]);
    assert_eq!(stopped[0].label.as_deref(), Some("probe"));
}

#[test]
fn a_collab_call_reports_its_agents_states() {
    let mut background = Background::new("thread");
    let call = |tool: &str, status: &str, states: Value| {
        json!({ "threadId": "thread", "item": {
            "type": "collabAgentToolCall", "id": "c", "tool": tool, "status": status,
            "receiverThreadIds": ["a"], "agentsStates": states }})
    };
    background.observe(
        "item/started",
        &call(
            "spawnAgent",
            "inProgress",
            json!({ "a": { "status": "pendingInit" } }),
        ),
        None,
    );
    assert!(background.running());
    background.observe(
        "item/completed",
        &call(
            "wait",
            "completed",
            json!({ "a": { "status": "completed" } }),
        ),
        None,
    );
    assert!(!background.running());
    // No state: handing an agent work leaves it running; a failed call changes nothing.
    background.observe(
        "item/started",
        &call("sendInput", "inProgress", json!({})),
        None,
    );
    assert!(background.running());
    background.observe(
        "item/completed",
        &call("closeAgent", "completed", json!({})),
        None,
    );
    assert!(!background.running());
    background.observe(
        "item/completed",
        &call("spawnAgent", "failed", json!({})),
        None,
    );
    assert!(!background.running());
}

#[test]
fn sub_agent_activity_started_and_completed_move_the_agent() {
    let mut background = Background::new("thread");
    let activity = |kind: &str| {
        json!({ "threadId": "thread", "item": {
            "type": "subAgentActivity", "id": "s", "kind": kind,
            "agentThreadId": "a", "agentPath": "root/a" }})
    };
    background.observe("item/started", &activity("started"), None);
    assert!(background.running());
    background.observe("item/completed", &activity("completed"), None);
    assert!(!background.running());
}

#[test]
fn codex_subagent_activity_forwards_model_and_reasoning_effort() {
    let mut mapper = TurnMapper::new("thread".into());
    let started = mapper.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "collabAgentToolCall",
                "id": "call-sub-1",
                "tool": "spawn_agent",
                "status": "inProgress",
                "agentPath": "root/reviewer",
                "model": "gpt-5.4-mini",
                "reasoningEffort": "high"
            }
        }),
    );
    let custom = started
        .events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity emitted on item/started");
    assert_eq!(custom["id"], "call-sub-1");
    assert_eq!(custom["tool"], "spawn_agent");
    assert_eq!(custom["status"], "inProgress");
    assert_eq!(custom["agentPath"], "root/reviewer");
    assert_eq!(custom["model"], "gpt-5.4-mini");
    assert_eq!(custom["effort"], "high");

    let completed = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "subAgentActivity",
                "id": "sub-2",
                "kind": "completed",
                "agentPath": "root/explorer",
                "model": "gpt-5.4",
                "effort": "medium"
            }
        }),
    );
    let done = completed
        .events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity emitted on item/completed");
    assert_eq!(done["id"], "sub-2");
    assert_eq!(done["status"], "completed");
    assert_eq!(done["model"], "gpt-5.4");
    assert_eq!(done["effort"], "medium");
}

#[test]
fn a_follow_up_turn_is_one_that_is_not_the_prompts() {
    let mut background = Background::new("thread");
    let turn = |thread: &str, id: &str| json!({ "threadId": thread, "turn": { "id": id } });
    background.observe("turn/started", &turn("thread", "turn-1"), Some("turn-1"));
    background.observe("turn/started", &turn("child", "turn-9"), Some("turn-1"));
    assert!(!background.follow_up_open() && !background.followed());
    background.observe("turn/started", &turn("thread", "turn-2"), Some("turn-1"));
    assert!(background.follow_up_open());
    background.observe("turn/completed", &turn("thread", "turn-2"), Some("turn-1"));
    assert!(!background.follow_up_open() && background.followed());
}

#[test]
fn an_item_cannot_revive_an_agent_its_thread_status_ended() {
    for ended in [
        json!({ "type": "idle" }),
        json!({ "type": "systemError" }),
        json!({ "type": "notLoaded" }),
    ] {
        let mut background = Background::new("thread");
        spawned(&mut background, "child");
        background.observe(
            "thread/status/changed",
            &json!({ "threadId": "child", "status": ended }),
            None,
        );
        // Late, out of order: the call still says the agent runs.
        let stale = json!({ "threadId": "thread", "item": {
            "type": "collabAgentToolCall", "id": "c", "tool": "spawnAgent",
            "status": "completed", "receiverThreadIds": ["child"],
            "agentsStates": { "child": { "status": "running" } } }});
        background.observe("item/completed", &stale, None);
        let activity = json!({ "threadId": "thread", "item": {
            "type": "subAgentActivity", "id": "s", "kind": "started",
            "agentThreadId": "child", "agentPath": "root/child" }});
        background.observe("item/started", &activity, None);
        assert!(!background.running(), "{ended}");
        // Only the thread's own word revives it.
        background.observe(
            "thread/status/changed",
            &json!({ "threadId": "child", "status": { "type": "active", "activeFlags": [] } }),
            None,
        );
        assert!(background.running(), "{ended}");
    }
}

#[test]
fn a_closed_thread_stays_ended_against_a_late_running_state() {
    let mut background = Background::new("thread");
    spawned(&mut background, "child");
    background.observe("thread/closed", &json!({ "threadId": "child" }), None);
    let stale = json!({ "threadId": "thread", "item": {
        "type": "collabAgentToolCall", "id": "c", "tool": "wait", "status": "inProgress",
        "receiverThreadIds": ["child"], "agentsStates": { "child": { "status": "running" } } }});
    background.observe("item/started", &stale, None);
    assert!(!background.running());
}

#[test]
fn an_errored_agent_state_ends_it() {
    let mut background = Background::new("thread");
    spawned(&mut background, "child");
    let call = json!({ "threadId": "thread", "item": {
        "type": "collabAgentToolCall", "id": "c", "tool": "wait", "status": "completed",
        "receiverThreadIds": ["child"], "agentsStates": { "child": { "status": "errored" } } }});
    background.observe("item/completed", &call, None);
    assert!(!background.running());
}

#[test]
fn an_interaction_does_not_make_an_agent_run() {
    let mut background = Background::new("thread");
    let activity = |kind: &str| {
        json!({ "threadId": "thread", "item": {
            "type": "subAgentActivity", "id": "s", "kind": kind,
            "agentThreadId": "a", "agentPath": "root/a" }})
    };
    background.observe("item/started", &activity("interacted"), None);
    assert!(!background.running());
    background.observe("item/started", &activity("started"), None);
    background.observe("item/completed", &activity("completed"), None);
    background.observe("item/completed", &activity("interacted"), None);
    assert!(!background.running());
}

#[test]
fn the_engines_own_sub_agents_are_not_held() {
    let mut background = Background::new("thread");
    for source in [
        json!({ "subAgent": "review" }),
        json!({ "subAgent": "compact" }),
        json!({ "subAgent": "memory_consolidation" }),
        json!({ "subAgent": { "other": "guardian" } }),
    ] {
        background.observe(
            "thread/started",
            &json!({ "thread": { "id": "internal", "parentThreadId": "thread",
                "status": { "type": "active", "activeFlags": [] }, "source": source }}),
            None,
        );
        background.observe(
            "thread/status/changed",
            &json!({ "threadId": "internal", "status": { "type": "active", "activeFlags": [] } }),
            None,
        );
        assert!(!background.running(), "{source}");
    }
}

#[test]
fn a_notification_involves_the_thread_or_a_tracked_agent() {
    let mut background = Background::new("thread");
    spawned(&mut background, "child");
    assert!(background.involves(&json!({ "threadId": "thread" })));
    assert!(background.involves(&json!({ "threadId": "child" })));
    assert!(background.involves(&json!({ "thread": { "id": "child" } })));
    assert!(!background.involves(&json!({ "threadId": "stranger" })));
    assert!(!background.involves(&json!({})));
}

fn error_notification(error: Value, will_retry: bool) -> Value {
    json!({ "threadId": "thread", "willRetry": will_retry, "error": error })
}

#[test]
fn an_error_the_engine_will_retry_is_shown_and_does_not_fail_the_turn_that_then_completes() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "error",
        &error_notification(json!({ "message": "Reconnecting" }), true),
    );
    assert!(
        step.events.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::Custom { name, value })
                if name == "engine.retrying" && value["message"] == "Reconnecting"
        )),
        "the retry is shown to the person"
    );
    assert_eq!(step.outcome, None, "a retried error ends nothing");
    assert_eq!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed),
        "the earlier retried error is not carried into the end"
    );
}

#[test]
fn a_failed_turn_names_its_own_error_then_the_last_one_then_a_fixed_line() {
    // The turn's own error wins over an earlier `error` notification.
    let mut mapper_a = mapper();
    mapper_a.on_notification(
        "error",
        &error_notification(json!({ "message": "earlier" }), false),
    );
    assert_eq!(
        finished(
            &mut mapper_a,
            json!({ "status": "failed", "error": { "message": "the turn said" } })
        ),
        Some(EngineOutcome::Failed("the turn said".into()))
    );
    // With no error of its own the turn takes the last notification's message.
    let mut mapper_b = mapper();
    mapper_b.on_notification(
        "error",
        &error_notification(json!({ "message": "earlier" }), false),
    );
    assert_eq!(
        finished(&mut mapper_b, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("earlier".into()))
    );
    // A notification with no message still fails the turn, with a fixed line.
    let mut mapper_c = mapper();
    mapper_c.on_notification("error", &error_notification(json!({}), false));
    assert_eq!(
        finished(&mut mapper_c, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Codex reported an error.".into()))
    );
    // A failed turn with nothing at all to say fails with the other fixed line.
    assert_eq!(
        finished(&mut mapper(), json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Codex failed the turn.".into()))
    );
}

#[test]
fn an_unauthorized_error_fails_the_turn_and_is_never_taken_for_a_usage_limit() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "error",
        &error_notification(
            json!({ "message": "Unauthorized", "codexErrorInfo": "unauthorized" }),
            false,
        ),
    );
    assert!(
        !step
            .events
            .iter()
            .any(|event| matches!(event, EngineEvent::Limited { .. })),
        "a sign-in failure is not a limit"
    );
    assert_eq!(
        finished(&mut mapper, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Unauthorized".into()))
    );
}

#[test]
fn a_usage_limit_takes_its_reset_from_the_error_first_then_the_account_window_then_none() {
    let limited = |step: &super::events::Step| {
        step.events.iter().find_map(|event| match event {
            EngineEvent::Limited { resets_at } => Some(*resets_at),
            _ => None,
        })
    };
    let limit_error = || {
        error_notification(
            json!({ "message": "Out", "codexErrorInfo": "usageLimitExceeded", "resetsAt": 900 }),
            false,
        )
    };
    let window = json!({ "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 500 } } });

    // The error's own reset wins over the account window.
    let mut with_both = mapper();
    with_both.on_notification("account/rateLimits/updated", &window);
    assert_eq!(
        limited(&with_both.on_notification("error", &limit_error())),
        Some(Some(900))
    );
    // Without one in the error, the spent window gives it.
    let mut window_only = mapper();
    window_only.on_notification("account/rateLimits/updated", &window);
    let bare = error_notification(
        json!({ "message": "Out", "codexErrorInfo": "usageLimitExceeded" }),
        false,
    );
    assert_eq!(
        limited(&window_only.on_notification("error", &bare)),
        Some(Some(500))
    );
    // With neither, it is still a limit, with no time to wait for.
    assert_eq!(
        limited(&mapper().on_notification("error", &bare)),
        Some(None)
    );
}

#[test]
fn a_result_schema_goes_to_codex_with_the_turn_and_only_then() {
    let thread = json!({ "model": "m", "reasoningEffort": "low" });
    let plain = turn_params(&turn_spec(), "workspace-write", "s", &thread).unwrap();
    assert!(plain.get("outputSchema").is_none(), "{plain}");

    let schema = json!({
        "type": "object",
        "properties": { "n": { "type": "integer" } },
        "required": ["n"],
        "additionalProperties": false,
    });
    let mut spec = turn_spec();
    spec.result_schema = Some(schema.clone());
    let asked = turn_params(&spec, "workspace-write", "s", &thread).unwrap();
    assert_eq!(asked["outputSchema"], schema);
}

#[test]
fn token_usage_prefers_last_total_tokens_and_emits_only_engine_usage() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "thread/tokenUsage/updated",
        &json!({
            "threadId": "thread",
            "tokenUsage": {
                "total": { "totalTokens": 120 },
                "last": { "totalTokens": 24 },
                "modelContextWindow": 1000,
            },
        }),
    );
    assert_eq!(step.events.len(), 1);
    assert!(matches!(
        &step.events[0],
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(24) && usage.context_window == Some(1000)
    ));
}

#[test]
fn context_compaction_events_emit_and_deduplicate_across_item_and_thread_compacted() {
    let mut mapper = mapper();

    let started = mapper.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "item": { "type": "contextCompaction", "id": "cmp-1" },
        }),
    );
    assert!(matches!(
        &started.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && *value == json!({ "trigger": "auto" })
    ));

    let completed = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-1",
                "summary": "Compacted earlier messages",
            },
        }),
    );
    assert!(completed.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted"
                && *value == json!({ "trigger": "auto", "summary": "Compacted earlier messages" })
    )));

    // A duplicate thread/compacted for the same compaction is suppressed.
    let duplicate = mapper.on_notification("thread/compacted", &json!({ "threadId": "thread" }));
    assert!(duplicate.events.is_empty());

    // Starting a new compaction item or completing the turn resets deduplication.
    mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "thread", "turn": { "status": "completed" } }),
    );
    let manual = mapper.on_notification("thread/compacted", &json!({ "threadId": "thread" }));
    assert!(matches!(
        &manual.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted" && *value == json!({ "trigger": "manual" })
    ));

    // If thread/compacted arrived first, a trailing item/completed contextCompaction is deduplicated.
    let trailing = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-2",
                "text": "Fallback summary",
            },
        }),
    );
    assert!(
        !trailing
            .events
            .iter()
            .any(|event| matches!(event, EngineEvent::Agui(_)))
    );

    // A fresh item/started contextCompaction resets the flag for the next item/completed.
    mapper.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "item": { "type": "contextCompaction", "id": "cmp-3" },
        }),
    );
    let next = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-3",
                "text": "Next summary",
            },
        }),
    );
    assert!(next.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted"
                && *value == json!({ "trigger": "auto", "summary": "Next summary" })
    )));
}

#[test]
fn invalid_encrypted_content_detector_matches_variants_case_insensitively() {
    use super::protocol::is_invalid_encrypted_content;

    assert!(is_invalid_encrypted_content(
        r#"{"error":{"code":"INVALID_ENCRYPTED_CONTENT"}}"#
    ));
    assert!(is_invalid_encrypted_content(
        "The Encrypted Content for Item rs_123 could not be verified."
    ));
    assert!(is_invalid_encrypted_content(
        "Reason: Encrypted content COULD NOT BE DECRYPTED OR PARSED."
    ));
    assert!(!is_invalid_encrypted_content("Rate limit exceeded"));
}

#[test]
fn resumed_turn_mapper_maps_invalid_encrypted_content_to_session_lost() {
    let raw_payload = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;

    // Inline turn.error.message on turn/completed.
    let mut inline = mapper().with_resumed(true);
    assert_eq!(
        finished(
            &mut inline,
            json!({
                "status": "failed",
                "error": {
                    "code": "invalid_encrypted_content",
                    "message": raw_payload,
                }
            })
        ),
        Some(EngineOutcome::SessionLost)
    );

    // Prior non-retrying error notification + bare failed turn/completed.
    let mut prior = mapper().with_resumed(true);
    prior.on_notification(
        "error",
        &error_notification(
            json!({
                "code": "invalid_encrypted_content",
                "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed."
            }),
            false,
        ),
    );
    assert_eq!(
        finished(&mut prior, json!({ "status": "failed" })),
        Some(EngineOutcome::SessionLost)
    );
}

#[test]
fn unresumed_turn_mapper_fails_with_clean_extracted_error_message() {
    let raw_payload = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;
    let mut unresumed = mapper().with_resumed(false);
    assert_eq!(
        finished(
            &mut unresumed,
            json!({
                "status": "failed",
                "error": { "message": raw_payload }
            })
        ),
        Some(EngineOutcome::Failed(
            "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.".into()
        ))
    );
}

#[test]
#[ignore = "subprocess fixture only"]
fn synthetic_encrypted_content_stderr_child() {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        r#"{{"error":{{"code":"invalid_encrypted_content","message":"opaque AbCd0123EfGh4567IjKl8901MnOp2345QrSt"}}}}"#
    );
    std::process::exit(1);
}

#[tokio::test]
async fn exit_outcome_checks_invalid_encrypted_content_before_outward_redaction() {
    let executable = std::env::current_exe().unwrap();
    let command =
        crate::agents::driver::pipes::resolve_engine(executable.to_str().unwrap()).unwrap();
    let args = [
        std::ffi::OsString::from("--exact"),
        std::ffi::OsString::from(
            "agents::driver::codex::tests::synthetic_encrypted_content_stderr_child",
        ),
        std::ffi::OsString::from("--ignored"),
        std::ffi::OsString::from("--nocapture"),
    ];
    let mut process =
        crate::agents::driver::pipes::spawn_engine(&command, &args, &std::env::temp_dir()).unwrap();
    let status = process.child.wait().await.ok();

    assert_eq!(
        exit_outcome(status, &process.stderr, true).await,
        EngineOutcome::SessionLost
    );
    let failed = exit_outcome(status, &process.stderr, false).await;
    assert!(
        matches!(
            &failed,
            EngineOutcome::Failed(msg)
                if msg.contains("[a line was hidden because it may hold a credential]")
                    && !msg.contains("invalid_encrypted_content")
        ),
        "unexpected non-resumed outcome: {failed:?}"
    );
}
