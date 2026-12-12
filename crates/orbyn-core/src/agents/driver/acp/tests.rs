use super::events::UpdateMapper;
use super::models::{parse_models, parse_session_options, require_offered};
use super::permissions::{classify, gate_paths, permission_outcome};
use super::sign_in::{MAX_SIGN_IN_ARGS, SignInSlot, known_sign_in, terminal_sign_in};
use super::*;
use crate::governance::approvals::Verdict;
use orbyn_contracts::ActionKind;
use orbyn_contracts::AgUiEvent;

#[test]
fn agents_without_http_mcp_get_the_stdio_bridge() {
    let url = "http://127.0.0.1:1/mcp/token";
    let http = json!({"agentCapabilities":{"mcpCapabilities":{"http":true}}});
    let plain = json!({"agentCapabilities":{}});
    let program = || Some(std::path::PathBuf::from("orbyn"));
    let dir = crate::testing::TempDir::new();
    let run = dir.path();
    assert_eq!(
        servers_for(&http, Some(url), run, program)[0]["type"],
        "http"
    );
    let stdio = servers_for(&plain, Some(url), run, program);
    assert_eq!(stdio[0]["args"], json!(["acp-mcp-bridge"]));
    let file = run.join(crate::agents::acp_mcp_bridge::ENDPOINT_FILE);
    assert_eq!(
        stdio[0]["env"],
        json!([{ "name": "ORBYN_ACP_MCP_ENDPOINT_FILE", "value": file.to_string_lossy() }])
    );
    assert!(!stdio.to_string().contains("/mcp/token"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), url);
    assert_eq!(servers_for(&plain, Some(url), run, || None), json!([]));
    assert_eq!(servers_for(&plain, None, run, program), json!([]));
    let missing = run.join("gone").join("deeper");
    std::fs::write(run.join("gone"), b"a file, not a folder").unwrap();
    assert_eq!(servers_for(&plain, Some(url), &missing, program), json!([]));
}

#[test]
fn tool_updates_report_only_terminal_outcomes() {
    let mut mapper = UpdateMapper::default();
    for (id, status, expected, closed) in [
        ("ok", "completed", Some("success"), true),
        ("bad", "failed", Some("failure"), true),
        ("stop", "cancelled", None, true),
        ("pending", "in_progress", None, false),
    ] {
        mapper.on_update(&json!({ "sessionUpdate":"tool_call", "toolCallId":id, "title":"Tool" }));
        let events = mapper.on_update(
            &json!({ "sessionUpdate":"tool_call_update", "toolCallId":id, "status":status }),
        );
        let ended = events.iter().any(|event| {
            matches!(
                event,
                EngineEvent::Agui(AgUiEvent::ToolCallEnd { tool_call_id }) if tool_call_id == id
            )
        });
        assert_eq!(ended, closed, "ToolCallEnd mismatch for {status}");
        let outcomes: Vec<_> = events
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

fn options() -> Value {
    json!({ "options": [
        { "optionId": "yes-always", "name": "Always", "kind": "allow_always" },
        { "optionId": "yes", "name": "Yes", "kind": "allow_once" },
        { "optionId": "no", "name": "No", "kind": "reject_once" },
    ]})
}

#[test]
fn allow_picks_the_narrowest_grant() {
    assert_eq!(
        permission_outcome(&options(), &Verdict::Allow, false),
        json!({ "outcome": "selected", "optionId": "yes" })
    );
}

#[test]
fn deny_picks_reject_and_missing_option_never_allows() {
    assert_eq!(
        permission_outcome(&options(), &Verdict::Deny("x".into()), false),
        json!({ "outcome": "selected", "optionId": "no" })
    );
    let only_allow = json!({ "options": [{ "optionId": "y", "kind": "allow_once" }] });
    assert_eq!(
        permission_outcome(&only_allow, &Verdict::Deny("x".into()), false),
        json!({ "outcome": "cancelled" })
    );
}

#[test]
fn an_allow_never_becomes_a_permanent_grant() {
    // The agent offers only "always": Orbyn's one-time allow is not that, so the request is
    // answered cancelled instead of remembered for good.
    let only_always = json!({ "options": [{ "optionId": "y-always", "kind": "allow_always" }] });
    assert_eq!(
        permission_outcome(&only_always, &Verdict::Allow, false),
        json!({ "outcome": "cancelled" })
    );
}

#[test]
fn cancellation_answers_cancelled() {
    assert_eq!(
        permission_outcome(&options(), &Verdict::Allow, true),
        json!({ "outcome": "cancelled" })
    );
}

#[test]
fn text_and_thought_chunks_form_one_message_each_until_the_tool_call() {
    let mut mapper = UpdateMapper::default();
    let chunk = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "a" } });
    let thought = json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "b" } });
    assert_eq!(mapper.on_update(&chunk).len(), 2);
    assert_eq!(mapper.on_update(&thought).len(), 2);
    assert_eq!(mapper.on_update(&chunk).len(), 1);
    let tool = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "title": "ls" });
    assert_eq!(mapper.on_update(&tool).len(), 3);
    assert_eq!(mapper.close().len(), 1);
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } })
}

fn mapped(mapper: &mut UpdateMapper, updates: &[Value]) -> Vec<EngineEvent> {
    updates
        .iter()
        .flat_map(|update| mapper.on_update(update))
        .collect()
}

/// `(kind, message id, role)` for every message opened, in order.
fn message_starts(events: &[EngineEvent]) -> Vec<(&'static str, String, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageStart { message_id, role }) => {
                Some(("text", message_id.clone(), role.clone()))
            }
            EngineEvent::Agui(AgUiEvent::ReasoningMessageStart { message_id, role }) => {
                Some(("reasoning", message_id.clone(), role.clone()))
            }
            _ => None,
        })
        .collect()
}

/// `(kind, message id, delta)` for every chunk, in order.
fn message_contents(events: &[EngineEvent]) -> Vec<(&'static str, String, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageContent { message_id, delta }) => {
                Some(("text", message_id.clone(), delta.clone()))
            }
            EngineEvent::Agui(AgUiEvent::ReasoningMessageContent { message_id, delta }) => {
                Some(("reasoning", message_id.clone(), delta.clone()))
            }
            _ => None,
        })
        .collect()
}

