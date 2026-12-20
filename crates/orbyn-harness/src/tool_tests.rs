use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::{
    HarnessEvent, HostPort, ModelChunk, ModelTransport, ScriptStep, ScriptedModel, ToolOutcome,
    ToolProposal, TurnInput, TurnLimits, TurnOutcome, run_turn, run_turn_with_host,
};

fn turn_input(prompt: &str) -> TurnInput {
    TurnInput {
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: prompt.into(),
        context: "workspace context".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

async fn collect_all(mut rx: mpsc::Receiver<HarnessEvent>) -> Vec<HarnessEvent> {
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    events
}

struct MockHost;

#[async_trait]
impl HostPort for MockHost {
    async fn execute_tool(
        &self,
        proposal: ToolProposal,
        _cancel: CancellationToken,
    ) -> ToolOutcome {
        match proposal.name.as_str() {
            "read_file" => ToolOutcome::Completed {
                content: "fixture body".into(),
                truncated: false,
            },
            _ => ToolOutcome::Denied {
                reason: "write operations are not enabled in read-only mode".into(),
            },
        }
    }
}

struct UniqueLoopTransport;

#[async_trait]
impl ModelTransport for UniqueLoopTransport {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        _cancel: CancellationToken,
    ) -> Result<(), String> {
        let next_id = format!("loop-call-{}", input.tool_results.len() + 1);
        let _ = chunks
            .send(ModelChunk::ToolCall(ToolProposal {
                call_id: next_id,
                name: "read_file".into(),
                arguments: serde_json::json!({ "path": "notes.txt" }),
            }))
            .await;
        let _ = chunks.send(ModelChunk::Complete).await;
        Ok(())
    }
}

#[tokio::test]
async fn multi_step_tool_loop_feeds_paired_results_to_next_step() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let host = Arc::new(MockHost);
    let (tx, rx) = mpsc::channel(32);

    run_turn_with_host(
        turn_input("[harness:read-and-denied-edit:notes.txt]"),
        transport,
        host,
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;

    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::ToolCall { call_id, name, .. }
            if call_id == "call-read-1" && name == "read_file"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::ToolResult {
            call_id,
            name,
            outcome: ToolOutcome::Completed { content, truncated: false },
        } if call_id == "call-read-1" && name == "read_file" && content == "fixture body"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        HarnessEvent::ToolResult {
            call_id,
            name,
            outcome: ToolOutcome::Denied { reason },
        } if call_id == "call-edit-2" && name == "edit_file" && reason.contains("read-only")
    )));
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::TextDelta { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert!(text.contains("fixture body"), "{text}");
    assert!(text.contains("Edit denied"), "{text}");
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );
}

#[tokio::test]
async fn default_run_turn_uses_no_tools_host_and_denies_all_proposals() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, rx) = mpsc::channel(32);

    run_turn(
        turn_input("[harness:read-and-denied-edit:notes.txt]"),
        transport,
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;

    let denied_count = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                HarnessEvent::ToolResult {
                    outcome: ToolOutcome::Denied { reason },
                    ..
                } if reason == "tools are not enabled for this turn"
            )
        })
        .count();
    assert_eq!(denied_count, 2);
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );
}

#[tokio::test]
async fn max_steps_enforced_when_model_keeps_proposing_tools() {
    let mut input = turn_input("keep looping");
    input.limits.max_steps = 2;
    let (tx, rx) = mpsc::channel(32);

    run_turn_with_host(
        input,
        Arc::new(UniqueLoopTransport),
        Arc::new(MockHost),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;

    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg)))
            if msg.contains("step limit exceeded (2 steps)")
    ));
}

#[tokio::test]
async fn duplicate_tool_call_id_across_steps_and_within_step_fails_cleanly() {
    // Duplicate within the same step.
    let same_step = Arc::new(ScriptedModel::new(vec![
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "dup-1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "a.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "dup-1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "b.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::Complete),
    ]));
    let (tx, rx) = mpsc::channel(16);
    run_turn_with_host(
        turn_input("dup-same"),
        same_step,
        Arc::new(MockHost),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg)))
            if msg.contains("duplicate tool call id")
    ));

    // Duplicate across steps (fixed ScriptedModel repeats the same call_id on step 2).
    let cross_step = Arc::new(ScriptedModel::new(vec![
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "repeat-across-steps".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "a.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::Complete),
    ]));
    let (tx, rx) = mpsc::channel(16);
    run_turn_with_host(
        turn_input("dup-cross"),
        cross_step,
        Arc::new(MockHost),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg)))
            if msg.contains("duplicate tool call id")
    ));
}

#[tokio::test]
async fn proposals_per_step_capped_by_max_events() {
    let steps = vec![
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "c1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "a.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "c2".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "b.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::ToolCall(ToolProposal {
            call_id: "c3".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "c.txt" }),
        })),
        ScriptStep::Chunk(ModelChunk::Complete),
    ];
    let mut input = turn_input("too-many-proposals");
    input.limits.max_events = 2;
    let (tx, rx) = mpsc::channel(16);
    run_turn_with_host(
        input,
        Arc::new(ScriptedModel::new(steps)),
        Arc::new(MockHost),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg)))
            if msg.contains("tool proposal limit exceeded")
    ));
}

struct BlockingHost {
    started: Arc<Notify>,
}

#[async_trait]
impl HostPort for BlockingHost {
    async fn execute_tool(
        &self,
        _proposal: ToolProposal,
        cancel: CancellationToken,
    ) -> ToolOutcome {
        self.started.notify_one();
        cancel.cancelled().await;
        ToolOutcome::Cancelled
    }
}

#[tokio::test]
async fn cancellation_during_tool_execution_emits_cancelled_once() {
    let started = Arc::new(Notify::new());
    let host = Arc::new(BlockingHost {
        started: Arc::clone(&started),
    });
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();

    let handle = tokio::spawn(run_turn_with_host(
        turn_input("[harness:read-and-denied-edit:notes.txt]"),
        transport,
        host,
        tx,
        cancel.clone(),
    ));

    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("host tool execution started");
    cancel.cancel();

    let events = collect_all(rx).await;
    handle.await.expect("turn task joined");

    assert_eq!(
        events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Cancelled))
    );
    let finished_count = events
        .iter()
        .filter(|event| matches!(event, HarnessEvent::Finished(_)))
        .count();
    assert_eq!(finished_count, 1);
}
