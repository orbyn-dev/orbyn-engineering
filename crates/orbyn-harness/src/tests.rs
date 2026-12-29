use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    HarnessError, HarnessEvent, ModelChunk, ScriptStep, ScriptedModel, ToolOutcome, TurnInput,
    TurnLimits, TurnOutcome, run_turn,
};

pub(super) fn turn_input(prompt: &str) -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: "run-1".into(),
        thread_id: "thread-1".into(),
        user_prompt: prompt.into(),
        context: "workspace context".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

pub(super) async fn collect_all(mut rx: mpsc::Receiver<HarnessEvent>) -> Vec<HarnessEvent> {
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn normal_text_stream_frames_start_deltas_end_and_single_finished() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();

    run_turn(turn_input("say hello"), transport, tx, cancel).await;
    let events = collect_all(rx).await;

    assert_eq!(
        events,
        vec![
            HarnessEvent::TextStart {
                message_id: "harness-run-1-msg-1".into(),
            },
            HarnessEvent::TextDelta {
                message_id: "harness-run-1-msg-1".into(),
                delta: "Hello ".into(),
            },
            HarnessEvent::TextDelta {
                message_id: "harness-run-1-msg-1".into(),
                delta: "from ".into(),
            },
            HarnessEvent::TextDelta {
                message_id: "harness-run-1-msg-1".into(),
                delta: "orbyn-harness.".into(),
            },
            HarnessEvent::TextEnd {
                message_id: "harness-run-1-msg-1".into(),
            },
            HarnessEvent::Finished(TurnOutcome::Completed),
        ]
    );
}

#[tokio::test]
async fn slow_stream_cancellation_emits_cancelled_once_and_drops_late_output() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, mut rx) = mpsc::channel(16);
    let cancel = CancellationToken::new();

    let handle = tokio::spawn(run_turn(
        turn_input("[harness:slow]"),
        transport,
        tx,
        cancel.clone(),
    ));

    let first = rx.recv().await.expect("start event");
    let second = rx.recv().await.expect("first delta");
    assert_eq!(
        first,
        HarnessEvent::TextStart {
            message_id: "harness-run-1-msg-1".into()
        }
    );
    assert_eq!(
        second,
        HarnessEvent::TextDelta {
            message_id: "harness-run-1-msg-1".into(),
            delta: "working...".into()
        }
    );

    cancel.cancel();

    let mut rest = Vec::new();
    while let Some(event) = rx.recv().await {
        rest.push(event);
    }
    handle.await.expect("turn task joined");

    assert_eq!(rest, vec![HarnessEvent::Finished(TurnOutcome::Cancelled)]);
    assert!(
        !rest.iter().any(|event| matches!(
            event,
            HarnessEvent::TextDelta { delta, .. } if delta.contains("LATE_AFTER_CANCEL")
        )),
        "late chunk must be dropped after cancel: {rest:?}"
    );
}

#[tokio::test]
async fn final_completion_reclaims_transport_before_usage_is_read() {
    // Stay on one worker. An abort request alone cannot drop the sender
    // before run_turn returns to its caller and the caller reads usage.
    let transport = Arc::new(ScriptedModel::new(vec![
        ScriptStep::Chunk(ModelChunk::Complete),
        ScriptStep::WaitCancelled(Duration::from_secs(30)),
    ]));
    let producer = Arc::downgrade(&transport);
    let (tx, rx) = mpsc::channel(8);
    run_turn(
        turn_input("finish"),
        transport,
        tx,
        CancellationToken::new(),
    )
    .await;
    assert!(
        producer.upgrade().is_none(),
        "terminal producer still alive"
    );
    assert_eq!(
        collect_all(rx).await,
        [HarnessEvent::Finished(TurnOutcome::Completed)]
    );
}