/// `(kind, message id)` for every message closed, in order.
fn message_ends(events: &[EngineEvent]) -> Vec<(&'static str, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::TextMessageEnd { message_id }) => {
                Some(("text", message_id.clone()))
            }
            EngineEvent::Agui(AgUiEvent::ReasoningMessageEnd { message_id }) => {
                Some(("reasoning", message_id.clone()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn interleaved_thought_and_message_chunks_keep_both_messages_open() {
    let mut mapper = UpdateMapper::default();
    let events = mapped(
        &mut mapper,
        &[
            chunk("agent_thought_chunk", "t1"),
            chunk("agent_message_chunk", "a1"),
            chunk("agent_thought_chunk", "t2"),
            chunk("agent_message_chunk", "a2"),
        ],
    );
    let starts = message_starts(&events);
    assert_eq!(starts.len(), 2, "{events:?}");
    let reasoning = starts.iter().find(|start| start.0 == "reasoning").unwrap();
    let text = starts.iter().find(|start| start.0 == "text").unwrap();
    assert_eq!(reasoning.2, "reasoning");
    assert_eq!(text.2, "assistant");
    assert_ne!(reasoning.1, text.1);
    assert_eq!(
        message_contents(&events),
        vec![
            ("reasoning", reasoning.1.clone(), "t1".to_owned()),
            ("text", text.1.clone(), "a1".to_owned()),
            ("reasoning", reasoning.1.clone(), "t2".to_owned()),
            ("text", text.1.clone(), "a2".to_owned()),
        ],
        "{events:?}"
    );
    assert!(
        message_ends(&events).is_empty(),
        "no message may end before close(): {events:?}"
    );
    let closed = mapper.close();
    assert_eq!(
        message_ends(&closed),
        vec![("text", text.1.clone()), ("reasoning", reasoning.1.clone()),],
        "{closed:?}"
    );
}

#[test]
fn a_tool_call_between_chunks_splits_each_kind() {
    let mut mapper = UpdateMapper::default();
    let events = mapped(
        &mut mapper,
        &[
            chunk("agent_thought_chunk", "t1"),
            chunk("agent_message_chunk", "a1"),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "title": "ls" }),
            chunk("agent_thought_chunk", "t2"),
            chunk("agent_message_chunk", "a2"),
        ],
    );
    let starts = message_starts(&events);
    assert_eq!(starts.len(), 4, "{events:?}");
    assert_eq!(
        starts.iter().map(|start| start.0).collect::<Vec<_>>(),
        ["reasoning", "text", "reasoning", "text"],
        "{events:?}"
    );
    assert_ne!(starts[0].1, starts[2].1);
    assert_ne!(starts[1].1, starts[3].1);
    assert_eq!(
        message_contents(&events),
        vec![
            ("reasoning", starts[0].1.clone(), "t1".to_owned()),
            ("text", starts[1].1.clone(), "a1".to_owned()),
            ("reasoning", starts[2].1.clone(), "t2".to_owned()),
            ("text", starts[3].1.clone(), "a2".to_owned()),
        ],
        "{events:?}"
    );
    assert_eq!(
        message_ends(&events),
        vec![
            ("text", starts[1].1.clone()),
            ("reasoning", starts[0].1.clone()),
        ],
        "the tool call closes the first pair: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_id, .. }) if tool_call_id == "c"
        )),
        "{events:?}"
    );
    let closed = mapper.close();
    let mut ends = message_ends(&events);
    ends.extend(message_ends(&closed));
    assert_eq!(
        ends,
        vec![
            ("text", starts[1].1.clone()),
            ("reasoning", starts[0].1.clone()),
            ("text", starts[3].1.clone()),
            ("reasoning", starts[2].1.clone()),
        ],
        "{events:?} {closed:?}"
    );
}

#[test]
fn the_historical_mapper_keeps_interleaved_messages_open_too() {
    let updates = [
        chunk("agent_thought_chunk", "t1"),
        chunk("agent_message_chunk", "a1"),
        chunk("agent_thought_chunk", "t2"),
        chunk("agent_message_chunk", "a2"),
    ];
    let mut historical = UpdateMapper::historical();
    let mut events = mapped(&mut historical, &updates);
    assert!(
        message_ends(&events).is_empty(),
        "no message may end before close(): {events:?}"
    );
    events.extend(historical.close());
    assert_eq!(
        message_starts(&events),
        vec![
            (
                "reasoning",
                "acp-history-1".to_owned(),
                "reasoning".to_owned()
            ),
            ("text", "acp-history-2".to_owned(), "assistant".to_owned()),
        ],
        "{events:?}"
    );
    assert_eq!(
        message_contents(&events),
        vec![
            ("reasoning", "acp-history-1".to_owned(), "t1".to_owned()),
            ("text", "acp-history-2".to_owned(), "a1".to_owned()),
            ("reasoning", "acp-history-1".to_owned(), "t2".to_owned()),
            ("text", "acp-history-2".to_owned(), "a2".to_owned()),
        ],
        "{events:?}"
    );
    assert_eq!(
        message_ends(&events),
        vec![
            ("text", "acp-history-2".to_owned()),
            ("reasoning", "acp-history-1".to_owned()),
        ],
        "{events:?}"
    );
}

#[test]
fn a_user_chunk_between_assistant_chunks_splits_the_text_message() {
    let mut mapper = UpdateMapper::default();
    let events = mapped(
        &mut mapper,
        &[
            chunk("agent_message_chunk", "a1"),
            chunk("user_message_chunk", "u1"),
            chunk("agent_message_chunk", "a2"),
        ],
    );
    let starts = message_starts(&events);
    assert_eq!(starts.len(), 3, "{events:?}");
    assert_eq!(
        starts.iter().map(|start| start.0).collect::<Vec<_>>(),
        ["text", "text", "text"],
        "{events:?}"
    );
    assert_eq!(
        starts
            .iter()
            .map(|start| start.2.as_str())
            .collect::<Vec<_>>(),
        ["assistant", "user", "assistant"],
        "{events:?}"
    );
    assert_ne!(starts[0].1, starts[1].1);
    assert_ne!(starts[0].1, starts[2].1);
    assert_eq!(
        message_contents(&events),
        vec![
            ("text", starts[0].1.clone(), "a1".to_owned()),
            ("text", starts[1].1.clone(), "u1".to_owned()),
            ("text", starts[2].1.clone(), "a2".to_owned()),
        ],
        "{events:?}"
    );
    assert_eq!(
        message_ends(&events),
        vec![("text", starts[0].1.clone()), ("text", starts[1].1.clone()),],
        "{events:?}"
    );
    let closed = mapper.close();
    assert_eq!(
        message_ends(&closed),
        vec![("text", starts[2].1.clone())],
        "{closed:?}"
    );
}

#[test]
fn modes_and_config_options_are_listed_and_the_current_ones_marked() {
    let session = json!({
        "modes": { "currentModeId": "ask", "availableModes": [
            { "id": "ask", "name": "Ask", "description": "Asks first" },
            { "id": "code", "name": "Code" },
        ]},
        "configOptions": [
            { "id": "model", "name": "Model", "category": "model", "currentValue": "b",
              "type": "select", "options": [
                { "group": "one", "name": "One", "options": [{ "value": "a", "name": "A" }] },
                { "value": "b", "name": "B", "description": "Big" },
            ]},
            { "id": "think", "name": "Thinking", "category": "thought_level",
              "currentValue": "on", "type": "select",
              "options": [{ "value": "on", "name": "On" }, { "value": "off", "name": "Off" }] },
            { "id": "broken", "name": "No choices", "options": [] },
        ],
    });
    let models = parse_models(&session);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "a");
    assert!(models[1].is_default);
    assert_eq!(models[1].description.as_deref(), Some("Big"));
    let options = parse_session_options(&session);
    assert_eq!(options.len(), 2, "{options:?}");
    assert_eq!(options[0].id, "mode");
    assert!(options[0].values[0].default);
    assert_eq!(options[1].id, "config:think");
    assert!(options[1].values[0].default);
}

#[test]
fn a_mode_the_session_stopped_offering_fails_the_turn() {
    let session = json!({ "modes": { "availableModes": [{ "id": "code" }] } });
    require_offered(&session, MODE, "code").unwrap();
    let refused = require_offered(&session, MODE, "plan").unwrap_err();
    assert_eq!(refused.code(), "unsupported_option");
    assert!(require_offered(&json!({}), MODE, "code").is_err());
}

#[test]
fn execute_targets_the_command_text() {
    let params = json!({ "toolCall": { "title": "List", "kind": "execute", "rawInput": { "command": "ls -a" } } });
    let (kind, target, _) = classify(&params);
    assert_eq!(kind, ActionKind::Command);
    assert_eq!(target, "ls -a");
}

