use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, CHIEF_MESSAGE_EVENT, ChiefCommsMode, CrewThreadMode, EngineTier, ErrorCode,
    PatternKind, PatternScope, PermissionMode, RedactionPatternInput, RunState, Thread,
};
use serde_json::{Value, json};

use super::MAX_TELL_USER_CALLS_PER_RUN;
use super::tests::{attach_formal_crew_worker, ready_project, reg, thread};
use crate::app::{Core, CoreConfig};
use crate::crew::TELL_USER_TOOL;
use crate::crew::channel_runner::tests::{TempDir, stub_core};
use crate::governance::approvals::RunScope;
use crate::store::Admission;
use crate::tools::mcp::McpBinding;

pub(super) fn setup_core(dir: &TempDir) -> (Arc<Core>, String, Thread) {
    let core = stub_core(dir, Vec::new());
    core.mcp.bind_host(&core);
    reg(&core, "claude", "claude", EngineTier::Native, true);
    reg(&core, "harness", "harness", EngineTier::Native, false);
    let project_id = ready_project(&core, dir);
    let lead = thread(&core, &project_id, "claude", None);
    (core, project_id, lead)
}

pub(super) fn binding_for(t: &Thread, run_id: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run_id.to_owned(),
            thread_id: t.id.clone(),
            project_id: t.project_id.clone(),
            engine: t.engine.clone(),
            family: t.engine.clone(),
            write_scope: None,
            mode: PermissionMode::FullAccess,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

pub(super) fn admit_with_mode(core: &Core, thread_id: &str, mode: ChiefCommsMode) -> String {
    let run = core
        .store
        .admit_run(Admission {
            thread_id,
            prompt: "coordinate work",
            actor: "person",
        })
        .unwrap();
    core.store.set_run_chief_comms_mode(&run.id, mode).unwrap();
    run.id
}

#[tokio::test]
async fn tell_user_commits_atomic_events_metadata_audit_redaction_and_clears_on_close() {
    let dir = TempDir::new();
    let (core, _project_id, lead) = setup_core(&dir);
    core.save_redaction_pattern(
        "person",
        None,
        &RedactionPatternInput {
            name: "Internal token".into(),
            pattern: "SECRETPROJ-[A-Z0-9]{12}".into(),
            kind: PatternKind::Regex,
            applies_to: PatternScope::Anywhere,
            accept_broad: None,
        },
    )
    .unwrap();
    core.save_redaction_pattern(
        "person",
        None,
        &RedactionPatternInput {
            name: "Env token".into(),
            pattern: "CUSTENV-[A-Z0-9]{12}".into(),
            kind: PatternKind::Regex,
            applies_to: PatternScope::EnvironmentValues,
            accept_broad: None,
        },
    )
    .unwrap();
    let run_id = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    let binding = binding_for(&lead, &run_id);
    let token = core.mcp.register(binding.clone()).unwrap();

    let raw_gh = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    let raw_custom = "SECRETPROJ-ZXCVBN123456";
    let raw_env = "CUSTENV-123456789012";
    let resp = core
        .mcp
        .handle(
            &token,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {
                    "name": TELL_USER_TOOL,
                    "arguments": {
                        "kind": "update",
                        "headline": format!("  Status {raw_gh} MY_FLAG={raw_env}  "),
                        "message": format!("  Shipped fix; {raw_gh}, {raw_custom}, MY_FLAG={raw_env}.  "),
                        "worker_refs": ["builder", "Builder", "forged-evil", "chief"]
                    }
                }
            }),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(resp.get("error").is_none(), "{resp}");
    assert_ne!(resp["result"]["isError"], true, "{resp}");
    let body: Value =
        serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let expected_id = format!("chief-msg-{run_id}-1");
    assert_eq!(
        body,
        json!({ "ok": true, "delivered": true, "deduplicated": false, "message_id": expected_id, "kind": "update" })
    );

    let events: Vec<AgUiEvent> = core
        .store
        .events_after(&lead.id, 0, 100)
        .unwrap()
        .into_iter()
        .skip(4)
        .map(|row| row.event)
        .collect();
    assert_eq!(events.len(), 4, "{events:?}");
    let AgUiEvent::Custom { name, value } = &events[0] else {
        panic!("expected crew.chief_message, got {:?}", events[0]);
    };
    assert_eq!(name, CHIEF_MESSAGE_EVENT);
    assert_eq!(
        (
            &value["messageId"],
            &value["runId"],
            &value["kind"],
            &value["callIndex"],
            &value["workerRefs"]
        ),
        (
            &json!(expected_id),
            &json!(run_id),
            &json!("update"),
            &json!(1),
            &json!(["builder"])
        )
    );
    let h = value["headline"].as_str().unwrap();
    assert!(!h.contains(&raw_gh) && !h.contains(raw_env) && h.contains("[redacted]"));
    assert!(h.contains("[hidden: Env token]"), "{h}");
    assert!(matches!(
        &events[1],
        AgUiEvent::TextMessageStart { message_id, role } if *message_id == expected_id && role == "assistant"
    ));
    let AgUiEvent::TextMessageContent { message_id, delta } = &events[2] else {
        panic!("expected TextMessageContent, got {:?}", events[2]);
    };
    assert_eq!(*message_id, expected_id);
    assert!(!delta.contains(&raw_gh) && !delta.contains(raw_custom) && !delta.contains(raw_env));
    assert!(
        delta.contains("[redacted]")
            && delta.contains("[hidden: Internal token]")
            && delta.contains("[hidden: Env token]")
            && delta.starts_with("Shipped fix;"),
        "{delta}"
    );
    assert!(matches!(
        &events[3],
        AgUiEvent::TextMessageEnd { message_id } if *message_id == expected_id
    ));

    let audits = core.store.list_audit(Some(&lead.id), 20).unwrap();
    let sent = audits
        .iter()
        .find(|row| row.action == "crew.chief_comms.sent")
        .expect("crew.chief_comms.sent audit row");
    assert_eq!(sent.detail["message_id"], expected_id);
    assert_eq!(sent.detail["worker_ref_count"], 1);
    assert_eq!(sent.detail["deduplicated"], false);
    let audit_text = sent.detail.to_string();
    assert!(!audit_text.contains("Shipped fix") && !audit_text.contains("Status "));
    assert!(
        !audit_text.contains(&raw_gh)
            && !audit_text.contains(raw_custom)
            && !audit_text.contains(raw_env)
    );

    // Corrupt redaction settings fail closed with zero new events or audits persisted.
    let events_before = core.store.events_after(&lead.id, 0, 100).unwrap().len();
    let audits_before = core.store.list_audit(Some(&lead.id), 50).unwrap().len();
    core.store.set_setting("redaction", "{not-json").unwrap();
    let fail_closed = core
        .crew_tell_user_tool(
            &binding,
            &json!({ "kind": "update", "message": "Must not persist" }),
        )
        .unwrap_err();
    assert_eq!(fail_closed.code, ErrorCode::InvalidObject);
    assert_eq!(
        core.store.events_after(&lead.id, 0, 100).unwrap().len(),
        events_before
    );
    assert_eq!(
        core.store.list_audit(Some(&lead.id), 50).unwrap().len(),
        audits_before
    );
    core.store.set_setting("redaction", "{}").unwrap();

    let q_reply = core
        .crew_tell_user_tool(
            &binding,
            &json!({ "kind": "question", "message": "Approve deploy?" }),
        )
        .unwrap();
    assert!(
        q_reply["hint"]
            .as_str()
            .unwrap()
            .contains("End your turn now")
    );
    assert_eq!(core.chief_comms_committed_messages(&run_id).len(), 2);

    core.runs
        .close_run_for_test(&run_id, RunState::Completed)
        .expect("close_run");
    assert!(core.chief_comms_run_state(&run_id).is_none());
    core.runs.shutdown().await;
}

