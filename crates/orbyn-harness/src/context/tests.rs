use tokio_util::sync::CancellationToken;

use super::{
    BudgetStopReason, CacheInputAccounting, CompactionOutcome, ContextBudget, ContextItem,
    ContextItemKind as Kind, NormalizedUsage, PriceCard, RunBudgetLimits, RunBudgetTracker,
    SummaryError, assemble_context, assemble_turn_context, compact_with_retry,
    invalidate_on_account_switch,
};
use crate::protocol::UsageDelta;

fn mk(id: &str, kind: Kind, text: &str, prov: &str) -> ContextItem {
    ContextItem::new(id, kind, text, prov, kind.is_protected())
}

fn budget(max_bytes: usize, max_tool_output_bytes: usize, retries: u8) -> ContextBudget {
    ContextBudget {
        max_bytes,
        max_tool_output_bytes,
        max_compaction_retries: retries,
    }
}

fn delta(
    i: Option<u64>,
    o: Option<u64>,
    cr: Option<u64>,
    cw: Option<u64>,
    r: Option<u64>,
    t: Option<u64>,
) -> UsageDelta {
    UsageDelta {
        input_tokens: i,
        output_tokens: o,
        cached_read_tokens: cr,
        cache_write_tokens: cw,
        reasoning_tokens: r,
        total_tokens: t,
    }
}

fn tracker(
    wall: u64,
    turns: u32,
    tools: u32,
    repeats: u32,
    spend: Option<f64>,
) -> RunBudgetTracker {
    RunBudgetTracker::new(RunBudgetLimits {
        max_wall_time_ms: wall,
        max_turns: turns,
        max_tool_calls: tools,
        max_repeated_identical_actions: repeats,
        max_spend_usd: spend,
    })
}

fn working_set() -> Vec<ContextItem> {
    vec![
        mk("goal-1", Kind::ActiveGoal, "Bounded context", "run:r1:goal"),
        mk("c-1", Kind::Constraint, "No fake zeros", "run:r1:c0"),
        mk("q-1", Kind::UnresolvedQuestion, "Cache rate?", "store:q:1"),
        ContextItem::grant_ref("grant-1", "grant_ref:apr-42", "store:apr:42"),
        mk(
            "rev-1",
            Kind::FileRevision,
            "src/lib.rs@abc",
            "store:files:r1",
        ),
        mk("tool-1", Kind::ToolPair, "read_file => ok", "store:rcpt:0"),
    ]
}

#[test]
fn assemble_retains_working_set_records_omissions_and_preserves_history() {
    let mut history = working_set();
    history.push(mk(
        "msg-old",
        Kind::HistoryMessage,
        &"A".repeat(180),
        "store:ev:1",
    ));
    history.push(mk("msg-new", Kind::HistoryMessage, "recent", "store:ev:2"));
    let snapshot = history.clone();

    let base: usize = working_set().iter().map(|i| i.byte_len).sum();
    let out = assemble_context(&history, &budget(base + 20, 256, 1));

    assert!(out.original_history_preserved && !out.compacted);
    assert_eq!(history, snapshot);
    for id in [
        "goal-1", "c-1", "q-1", "grant-1", "rev-1", "tool-1", "msg-new",
    ] {
        assert!(out.items.iter().any(|i| i.id == id), "missing {id}");
    }
    assert!(!out.items.iter().any(|i| i.id == "msg-old"));
    assert_eq!(out.omissions.len(), 1);
    assert_eq!(out.omissions[0].item_id, "msg-old");
    assert_eq!(out.omissions[0].original_bytes, 180);
    assert!(out.omissions[0].reason.contains("store:ev:1"));
}

