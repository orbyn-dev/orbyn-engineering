//! Replay: compaction and handoff.
//!
//! U2's transcript records four child calls (Read, Grep, Grep, Glob), one checkpoint and two
//! instruction-source reads; the sequence is replayed twice and the conversation reopened.
//! Baseline: the worker thread preserves the event order and run attribution, one compaction
//! settles per run, and reading the log writes nothing and starts no tool call. Gaps recorded in
//! evidence: no program-parent grouping or covered-item count in the event model (R1/R2), no
//! context-source rows or runtime-context event (R3, W4 K7), and a missing skill read has no
//! unconfirmed receipt because the ledger records only verified reads.

use orbyn_contracts::{AgUiEvent, RunState};
use serde_json::json;

use super::{arc, crew_child, lighthouse};
use crate::crew::tests::support::harness::Turn;
use crate::store::Admission;

/// The checkpoint summary covers three history items of about 8,806 tokens. The covered counts
/// are fixture data for the replay; the baseline reader ignores them until R2 lands.
fn handoff_events() -> Vec<AgUiEvent> {
    let mut events = Vec::new();
    // One program call's four child operations: Read, Grep, Grep, Glob. Source is not a fifth.
    for (id, name) in [
        ("tc-read", "Read"),
        ("tc-grep-1", "Grep"),
        ("tc-grep-2", "Grep"),
        ("tc-glob", "Glob"),
    ] {
        events.push(AgUiEvent::ToolCallStart {
            tool_call_id: id.into(),
            tool_call_name: name.into(),
        });
        events.push(AgUiEvent::ToolCallEnd {
            tool_call_id: id.into(),
        });
    }
    // Compaction request and its one settled checkpoint.
    events.push(AgUiEvent::Custom {
        name: "context.compacting".into(),
        value: json!({ "trigger": "auto", "compactionId": "cmp-lh-1" }),
    });
    events.push(AgUiEvent::Custom {
        name: "context.compacted".into(),
        value: json!({
            "trigger": "auto",
            "compactionId": "cmp-lh-1",
            "beforeTokens": 18100,
            "afterTokens": 10420,
            "coveredItems": 3,
            "coveredTokens": 8806
        }),
    });
    // The two instruction sources that were recorded again after the checkpoint.
    for (id, path) in [
        ("tc-source-agents", "AGENTS.md"),
        ("tc-source-claude", "CLAUDE.md"),
    ] {
        events.push(AgUiEvent::ToolCallStart {
            tool_call_id: id.into(),
            tool_call_name: "Read".into(),
        });
        events.push(AgUiEvent::ToolCallArgs {
            tool_call_id: id.into(),
            delta: format!("{{\"path\":\"{path}\"}}"),
        });
        events.push(AgUiEvent::ToolCallEnd {
            tool_call_id: id.into(),
        });
    }
    events
}

fn append_handoff(w: &super::World, run: &str) {
    for event in handoff_events() {
        w.core.store.append_run_event(run, &event).unwrap();
    }
}

#[tokio::test]
async fn one_checkpoint_and_four_child_calls_survive_a_replay_and_a_reopen() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let worker = crew_child(&w, "U2");
    let start_run = |w: &super::World| {
        let run = w
            .core
            .store
            .admit_run(Admission {
                thread_id: &worker,
                prompt: "Calibration handoff.",
                actor: "crew",
            })
            .unwrap();
        w.core.store.mark_starting(&run.id).unwrap();
        w.core.store.mark_running(&run.id).unwrap();
        run.id
    };

    // Replay 1: the recorded sequence.
    let run1 = start_run(&w);
    append_handoff(&w, &run1);
    w.core
        .store
        .finish_run(&run1, RunState::Completed, None)
        .unwrap();

    let read_run = |w: &super::World, run: &str| -> Vec<AgUiEvent> {
        w.core
            .store
            .events_after(&worker, 0, 5000)
            .unwrap()
            .into_iter()
            .filter(|row| row.run_id.as_deref() == Some(run))
            .map(|row| row.event)
            .collect()
    };
    let run1_events = read_run(&w, &run1);
    assert_eq!(
        run1_events
            .iter()
            .filter(|event| matches!(event, AgUiEvent::ToolCallStart { tool_call_name, .. } if matches!(tool_call_name.as_str(), "Read" | "Grep" | "Glob")))
            .count(),
        6,
        "four child calls plus the two instruction-source reads"
    );
    assert_eq!(
        run1_events
            .iter()
            .filter(|event| matches!(event, AgUiEvent::Custom { name, .. } if name == "context.compacted"))
            .count(),
        1,
        "exactly one settled checkpoint in the run"
    );
    // Order: the four child calls come before the checkpoint, the two sources after it.
    let position = |needle: &dyn Fn(&AgUiEvent) -> bool| {
        run1_events.iter().position(needle).expect("event present")
    };
    let checkpoint = position(
        &|event| matches!(event, AgUiEvent::Custom { name, .. } if name == "context.compacted"),
    );
    let first_call = position(
        &|event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "tc-read"),
    );
    let glob_call = position(
        &|event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "tc-glob"),
    );
    let agents = position(
        &|event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "tc-source-agents"),
    );
    let claude = position(
        &|event| matches!(event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id == "tc-source-claude"),
    );
    assert!(first_call < glob_call && glob_call < checkpoint);
    assert!(checkpoint < agents && agents < claude);
    // The covered counts are stored with the checkpoint but are not yet a read-model field.
    let checkpoint_value = run1_events
        .iter()
        .find_map(|event| match event {
            AgUiEvent::Custom { name, value } if name == "context.compacted" => Some(value.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(checkpoint_value["coveredItems"], 3);
    assert_eq!(checkpoint_value["coveredTokens"], 8806);

    // Reopening the conversation twice changes nothing and issues no tool call.
    let audit_calls = |w: &super::World| {
        w.core
            .store
            .list_audit(None, 1000)
            .unwrap()
            .into_iter()
            .filter(|row| row.action == "tool.call")
            .count()
    };
    let runs_before = w.core.store.run_count(&worker).unwrap();
    let audit_before = audit_calls(&w);
    let _first_open = read_run(&w, &run1);
    let _second_open = read_run(&w, &run1);
    assert_eq!(w.core.store.run_count(&worker).unwrap(), runs_before);
    assert_eq!(audit_calls(&w), audit_before);

    // Replay 2: the same sequence recorded again; each run keeps its own single checkpoint.
    let run2 = start_run(&w);
    append_handoff(&w, &run2);
    w.core
        .store
        .finish_run(&run2, RunState::Completed, None)
        .unwrap();
    let run2_events = read_run(&w, &run2);
    assert_eq!(
        run2_events
            .iter()
            .filter(|event| matches!(event, AgUiEvent::Custom { name, .. } if name == "context.compacted"))
            .count(),
        1
    );
    // Both runs belong to U2's thread; the parent thread has none of them.
    let parent_events = w.core.store.events_after(&w.lead, 0, 500).unwrap();
    assert!(parent_events.iter().all(|row| {
        !matches!(&row.event, AgUiEvent::ToolCallStart { tool_call_id, .. } if tool_call_id.starts_with("tc-"))
    }));

    // No skill was loaded on either run: a missing skill read stays unconfirmed, not verified.
    for run in [&run1, &run2] {
        assert!(w.core.store.run_skill_reads(run).unwrap().is_empty());
    }
}