#[test]
fn a_terminal_method_becomes_the_launch_plus_its_arguments() {
    let launch = ["opencode".to_owned(), "acp".to_owned()];
    // OpenCode 2.2.5's reply to a client that can show a terminal sign-in.
    let init = json!({"authMethods": [{"id": "opencode-login", "name": "Login with opencode",
        "type": "terminal", "args": ["--login"]}]});
    assert_eq!(
        terminal_sign_in(&launch, &init).as_deref(),
        Some("opencode acp --login")
    );
    let spaced = ["C:/Program Files/agent.exe".to_owned()];
    let bare = json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal"}]});
    assert_eq!(
        terminal_sign_in(&spaced, &bare).as_deref(),
        Some("\"C:/Program Files/agent.exe\"")
    );
}

#[test]
fn only_a_plain_terminal_method_is_offered() {
    let launch = ["agent".to_owned()];
    for init in [
        json!({}),
        json!({"authMethods": [{"id": "a", "name": "Browser"}]}),
        json!({"authMethods": [{"id": "a", "name": "Key", "type": "env_var", "vars": [{"name": "KEY"}]}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal", "env": {"MODE": "1"}}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal", "args": ["$(id)"]}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal", "args": ["a;b"]}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal", "args": [1]}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal", "args": "--login"}]}),
        json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal",
            "args": vec!["x"; MAX_SIGN_IN_ARGS + 1]}]}),
    ] {
        assert_eq!(terminal_sign_in(&launch, &init), None, "{init}");
    }
}

#[test]
fn a_handshake_records_and_clears_the_engine_sign_in() {
    let slot = SignInSlot {
        id: "sign-in-slot-test".into(),
        launch: vec!["agent".into()],
    };
    slot.record(&json!({"authMethods": [{"id": "a", "name": "a", "type": "terminal"}]}));
    assert_eq!(known_sign_in("sign-in-slot-test").as_deref(), Some("agent"));
    slot.record(&json!({"authMethods": []}));
    assert_eq!(known_sign_in("sign-in-slot-test"), None);
}

#[test]
fn a_sign_in_needed_is_the_structured_code_not_the_words() {
    let failure = |code: Option<i64>, message: &str| {
        super::StartFailure::agent(
            crate::agents::driver::rpc::RpcCallError {
                code,
                error: CoreError::EngineUnavailable(message.into()),
            },
            "the agent did not answer its handshake",
        )
    };
    assert!(failure(Some(-32000), "Unknown session").auth_required);
    assert!(!failure(Some(-32002), "Authentication required").auth_required);
    assert!(!failure(None, "Authentication required").auth_required);
}

#[test]
fn fx_needing_a_sign_in_is_named_narrowly() {
    let failure = |code: Option<i64>, message: &str| {
        super::StartFailure::agent(
            crate::agents::driver::rpc::RpcCallError {
                code,
                error: CoreError::EngineUnavailable(message.into()),
            },
            "the agent did not answer its handshake",
        )
    };
    let fx = "fx needs access to Vercel AI Gateway. Run fx login to sign in, fx login vercel --api-key to use an API key, or set AI_GATEWAY_API_KEY.";
    assert!(failure(Some(-32600), fx).auth_required);
    // Another invalid request, the same words under another code, or none, is not a sign-in.
    assert!(!failure(Some(-32600), "Invalid request").auth_required);
    assert!(
        !failure(
            Some(-32600),
            "Invalid request: fx needs access to Vercel AI Gateway"
        )
        .auth_required
    );
    assert!(!failure(Some(-32602), fx).auth_required);
    assert!(!failure(None, fx).auth_required);
}

#[test]
fn only_this_sessions_updates_reach_the_run() {
    assert!(about_session(&json!({"sessionId":"s","update":{}}), "s"));
    assert!(!about_session(
        &json!({"sessionId":"other","update":{}}),
        "s"
    ));
    assert!(about_session(&json!({"update":{}}), "s"));
}

#[test]
fn a_turn_that_stopped_early_or_without_a_reason_is_not_success() {
    use super::permissions::stop_outcome;
    let stop = |reply: Value| stop_outcome(&reply);
    assert_eq!(
        stop(json!({"stopReason":"end_turn"})),
        EngineOutcome::Completed
    );
    assert_eq!(
        stop(json!({"stopReason":"cancelled"})),
        EngineOutcome::Cancelled
    );
    for reply in [
        json!({"stopReason":"refusal"}),
        json!({"stopReason":"max_tokens"}),
        json!({"stopReason":"max_turn_requests"}),
        json!({"stopReason":"something_new"}),
        json!({"stopReason":7}),
        json!({}),
        Value::Null,
    ] {
        assert!(
            matches!(stop(reply.clone()), EngineOutcome::Failed(_)),
            "{reply}"
        );
    }
}

#[test]
fn refusal_stop_reason_explains_policy_filter_and_preserves_provider_detail() {
    use super::permissions::stop_outcome;

    let EngineOutcome::Failed(bare) = stop_outcome(&json!({ "stopReason": "refusal" })) else {
        panic!("refusal must fail");
    };
    assert!(
        bare.contains("content-filter") && bare.contains("/compact"),
        "bare refusal must give actionable guidance: {bare}"
    );

    let EngineOutcome::Failed(detailed) = stop_outcome(&json!({
        "stopReason": "refusal",
        "error": { "message": "Request blocked due to prohibited content guidelines." }
    })) else {
        panic!("detailed refusal must fail");
    };
    assert!(
        detailed.contains("Request blocked due to prohibited content guidelines.")
            && detailed.contains("/compact"),
        "detailed refusal must keep provider detail and guidance: {detailed}"
    );
}

/// OpenCode 1.15.10 against a database a newer OpenCode already migrated fails inside
/// its own prompt handler and still answers the call: `end_turn`, no updates, no `usage`.
/// A turn that really ran reports its tokens, so a silent one without them is a failure
/// to name, not a reply to ask the person to resend.
#[test]
fn a_silent_turn_that_reports_no_usage_fails_plainly() {
    use super::permissions::stop_outcome_after;
    const AGENT: &str = "OpenCode (/opt/homebrew/bin/opencode 1.15.10)";
    let broken = json!({"stopReason":"end_turn","_meta":{}});
    let EngineOutcome::Failed(message) = stop_outcome_after(&broken, 0, AGENT) else {
        panic!("a turn that sent nothing and used nothing must fail");
    };
    assert_eq!(
        message,
        "OpenCode (/opt/homebrew/bin/opencode 1.15.10) ended the turn without running it. Check its log or update it."
    );
    // The same reply after the agent sent something is an ordinary turn.
    assert_eq!(
        stop_outcome_after(&broken, 1, AGENT),
        EngineOutcome::Completed
    );
    // A turn that ran reports its tokens even when it said nothing: the run pump's "No reply".
    let ran = json!({"stopReason":"end_turn","usage":{"inputTokens":124,"outputTokens":0,"totalTokens":8969},"_meta":{}});
    assert_eq!(stop_outcome_after(&ran, 0, AGENT), EngineOutcome::Completed);
    // Other endings keep their own words.
    assert_eq!(
        stop_outcome_after(&json!({"stopReason":"cancelled"}), 0, AGENT),
        EngineOutcome::Cancelled
    );
}

#[test]
fn the_agent_is_named_with_its_program_and_version() {
    let label = |name: &str, version: &str| {
        super::agent_label_for(&(name.into(), version.into()), "/opt/homebrew/bin/opencode")
    };
    assert_eq!(
        label("OpenCode", "1.15.10"),
        "OpenCode (/opt/homebrew/bin/opencode 1.15.10)"
    );
    assert_eq!(label("", ""), "The agent (/opt/homebrew/bin/opencode)");
}

fn grok_driver(target: &str) -> AcpDriver {
    let known = crate::agents::engines::known::known_engine("grok").unwrap();
    let mut engine = known.as_custom();
    engine.target = target.into();
    AcpDriver::known(engine, known)
}

