use serde_json::json;

use crate::context::{ContextItem, ContextItemKind};
use crate::optimizations::{
    AblationDecision, AblationMetric, AblationReport, OptimizationFlags, RollbackReason,
    StablePrefixInput, assemble_stable_prompt_layout, build_stable_prefix_key,
    canonicalize_tool_definitions, compare_ablation_candidate,
    compare_ablation_candidate_from_baseline, prune_non_protected_context,
    strip_volatile_timestamps,
};
use crate::protocol::ToolDefinition;

fn history(id: &str, text: &str) -> ContextItem {
    ContextItem::new(id, ContextItemKind::HistoryMessage, text, "turn", false)
}

fn tool_def(name: &str, params: serde_json::Value) -> ToolDefinition {
    ToolDefinition {
        name: name.into(),
        description: format!("Run {name}"),
        parameters: params,
    }
}

fn sample_tools_a() -> Vec<ToolDefinition> {
    vec![
        tool_def(
            "read_file",
            json!({ "type": "object", "properties": { "path": { "type": "string" }, "limit": { "type": "integer" } }, "required": ["path"] }),
        ),
        tool_def(
            "edit_file",
            json!({ "required": ["path", "patch"], "type": "object", "properties": { "patch": { "type": "string" }, "path": { "type": "string" } } }),
        ),
    ]
}

fn sample_tools_reordered() -> Vec<ToolDefinition> {
    vec![
        tool_def(
            "edit_file",
            json!({ "properties": { "path": { "type": "string" }, "patch": { "type": "string" } }, "required": ["path", "patch"], "type": "object" }),
        ),
        tool_def(
            "read_file",
            json!({ "required": ["path"], "properties": { "limit": { "type": "integer" }, "path": { "type": "string" } }, "type": "object" }),
        ),
    ]
}

fn sample_prefix_input(tools: Vec<ToolDefinition>, timestamp: &str) -> StablePrefixInput {
    StablePrefixInput {
        account_id: "acct-alpha".into(),
        model_id: "model-v1@rev-2026-12".into(),
        repository_id: "repo-orbyn".into(),
        policy_version: "policy-v3".into(),
        tool_catalog_version: "tools-v2".into(),
        reusable_instructions: vec![
            "Follow repository guardrails.".into(),
            format!("Session checked at {timestamp}."),
        ],
        tools,
    }
}

#[test]
fn stable_prefix_key_is_identical_across_turns_with_reordered_tools_and_volatile_timestamps() {
    let canonical_a = canonicalize_tool_definitions(&sample_tools_a());
    let canonical_b = canonicalize_tool_definitions(&sample_tools_reordered());
    assert_eq!(canonical_a, canonical_b);
    assert_eq!(canonical_a[0].name, "edit_file");
    assert_eq!(canonical_a[1].name, "read_file");

    let turn_1 = sample_prefix_input(sample_tools_a(), "2026-12-20T18:37:16Z");
    let turn_2 = sample_prefix_input(sample_tools_reordered(), "2026-12-21T09:15:42.123+00:00");

    let key_1 = build_stable_prefix_key(&turn_1);
    let key_2 = build_stable_prefix_key(&turn_2);
    assert_eq!(key_1, key_2);
    assert_eq!(key_1.fingerprint.len(), 32);
    assert!(key_1.can_reuse(&key_2));

    let flags = OptimizationFlags::baseline().with_stable_prefix_ordering(true);
    let layout_1 = assemble_stable_prompt_layout(
        &turn_1.reusable_instructions,
        &["User asks turn 1".into()],
        flags,
    );
    let layout_2 = assemble_stable_prompt_layout(
        &turn_2.reusable_instructions,
        &["User asks turn 2".into()],
        flags,
    );
    assert_eq!(layout_1.reusable_prefix, layout_2.reusable_prefix);
    assert_eq!(
        strip_volatile_timestamps("Checked at 2026-12-20 10:20:30 now"),
        "Checked at <timestamp> now"
    );
    assert_ne!(layout_1.volatile_suffix, layout_2.volatile_suffix);
}

#[test]
fn stable_prefix_key_invalidates_on_every_scope_partition_change() {
    let base_input = sample_prefix_input(sample_tools_a(), "2026-12-20T18:37:16Z");
    let base_key = build_stable_prefix_key(&base_input);

    type ScopeMutator = fn(&mut StablePrefixInput);
    let mutators: &[ScopeMutator] = &[
        |i| i.account_id = "acct-beta".into(),
        |i| i.model_id = "model-v2@rev-2026-12".into(),
        |i| i.repository_id = "repo-other".into(),
        |i| i.policy_version = "policy-v4".into(),
        |i| i.tool_catalog_version = "tools-v3".into(),
    ];

    for apply in mutators {
        let mut variant = base_input.clone();
        apply(&mut variant);
        let key = build_stable_prefix_key(&variant);
        assert!(!base_key.can_reuse(&key));
        assert_ne!(base_key.fingerprint, key.fingerprint);
    }
}

#[test]
fn selective_context_pruning_preserves_protected_items_and_trims_old_history() {
    let items = vec![
        ContextItem::new("goal", ContextItemKind::ActiveGoal, "ship fix", "sys", true),
        history("h1", "old 1"),
        history("h2", "old 2"),
        ContextItem::grant_ref("grant", "grant:repo:read", "policy"),
        history("h3", "recent"),
    ];

    assert_eq!(
        prune_non_protected_context(&items, 1, OptimizationFlags::baseline()).len(),
        5
    );
    let pruned = prune_non_protected_context(
        &items,
        1,
        OptimizationFlags::baseline().with_selective_context_pruning(true),
    );
    let ids: Vec<&str> = pruned.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, vec!["goal", "grant", "h3"]);
}