#[test]
fn tell_user_dedupes_idempotency_and_consecutive_duplicates_enforces_cap_and_validates() {
    let dir = TempDir::new();
    let (core, _project_id, lead) = setup_core(&dir);
    let run_id = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    let binding = binding_for(&lead, &run_id);
    let call = |a: Value| core.crew_tell_user_tool(&binding, &a);

    let secret_key = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
    for bad in [
        json!("not-an-object"),
        json!({ "kind": "update", "message": "ok", "extra": 1 }),
        json!({ "kind": "fallback", "message": "cannot forge fallback" }),
        json!({ "kind": "update", "message": "   \n\t  " }),
        json!({ "kind": "update", "message": "x".repeat(65_537) }),
        json!({ "kind": "update", "message": "ok", "headline": "   " }),
        json!({ "kind": "update", "message": "ok", "headline": "line1\nline2" }),
        json!({ "kind": "update", "message": "ok", "headline": "a".repeat(141) }),
        json!({ "kind": "update", "message": "ok", "idempotency_key": "bad key!" }),
        json!({ "kind": "update", "message": "ok", "idempotency_key": secret_key }),
        json!({ "kind": "update", "message": "ok", "worker_refs": vec!["b"; 9] }),
    ] {
        let err = call(bad).unwrap_err();
        assert!(matches!(
            err.code,
            ErrorCode::InvalidObject | ErrorCode::SecretDetected
        ));
    }

    let first =
        call(json!({ "kind": "update", "message": "First update", "idempotency_key": "step-1" }))
            .unwrap();
    let first_id = first["message_id"].as_str().unwrap().to_owned();
    let replay_key =
        call(json!({ "kind": "final", "message": "Different", "idempotency_key": "step-1" }))
            .unwrap();
    assert_eq!(
        (
            &replay_key["deduplicated"],
            &replay_key["message_id"],
            &replay_key["kind"]
        ),
        (&json!(true), &json!(first_id), &json!("update"))
    );
    let consec = call(json!({ "kind": "update", "message": "  First update  " })).unwrap();
    assert_eq!(
        (&consec["deduplicated"], &consec["message_id"]),
        (&json!(true), &json!(first_id))
    );
    let diff_kind = call(json!({ "kind": "final", "message": "First update" })).unwrap();
    assert_eq!(
        (&diff_kind["deduplicated"], &diff_kind["message_id"]),
        (&json!(false), &json!(format!("chief-msg-{run_id}-2")))
    );

    for idx in 3..=MAX_TELL_USER_CALLS_PER_RUN {
        let res = call(json!({ "kind": "update", "message": format!("Message #{idx}") })).unwrap();
        assert_eq!(res["message_id"], format!("chief-msg-{run_id}-{idx}"));
    }
    assert_eq!(
        call(json!({ "kind": "update", "message": "retry", "idempotency_key": "step-1" })).unwrap()
            ["deduplicated"],
        true
    );
    let err = call(json!({ "kind": "final", "message": "13th" })).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidObject);
    assert!(err.message.contains("limit (12) reached"), "{err:?}");
    assert_eq!(core.chief_comms_committed_messages(&run_id).len(), 12);
}