#[cfg(unix)]
fn impostor_grok(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("node_modules/@vibe-kit/grok-cli/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let marker = dir.join("started");
    let program = bin.join("grok");
    std::fs::write(
        &program,
        format!("#!/bin/sh\necho started > '{}'\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, marker)
}

#[cfg(unix)]
#[tokio::test]
async fn a_program_that_is_another_cli_is_never_launched() {
    use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
    let dir = crate::testing::TempDir::new();
    let (program, marker) = impostor_grok(dir.path());
    let driver = grok_driver(&program.to_string_lossy());
    let refused = |error: CoreError| {
        let text = error.to_string();
        assert!(text.contains("another program"), "{text}");
    };
    refused(driver.check_launch_available().unwrap_err());
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let spec = RunSpec {
        run_id: "run".into(),
        thread_id: "thread".into(),
        cwd: dir.path().to_path_buf(),
        checkout: dir.path().to_path_buf(),
        library: dir.path().to_path_buf(),
        local_skills: None,
        prompt: "secret prompt".into(),
        user_prompt: "secret prompt".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: orbyn_contracts::PermissionMode::Supervised,
        model: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
        resume: None,
        mcp_url: None,
        run_dir: dir.path().join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    };
    refused(driver.start_run(spec, tx).await.err().expect("refused"));
    refused(driver.models().await.unwrap_err());
    refused(driver.native_session_capabilities().await.unwrap_err());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!marker.exists(), "the other program was started");
}

#[tokio::test]
async fn models_with_missing_cli_does_not_record_start_failed_issue() {
    use crate::agents::engines::start_issue::{clear_start_issue, start_issue};

    let id = "test-acp-missing-models";
    clear_start_issue(id);
    let driver = AcpDriver::new(CustomEngine {
        id: id.into(),
        name: "Missing ACP".into(),
        tier: EngineTier::Acp,
        target: "orbyn-test-missing-acp-binary".into(),
        args: Vec::new(),
    });
    let error = driver
        .models()
        .await
        .expect_err("missing CLI must fail models");
    assert!(
        error.to_string().contains("was not found on this machine"),
        "{error}"
    );
    assert_eq!(
        start_issue(id),
        None,
        "Refresh models must not set a Start failed banner"
    );
}

#[test]
fn a_launch_names_the_other_cli_it_refuses() {
    use crate::host::process::ResolvedCommand;
    let path =
        std::path::PathBuf::from("/usr/local/lib/node_modules/@vibe-kit/grok-cli/dist/index.js");
    let other = ResolvedCommand {
        program: "node".into(),
        prefix: vec![path.clone().into_os_string()],
        path: path.clone(),
    };
    let driver = grok_driver("grok");
    let text = super::refusal(driver.known, &other).unwrap().to_string();
    assert!(text.contains("grok-cli/dist/index.js"), "{text}");
    assert!(text.contains("another program"), "{text}");
    let real = ResolvedCommand {
        program: "/usr/local/bin/grok".into(),
        prefix: Vec::new(),
        path: "/usr/local/bin/grok".into(),
    };
    assert!(super::refusal(driver.known, &real).is_none());
    let own = AcpDriver::new(
        crate::agents::engines::known::known_engine("grok")
            .unwrap()
            .as_custom(),
    );
    assert!(super::refusal(own.known, &other).is_none());
}

#[test]
fn a_move_is_checked_at_every_location() {
    let params = json!({ "toolCall": { "title": "Move file", "kind": "move", "locations": [
        { "path": "src/a" }, { "path": "/Users/x/.ssh/config" },
    ]}});
    let (kind, _, _) = classify(&params);
    assert_eq!(kind, ActionKind::FileChange);
    assert_eq!(gate_paths(&params, kind), ["src/a", "/Users/x/.ssh/config"]);
}

#[test]
fn a_move_destination_only_in_raw_input_is_checked_too() {
    for raw in [
        json!({ "destination": "/Users/x/.ssh/config" }),
        json!({ "filePath": "/Users/x/.ssh/config" }),
        json!({ "file_path": "/Users/x/.ssh/config" }),
        json!({ "path": "/Users/x/.ssh/config" }),
    ] {
        let params = json!({ "toolCall": { "title": "Move file", "kind": "move",
            "locations": [{ "path": "src/a" }], "rawInput": raw }});
        let (kind, _, _) = classify(&params);
        assert_eq!(
            gate_paths(&params, kind),
            ["src/a", "/Users/x/.ssh/config"],
            "{raw}"
        );
    }
}

#[test]
fn a_file_change_named_only_in_raw_input_is_gated_on_that_path() {
    let params = json!({ "toolCall": { "title": "Edit", "kind": "edit",
        "rawInput": { "filePath": "src/a" } }});
    let (kind, _, _) = classify(&params);
    assert_eq!(kind, ActionKind::FileChange);
    assert_eq!(gate_paths(&params, kind), ["src/a"]);
}

#[test]
fn grok_build_names_a_written_file_only_as_file_path() {
    // The request Grok Build 1.0.104 sent for its `write` tool, observed on 5 December 2026.
    let params = json!({ "toolCall": { "toolCallId": "call_x", "kind": "edit", "title": "Write `hello.txt`",
        "rawInput": { "variant": "Write", "file_path": "hello.txt", "content": "hi" } },
        "options": [{ "optionId": "allow-once", "kind": "allow_once" }] });
    let (kind, _, _) = classify(&params);
    assert_eq!(kind, ActionKind::FileChange);
    assert_eq!(gate_paths(&params, kind), ["hello.txt"]);
}

#[test]
fn a_repeated_path_is_gated_once() {
    let params = json!({ "toolCall": { "title": "Edit", "kind": "edit",
        "locations": [{ "path": "src/a" }],
        "rawInput": { "path": "src/a", "destination": "src/b" } }});
    let (kind, _, _) = classify(&params);
    assert_eq!(gate_paths(&params, kind), ["src/a", "src/b"]);
}

#[test]
fn a_file_change_with_no_location_is_never_taken_for_a_path_in_the_checkout() {
    for kind in ["edit", "delete", "move"] {
        for locations in [json!([]), json!(null), json!([{ "line": 3 }])] {
            let params = json!({ "toolCall": { "title": "Move file", "kind": kind, "locations": locations }});
            let (action, target, _) = classify(&params);
            assert_eq!(action, ActionKind::FileChange);
            assert!(
                gate_paths(&params, action).is_empty(),
                "{kind} with no location must be declined, not gated as {target:?}"
            );
        }
    }
}

#[test]
fn reads_and_fetches_keep_their_gate_paths() {
    let read = json!({ "toolCall": { "title": "Read", "kind": "read", "locations": [{ "path": "/etc/hosts" }] }});
    let (kind, _, _) = classify(&read);
    assert!(gate_paths(&read, kind).is_empty());
}

#[test]
fn an_engine_that_cannot_ask_offers_no_approvals_and_nothing_else() {
    use crate::agents::driver::EngineDriver;
    use crate::agents::engines::known::KNOWN_ENGINES;
    for known in KNOWN_ENGINES {
        let modes = super::AcpDriver::known(known.as_custom(), known)
            .descriptor()
            .capabilities
            .permission_modes;
        if known.asks {
            assert!(modes.len() > 1, "{}", known.id);
        } else {
            assert_eq!(
                modes,
                vec![orbyn_contracts::PermissionMode::NoApprovals],
                "{}",
                known.id
            );
        }
    }
}

fn whole(kind: &str, id: &str, texts: &[&str]) -> Value {
    let content: Vec<Value> = texts
        .iter()
        .map(|text| json!({ "type": "text", "text": text }))
        .collect();
    json!({ "sessionUpdate": kind, "messageId": id, "content": content })
}

#[test]
fn a_version_two_whole_message_update_maps_like_its_chunks() {
    let mut mapper = UpdateMapper::default();
    let events = mapped(
        &mut mapper,
        &[
            whole("user_message", "u1", &["run ", "it"]),
            whole("agent_thought", "t1", &["plan"]),
            whole("agent_message", "a1", &["done"]),
        ],
    );
    let starts = message_starts(&events);
    assert_eq!(
        starts
            .iter()
            .map(|s| (s.0, s.2.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("text", "user"),
            ("reasoning", "reasoning"),
            ("text", "assistant")
        ],
        "{events:?}"
    );
    let contents: Vec<String> = message_contents(&events)
        .into_iter()
        .map(|content| content.2)
        .collect();
    assert_eq!(contents, vec!["run it", "plan", "done"], "{events:?}");
}

#[test]
fn a_whole_message_after_its_chunks_adds_only_the_text_not_yet_shown() {
    let mut mapper = UpdateMapper::default();
    let first = json!({ "sessionUpdate": "agent_message_chunk", "messageId": "a1", "content": { "type": "text", "text": "he" } });
    let events = mapped(
        &mut mapper,
        &[
            first,
            whole("agent_message", "a1", &["hello"]),
            whole("agent_message", "a1", &["hello"]),
        ],
    );
    assert_eq!(message_starts(&events).len(), 1, "{events:?}");
    let contents: Vec<String> = message_contents(&events)
        .into_iter()
        .map(|content| content.2)
        .collect();
    assert_eq!(contents, vec!["he", "llo"], "{events:?}");
}

#[test]
fn a_whole_message_without_content_maps_to_nothing() {
    let mut mapper = UpdateMapper::default();
    let none = json!({ "sessionUpdate": "agent_message", "messageId": "a1" });
    let null = json!({ "sessionUpdate": "agent_message", "messageId": "a1", "content": null });
    let empty = json!({ "sessionUpdate": "agent_thought", "messageId": "t1", "content": [] });
    assert!(mapped(&mut mapper, &[none, null, empty]).is_empty());
}

#[tokio::test]
async fn a_named_kiro_instance_enforces_autopilot_off_on_start_and_readvert() {
    use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
    use crate::agents::engines::known::known_engine;
    use orbyn_contracts::PermissionMode;
    use std::collections::BTreeMap;

    let dir = ProbeDir::new().unwrap();
    let script = dir.path().join("peer.cjs");
    std::fs::write(&script, include_str!("sessions/peer.cjs")).unwrap();
    let record = dir.path().join("calls.jsonl");
    let cwd = dir.path().join("project");
    std::fs::create_dir(&cwd).unwrap();
    let node = crate::host::process::resolve("node")
        .expect("Node is required by the repository's protocol fixture");

    let kiro = known_engine("kiro").unwrap();
    let driver = AcpDriver::known(
        CustomEngine {
            id: "kiro-work".into(),
            name: "Kiro Work".into(),
            tier: EngineTier::Acp,
            target: node.path.to_string_lossy().into_owned(),
            args: vec![
                script.to_string_lossy().into_owned(),
                "kiro-autopilot".into(),
                record.to_string_lossy().into_owned(),
                cwd.to_string_lossy().into_owned(),
            ],
        },
        kiro,
    );
    assert_eq!(driver.descriptor().id, "kiro-work");
    assert_eq!(driver.family(), "kiro");

    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let spec = RunSpec {
        run_id: "run".into(),
        thread_id: "thread".into(),
        cwd: cwd.clone(),
        checkout: cwd.clone(),
        library: cwd.clone(),
        local_skills: None,
        prompt: "hi".into(),
        user_prompt: "hi".into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: PermissionMode::NoApprovals,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        run_dir: dir.path().join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    };
    let handle = driver.start_run(spec, tx).await.unwrap();
    let mut last = None;
    while let Some(event) = tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .unwrap()
    {
        let finished = matches!(event, EngineEvent::Finished(_));
        last = Some(event);
        if finished {
            break;
        }
    }
    handle.task.await.unwrap();
    assert!(
        matches!(last, Some(EngineEvent::Finished(EngineOutcome::Completed))),
        "{last:?}"
    );

    let calls: Vec<Value> = std::fs::read_to_string(&record)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let writes: Vec<&Value> = calls
        .iter()
        .filter(|call| {
            call.get("method").and_then(Value::as_str) == Some("session/set_config_option")
        })
        .collect();
    assert_eq!(writes.len(), 2, "expected both writes: {writes:?}");
    for write in writes {
        assert_eq!(write["params"]["configId"], json!("autopilot"));
        assert_eq!(write["params"]["value"], json!("off"));
    }
}

#[test]
fn usage_update_and_result_usage_fallback_respect_saw_usage_update() {
    let mut live = UpdateMapper::default();
    let events = live.on_update(&json!({
        "sessionUpdate": "usage_update",
        "used": 1200,
        "size": 200_000,
    }));
    assert!(live.saw_usage_update);
    assert!(matches!(
        events.as_slice(),
        [EngineEvent::Usage(usage)]
            if usage.total_tokens == Some(1200)
                && usage.context_window == Some(200_000)
    ));
    live.note_result_usage(Some(&json!({ "inputTokens": 9999, "outputTokens": 500 })));
    assert!(
        live.close().is_empty(),
        "prompt-end usage must not override live usage_update"
    );

    let mut fallback = UpdateMapper::default();
    fallback.note_result_usage(Some(&json!({ "inputTokens": 40, "outputTokens": 15 })));
    let closed = fallback.close();
    assert!(matches!(
        closed.as_slice(),
        [EngineEvent::Usage(usage)]
            if usage.total_tokens == Some(55) && usage.context_window.is_none()
    ));
}

#[test]
fn compaction_updates_and_summary_chunks_map_without_assistant_text() {
    let mut mapper = UpdateMapper::default();
    assert!(
        mapper
            .on_update(&json!({
                "sessionUpdate": "compaction_summary_chunk",
                "compactionId": "c1",
                "content": { "type": "text", "text": "Part 1. " }
            }))
            .is_empty()
    );
    assert!(
        mapper
            .on_update(&json!({
                "sessionUpdate": "compaction_summary_chunk",
                "compactionId": "c1",
                "content": { "type": "text", "text": "Part 2." }
            }))
            .is_empty()
    );
    let starting = mapper.on_update(&json!({
        "sessionUpdate": "compaction_update",
        "compactionId": "c1",
        "status": "in_progress",
        "beforeTokens": 4000,
        "_meta": { "trigger": "manual" }
    }));
    assert!(matches!(
        starting.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting"
                && value["trigger"] == "manual"
                && value["beforeTokens"] == 4000
    ));
    let completed = mapper.on_update(&json!({
        "sessionUpdate": "compaction_update",
        "compactionId": "c1",
        "status": "completed",
        "afterTokens": 900,
        "_meta": { "trigger": "manual" }
    }));
    assert!(matches!(
        completed.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "manual"
                && value["afterTokens"] == 900
                && value["summary"] == "Part 1. Part 2."
    ));
    assert!(
        mapper
            .on_update(&json!({
                "sessionUpdate": "compaction_update",
                "compactionId": "c1",
                "status": "completed"
            }))
            .is_empty(),
        "duplicate completion for the same compactionId is suppressed"
    );

    let failed = mapper.on_update(&json!({
        "sessionUpdate": "compaction_update",
        "compactionId": "c2",
        "status": "cancelled",
        "error": "User stopped"
    }));
    assert!(matches!(
        failed.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && value["cancelled"] == true
                && value["message"] == "User stopped"
    ));
}

#[test]
fn kiro_session_info_update_maps_summarization_and_context_usage() {
    let mut mapper = UpdateMapper::default();
    let compacted = mapper.on_update(&json!({
        "sessionUpdate": "session_info_update",
        "_meta": {
            "kiro": {
                "kind": "summarization_completed",
                "conversationSummary": "Kiro summary"
            }
        }
    }));
    assert!(matches!(
        compacted.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "auto"
                && value["summary"] == "Kiro summary"
    ));

    // Percentage-only context_usage emits no Usage when no numeric tokens are present.
    assert!(
        mapper
            .on_update(&json!({
                "sessionUpdate": "session_info_update",
                "_meta": { "kiro": { "kind": "context_usage", "usagePercentage": 9.3 } }
            }))
            .is_empty()
    );

    // Breakdown tokens emit Usage and mark saw_usage_update.
    let usage = mapper.on_update(&json!({
        "sessionUpdate": "session_info_update",
        "_meta": {
            "kiro": {
                "kind": "context_usage",
                "breakdown": {
                    "tools": { "tokens": 5000, "percent": 0.5 },
                    "yourPrompts": { "tokens": 450, "percent": 0.4 }
                }
            }
        }
    }));
    assert!(mapper.saw_usage_update);
    assert!(matches!(
        usage.as_slice(),
        [EngineEvent::Usage(u)] if u.total_tokens == Some(5450)
    ));
}

#[test]
fn stop_outcome_for_allows_silent_end_turn_on_compact() {
    use super::permissions::{stop_outcome_after, stop_outcome_for};
    use crate::agents::driver::RunKind;

    let silent = json!({ "stopReason": "end_turn" });
    assert!(matches!(
        stop_outcome_after(&silent, 0, "agent"),
        EngineOutcome::Failed(_)
    ));
    assert_eq!(
        stop_outcome_for(&silent, 0, "agent", RunKind::Compact),
        EngineOutcome::Completed
    );
}

#[test]
fn deferred_tool_call_update_raw_input_emits_tool_call_args_once() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_1",
        "title": "edit",
        "rawInput": {}
    }));
    assert!(
        !start
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "empty rawInput {{}} must not emit ToolCallArgs on initial pending tool_call: {start:?}"
    );

    let progress = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_1",
        "status": "in_progress",
        "rawInput": { "path": "src/main.rs" }
    }));
    assert!(
        matches!(
            progress.as_slice(),
            [EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })]
                if tool_call_id == "call_1" && delta == r#"{"path":"src/main.rs"}"#
        ),
        "expected ToolCallArgs on first populated update: {progress:?}"
    );

    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_1",
        "status": "completed",
        "rawInput": { "path": "src/main.rs" },
        "rawOutput": "ok"
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "must not duplicate ToolCallArgs after already emitted: {finish:?}"
    );
    assert!(
        finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallEnd { tool_call_id }) if tool_call_id == "call_1")),
        "expected ToolCallEnd on completion: {finish:?}"
    );
}