#[test]
fn grant_ref_allowlist_redacts_secrets_and_turn_context_deduplicates_by_id() {
    for secret in [
        "Bearer sk-live-secret123",
        "AKIAIOSFODNN7EXAMPLE",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
        "github_pat_11ABCDEF0123456789",
        r#"{"token":"secret"}"#,
        "grant_ref:with spaces",
        &"a".repeat(161),
    ] {
        let g = ContextItem::grant_ref("g-bad", secret, "store:apr:99");
        assert_eq!(g.content, "grant_ref:redacted", "failed to redact {secret}");
    }

    let history = vec![
        mk("goal-1", Kind::ActiveGoal, "Ship #4313", "run:r1:goal"),
        mk("skill-1", Kind::Constraint, "Pure Rust", "skills:1"),
        mk("user-1", Kind::HistoryMessage, "continue", "turn:1"),
    ];
    let dup_id_skill = mk("skill-1", Kind::Constraint, "Pure Rust", "skills:dup");
    let next_continue = mk("user-2", Kind::HistoryMessage, "continue", "turn:2");

    let out = assemble_turn_context(
        &history,
        Some(&next_continue),
        &[dup_id_skill],
        &ContextBudget::default(),
    );
    assert_eq!(out.items.iter().filter(|i| i.id == "skill-1").count(), 1);
    assert_eq!(
        out.items.iter().filter(|i| i.content == "continue").count(),
        2,
        "distinct turn IDs with repeated 'continue' must both be preserved"
    );
}

#[test]
fn oversized_tool_output_truncates_with_omission_preserving_goal() {
    let mut history = working_set();
    let big = "é".repeat(100);
    history.push(mk("tool-big", Kind::ToolPair, &big, "store:rcpt:1"));

    let out = assemble_context(&history, &budget(4096, 33, 1));
    assert!(out.items.iter().any(|i| i.id == "goal-1"));
    let tp = out
        .items
        .iter()
        .find(|i| i.id == "tool-big")
        .expect("retained");
    assert!(tp.byte_len <= 33 && tp.byte_len == tp.content.len());
    let om = out
        .omissions
        .iter()
        .find(|o| o.item_id == "tool-big")
        .expect("omission");
    assert_eq!((om.kind, om.original_bytes), (Kind::ToolPair, big.len()));
}