#[tokio::test]
async fn duplicate_completion_emits_only_one_terminal_event_and_drops_late_chunks() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();

    run_turn(
        turn_input("[harness:duplicate-complete]"),
        transport,
        tx,
        cancel,
    )
    .await;
    let events = collect_all(rx).await;

    let finished_count = events
        .iter()
        .filter(|event| matches!(event, HarnessEvent::Finished(_)))
        .count();
    assert_eq!(finished_count, 1, "must emit exactly one terminal event");
    assert_eq!(
        events.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Completed))
    );
    assert!(
        !events.iter().any(|event| matches!(
            event,
            HarnessEvent::TextDelta { delta, .. } if delta.contains("LATE_AFTER_COMPLETE")
        )),
        "late text after Complete must be dropped: {events:?}"
    );
}

#[tokio::test]
async fn bounded_backpressure_delivers_all_chunks_in_order() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let mut input = turn_input("[harness:backpressure]");
    input.limits.stream_channel_capacity = 2;
    let (tx, mut rx) = mpsc::channel(2);
    let cancel = CancellationToken::new();

    let handle = tokio::spawn(run_turn(input, transport, tx, cancel));

    let mut combined = String::new();
    let mut finished = None;
    while let Some(event) = rx.recv().await {
        match event {
            HarnessEvent::TextDelta { delta, .. } => combined.push_str(&delta),
            HarnessEvent::Finished(outcome) => finished = Some(outcome),
            _ => {}
        }
    }
    handle.await.expect("turn task joined");

    assert_eq!(finished, Some(TurnOutcome::Completed));
    assert!(combined.starts_with("chunk-00 "));
    assert!(combined.ends_with("chunk-63 "));
}

#[tokio::test]
async fn cancellation_wins_while_downstream_channel_is_full() {
    let mut steps = Vec::new();
    for i in 0..64 {
        steps.push(ScriptStep::Chunk(ModelChunk::TextDelta(format!("c{i}"))));
    }
    steps.push(ScriptStep::Chunk(ModelChunk::Complete));

    let transport = Arc::new(ScriptedModel::new(steps));
    let mut input = turn_input("flood");
    input.limits.stream_channel_capacity = 1;
    let (tx, mut rx) = mpsc::channel(1);
    let tx_probe = tx.clone();
    let cancel = CancellationToken::new();

    let handle = tokio::spawn(run_turn(input, transport, tx, cancel.clone()));

    // Read the first event (TextStart), then yield until the 1-slot channel fills.
    let first = rx.recv().await.expect("start event");
    assert!(matches!(first, HarnessEvent::TextStart { .. }));
    let filled = tokio::time::timeout(Duration::from_secs(2), async {
        while tx_probe.capacity() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(filled.is_ok(), "channel should fill under backpressure");
    drop(tx_probe);

    // Cancel while the loop is blocked on backpressure.
    cancel.cancel();

    let mut tail = Vec::new();
    let drained = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(event) = rx.recv().await {
            tail.push(event);
        }
    })
    .await;
    assert!(
        drained.is_ok(),
        "cancellation must not hang under backpressure"
    );
    handle.await.expect("turn task joined");

    assert_eq!(
        tail.last(),
        Some(&HarnessEvent::Finished(TurnOutcome::Cancelled))
    );
    assert!(
        tail.len() < 10,
        "loop must stop emitting promptly on cancel, got {} events",
        tail.len()
    );
}

#[tokio::test]
async fn leftover_chunks_are_wrapped_with_dedicated_message_id() {
    let transport = Arc::new(ScriptedModel::from_prompt_directives());
    let (tx, rx) = mpsc::channel(32);
    let cancel = CancellationToken::new();

    run_turn(
        turn_input("[harness:leftover-and-reply]"),
        transport,
        tx,
        cancel,
    )
    .await;
    let events = collect_all(rx).await;

    assert_eq!(
        events,
        vec![
            HarnessEvent::Leftover(Box::new(HarnessEvent::TextStart {
                message_id: "harness-run-1-step-1-leftover".into(),
            })),
            HarnessEvent::Leftover(Box::new(HarnessEvent::TextDelta {
                message_id: "harness-run-1-step-1-leftover".into(),
                delta: "Earlier background note.".into(),
            })),
            HarnessEvent::Leftover(Box::new(HarnessEvent::TextEnd {
                message_id: "harness-run-1-step-1-leftover".into(),
            })),
            HarnessEvent::TextStart {
                message_id: "harness-run-1-msg-1".into(),
            },
            HarnessEvent::TextDelta {
                message_id: "harness-run-1-msg-1".into(),
                delta: "Current turn answer.".into(),
            },
            HarnessEvent::TextEnd {
                message_id: "harness-run-1-msg-1".into(),
            },
            HarnessEvent::Finished(TurnOutcome::Completed),
        ]
    );
}

