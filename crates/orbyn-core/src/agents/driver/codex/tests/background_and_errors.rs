use super::super::background::Background;
use super::super::events::{TurnMapper, plan_content};
use super::*;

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

pub(super) fn spawned(background: &mut Background, id: &str) {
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
fn elicitation_form_uses_title_when_description_is_empty() {
    let form = json!({
        "mode": "form",
        "requestedSchema": {
            "type": "object",
            "properties": {
                "api_key": {
                    "type": "string",
                    "title": "API Key",
                    "description": ""
                }
            }
        }
    });
    let (questions, _) = super::super::sandbox::parse_elicitation_form(&form).unwrap();
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].header, "API Key");
    assert_eq!(
        questions[0].question, "API Key",
        "empty description must fall back to non-empty title rather than field key"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn steer_without_active_turn_id_emits_steer_failed() {
    use std::os::unix::fs::PermissionsExt;

    use super::super::{CodexDriver, EngineDriver, EngineEvent};
    use crate::agents::driver::{RunKind, SteerMessage};
    use crate::testing::TempDir;

    let dir = TempDir::new();
    let script = dir.path().join("fake-codex-compact.sh");
    let body = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
    *'"method":"thread/start"'*) printf '{"id":%s,"result":{"thread":{"id":"th-1"}}}\n' "$id" ;;
    *'"method":"thread/compact/start"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#;
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    );
    let mut spec = super::protocol_and_sandbox::turn_spec();
    spec.kind = RunKind::Compact;
    spec.cwd = dir.path().to_path_buf();
    spec.checkout = dir.path().to_path_buf();

    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let handle = driver.start_run(spec, tx).await.unwrap();
    // Wait until session is opened (RunKind::Compact enters run_protocol with turn_id == None).
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("session timeout")
        {
            Some(EngineEvent::Session(_)) => break,
            Some(_) => continue,
            None => panic!("event stream closed before session"),
        }
    }
    let steer_tx = handle.input.as_ref().expect("codex steer channel");
    steer_tx
        .send(SteerMessage {
            message_id: "m-no-turn".into(),
            prompt: "please run next".into(),
        })
        .unwrap();

    let failed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Some(EngineEvent::SteerFailed(s)) => return s,
                Some(_) => continue,
                None => panic!("event stream closed before SteerFailed"),
            }
        }
    })
    .await
    .expect("SteerMessage must emit SteerFailed when turn_id is None");
    assert_eq!(failed.message_id, "m-no-turn");
    handle.cancel.cancel();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), handle.task).await;
}