#[test]
fn compaction_retry_cancel_failure_and_account_switch_invariants() {
    let mut history = working_set();
    history.push(mk("m1", Kind::HistoryMessage, "First", "store:ev:1"));
    history.push(mk("m2", Kind::HistoryMessage, "Second", "store:ev:2"));
    let b = budget(2048, 256, 5); // capped at 1 retry (2 attempts max)

    let compacted = match compact_with_retry(&history, &b, &CancellationToken::new(), |_, n| {
        if n == 1 {
            Err(SummaryError::Failed("transient".into()))
        } else {
            Ok("Summary".into())
        }
    }) {
        CompactionOutcome::Compacted { context, attempts } => {
            assert_eq!(attempts, 2);
            assert!(context.compacted && context.original_history_preserved);
            assert!(
                context
                    .items
                    .iter()
                    .any(|i| i.kind == Kind::CompactionSummary)
            );
            context
        }
        other => panic!("expected Compacted, got {other:?}"),
    };

    let switched = invalidate_on_account_switch(&compacted, &history, &b, "acct-b");
    assert!(!switched.compacted && switched.original_history_preserved);
    assert!(
        !switched
            .items
            .iter()
            .any(|i| i.kind == Kind::CompactionSummary)
    );
    assert!(switched.items.iter().any(|i| i.id == "m1"));
    assert!(
        switched
            .omissions
            .iter()
            .any(|o| o.reason.contains("acct-b"))
    );

    let cancel = CancellationToken::new();
    let handle = cancel.clone();
    match compact_with_retry(&history, &b, &cancel, |_, _| {
        handle.cancel();
        Ok("late".into())
    }) {
        CompactionOutcome::Cancelled { context, attempts } => {
            assert_eq!(attempts, 1);
            assert!(!context.compacted && context.original_history_preserved);
            assert!(context.items.iter().any(|i| i.id == "m1"));
        }
        other => panic!("expected Cancelled, got {other:?}"),
    }

    let mut calls = 0u8;
    match compact_with_retry(&history, &b, &CancellationToken::new(), |_, _| {
        calls += 1;
        Err(SummaryError::Failed("down".into()))
    }) {
        CompactionOutcome::Failed {
            context,
            attempts,
            reason,
        } => {
            assert_eq!((calls, attempts, reason.as_str()), (2, 2, "down"));
            assert!(!context.compacted && context.original_history_preserved);
            assert!(context.items.iter().any(|i| i.id == "goal-1"));
            assert!(context.items.iter().any(|i| i.id == "tool-1"));
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn usage_accounting_and_run_budget_limits_enforce_all_rules() {
    let mut usage = NormalizedUsage::default();
    usage.merge_turn_usage(&delta(
        Some(1_000),
        Some(400),
        Some(200),
        None,
        Some(150),
        None,
    ));
    usage.merge_turn_usage(&delta(
        Some(500),
        Some(200),
        None,
        Some(100),
        Some(50),
        Some(700),
    ));
    assert_eq!(
        (
            usage.input_tokens,
            usage.output_tokens,
            usage.cached_read_tokens,
            usage.cache_write_tokens,
            usage.reasoning_tokens,
            usage.total_tokens,
        ),
        (
            Some(1_500),
            Some(600),
            Some(200),
            Some(100),
            Some(200),
            Some(2_100)
        )
    );

    let mut partial = NormalizedUsage::default();
    partial.merge_turn_usage(&delta(Some(100), None, None, None, None, None));
    assert_eq!((partial.output_tokens, partial.total_tokens), (None, None));

    let card = PriceCard {
        input_usd_per_million: Some(2.0),
        output_usd_per_million: Some(8.0),
        cached_read_usd_per_million: Some(0.5),
        cache_write_usd_per_million: Some(2.5),
        ..Default::default()
    };
    assert_eq!(partial.compute_cost(&card), None);
    assert!((usage.compute_cost(&card).expect("known cost") - 0.00775).abs() < 1e-9);
    assert_eq!(
        usage.compute_cost(&PriceCard {
            cache_write_usd_per_million: None,
            ..card
        }),
        None
    );

    let mut wall = tracker(1_000, 10, 10, 5, None);
    assert_eq!(wall.record_wall_time_ms(1_000), None);
    assert_eq!(
        wall.record_wall_time_ms(1_001),
        Some(BudgetStopReason::WallTimeExceeded)
    );
    // Monotonic: a smaller timestamp cannot clear an exceeded wall-time limit.
    assert_eq!(
        wall.record_wall_time_ms(500),
        Some(BudgetStopReason::WallTimeExceeded)
    );

    let mut turns = tracker(10_000, 1, 10, 5, None);
    assert_eq!(turns.record_turn(), None);
    assert_eq!(
        turns.record_turn(),
        Some(BudgetStopReason::TurnLimitExceeded)
    );

    let mut tools = tracker(10_000, 10, 1, 5, None);
    assert_eq!(tools.record_tool_call("read", "d1"), None);
    assert_eq!(
        tools.record_tool_call("read", "d2"),
        Some(BudgetStopReason::ToolCallLimitExceeded)
    );

    let mut loops = tracker(10_000, 10, 10, 2, None);
    assert_eq!(loops.record_tool_call("grep", "same"), None);
    assert_eq!(loops.record_tool_call("grep", "same"), None);
    let expected = BudgetStopReason::RepeatedActionLoop {
        action_key: "grep:same".into(),
        count: 3,
    };
    assert_eq!(loops.record_tool_call("grep", "same"), Some(expected));

    let mut spend = tracker(10_000, 10, 10, 5, Some(0.01));
    let d = delta(Some(1_000), Some(1_000), None, None, None, Some(2_000));
    assert_eq!(
        spend.record_usage(&d, None),
        Some(BudgetStopReason::UnknownPriceCannotSatisfyCap)
    );
    let pricey = PriceCard {
        input_usd_per_million: Some(5.0),
        output_usd_per_million: Some(10.0),
        ..Default::default()
    };
    assert_eq!(
        spend.record_usage(&d, Some(&pricey)),
        Some(BudgetStopReason::SpendLimitExceeded)
    );
}

#[test]
fn multi_turn_partial_usage_fails_closed_and_cache_accounting_matches_provider() {
    let card = PriceCard {
        input_usd_per_million: Some(3.0),
        output_usd_per_million: Some(15.0),
        cached_read_usd_per_million: Some(0.3),
        cache_write_usd_per_million: Some(3.75),
        cache_input_accounting: CacheInputAccounting::InclusiveOfInput,
        ..Default::default()
    };

    // Multi-turn partial usage: Turn 1 complete, Turn 2 omits output_tokens -> must fail closed.
    let mut spend = tracker(10_000, 10, 10, 5, Some(1.0));
    let turn1 = delta(Some(1_000), Some(400), None, None, None, None);
    let turn2_partial = delta(Some(500), None, None, None, None, None);
    assert_eq!(spend.record_usage(&turn1, Some(&card)), None);
    assert_eq!(
        spend.record_usage(&turn2_partial, Some(&card)),
        Some(BudgetStopReason::UnknownPriceCannotSatisfyCap)
    );
    assert!(spend.usage().has_unknown_required_usage);
    assert_eq!(spend.usage().compute_cost(&card), None);

    // OpenAI (InclusiveOfInput): input=1000 includes cached_read=400 -> uncached=600.
    // 600*3 + 400*0.3 + 200*3.75 + 100*15 = 1800 + 120 + 750 + 1500 = 4170 / 1e6 = 0.00417
    let mut openai = NormalizedUsage::default();
    let sample = delta(Some(1_000), Some(100), Some(400), Some(200), None, None);
    openai.merge_turn_usage_with_accounting(&sample, CacheInputAccounting::InclusiveOfInput);
    assert_eq!(openai.total_tokens, Some(1_300)); // 1000 + 100 + 200 cache_write
    let openai_cost = openai.compute_cost(&card).expect("openai cost");
    assert!((openai_cost - 0.00417).abs() < 1e-9, "got {openai_cost}");

    // Anthropic (ExclusiveOfInput): input=1000 is uncached; cached_read=400 is separate.
    // 1000*3 + 400*0.3 + 200*3.75 + 100*15 = 3000 + 120 + 750 + 1500 = 5370 / 1e6 = 0.00537
    let anthropic_card = PriceCard {
        cache_input_accounting: CacheInputAccounting::ExclusiveOfInput,
        ..card
    };
    let mut anthropic = NormalizedUsage::default();
    anthropic.merge_turn_usage_with_accounting(&sample, CacheInputAccounting::ExclusiveOfInput);
    assert_eq!(anthropic.total_tokens, Some(1_700)); // 1000 + 100 + 400 + 200
    let anthropic_cost = anthropic
        .compute_cost(&anthropic_card)
        .expect("anthropic cost");
    assert!(
        (anthropic_cost - 0.00537).abs() < 1e-9,
        "got {anthropic_cost}"
    );

    // Strict summary_cap: compacted context never exceeds budget.max_bytes.
    let mut history = working_set();
    history.push(mk("m1", Kind::HistoryMessage, "old", "store:ev:1"));
    let retained_bytes: usize = working_set().iter().map(|i| i.byte_len).sum();
    let tight = budget(retained_bytes + 10, 256, 1);
    match compact_with_retry(&history, &tight, &CancellationToken::new(), |_, _| {
        Ok("S".repeat(100))
    }) {
        CompactionOutcome::Compacted { context, .. } => {
            assert!(context.total_bytes <= tight.max_bytes);
            assert!(
                context
                    .omissions
                    .iter()
                    .any(|o| o.kind == Kind::CompactionSummary)
            );
        }
        other => panic!("expected Compacted, got {other:?}"),
    }
}
