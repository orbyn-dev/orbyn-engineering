use super::*;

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

pub(super) fn turn_spec() -> RunSpec {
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
        server_url: None,
        run_dir: "/run".into(),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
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
    for t in [json!({}), json!({ "model": "" })] {
        assert!(collaboration_mode(&spec, &t).unwrap_err().code() == "engine_unavailable");
    }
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
    assert_eq!(
        approval_policy(PermissionMode::Auto),
        json!({
            "granular": {
                "mcp_elicitations": true,
                "request_permissions": false,
                "rules": false,
                "sandbox_approval": false,
                "skill_approval": false,
            }
        })
    );
    assert_eq!(approvals_reviewer(PermissionMode::Auto), "auto_review");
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
    assert!(!is_tool_approval_schema(&url));
    assert!(classify_request("mcpServer/elicitation/request", &url, &mapper()).is_none());
    // No schema and no approval marker is not a plain yes/no either.
    assert!(!is_tool_approval_schema(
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
        "cancel"
    );
}

#[test]
fn a_form_that_asks_the_person_for_data_is_not_an_approval() {
    let form = json!({
        "serverName": "x", "message": "Your email?", "mode": "form",
        "requestedSchema": { "type": "object", "properties": { "email": { "type": "string" } } },
    });
    assert!(!is_tool_approval_schema(&form));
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
async fn wire_question_answer(
    method: &str,
    params: Value,
    answers: Option<crate::conversation::questions::Answers>,
) -> Value {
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
    let Some(EngineEvent::Question(ask)) = asked.recv().await else {
        panic!("the form never reached the question gate");
    };
    assert_eq!(ask.questions.len(), 1);
    assert_eq!(ask.questions[0].id, "email");
    let _ = ask.reply.send(answers);
    let done = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await;
    done.expect("the answer was never written").unwrap();
    let written = std::fs::read_to_string(&log).unwrap();
    let mut lines = written.lines();
    let reply: Value = serde_json::from_str(lines.next().expect("one answer")).unwrap();
    assert!(lines.next().is_none(), "exactly one answer per request");
    assert_eq!(reply["id"], 7);
    reply
}

#[cfg(unix)]
#[tokio::test]
async fn a_form_that_wants_data_routes_through_questions_and_dismissal_cancels() {
    let form = json!({
        "serverName": "x", "message": "Your email?", "mode": "form",
        "requestedSchema": {
            "type": "object",
            "required": ["email"],
            "properties": { "email": { "type": "string" } },
        },
    });
    let dismissed = wire_question_answer("mcpServer/elicitation/request", form.clone(), None).await;
    assert_eq!(dismissed["result"], json!({ "action": "cancel" }));
    assert!(dismissed.get("error").is_none());

    let answers = crate::conversation::questions::Answers::from([(
        "email".into(),
        vec!["ada@example.com".into()],
    )]);
    let answered = wire_question_answer("mcpServer/elicitation/request", form, Some(answers)).await;
    assert_eq!(
        answered["result"],
        json!({ "action": "accept", "content": { "email": "ada@example.com" } })
    );
    assert!(answered.get("error").is_none());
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
    assert_eq!(reply["result"], json!({ "action": "cancel" }));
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
    assert_eq!(guessed["result"], json!({ "action": "cancel" }));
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
fn permanent_and_session_approval_fall_back_to_highest_offered_option() {
    use crate::governance::approvals::ApprovalPersistence;

    let session_only = json!({
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
        "requestedSchema": {
            "type": "object",
            "required": ["choice"],
            "properties": { "choice": { "type": "string", "enum": ["once", "session"] } }
        }
    });
    assert_eq!(
        approval_response(
            "mcpServer/elicitation/request",
            &session_only,
            &Verdict::AllowWith(ApprovalPersistence::Permanent),
        )["content"],
        json!({ "choice": "session" })
    );

    let once_only = json!({
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
        "requestedSchema": {
            "type": "object",
            "required": ["choice"],
            "properties": { "choice": { "type": "string", "enum": ["once"] } }
        }
    });
    for p in [ApprovalPersistence::Permanent, ApprovalPersistence::Session] {
        let resp = approval_response(
            "mcpServer/elicitation/request",
            &once_only,
            &Verdict::AllowWith(p),
        );
        assert_eq!(resp["action"], "accept");
        assert_eq!(resp["content"], json!({ "choice": "once" }));
    }

    let no_once = json!({
        "_meta": { "codex_approval_kind": "mcp_tool_call" },
        "requestedSchema": {
            "type": "object",
            "required": ["choice"],
            "properties": { "choice": { "type": "string", "enum": ["session", "always"] } }
        }
    });
    assert_eq!(
        approval_response(
            "mcpServer/elicitation/request",
            &no_once,
            &Verdict::AllowWith(ApprovalPersistence::Once),
        ),
        json!({ "action": "cancel" })
    );
    assert_eq!(
        approval_response(
            "mcpServer/elicitation/request",
            &session_only,
            &Verdict::Deny("no".into()),
        ),
        json!({ "action": "decline", "content": null })
    );
}