#[test]
fn tell_user_auth_refuses_workers_channel_bots_subagents_solo_standard_stale_warm_and_disabled() {
    let dir = TempDir::new();
    let (core, project_id, lead) = setup_core(&dir);
    let args = json!({ "kind": "final", "message": "hello" });
    let deny = |t: &Thread, run_id: &str| {
        assert_eq!(
            core.crew_tell_user_tool(&binding_for(t, run_id), &args)
                .unwrap_err()
                .code,
            ErrorCode::NotAuthorized
        );
    };

    let mut off_cfg = CoreConfig::new(dir.path().join("off"), "http://127.0.0.1:1".into());
    off_cfg.engines.lookup_latest = false;
    off_cfg.crew_preview = false;
    let off_core = Core::open(off_cfg).unwrap();
    assert_eq!(
        off_core
            .crew_tell_user_tool(&binding_for(&lead, "run-x"), &args)
            .unwrap_err()
            .code,
        ErrorCode::UnknownTool
    );

    let std_run = admit_with_mode(&core, &lead.id, ChiefCommsMode::Standard);
    deny(&lead, &std_run);
    deny(&lead, "warm-123");
    core.runs.close_run_for_test(&std_run, RunState::Completed);

    let stale_run = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    core.runs
        .close_run_for_test(&stale_run, RunState::Completed);
    deny(&lead, &stale_run);

    let worker = thread(&core, &project_id, "claude", None);
    attach_formal_crew_worker(&core, &lead, &worker);
    let worker_run = admit_with_mode(&core, &worker.id, ChiefCommsMode::ToolOnly);
    deny(&worker, &worker_run);

    let bot_child = thread(&core, &project_id, "claude", Some("subagent"));
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .persistent_child
        .insert((lead.id.clone(), "builder".into()), bot_child.id.clone());
    let bot_run = admit_with_mode(&core, &bot_child.id, ChiefCommsMode::ToolOnly);
    deny(&bot_child, &bot_run);

    for rel in ["subagent", "side", "crew"] {
        let rel_t = thread(&core, &project_id, "claude", Some(rel));
        let rel_run = admit_with_mode(&core, &rel_t.id, ChiefCommsMode::ToolOnly);
        deny(&rel_t, &rel_run);
    }

    let solo = thread(&core, &project_id, "claude", None);
    core.store
        .set_crew_thread_mode(&solo.id, CrewThreadMode::Solo)
        .unwrap();
    let solo_run = admit_with_mode(&core, &solo.id, ChiefCommsMode::Standard);
    deny(&solo, &solo_run);
}

