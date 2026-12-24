//! Deterministic `Store::run_assistant_reply` / `run_assistant_reply_with_id` and Quiet Chief
//! zero-leak store consumer tests (`#4668` / `#4673`).

use orbyn_contracts::{
    AgUiEvent, ChiefCommsMode, ChiefInternalTextEvent, ChiefMessageEvent, ChiefMessageKind,
    RunState,
};

use super::{admit, fixture, running};
use crate::Store;
use crate::search::SearchScope;

fn append_chief(
    store: &Store,
    run_id: &str,
    idx: u32,
    kind: ChiefMessageKind,
    text: &str,
) -> String {
    let id = format!("chief-msg-{run_id}-{idx}");
    for ev in [
        ChiefMessageEvent {
            message_id: id.clone(),
            run_id: run_id.to_owned(),
            kind,
            headline: None,
            worker_refs: Vec::new(),
            fallback_reason: None,
            call_index: idx,
        }
        .into_event(),
        AgUiEvent::TextMessageStart {
            message_id: id.clone(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: id.clone(),
            delta: text.to_owned(),
        },
        AgUiEvent::TextMessageEnd {
            message_id: id.clone(),
        },
    ] {
        store.append_run_event(run_id, &ev).unwrap();
    }
    id
}

fn append_scratchpad(store: &Store, run_id: &str, text: &str) {
    let ev = ChiefInternalTextEvent {
        run_id: run_id.to_owned(),
        internal_message_id: "internal-1".into(),
        seq_chunk: 0,
        text: text.to_owned(),
        done: true,
        truncated: None,
    }
    .into_event();
    store.append_run_event(run_id, &ev).unwrap();
}

fn append_tool(store: &Store, run_id: &str, call_id: &str, name: &str) {
    for ev in [
        AgUiEvent::ToolCallStart {
            tool_call_id: call_id.into(),
            tool_call_name: name.into(),
        },
        AgUiEvent::ToolCallEnd {
            tool_call_id: call_id.into(),
        },
    ] {
        store.append_run_event(run_id, &ev).unwrap();
    }
}

#[test]
fn chief_msg_prefers_latest_by_seq_even_with_trailing_or_interleaved_tool_calls() {
    let f = fixture();

    // 1. chief-msg-* followed by crew_delegate tool calls still returns chief-msg-*.
    let run1 = running(&f.store, &f.thread);
    f.store
        .set_run_chief_comms_mode(&run1, ChiefCommsMode::ToolOnly)
        .unwrap();
    append_scratchpad(&f.store, &run1, "PRIVATE_SCRATCHPAD_BEFORE");
    let msg1 = append_chief(&f.store, &run1, 1, ChiefMessageKind::Update, "Started.");
    append_tool(&f.store, &run1, "tc-del-1", "crew_delegate");
    f.store
        .finish_run(&run1, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store
            .run_assistant_reply_with_id(&f.thread, &run1)
            .unwrap(),
        Some((msg1, "Started.".into()))
    );

    // 2. Multiple chief-msg-* calls (update then final) returns only the latest (final).
    let run2 = running(&f.store, &f.thread);
    f.store
        .set_run_chief_comms_mode(&run2, ChiefCommsMode::ToolOnly)
        .unwrap();
    let _ = append_chief(&f.store, &run2, 1, ChiefMessageKind::Update, "Halfway.");
    let msg_final = append_chief(&f.store, &run2, 2, ChiefMessageKind::Final, "All green.");
    append_tool(&f.store, &run2, "tc-after", "crew_delegate");
    f.store
        .finish_run(&run2, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store
            .run_assistant_reply_with_id(&f.thread, &run2)
            .unwrap(),
        Some((msg_final.clone(), "All green.".into()))
    );
    assert_eq!(
        f.store
            .run_assistant_reply(&f.thread, &run2)
            .unwrap()
            .as_deref(),
        Some("All green.")
    );

    // Raw thread_events fallback (when thread_messages has no rows) matches identically.
    f.store
        .writer()
        .execute("DELETE FROM thread_messages WHERE run_key = ?1", [&run2])
        .unwrap();
    assert_eq!(
        f.store
            .run_assistant_reply_with_id(&f.thread, &run2)
            .unwrap(),
        Some((msg_final, "All green.".into()))
    );

    // Standard multi-message run without tools still joins both assistant messages.
    let std_run = admit(&f.store, &f.thread).unwrap();
    f.store.mark_starting(&std_run.id).unwrap();
    f.store.mark_running(&std_run.id).unwrap();
    for (id, delta) in [("m-a", "Part one."), ("m-b", "Part two.")] {
        for ev in [
            AgUiEvent::TextMessageStart {
                message_id: id.into(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: id.into(),
                delta: delta.into(),
            },
        ] {
            f.store.append_run_event(&std_run.id, &ev).unwrap();
        }
    }
    f.store
        .finish_run(&std_run.id, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store
            .run_assistant_reply_with_id(&f.thread, &std_run.id)
            .unwrap(),
        Some(("m-b".into(), "Part one.\n\nPart two.".into()))
    );
}

#[test]
fn silent_handoff_and_internal_text_only_runs_return_none() {
    let f = fixture();

    // Silent handoff returns None even if internal text, tools, or stray prose exist.
    let silent = running(&f.store, &f.thread);
    f.store
        .set_run_chief_comms_mode(&silent, ChiefCommsMode::ToolOnly)
        .unwrap();
    append_scratchpad(&f.store, &silent, "PRIVATE_SCRATCHPAD_SECRET_TOKEN_XYZ");
    append_tool(&f.store, &silent, "tc-1", "crew_delegate");
    for ev in [
        AgUiEvent::TextMessageStart {
            message_id: "stray-1".into(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: "stray-1".into(),
            delta: "Must never be returned".into(),
        },
    ] {
        f.store.append_run_event(&silent, &ev).unwrap();
    }
    f.store.mark_run_silent_handoff(&silent).unwrap();
    f.store
        .finish_run(&silent, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.run_assistant_reply(&f.thread, &silent).unwrap(),
        None
    );

    // ToolOnly run with ONLY Custom("chief.internal_text") returns None (no fallback leak).
    let internal_only = running(&f.store, &f.thread);
    f.store
        .set_run_chief_comms_mode(&internal_only, ChiefCommsMode::ToolOnly)
        .unwrap();
    append_scratchpad(
        &f.store,
        &internal_only,
        "PRIVATE_SCRATCHPAD_SECRET_TOKEN_XYZ",
    );
    f.store
        .finish_run(&internal_only, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store
            .run_assistant_reply(&f.thread, &internal_only)
            .unwrap(),
        None
    );
}

#[test]
fn quiet_chief_store_consumers_never_leak_private_scratchpad() {
    let f = fixture();
    let secret = "PRIVATE_SCRATCHPAD_SECRET_TOKEN_XYZ";
    let public_msg = "Public user update";

    let run = running(&f.store, &f.thread);
    f.store
        .set_run_chief_comms_mode(&run, ChiefCommsMode::ToolOnly)
        .unwrap();
    append_scratchpad(&f.store, &run, secret);
    append_chief(&f.store, &run, 1, ChiefMessageKind::Final, public_msg);
    f.store.finish_run(&run, RunState::Completed, None).unwrap();

    assert_eq!(
        f.store
            .run_assistant_reply(&f.thread, &run)
            .unwrap()
            .as_deref(),
        Some(public_msg)
    );
    let latest = f.store.latest_seq(&f.thread).unwrap();
    let parent = f.store.thread(&f.thread).unwrap();
    let forked = f
        .store
        .fork_thread(&parent, latest, "Forked Quiet Chief", "fork", None)
        .unwrap();
    for tid in [&f.thread, &forked.id] {
        let scope = SearchScope {
            thread_id: Some(tid.clone()),
            ..SearchScope::default()
        };
        let pub_hits = f.store.search_messages(public_msg, &scope).unwrap();
        let sec_hits = f.store.search_messages(secret, &scope).unwrap();
        assert_eq!(pub_hits.hits.len(), 1);
        assert!(sec_hits.hits.is_empty());
        let (transcript, _) = f.store.transcript_messages(tid, 50).unwrap();
        assert!(transcript.iter().any(|m| m.text.contains(public_msg)));
        assert!(transcript.iter().all(|m| !m.text.contains(secret)));
        let handoff = f
            .store
            .handoff_text(tid, f.store.latest_seq(tid).unwrap())
            .unwrap();
        let recovery = f.store.recovery_handoff(tid).unwrap();
        assert!(handoff.contains(public_msg) && !handoff.contains(secret));
        assert!(recovery.contains(public_msg) && !recovery.contains(secret));
    }
}
