//! Pure Slice 3 policy tests: capacity/reserve/threshold, host-trigger decisions, the
//! context-rejection classifier, retry-once, occupancy reading and fallback route order.

use orbyn_contracts::{AgUiEvent, ModelInfo, ThreadEvent, ThreadUsage};
use serde_json::json;

use crate::agents::context_recovery::{
    CompactionRoute, ContextRejection, HOST_TRIGGER_RESERVE_CAP_TOKENS, HostTriggerDecision,
    HostTriggerInputs, RetryDecision, classify_context_rejection, decide_host_trigger,
    decide_retry, effective_capacity, fallback_order_rank, pick_model_window, read_occupancy,
    reserve_for, run_had_native_reduction, run_turn_acted, threshold_for,
};

fn event(seq: i64, run: Option<&str>, event: AgUiEvent) -> ThreadEvent {
    ThreadEvent {
        seq,
        thread_id: "t".into(),
        run_id: run.map(str::to_owned),
        ts: "2026-12-18T00:00:00Z".into(),
        event,
    }
}

fn usage(seq: i64, total: Option<u64>) -> ThreadEvent {
    event(
        seq,
        None,
        AgUiEvent::Custom {
            name: "usage".into(),
            value: json!({"total_tokens": total, "coveredTokens": 999_999}),
        },
    )
}

fn compacted(seq: i64, after: Option<u64>) -> ThreadEvent {
    let mut value = json!({});
    if let Some(after) = after {
        value["afterTokens"] = json!(after);
    }
    event(
        seq,
        None,
        AgUiEvent::Custom {
            name: "context.compacted".into(),
            value,
        },
    )
}

#[test]
fn capacity_reserve_and_threshold_are_explicit_and_bounded() {
    assert_eq!(effective_capacity(Some(1000), Some(2000)), Some(1000));
    assert_eq!(effective_capacity(None, Some(2000)), Some(2000));
    assert_eq!(effective_capacity(Some(0), Some(2000)), Some(2000));
    assert_eq!(effective_capacity(None, None), None);
    assert_eq!(reserve_for(1000), 200);
    assert_eq!(threshold_for(1000), 800);
    assert_eq!(reserve_for(50_000), 10_000);
    assert_eq!(threshold_for(50_000), 40_000);
    // 20% of 200k would be 40k; the explicit finite cap wins.
    assert_eq!(reserve_for(200_000), HOST_TRIGGER_RESERVE_CAP_TOKENS);
    assert_eq!(threshold_for(200_000), 183_616);
}

#[test]
fn host_trigger_requires_owner_opt_in_known_capacity_and_one_attempt() {
    let host = CompactionRoute::host_triggered("kiro-extension");
    let native = CompactionRoute::native_auto("claude-cli");
    let unsupported = CompactionRoute::unsupported();
    let inputs = HostTriggerInputs {
        capacity: Some(1000),
        occupancy: Some(800),
    };
    let opencode_negotiated = CompactionRoute::opencode(None);
    assert_eq!(
        opencode_negotiated.owner,
        crate::agents::context_recovery::CompactionOwner::Unsupported
    );
    // A provider that reported the host handshake is host-owned already, but not manually
    // compactive until the host advertises the compact command.
    let opencode_host =
        CompactionRoute::opencode(Some(&crate::agents::context_recovery::OpenCodeHandshake {
            supports_disable_background_compaction: true,
            server_version: Some("2.3.1".into()),
        }));
    assert_eq!(
        opencode_host.owner,
        crate::agents::context_recovery::CompactionOwner::HostTriggered
    );
    assert!(!opencode_host.manual);
    assert_eq!(
        decide_host_trigger(&opencode_host, true, false, inputs, false),
        HostTriggerDecision::WrongOwner
    );
    let opencode_host = opencode_host.resolve(true);
    assert!(opencode_host.manual);
    assert_eq!(
        decide_host_trigger(&opencode_host, true, false, inputs, false),
        HostTriggerDecision::Trigger
    );
    assert_eq!(
        decide_host_trigger(&host, true, false, inputs, false),
        HostTriggerDecision::Trigger
    );
    assert_eq!(
        decide_host_trigger(&host, false, false, inputs, false),
        HostTriggerDecision::Disabled
    );
    assert_eq!(
        decide_host_trigger(&native, true, false, inputs, false),
        HostTriggerDecision::WrongOwner
    );
    assert_eq!(
        decide_host_trigger(&unsupported, true, false, inputs, false),
        HostTriggerDecision::WrongOwner
    );
    assert_eq!(
        decide_host_trigger(&host, true, true, inputs, false),
        HostTriggerDecision::ChannelBot
    );
    assert_eq!(
        decide_host_trigger(&host, true, false, inputs, true),
        HostTriggerDecision::AttemptSpent
    );
    assert_eq!(
        decide_host_trigger(
            &host,
            true,
            false,
            HostTriggerInputs {
                capacity: None,
                occupancy: Some(900)
            },
            false
        ),
        HostTriggerDecision::CapacityUnknown
    );
    assert_eq!(
        decide_host_trigger(
            &host,
            true,
            false,
            HostTriggerInputs {
                capacity: Some(1000),
                occupancy: None
            },
            false
        ),
        HostTriggerDecision::OccupancyUnknown
    );
    assert_eq!(
        decide_host_trigger(
            &host,
            true,
            false,
            HostTriggerInputs {
                capacity: Some(1000),
                occupancy: Some(799)
            },
            false
        ),
        HostTriggerDecision::ThresholdNotMet
    );
    assert_eq!(
        decide_host_trigger(
            &host,
            true,
            false,
            HostTriggerInputs {
                capacity: Some(1000),
                occupancy: Some(800)
            },
            false
        ),
        HostTriggerDecision::Trigger
    );
    assert_eq!(
        HostTriggerDecision::ThresholdNotMet.code(),
        Some("threshold_not_met")
    );
    assert_eq!(HostTriggerDecision::Trigger.code(), None);
    assert_eq!(fallback_order_rank(&native), 0);
    assert_eq!(fallback_order_rank(&host), 1);
    assert_eq!(fallback_order_rank(&unsupported), 2);
}