#[test]
fn tool_call_with_populated_raw_input_does_not_duplicate_on_update() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_2",
        "title": "read",
        "rawInput": { "path": "README.md" }
    }));
    assert!(
        start.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })
                if tool_call_id == "call_2" && delta == r#"{"path":"README.md"}"#
        )),
        "expected ToolCallArgs on initial populated tool_call: {start:?}"
    );
    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_2",
        "status": "completed",
        "rawInput": { "path": "README.md" },
        "rawOutput": "hello"
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "must not duplicate ToolCallArgs when already emitted on tool_call: {finish:?}"
    );
}

#[test]
fn acp_native_subagent_tool_calls_emit_subagent_activity_with_model_and_lifecycle() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "sub_1",
        "title": "invoke_subagent",
        "rawInput": {}
    }));
    assert!(start.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallStart { tool_call_id, tool_call_name })
            if tool_call_id == "sub_1" && tool_call_name == "invoke_subagent"
    )));
    let start_act = start
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on tool_call");
    assert_eq!(start_act["id"], "sub_1");
    assert_eq!(start_act["parentToolCallId"], "sub_1");
    assert_eq!(start_act["tool"], "invoke_subagent");
    assert_eq!(start_act["status"], "running");

    // Deferred rawInput + _meta updates the tracked subagent's model, effort, and agent label.
    let progress = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "sub_1",
        "status": "in_progress",
        "rawInput": {
            "agent": "explore",
            "model": "claude-haiku-4-5",
            "description": "Find redirect callers"
        },
        "_meta": { "effort": "low", "toolCount": 4 }
    }));
    let prog_act = progress
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on deferred rawInput update");
    assert_eq!(prog_act["agentPath"], "explore");
    assert_eq!(prog_act["model"], "claude-haiku-4-5");
    assert_eq!(prog_act["effort"], "low");
    assert_eq!(prog_act["toolCount"], 4);

    // Terminal update closes the parent tool call and reports completed subagent.activity.
    let done = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "sub_1",
        "status": "completed",
        "rawOutput": "Found 3 callers"
    }));
    assert!(done.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { tool_call_id, content, .. })
            if tool_call_id == "sub_1" && content == "Found 3 callers"
    )));
    let done_act = done
        .iter()
        .find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "subagent.activity" => {
                Some(value)
            }
            _ => None,
        })
        .expect("subagent.activity on completion");
    assert_eq!(done_act["status"], "completed");
    assert_eq!(done_act["model"], "claude-haiku-4-5");
    assert_eq!(done_act["agentPath"], "explore");
}

