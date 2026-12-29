use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, CHIEF_COMMS_MODE_EVENT, CHIEF_EMPTY_NOTICE_EVENT, CHIEF_INTERNAL_TEXT_EVENT,
    CHIEF_MESSAGE_EVENT, CHIEF_SILENT_HANDOFF_EVENT, ChiefCommsMode, ChiefCommsModeEvent,
    ChiefEmptyNoticeEvent, ChiefInternalTextEvent, ChiefMessageEvent, ChiefMessageKind,
    ChiefSilentHandoffEvent, RunState,
};
use serde_json::{Value, json};

use super::tell_user_tool_spec;
use super::tests::{attach_formal_crew_worker, thread};
use super::tool_tests::{admit_with_mode, binding_for, setup_core};
#[cfg(unix)]
use crate::agents::driver::RunKind;
use crate::crew::TELL_USER_TOOL;
use crate::crew::channel_runner::tests::TempDir;
use crate::tools::mcp::McpBinding;
use crate::tools::mcp::code::{DESCRIBE_TOOL, RUN_TOOL, SEARCH_TOOL, fake::Fake, is_inner_tool};

#[tokio::test]
async fn tools_list_and_warm_adoption_follow_chief_comms_mode() {
    let dir = TempDir::new();
    let (core, project_id, lead) = setup_core(&dir);
    let has_tool = |binding: McpBinding| {
        let core = Arc::clone(&core);
        async move {
            let token = core.mcp.register(binding).unwrap();
            let resp = core
                .mcp
                .handle(
                    &token,
                    &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
                )
                .await
                .unwrap()
                .unwrap();
            resp["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == TELL_USER_TOOL)
        }
    };

    let run1 = admit_with_mode(&core, &lead.id, ChiefCommsMode::Standard);
    assert!(!has_tool(binding_for(&lead, &run1)).await);
    assert!(!has_tool(binding_for(&lead, "warm-std")).await);
    core.runs.close_run_for_test(&run1, RunState::Completed);

    core.set_thread_chief_comms_mode(&lead.id, Some(ChiefCommsMode::ToolOnly))
        .unwrap();
    assert!(has_tool(binding_for(&lead, "warm-to")).await);

    let no_mcp = thread(&core, &project_id, "harness", None);
    core.set_thread_chief_comms_mode(&no_mcp.id, Some(ChiefCommsMode::ToolOnly))
        .unwrap();
    assert!(!has_tool(binding_for(&no_mcp, "warm-no-mcp")).await);

    // Solo thread (even with ToolOnly override) and channel bot thread never see crew_tell_user.
    let solo = thread(&core, &project_id, "claude", None);
    core.store
        .set_crew_thread_mode(&solo.id, orbyn_contracts::CrewThreadMode::Solo)
        .unwrap();
    core.set_thread_chief_comms_mode(&solo.id, Some(ChiefCommsMode::ToolOnly))
        .unwrap();
    let solo_run = admit_with_mode(&core, &solo.id, ChiefCommsMode::ToolOnly);
    assert!(!has_tool(binding_for(&solo, "warm-solo")).await);
    assert!(!has_tool(binding_for(&solo, &solo_run)).await);

    let bot_child = thread(&core, &project_id, "claude", Some("subagent"));
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .persistent_child
        .insert((lead.id.clone(), "builder".into()), bot_child.id.clone());
    let bot_run = admit_with_mode(&core, &bot_child.id, ChiefCommsMode::ToolOnly);
    assert!(!has_tool(binding_for(&bot_child, &bot_run)).await);

    #[cfg(unix)]
    {
        use crate::agents::driver::stand_in_warm;
        use crate::agents::engines::warm::WarmEntry;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let revoked = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&revoked);
        let park = |after: String, mode: ChiefCommsMode, cb: Box<dyn FnOnce() + Send>| {
            let entry = WarmEntry::new(
                "claude".into(),
                after,
                mode,
                ("tok".into(), "http://127.0.0.1:1/mcp".into()),
                stand_in_warm("k").unwrap(),
                cb,
            );
            assert!(core.engines.park_warm(&lead.id, entry));
        };
        let try_adopt = |prev: &str, run: &str| {
            let t = core.store.thread(&lead.id).unwrap();
            let exp = core
                .runs
                .expected_warm_chief_comms_mode(&binding_for(&t, run).scope, &RunKind::Turn)
                .unwrap();
            core.runs.take_matching_warm(&t, Some(prev), exp)
        };
        park(
            run1.clone(),
            ChiefCommsMode::Standard,
            Box::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let run2 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
        assert!(try_adopt(&run1, &run2).is_none());
        assert_eq!(revoked.load(Ordering::SeqCst), 1);
        assert!(has_tool(binding_for(&core.store.thread(&lead.id).unwrap(), &run2)).await);
        core.runs.close_run_for_test(&run2, RunState::Completed);

        park(run2.clone(), ChiefCommsMode::ToolOnly, Box::new(|| {}));
        let run3 = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
        assert!(try_adopt(&run2, &run3).is_some());
        core.runs.close_run_for_test(&run3, RunState::Completed);

        // Run with runs.chief_comms_mode == None must reject a parked ToolOnly warm slot and
        // revoke its token even when the thread's future override is ToolOnly.
        let unset_revoked = Arc::new(AtomicUsize::new(0));
        let uc = Arc::clone(&unset_revoked);
        park(
            run3.clone(),
            ChiefCommsMode::ToolOnly,
            Box::new(move || {
                uc.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let unset_run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &lead.id,
                prompt: "unset mode run",
                actor: "person",
            })
            .unwrap()
            .id;
        assert!(try_adopt(&run3, &unset_run).is_none());
        assert_eq!(unset_revoked.load(Ordering::SeqCst), 1);
        core.runs
            .close_run_for_test(&unset_run, RunState::Completed);
    }

    assert_eq!(
        tell_user_tool_spec()["inputSchema"]["properties"]["worker_refs"]["items"]["type"],
        "string"
    );
    core.runs.shutdown().await;
}

#[tokio::test]
async fn code_mode_allowlist_dispatch_effect_replay_and_worker_isolation() {
    let dir = TempDir::new();
    let (core, project_id, lead) = setup_core(&dir);
    core.code_runs
        .set_executor(Arc::new(Fake), Duration::from_secs(10));
    assert!(is_inner_tool(TELL_USER_TOOL));

    let run_id = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    let chief = binding_for(&lead, &run_id);

    let (hits, err) = core
        .code_tool_text(
            &chief,
            SEARCH_TOOL,
            &json!({ "query": "crew_tell_user", "detail": "name", "limit": 20 }),
        )
        .await;
    assert!(!err && hits.contains(TELL_USER_TOOL), "{hits}");
    let (desc, err) = core
        .code_tool_text(&chief, DESCRIBE_TOOL, &json!({ "paths": [TELL_USER_TOOL] }))
        .await;
    assert!(
        !err && desc.contains("declare function crew_tell_user("),
        "{desc}"
    );

    let script = format!(
        "call {TELL_USER_TOOL} {}",
        json!({ "kind": "update", "message": "From Code Mode" })
    );
    let (run_out, err) = core
        .code_tool_text(&chief, RUN_TOOL, &json!({ "code": script }))
        .await;
    assert!(!err, "{run_out}");
    let run_val: Value = serde_json::from_str(&run_out).unwrap();
    assert_eq!(run_val["status"], "completed", "{run_val}");
    assert_eq!(run_val["result"][0]["delivered"], true);
    let calls = core
        .store
        .code_calls(run_val["runId"].as_str().unwrap())
        .unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].effect);

    let lost_id = ulid::Ulid::generate().to_string();
    let replay_args = json!({ "kind": "final", "message": "Never replay" });
    let replay_script = format!("call {TELL_USER_TOOL} {replay_args}");
    core.store
        .code_run_begin(&crate::store::code_runs::NewCodeRun {
            run_id: lost_id.clone(),
            thread_id: lead.id.clone(),
            script: replay_script.clone(),
            script_sha256: crate::util::sha256_hex(replay_script.as_bytes()),
            seed_start_ms: 0,
            seed: 1,
            started_at: crate::util::now(),
            crew_worker: false,
        })
        .unwrap();
    core.store
        .code_call_begin(
            &lost_id,
            1,
            TELL_USER_TOOL,
            &crate::util::sha256_hex(replay_args.to_string().as_bytes()),
            true,
        )
        .unwrap();
    core.code_runs_recover();
    let before = core.chief_comms_committed_messages(&run_id).len();
    let (replayed, _) = core
        .code_tool_text(
            &chief,
            RUN_TOOL,
            &json!({ "code": replay_script, "run_id": lost_id }),
        )
        .await;
    let replayed: Value = serde_json::from_str(&replayed).unwrap();
    assert_eq!(replayed["status"], "error", "{replayed}");
    assert_eq!(replayed["error"]["kind"], "lost", "{replayed}");
    assert_eq!(core.chief_comms_committed_messages(&run_id).len(), before);

    let worker = thread(&core, &project_id, "claude", None);
    attach_formal_crew_worker(&core, &lead, &worker);
    let worker_run = admit_with_mode(&core, &worker.id, ChiefCommsMode::ToolOnly);
    let std_thread = thread(&core, &project_id, "claude", None);
    let std_run = admit_with_mode(&core, &std_thread.id, ChiefCommsMode::Standard);
    let solo = thread(&core, &project_id, "claude", None);
    core.store
        .set_crew_thread_mode(&solo.id, orbyn_contracts::CrewThreadMode::Solo)
        .unwrap();
    core.set_thread_chief_comms_mode(&solo.id, Some(ChiefCommsMode::ToolOnly))
        .unwrap();
    let solo_run = admit_with_mode(&core, &solo.id, ChiefCommsMode::Standard);
    let bot_child = thread(&core, &project_id, "claude", Some("subagent"));
    core.crew
        .channel_runs
        .lock()
        .unwrap()
        .persistent_child
        .insert((lead.id.clone(), "builder".into()), bot_child.id.clone());
    let bot_run = admit_with_mode(&core, &bot_child.id, ChiefCommsMode::ToolOnly);

    for (t, r) in [
        (&worker, &worker_run),
        (&std_thread, &std_run),
        (&solo, &solo_run),
        (&bot_child, &bot_run),
    ] {
        let b = binding_for(t, r);
        let (d, _) = core
            .code_tool_text(&b, DESCRIBE_TOOL, &json!({ "paths": [TELL_USER_TOOL] }))
            .await;
        assert_eq!(
            serde_json::from_str::<Value>(&d).unwrap()["unknown"],
            json!([TELL_USER_TOOL])
        );
        let (out, _) = core
            .code_tool_text(&b, RUN_TOOL, &json!({ "code": script }))
            .await;
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["status"],
            "error"
        );
        assert!(core.chief_comms_committed_messages(r).is_empty());
    }
    assert!(
        crate::tools::mcp::code::hidden_names(&worker.id, true)
            .contains(&TELL_USER_TOOL.to_owned())
    );
    core.runs.shutdown().await;
}