#[test]
fn occupancy_prefers_the_newest_compaction_or_usage_and_ignores_covered_tokens() {
    let stored = ThreadUsage {
        total_tokens: Some(700),
        context_window: Some(1000),
        raw: json!({"coveredTokens": 999_999}),
    };
    // No events: stored usage is the only evidence.
    assert_eq!(read_occupancy(&[], Some(&stored)), Some(700));
    assert_eq!(read_occupancy(&[], None), None);
    // A compaction newer than usage without afterTokens is stale/unknown, never old usage.
    assert_eq!(
        read_occupancy(&[usage(2, Some(900)), compacted(5, None)], Some(&stored)),
        None
    );
    assert_eq!(
        read_occupancy(
            &[usage(2, Some(900)), compacted(5, Some(300))],
            Some(&stored)
        ),
        Some(300)
    );
    // A newer usage event wins over the earlier compaction.
    assert_eq!(
        read_occupancy(
            &[compacted(2, Some(300)), usage(5, Some(420))],
            Some(&stored)
        ),
        Some(420)
    );
    // coveredTokens alone is never occupancy.
    assert_eq!(
        read_occupancy(
            &[usage(2, None)],
            Some(&ThreadUsage {
                total_tokens: None,
                context_window: Some(1000),
                raw: json!({"coveredTokens": 500_000}),
            })
        ),
        None
    );
}

#[test]
fn context_rejection_classifier_is_closed_and_ignores_other_failures() {
    assert_eq!(
        classify_context_rejection("context length exceeded", None),
        Some(ContextRejection::ContextLengthExceeded)
    );
    assert_eq!(
        classify_context_rejection("maximum context length is 128000 tokens", None),
        Some(ContextRejection::MaximumContextLength)
    );
    assert_eq!(
        classify_context_rejection("prompt is too long: 200000 tokens", None),
        Some(ContextRejection::PromptTooLong)
    );
    assert_eq!(
        classify_context_rejection("context window exceeded", None),
        Some(ContextRejection::ContextWindowExceeded)
    );
    assert_eq!(
        classify_context_rejection("provider error", Some("context_length_exceeded")),
        Some(ContextRejection::ContextLengthExceeded)
    );
    // Other failures and unknown text never classify.
    for text in [
        "rate limit exceeded",
        "quota exhausted",
        "invalid api key",
        "authentication failed",
        "turn timed out",
        "tool failed",
    ] {
        assert_eq!(classify_context_rejection(text, None), None, "{text}");
    }
    assert_eq!(
        classify_context_rejection("rate limit", Some("rate_limit")),
        None
    );
}