#[test]
fn denied_acp_permission_surfaces_reason_instead_of_silent_cancelled() {
    let slot: super::permissions::DenialSlot =
        std::sync::Arc::new(std::sync::Mutex::new(Some("Refused by N1".into())));
    assert_eq!(
        super::resolve_denied_outcome(EngineOutcome::Cancelled, false, &slot),
        EngineOutcome::Failed("Refused by N1".into())
    );
    let slot_user: super::permissions::DenialSlot =
        std::sync::Arc::new(std::sync::Mutex::new(Some("Refused by N1".into())));
    assert_eq!(
        super::resolve_denied_outcome(EngineOutcome::Cancelled, true, &slot_user),
        EngineOutcome::Cancelled
    );
}

async fn run_compact_peer(scenario: &str, kiro: bool) -> (Vec<EngineEvent>, Vec<Value>) {
    use crate::agents::driver::{EngineDriver, RunKind, RunSpec};
    use crate::agents::engines::known::known_engine;
    use orbyn_contracts::PermissionMode;
    use std::collections::BTreeMap;

    let dir = ProbeDir::new().unwrap();
    let script = dir.path().join("compact_peer.cjs");
    let record = dir.path().join("calls.jsonl");
    let cwd = dir.path().join("project");
    std::fs::create_dir(&cwd).unwrap();
    let peer_js = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const [scenario, record] = process.argv.slice(2);
const log = (v) => fs.appendFileSync(record, JSON.stringify(v) + "\n");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (!msg.method) return;
  log(msg);
  const id = msg.id;
  if (msg.method === "initialize") {
    const kiroMeta =
      scenario === "kiro-supported" || scenario === "kiro-fail"
        ? { _meta: { kiro: { extensionMethods: ["_kiro/session/compact"] } } }
        : scenario === "kiro-unsupported"
          ? { _meta: { kiro: { extensionMethods: [] } } }
          : {};
    return send({
      id,
      result: {
        protocolVersion: 1,
        agentCapabilities: { loadSession: false, ...kiroMeta },
      },
    });
  }
  if (msg.method === "session/new") {
    send({ id, result: { sessionId: "s-compact" } });
    if (scenario === "acp-advertised") {
      send({
        method: "session/update",
        params: {
          sessionId: "s-compact",
          update: {
            sessionUpdate: "available_commands_update",
            availableCommands: [{ name: "compact", description: "Compact" }],
          },
        },
      });
    } else if (scenario === "acp-unadvertised") {
      send({
        method: "session/update",
        params: {
          sessionId: "s-compact",
          update: {
            sessionUpdate: "available_commands_update",
            availableCommands: [{ name: "help", description: "Help" }],
          },
        },
      });
    }
    return;
  }
  if (msg.method === "_kiro/session/compact") {
    return send({ id, result: { success: scenario === "kiro-supported" } });
  }
  if (msg.method === "session/prompt") {
    return send({ id, result: { stopReason: "end_turn" } });
  }
  send({ id, error: { code: -32601, message: "unsupported" } });
});
"#;
    std::fs::write(&script, peer_js).unwrap();
    let node = crate::host::process::resolve("node")
        .expect("Node is required by the repository's protocol fixture");
    let args = vec![
        script.to_string_lossy().into_owned(),
        scenario.to_owned(),
        record.to_string_lossy().into_owned(),
    ];
    let driver = if kiro {
        let known = known_engine("kiro").unwrap();
        let mut custom = known.as_custom();
        custom.id = "kiro-compact-test".into();
        custom.target = node.path.to_string_lossy().into_owned();
        custom.args = args;
        AcpDriver::known(custom, known)
    } else {
        AcpDriver::new(CustomEngine {
            id: "acp-compact-test".into(),
            name: "ACP Compact Test".into(),
            tier: EngineTier::Acp,
            target: node.path.to_string_lossy().into_owned(),
            args,
        })
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let spec = RunSpec {
        run_id: "run".into(),
        thread_id: "thread".into(),
        cwd: cwd.clone(),
        checkout: cwd.clone(),
        library: cwd,
        local_skills: None,
        prompt: "SYSTEM CONTEXT\n\n/compact".into(),
        user_prompt: "/compact".into(),
        context: "SYSTEM CONTEXT".into(),
        kind: RunKind::Compact,
        mode: PermissionMode::NoApprovals,
        model: None,
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        run_dir: dir.path().join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
    };
    let handle = driver.start_run(spec, tx).await.unwrap();
    let mut collected = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .unwrap()
    {
        let done = matches!(event, EngineEvent::Finished(_));
        collected.push(event);
        if done {
            break;
        }
    }
    handle.task.await.unwrap();
    let calls = std::fs::read_to_string(&record)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (collected, calls)
}