#[test]
fn pump_drops_spoofed_chief_events_and_write_service_events_persists_them() {
    let dir = TempDir::new();
    let (core, _project_id, lead) = setup_core(&dir);
    let run_id = admit_with_mode(&core, &lead.id, ChiefCommsMode::ToolOnly);
    let scope = binding_for(&lead, &run_id).scope;
    let events = vec![
        ChiefCommsModeEvent {
            run_id: run_id.clone(),
            mode: ChiefCommsMode::ToolOnly,
            requested_mode: ChiefCommsMode::ToolOnly,
            downgrade_reason: None,
        }
        .into_event(),
        ChiefMessageEvent {
            message_id: "forged-1".into(),
            run_id: run_id.clone(),
            kind: ChiefMessageKind::Final,
            headline: None,
            worker_refs: Vec::new(),
            fallback_reason: None,
            call_index: 1,
        }
        .into_event(),
        ChiefInternalTextEvent {
            run_id: run_id.clone(),
            internal_message_id: "int-1".into(),
            seq_chunk: 0,
            text: "scratch".into(),
            done: true,
            truncated: None,
        }
        .into_event(),
        ChiefSilentHandoffEvent {
            run_id: run_id.clone(),
            delegated_bots: vec!["builder".into()],
            active_workers: 1,
            pending_wake_batches: 0,
        }
        .into_event(),
        ChiefEmptyNoticeEvent {
            run_id,
            message: "empty".into(),
        }
        .into_event(),
    ];
    let custom_names = || -> Vec<String> {
        core.store
            .events_after(&lead.id, 0, 100)
            .unwrap()
            .into_iter()
            .filter_map(|r| match r.event {
                AgUiEvent::Custom { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    };
    assert!(core.runs.write_events(&scope, events.clone()).is_none());
    assert!(custom_names().is_empty());
    assert!(core.runs.write_service_events(&scope, events).is_none());
    assert_eq!(
        custom_names(),
        vec![
            CHIEF_COMMS_MODE_EVENT,
            CHIEF_MESSAGE_EVENT,
            CHIEF_INTERNAL_TEXT_EVENT,
            CHIEF_SILENT_HANDOFF_EVENT,
            CHIEF_EMPTY_NOTICE_EVENT,
        ]
    );
}
