use super::super::events::UpdateMapper;
use super::super::permissions::{classify, gate_paths};
use super::mapper::grok_driver;
use super::*;
use orbyn_contracts::ActionKind;
use orbyn_contracts::AgUiEvent;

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
    let text = super::super::refusal(driver.known, &other)
        .unwrap()
        .to_string();
    assert!(text.contains("grok-cli/dist/index.js"), "{text}");
    assert!(text.contains("another program"), "{text}");
    let real = ResolvedCommand {
        program: "/usr/local/bin/grok".into(),
        prefix: Vec::new(),
        path: "/usr/local/bin/grok".into(),
    };
    assert!(super::super::refusal(driver.known, &real).is_none());
    let own = AcpDriver::new(
        crate::agents::engines::known::known_engine("grok")
            .unwrap()
            .as_custom(),
    );
    assert!(super::super::refusal(own.known, &other).is_none());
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
        let modes = super::super::AcpDriver::known(known.as_custom(), known)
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
    std::fs::write(&script, include_str!("../sessions/peer.cjs")).unwrap();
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
        server_url: None,
        run_dir: dir.path().join("run"),
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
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
    let closed = live.close();
    assert!(
        matches!(
            closed.as_slice(),
            [EngineEvent::Usage(usage)]
                if usage.total_tokens == Some(10_499)
                    && usage.raw["inputTokens"] == 9999
                    && usage.raw["outputTokens"] == 500
        ),
        "context-only usage_update must not suppress billable result_usage: {closed:?}"
    );

    let mut billable_live = UpdateMapper::default();
    let _ = billable_live.on_update(&json!({
        "sessionUpdate": "usage_update",
        "inputTokens": 1200,
        "outputTokens": 300,
    }));
    assert!(billable_live.saw_usage_update);
    billable_live.note_result_usage(Some(&json!({ "inputTokens": 9999, "outputTokens": 500 })));
    assert!(
        billable_live.close().is_empty(),
        "billable live usage_update must not be duplicated by prompt-end result_usage"
    );

    let mut empty_live = UpdateMapper::default();
    let _ = empty_live.on_update(&json!({ "sessionUpdate": "usage_update" }));
    assert!(empty_live.saw_usage_update);
    empty_live.note_result_usage(Some(&json!({ "inputTokens": 70, "outputTokens": 30 })));
    let empty_closed = empty_live.close();
    assert!(
        matches!(
            empty_closed.as_slice(),
            [EngineEvent::Usage(usage)] if usage.total_tokens == Some(100)
        ),
        "tokenless usage_update must not suppress billable result_usage: {empty_closed:?}"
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
        // Captured ACP shape: before/after tokens are top-level; `_meta` is provider metadata.
        // Counts placed in `_meta` (or in the other provider bags) are not covered-history data.
        "_meta": {
            "trigger": "manual",
            "coveredItems": 99,
            "coveredTokens": 1234,
            "beforeTokens": 1,
            "afterTokens": 2
        }
    }));
    assert!(matches!(
        completed.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "manual"
                && value["afterTokens"] == 900
                && value["summary"] == "Part 1. Part 2."
                && value.get("coveredItems").is_none()
                && value.get("coveredTokens").is_none()
                && value.get("beforeTokens").is_none()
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
    use super::super::permissions::{stop_outcome_after, stop_outcome_for};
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