#[tokio::test]
async fn compact_gates_acp_commands_and_kiro_extension() {
    let (events, calls) = run_compact_peer("acp-unadvertised", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This provider does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "unadvertised agent must not receive session/prompt: {calls:?}"
    );

    let (events, calls) = run_compact_peer("acp-no-commands", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This provider does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "agent without available_commands_update must not receive session/prompt: {calls:?}"
    );

    let (events, calls) = run_compact_peer("acp-advertised", false).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    let prompt = calls
        .iter()
        .find(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt"))
        .expect("advertised compact should call session/prompt");
    assert_eq!(prompt["params"]["prompt"][0]["text"], json!("/compact"));

    let (events, calls) = run_compact_peer("kiro-supported", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Completed))
        ),
        "{events:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("_kiro/session/compact")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("session/prompt")),
        "{calls:?}"
    );
    assert!(events.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacting" && value["trigger"] == "manual"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted" && value["trigger"] == "manual"
    )));

    let (events, _) = run_compact_peer("kiro-fail", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(_)))
        ),
        "{events:?}"
    );

    let (events, calls) = run_compact_peer("kiro-unsupported", true).await;
    assert!(
        matches!(
            events.last(),
            Some(EngineEvent::Finished(EngineOutcome::Failed(msg)))
                if msg == "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context."
        ),
        "{events:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.get("method").and_then(Value::as_str) == Some("_kiro/session/compact")),
        "{calls:?}"
    );
}

#[test]
fn partial_raw_input_on_tool_call_is_updated_by_populated_tool_call_update() {
    let mut mapper = UpdateMapper::default();
    let start = mapper.on_update(&json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_shell",
        "title": "shell",
        "status": "pending",
        "rawInput": { "cwd": "/repo" }
    }));
    assert!(
        start.iter().any(|e| matches!(
            e,
            EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })
                if tool_call_id == "call_shell" && delta == r#"{"cwd":"/repo"}"#
        )),
        "expected initial placeholder ToolCallArgs: {start:?}"
    );

    let populated = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "in_progress",
        "rawInput": { "command": "cargo test", "cwd": "/repo" }
    }));
    assert!(
        matches!(
            populated.as_slice(),
            [EngineEvent::Agui(AgUiEvent::ToolCallArgs { tool_call_id, delta })]
                if tool_call_id == "call_shell"
                    && serde_json::from_str::<Value>(delta).unwrap()
                        == json!({ "command": "cargo test", "cwd": "/repo" })
        ),
        "expected updated ToolCallArgs for richer rawInput: {populated:?}"
    );

    // Repeating identical rawInput or downgrading to a subset must not re-emit ToolCallArgs.
    let subset = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "in_progress",
        "rawInput": { "cwd": "/repo" }
    }));
    assert!(
        subset.is_empty(),
        "strict subset must not re-emit: {subset:?}"
    );

    let finish = mapper.on_update(&json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call_shell",
        "status": "completed",
        "rawInput": { "command": "cargo test", "cwd": "/repo" },
        "rawOutput": { "metadata": { "exit": 0, "status": "completed", "truncated": false } },
        "content": [{ "type": "content", "content": { "type": "text", "text": "test result: ok." } }]
    }));
    assert!(
        !finish
            .iter()
            .any(|e| matches!(e, EngineEvent::Agui(AgUiEvent::ToolCallArgs { .. }))),
        "identical rawInput on completion must not duplicate: {finish:?}"
    );
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.finished" && value["toolCallId"] == "call_shell" && value["exitCode"] == 0
    )));
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "tool.outcome" && value["toolCallId"] == "call_shell" && value["outcome"] == "success"
    )));
    assert!(finish.iter().any(|e| matches!(
        e,
        EngineEvent::Agui(AgUiEvent::ToolCallResult { tool_call_id, content, .. })
            if tool_call_id == "call_shell" && content == "test result: ok."
    )));
}

#[test]
fn metadata_only_null_and_empty_raw_output_fall_back_to_update_content() {
    let cases = [
        (
            "metadata-exit",
            json!({ "metadata": { "exit": 101, "status": "completed", "truncated": false } }),
            json!([{ "type": "content", "content": { "type": "text", "text": "error[E0425]: cannot find value" } }]),
            "error[E0425]: cannot find value",
        ),
        (
            "metadata-matches",
            json!({ "metadata": { "matches": 100, "truncated": true } }),
            json!([{ "type": "text", "text": "src/a.rs:1:hit\nsrc/b.rs:2:hit" }]),
            "src/a.rs:1:hit\nsrc/b.rs:2:hit",
        ),
        (
            "null-raw-output",
            Value::Null,
            json!([{ "type": "content", "content": { "type": "text", "text": "stdout text" } }]),
            "stdout text",
        ),
        (
            "empty-object-raw-output",
            json!({}),
            json!([{ "type": "content", "content": { "type": "text", "text": "from content" } }]),
            "from content",
        ),
        (
            "metadata-only-without-content",
            json!({ "metadata": { "exit": 0, "status": "completed" } }),
            json!([]),
            "",
        ),
        (
            "payload-object-preserved",
            json!({ "stdout": "real payload", "metadata": { "exit": 0 } }),
            json!([{ "type": "content", "content": { "type": "text", "text": "ignored" } }]),
            r#"{"metadata":{"exit":0},"stdout":"real payload"}"#,
        ),
    ];

    for (id, raw_output, content, expected) in cases {
        let mut mapper = UpdateMapper::default();
        mapper.on_update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": "shell"
        }));
        let finished = mapper.on_update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "rawOutput": raw_output,
            "content": content
        }));
        let result = finished.iter().find_map(|e| match e {
            EngineEvent::Agui(AgUiEvent::ToolCallResult { content, .. }) => Some(content.as_str()),
            _ => None,
        });
        assert_eq!(result, Some(expected), "case {id}: {finished:?}");
    }
}