#[tokio::test]
async fn output_byte_and_event_limits_and_zero_validation_are_enforced() {
    let invalid = TurnLimits {
        max_steps: 0,
        ..TurnLimits::default()
    };
    assert_eq!(
        invalid.validate(),
        Err(HarnessError::InvalidLimits("max_steps"))
    );

    // Zero limit fails before transport runs.
    let (tx, rx) = mpsc::channel(8);
    let mut bad_input = turn_input("hi");
    bad_input.limits.stream_channel_capacity = 0;
    run_turn(
        bad_input,
        Arc::new(ScriptedModel::from_prompt_directives()),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert_eq!(
        events,
        vec![HarnessEvent::Finished(TurnOutcome::Failed(
            "invalid turn limits: stream_channel_capacity must be greater than zero".into()
        ))]
    );

    // Output byte limit fails cleanly.
    let (tx, rx) = mpsc::channel(16);
    let mut byte_input = turn_input("hello");
    byte_input.limits.max_output_bytes = 5;
    run_turn(
        byte_input,
        Arc::new(ScriptedModel::from_prompt_directives()),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg))) if msg.contains("output limit exceeded")
    ));

    // Event limit fails cleanly.
    let (tx, rx) = mpsc::channel(16);
    let mut event_input = turn_input("[harness:backpressure]");
    event_input.limits.max_events = 3;
    run_turn(
        event_input,
        Arc::new(ScriptedModel::from_prompt_directives()),
        tx,
        CancellationToken::new(),
    )
    .await;
    let events = collect_all(rx).await;
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::Finished(TurnOutcome::Failed(msg))) if msg.contains("event limit exceeded")
    ));
}

#[test]
fn frozen_schema_round_trips_through_json() {
    let input = turn_input("roundtrip");
    let encoded_input = serde_json::to_string(&input).expect("serialize input");
    let decoded_input: TurnInput = serde_json::from_str(&encoded_input).expect("deserialize input");
    assert_eq!(decoded_input, input);

    let event = HarnessEvent::Leftover(Box::new(HarnessEvent::TextDelta {
        message_id: "harness-run-1-leftover".into(),
        delta: "note".into(),
    }));
    let encoded_event = serde_json::to_string(&event).expect("serialize event");
    let decoded_event: HarnessEvent =
        serde_json::from_str(&encoded_event).expect("deserialize event");
    assert_eq!(decoded_event, event);

    let tool_event = HarnessEvent::ToolResult {
        call_id: "call-1".into(),
        name: "read_file".into(),
        outcome: ToolOutcome::Denied {
            reason: "read-only".into(),
        },
    };
    let encoded_tool = serde_json::to_string(&tool_event).expect("serialize tool event");
    let decoded_tool: HarnessEvent =
        serde_json::from_str(&encoded_tool).expect("deserialize tool event");
    assert_eq!(decoded_tool, tool_event);
}

#[test]
fn turn_images_are_ephemeral_and_never_accept_paths_or_urls() {
    use crate::TurnImage;
    for source in [
        "/file.png",
        "https://example.com/file.png",
        "data:image/png;base64,AAAA",
    ] {
        assert!(TurnImage::from_bytes(source.as_bytes().to_vec()).is_err());
    }
    let mut input = turn_input("inspect");
    let text_only = serde_json::to_value(&input).unwrap();
    input
        .images
        .push(TurnImage::from_bytes(b"GIF89aPRIVATE".to_vec()).unwrap());
    assert_eq!(
        format!("{:?}", input.images[0]),
        r#"TurnImage { media_type: "image/gif", bytes: "[REDACTED]" }"#
    );
    assert_eq!(serde_json::to_value(&input).unwrap(), text_only);
    assert!(
        serde_json::from_value::<TurnInput>(text_only)
            .unwrap()
            .images
            .is_empty()
    );
}