fn setup_voice_core(
    dir: &TempDir,
    fake_tts: Arc<orbyn_voice::tts::FakeTtsEngine>,
) -> (Arc<Core>, String, Thread) {
    let mut cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    cfg.engines.claude_program = "orbyn-test-no-such-claude".into();
    cfg.engines.codex_program = "orbyn-test-no-such-codex".into();
    cfg.engines.known_engine_ids = Some(Vec::new());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    let mut raw = Core::open(cfg).unwrap();
    raw.voice = Arc::new(crate::plugins::voice::VoiceService::new_with_tts(
        &dir.path().join("data"),
        fake_tts,
    ));
    let core = Arc::new(raw);
    core.runs.ensure_crew_bound(&core);
    core.mcp.bind_host(&core);
    reg(&core, "claude", "claude", EngineTier::Native, true);
    let project_id = ready_project(&core, dir);
    let lead = thread(&core, &project_id, "claude", None);
    core.set_voice_config(orbyn_contracts::VoiceConfig {
        enabled: true,
        tts_replies: true,
        ..Default::default()
    })
    .unwrap();
    (core, project_id, lead)
}

async fn wait_for_live_text(handle: &orbyn_voice::live::FakeLiveTalkerHandle, needle: &str) {
    let mut rx = handle.subscribe_activity();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !handle.sent_texts().iter().any(|text| text.contains(needle)) {
            rx.changed().await.expect("live activity open");
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing '{needle}' in {:?}", handle.sent_texts()));
}

fn append_scratchpad(core: &Core, run_id: &str, text: &str) {
    let ev = orbyn_contracts::ChiefInternalTextEvent {
        run_id: run_id.to_owned(),
        internal_message_id: format!("int-{run_id}"),
        seq_chunk: 0,
        text: text.to_owned(),
        done: true,
        truncated: None,
    }
    .into_event();
    core.store.append_run_event(run_id, &ev).unwrap();
}

#[tokio::test]
async fn quiet_chief_zero_leak_consumers_and_live_voice_parity() {
    use orbyn_voice::live::{
        FakeLiveTalkerBackend, LiveTalkerEvent, LiveTalkerProvider as VoiceLiveProvider,
    };

    let dir = TempDir::new();
    let fake_tts = Arc::new(orbyn_voice::tts::FakeTtsEngine::new());
    let (core, project_id, lead) = setup_voice_core(&dir, fake_tts.clone());
    let (backend, handle) = FakeLiveTalkerBackend::new(VoiceLiveProvider::LocalHybrid);
    core.start_live_talker_with_backend(
        crate::plugins::voice::LiveTalkerStartRequest {
            thread_id: Some(lead.id.clone()),
            ..Default::default()
        },
        Box::new(backend),
    )
    .await
    .unwrap();

    let secret = "PRIVATE_SCRATCHPAD_SECRET_TOKEN_XYZ";
    let public_update = "Public user update";
    let tell = |b: &McpBinding, kind: &str, msg: &str| {
        core.crew_tell_user_tool(b, &json!({ "kind": kind, "message": msg }))
            .unwrap()
    };
    let last_ann = || core.live_talker_status().unwrap().last_announcement;

    // Run 1: scratchpad + mid-run `update` + trailing tool call -> speaks ONCE, dedupes on close.
    let r1 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    append_scratchpad(&core, &r1, secret);
    let b1 = binding_for(&lead, &r1);
    let msg1_id = tell(&b1, "update", public_update)["message_id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for_live_text(&handle, public_update).await;
    assert!(core.voice.was_chief_message_spoken(&r1, &msg1_id));
    assert!(core.chief_comms_was_spoken(&r1, &msg1_id));
    assert_eq!(tell(&b1, "update", public_update)["deduplicated"], true);
    for ev in [
        AgUiEvent::ToolCallStart {
            tool_call_id: "tc-del".into(),
            tool_call_name: "crew_delegate".into(),
        },
        AgUiEvent::ToolCallEnd {
            tool_call_id: "tc-del".into(),
        },
    ] {
        core.store.append_run_event(&r1, &ev).unwrap();
    }
    core.runs.close_run_for_test(&r1, RunState::Completed);
    assert!(!core.voice.was_chief_message_spoken(&r1, &msg1_id));

    // Live Voice `task_status` and every store/crew consumer see only public update, zero scratchpad.
    let mut rx = handle.subscribe_activity();
    handle.emit(LiveTalkerEvent::ToolCall {
        call_id: "tc-status".into(),
        name: "task_status".into(),
        arguments: json!({ "thread_id": lead.id }),
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while handle.tool_results().is_empty() {
            rx.changed().await.expect("live activity open");
        }
    })
    .await
    .expect("task_status tool result");
    assert_eq!(
        handle.tool_results()[0].result["latest_run"]["latest_summary"].as_str(),
        Some(public_update)
    );
    let reply1 = core.store.run_assistant_reply(&lead.id, &r1).unwrap();
    assert_eq!(reply1.as_deref(), Some(public_update));
    let captured =
        crate::crew::history_boundary::capture(&core.store, &lead, std::slice::from_ref(&r1))
            .unwrap();
    assert!(captured.block.contains(public_update) && !captured.block.contains(secret));
    let scope = crate::store::search::SearchScope {
        thread_id: Some(lead.id.clone()),
        ..Default::default()
    };
    let pub_hits = core.store.search_messages(public_update, &scope).unwrap();
    let sec_hits = core.store.search_messages(secret, &scope).unwrap();
    assert_eq!(pub_hits.hits.len(), 1);
    assert!(sec_hits.hits.is_empty());
    let (transcript, _) = core.store.transcript_messages(&lead.id, 50).unwrap();
    assert!(transcript.iter().any(|m| m.text.contains(public_update)));
    assert!(transcript.iter().all(|m| !m.text.contains(secret)));
    let recovery = core.store.recovery_handoff(&lead.id).unwrap();
    assert!(recovery.contains(public_update) && !recovery.contains(secret));

    // Run 2: silent handoff stays completely silent (no "Task completed.", no scratchpad).
    let r2 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    append_scratchpad(&core, &r2, secret);
    core.store.mark_run_silent_handoff(&r2).unwrap();
    core.runs.close_run_for_test(&r2, RunState::Completed);
    assert_eq!(core.store.run_assistant_reply(&lead.id, &r2).unwrap(), None);
    assert_eq!(last_ann().as_deref(), Some(public_update));

    // Run 3: mid-run `update` + `final` speaks each ONCE.
    let r3 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    let b3 = binding_for(&lead, &r3);
    tell(&b3, "update", "Step one started.");
    wait_for_live_text(&handle, "Step one started.").await;
    tell(&b3, "final", "All work complete.");
    core.runs.close_run_for_test(&r3, RunState::Completed);
    wait_for_live_text(&handle, "All work complete.").await;

    // Run 4: mid-run `question` speaks ONCE and does not double-speak at close_run.
    let r4 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    tell(&binding_for(&lead, &r4), "question", "Approve deploy?");
    wait_for_live_text(&handle, "Approve deploy?").await;
    core.runs.close_run_for_test(&r4, RunState::Completed);
    assert_eq!(last_ann().as_deref(), Some("Approve deploy?"));

    // Different thread's mid-run update does not interrupt a live session bound to `lead.id`.
    let other = thread(&core, &project_id, "claude", None);
    let r_other = admit_with_mode(&core, &other.id, ChiefCommsMode::ToolOnly);
    let other_res = tell(&binding_for(&other, &r_other), "update", "Other thread");
    let other_id = other_res["message_id"].as_str().unwrap();
    assert!(!core.voice.was_chief_message_spoken(&r_other, other_id));
    core.runs.close_run_for_test(&r_other, RunState::Cancelled);

    // Run 5 sentinel flushes prior async sends before asserting exact announcement sequence.
    let r5 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    tell(&binding_for(&lead, &r5), "final", "Done.");
    core.runs.close_run_for_test(&r5, RunState::Completed);
    wait_for_live_text(&handle, "Done.").await;

    let sent = handle.sent_texts();
    assert_eq!(
        sent,
        vec![
            public_update.to_owned(),
            "Step one started.".to_owned(),
            "All work complete.".to_owned(),
            "Approve deploy?".to_owned(),
            "Done.".to_owned(),
        ]
    );
    assert!(
        sent.iter()
            .all(|s| !s.contains(secret) && !s.contains("Task completed."))
    );

    let _ = core.stop_live_talker().await;

    // With Live Talker stopped, TTS fallback skips silent handoff and scratchpad-only runs,
    // and speaks ONLY deliberate `chief-msg-*` replies.
    let r_sil = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    append_scratchpad(&core, &r_sil, secret);
    core.store.mark_run_silent_handoff(&r_sil).unwrap();
    core.runs.close_run_for_test(&r_sil, RunState::Completed);

    let r_int = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    append_scratchpad(&core, &r_int, secret);
    core.runs.close_run_for_test(&r_int, RunState::Completed);

    let r_tts = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    append_scratchpad(&core, &r_tts, secret);
    tell(&binding_for(&lead, &r_tts), "final", "TTS final reply");
    core.runs.close_run_for_test(&r_tts, RunState::Completed);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while fake_tts.spoken_texts().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("tts fallback reply");
    assert_eq!(fake_tts.spoken_texts(), vec!["TTS final reply"]);

    core.runs.shutdown().await;
}