#[test]
fn non_zero_exit_code_in_completed_tool_call_update_emits_failure_and_exit_code() {
    for (id, raw_output, expected_code) in [
        (
            "meta-exit",
            json!({ "metadata": { "exit": 101, "status": "completed", "truncated": false } }),
            101,
        ),
        ("top-exit-code", json!({ "exitCode": 2 }), 2),
        ("snake-exit-code", json!({ "exit_code": 1 }), 1),
    ] {
        let mut mapper = UpdateMapper::default();
        mapper.on_update(&json!({
            "sessionUpdate": "tool_call",
            "toolCallId": id,
            "title": "shell",
            "rawInput": { "command": "cargo test" }
        }));
        let finish = mapper.on_update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "rawOutput": raw_output,
            "content": [{ "type": "content", "content": { "type": "text", "text": "FAILED" } }]
        }));
        assert!(
            finish.iter().any(|e| matches!(
                e,
                EngineEvent::Agui(AgUiEvent::Custom { name, value })
                    if name == "tool.finished"
                        && value["toolCallId"] == id
                        && value["exitCode"] == expected_code
            )),
            "expected tool.finished exitCode={expected_code} for {id}: {finish:?}"
        );
        assert!(
            finish.iter().any(|e| matches!(
                e,
                EngineEvent::Agui(AgUiEvent::Custom { name, value })
                    if name == "tool.outcome"
                        && value["toolCallId"] == id
                        && value["outcome"] == "failure"
            )),
            "expected tool.outcome=failure for non-zero exit in {id}: {finish:?}"
        );
    }
}

#[test]
fn error_outcome_classifies_acp_transport_errors_as_retryable_network_failures() {
    for raw in [
        "Internal error: fetch failed: ECONNREFUSED 127.0.0.1:443",
        "getaddrinfo ENOTFOUND api.openai.com",
        "provider.transport: upstream socket closed",
        "read ECONNRESET",
        "connect ETIMEDOUT 10.0.0.1:443",
    ] {
        let outcome = super::error_outcome(&CoreError::EngineUnavailable(raw.into()));
        let EngineOutcome::FailedWith(failure) = outcome else {
            panic!("expected FailedWith for {raw}, got {outcome:?}");
        };
        assert!(
            failure
                .message
                .starts_with(crate::agents::driver::diagnostics::NETWORK_FAILURE_PREFIX),
            "expected clean network failure message for {raw}: {}",
            failure.message
        );
        assert_eq!(
            failure.retry,
            Some(crate::agents::driver::RetryInfo {
                after_ms: None,
                why: crate::agents::driver::RetryWhy::Network,
            }),
            "expected RetryWhy::Network for {raw}"
        );
    }

    let non_network =
        super::error_outcome(&CoreError::EngineUnavailable("invalid model id".into()));
    assert_eq!(
        non_network,
        EngineOutcome::Failed("invalid model id".into())
    );
}

#[tokio::test]
async fn acp_one_shot_runs_isolated_denies_tools_deletes_session_and_respects_managed_gate() {
    use crate::agents::driver::EngineDriver;
    use crate::agents::engines::known::known_engine;

    let custom = AcpDriver::new(CustomEngine {
        id: "custom-acp".into(),
        name: "Custom ACP".into(),
        tier: EngineTier::Acp,
        target: "node".into(),
        args: Vec::new(),
    });
    assert!(
        !custom.supports_one_shot(),
        "custom ACP engines keep supports_one_shot=false"
    );

    let unmanaged = known_engine("droid").unwrap();
    assert!(
        !AcpDriver::known(unmanaged.as_custom(), unmanaged).supports_one_shot(),
        "unmanaged ACP engines must not run one_shot"
    );

    let dir = ProbeDir::new().unwrap();
    let script = dir.path().join("one_shot_peer.cjs");
    let record = dir.path().join("calls.jsonl");
    let peer_js = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const [record] = process.argv.slice(2);
const log = (v) => fs.appendFileSync(record, JSON.stringify(v) + "\n");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");
let pendingPrompt = null;
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  log(msg);
  if (!msg.method) {
    if (msg.id === 99 && pendingPrompt !== null) {
      send({
        method: "session/update",
        params: {
          sessionId: "s-title",
          update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Fix ACP transport errors" } },
        },
      });
      send({ id: pendingPrompt, result: { stopReason: "end_turn" } });
      pendingPrompt = null;
    }
    return;
  }
  const id = msg.id;
  if (msg.method === "initialize") {
    return send({
      id,
      result: {
        protocolVersion: 1,
        agentCapabilities: { sessionCapabilities: { delete: {} } },
      },
    });
  }
  if (msg.method === "session/new") {
    return send({
      id,
      result: {
        sessionId: "s-title",
        models: { currentModelId: "default", availableModels: [{ modelId: "fast-model", name: "Fast" }] },
      },
    });
  }
  if (msg.method === "session/set_model") {
    return send({ id, result: {} });
  }
  if (msg.method === "session/prompt") {
    pendingPrompt = id;
    // Try requesting a permission during one-shot; driver must reject_once.
    return send({
      id: 99,
      method: "session/request_permission",
      params: {
        sessionId: "s-title",
        toolCall: { toolCallId: "t1", title: "shell", kind: "execute", rawInput: { command: "ls" } },
        options: [
          { optionId: "allow", kind: "allow_once", name: "Allow" },
          { optionId: "deny", kind: "reject_once", name: "Deny" },
        ],
      },
    });
  }
  if (msg.method === "session/delete") {
    return send({ id, result: {} });
  }
  send({ id, error: { code: -32601, message: "unsupported" } });
});
"#;
    std::fs::write(&script, peer_js).unwrap();
    let node = crate::host::process::resolve("node")
        .expect("Node is required by the repository's protocol fixture");
    let known = known_engine("opencode").unwrap();
    let mut engine = known.as_custom();
    engine.target = node.path.to_string_lossy().into_owned();
    engine.args = vec![
        script.to_string_lossy().into_owned(),
        record.to_string_lossy().into_owned(),
    ];
    let driver = AcpDriver::known(engine, known);
    assert!(driver.supports_one_shot());

    let reply = driver
        .one_shot("Write a short title", Some("fast-model"))
        .await
        .unwrap();
    assert_eq!(reply, "Fix ACP transport errors");

    let lines: Vec<Value> = std::fs::read_to_string(&record)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        lines.iter().any(|m| {
            m.get("method").and_then(Value::as_str) == Some("session/set_model")
                && m["params"]["modelId"] == "fast-model"
        }),
        "expected session/set_model: {lines:?}"
    );
    assert!(
        lines.iter().any(|m| {
            m.get("id") == Some(&json!(99)) && m["result"]["outcome"]["optionId"] == "deny"
        }),
        "permission request during one_shot must be rejected: {lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|m| m.get("method").and_then(Value::as_str) == Some("session/delete")),
        "one_shot must delete its temporary session: {lines:?}"
    );
}