fn baseline_metric() -> AblationMetric {
    AblationMetric {
        median_latency_ms: 1_200,
        p95_latency_ms: 2_400,
        base_cost_micro_usd: 50_000,
        compaction_cost_micro_usd: 0,
        total_tasks: 20,
        verified_successes: 18,
        missed_context: 0,
        stale_reads: 0,
        tool_calls_total: 40,
        peak_memory_bytes: 64 * 1024 * 1024,
        cached_read_tokens: 0,
    }
}

fn assert_rolled_back(
    report: &AblationReport,
    expected_flags: OptimizationFlags,
    expected: &RollbackReason,
) {
    assert!(!report.is_retained());
    assert_eq!(report.effective_flags, expected_flags);
    match &report.decision {
        AblationDecision::Rollback { reasons } => assert!(reasons.contains(expected)),
        AblationDecision::Retain => panic!("expected rollback with {expected:?}"),
    }
}

#[test]
fn ablation_retains_supported_improvement_and_accounts_for_compaction_cost() {
    let baseline = baseline_metric();
    let improved_flags = OptimizationFlags::baseline().with_stable_prefix_ordering(true);
    let improved = AblationMetric {
        median_latency_ms: 920,
        base_cost_micro_usd: 35_000,
        compaction_cost_micro_usd: 2_000,
        cached_read_tokens: 12_000,
        ..baseline.clone()
    };

    let retained =
        compare_ablation_candidate("stable_prefix", improved_flags, &baseline, &improved);
    assert!(retained.is_retained());
    assert_eq!(retained.effective_flags, improved_flags);
    assert_eq!(retained.total_cost_delta_micro_usd, -13_000);
    assert_eq!(retained.median_latency_delta_ms, -280);

    let pruning_flags = improved_flags.with_selective_context_pruning(true);
    let compaction_heavy = AblationMetric {
        base_cost_micro_usd: 46_000,
        compaction_cost_micro_usd: 9_000,
        ..baseline.clone()
    };
    // Rolling back the regressed second flag restores `improved_flags`, not blank baseline.
    let rolled_back = compare_ablation_candidate_from_baseline(
        "pruning_costly",
        improved_flags,
        pruning_flags,
        &baseline,
        &compaction_heavy,
    );
    assert_eq!(rolled_back.total_cost_delta_micro_usd, 5_000);
    assert_rolled_back(
        &rolled_back,
        improved_flags,
        &RollbackReason::CompactionCostExceedsSavings {
            baseline_total_micro_usd: 50_000,
            candidate_total_micro_usd: 55_000,
        },
    );
}

#[test]
fn ablation_rolls_back_on_correctness_task_mismatch_and_resource_regressions() {
    let baseline = baseline_metric();
    let flags = OptimizationFlags::all_enabled(4);

    type MetricMutator = fn(&mut AblationMetric);
    let cases: &[(&str, MetricMutator, RollbackReason)] = &[
        (
            "task_mismatch",
            |m| {
                m.median_latency_ms = 700;
                m.total_tasks = 25;
                m.verified_successes = 19;
            },
            RollbackReason::TaskCountMismatch {
                baseline_tasks: 20,
                candidate_tasks: 25,
            },
        ),
        (
            "regressed_success",
            |m| {
                m.median_latency_ms = 700;
                m.verified_successes = 17;
            },
            RollbackReason::VerifiedSuccessRegression {
                baseline: 18,
                candidate: 17,
            },
        ),
        (
            "stale_read",
            |m| {
                m.median_latency_ms = 700;
                m.stale_reads = 1;
            },
            RollbackReason::StaleReadDetected { count: 1 },
        ),
        (
            "missed_context",
            |m| {
                m.median_latency_ms = 700;
                m.missed_context = 2;
            },
            RollbackReason::MissedContextDetected { count: 2 },
        ),
        (
            "call_amp",
            |m| {
                m.median_latency_ms = 800;
                m.tool_calls_total = 60;
            },
            RollbackReason::CallAmplificationRegression {
                baseline_calls: 40,
                candidate_calls: 60,
                ratio_bps: 15_000,
            },
        ),
        (
            "p95_latency_regression",
            |m| {
                m.base_cost_micro_usd = 40_000;
                m.p95_latency_ms = 3_100;
            },
            RollbackReason::LatencyRegression {
                baseline_median_ms: 1_200,
                candidate_median_ms: 1_200,
                baseline_p95_ms: 2_400,
                candidate_p95_ms: 3_100,
            },
        ),
        (
            "peak_memory_regression",
            |m| {
                m.median_latency_ms = 900;
                m.peak_memory_bytes = 96 * 1024 * 1024;
            },
            RollbackReason::PeakMemoryRegression {
                baseline_bytes: 64 * 1024 * 1024,
                candidate_bytes: 96 * 1024 * 1024,
            },
        ),
    ];

    for (label, mutate, expected) in cases {
        let mut candidate = baseline.clone();
        mutate(&mut candidate);
        let report = compare_ablation_candidate(*label, flags, &baseline, &candidate);
        assert_rolled_back(&report, OptimizationFlags::baseline(), expected);
    }
}