#[test]
fn retry_once_needs_safe_replay_no_action_and_a_reduction() {
    assert_eq!(decide_retry(true, false, true, false), RetryDecision::Retry);
    assert_eq!(
        decide_retry(true, false, false, false),
        RetryDecision::NoReduction
    );
    assert_eq!(
        decide_retry(false, false, true, false),
        RetryDecision::Unsafe
    );
    assert_eq!(decide_retry(true, true, true, false), RetryDecision::Unsafe);
    assert_eq!(
        decide_retry(true, false, true, true),
        RetryDecision::Exhausted
    );
    assert_eq!(
        decide_retry(true, true, false, true),
        RetryDecision::Exhausted
    );
}

#[test]
fn acted_and_native_reduction_are_read_from_this_runs_events_only() {
    let run = "run-1";
    let text = event(
        1,
        Some(run),
        AgUiEvent::TextMessageContent {
            message_id: "m".into(),
            delta: "hello".into(),
        },
    );
    let prompt = event(
        0,
        Some(run),
        AgUiEvent::TextMessageContent {
            message_id: format!("{run}:prompt"),
            delta: "hello".into(),
        },
    );
    let steer = event(
        0,
        Some(run),
        AgUiEvent::TextMessageContent {
            message_id: format!("{run}:steer1:prompt"),
            delta: "steer".into(),
        },
    );
    let tool = event(
        2,
        Some(run),
        AgUiEvent::ToolCallStart {
            tool_call_id: "tc".into(),
            tool_call_name: "Read".into(),
        },
    );
    let compacted = event(
        3,
        Some(run),
        AgUiEvent::Custom {
            name: "context.compacted".into(),
            value: json!({"trigger": "auto"}),
        },
    );
    let other_run = event(
        4,
        Some("run-2"),
        AgUiEvent::ToolCallStart {
            tool_call_id: "tc2".into(),
            tool_call_name: "Write".into(),
        },
    );
    assert!(!run_turn_acted(
        &[compacted.clone(), other_run.clone()],
        run
    ));
    assert!(!run_turn_acted(&[prompt, steer.clone()], run));
    assert!(run_turn_acted(&[steer, text.clone()], run));
    assert!(run_turn_acted(&[tool], run));
    assert!(!run_had_native_reduction(&[text.clone(), other_run], run));
    assert!(run_had_native_reduction(&[text, compacted], run));
}

fn model(id: &str, label: &str, is_default: bool, context_window: Option<u64>) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        label: label.into(),
        description: None,
        is_default,
        custom: false,
        options: Vec::new(),
        input_modalities: Vec::new(),
        context_window,
        supports_tools: None,
        upgrade: None,
    }
}

#[test]
fn named_unknown_model_never_borrows_another_models_window() {
    let models = vec![
        model("listed", "Listed", true, Some(1000)),
        model("other", "Other", false, Some(2000)),
    ];
    // Unnamed threads may use the catalog default (or first when no default is marked).
    assert_eq!(pick_model_window(&models, None), Some(1000));
    // A named model matches by id or label.
    assert_eq!(pick_model_window(&models, Some("listed")), Some(1000));
    assert_eq!(pick_model_window(&models, Some("Other")), Some(2000));
    // A named model the catalog does not list is unknown capacity: no fallback to another model.
    assert_eq!(pick_model_window(&models, Some("missing")), None);
    // A named model with no reported window is unknown, even when another model has one.
    let one = vec![model("plain", "Plain", true, None)];
    assert_eq!(pick_model_window(&one, Some("plain")), None);
    // Without a default, only an unnamed thread uses the first entry.
    let no_default = vec![model("first", "First", false, Some(4000))];
    assert_eq!(pick_model_window(&no_default, None), Some(4000));
    assert_eq!(pick_model_window(&no_default, Some("absent")), None);
}

#[test]
fn harness_occupancy_ignores_cumulative_totals_even_when_the_final_step_is_unknown() {
    for last in [Some(150_u64), None] {
        let stored = ThreadUsage {
            total_tokens: Some(270),
            context_window: Some(500),
            raw: json!({"schema":"orbyn-harness-usage-v1","context_used_tokens":last}),
        };
        assert_eq!(read_occupancy(&[], Some(&stored)), last);
        let latest = event(
            3,
            None,
            AgUiEvent::Custom {
                name: "usage".into(),
                value: json!(stored),
            },
        );
        assert_eq!(read_occupancy(&[usage(2, Some(450)), latest], None), last);
    }
}
