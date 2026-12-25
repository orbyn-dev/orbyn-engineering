use orbyn_harness::{
    BudgetStopReason, CacheInputAccounting, NormalizedUsage, PriceCard, RunBudgetLimits,
    RunBudgetTracker, UsageDelta,
};

use super::{
    CONFORMANCE_MATRIX_SCHEMA_VERSION, ConformanceMatrix, ConformanceOperation,
    ConformanceProfileKind, OFFLINE_FIXTURE_PROVENANCE, OperationResult,
    run_full_conformance_matrix, run_profile_conformance,
};

#[tokio::test]
async fn all_seven_profiles_pass_all_ten_conformance_operations() {
    let matrix = run_full_conformance_matrix().await;
    assert_eq!(matrix.schema_version, CONFORMANCE_MATRIX_SCHEMA_VERSION);
    assert_eq!(matrix.records.len(), ConformanceProfileKind::ALL.len());

    for kind in ConformanceProfileKind::ALL {
        let rec = matrix.records.get(&kind).expect("profile record");
        assert_eq!((rec.profile_kind, rec.protocol), (kind, kind.protocol()));
        assert_eq!(rec.provenance, OFFLINE_FIXTURE_PROVENANCE);
        assert!(!rec.server_version.is_empty() && !rec.model_revision.is_empty());
        assert!(rec.usage_verified && rec.qualified_for_tools && !rec.silent_feature_loss_detected);
        assert_eq!(rec.operations.len(), ConformanceOperation::ALL.len());
        for op in ConformanceOperation::ALL {
            assert_eq!(
                rec.operations.get(&op),
                Some(&OperationResult::Passed),
                "{kind:?}.{op:?} failed: {:?}",
                rec.operations.get(&op)
            );
        }
        assert!(rec.all_operations_passed());
    }

    // Identical matrix has zero silent feature loss against itself.
    assert!(matrix.assert_no_silent_feature_loss(&matrix).is_ok());

    // Versioned matrix serializes to valid JSON and round-trips losslessly.
    let encoded = serde_json::to_string_pretty(&matrix).expect("serialize matrix");
    let decoded: ConformanceMatrix = serde_json::from_str(&encoded).expect("deserialize matrix");
    assert_eq!(decoded, matrix);
    assert!(encoded.contains("\"offline_fixture\""));
    assert!(encoded.contains("\"schema_version\": 1"));
}

#[test]
fn usage_accounting_reconciles_all_counters_without_double_counting_and_fails_closed() {
    let card = |i, o, cr, cw, reas, acct| PriceCard {
        input_usd_per_million: Some(i),
        output_usd_per_million: Some(o),
        cached_read_usd_per_million: Some(cr),
        cache_write_usd_per_million: Some(cw),
        reasoning_usd_per_million: reas,
        cache_input_accounting: acct,
        price_source: Some("offline-fixture".into()),
        currency: Some("USD".into()),
        price_effective_date: Some("2026-01-01".into()),
    };
    let inclusive_delta = UsageDelta {
        input_tokens: Some(1_000),
        output_tokens: Some(200),
        cached_read_tokens: Some(400),
        cache_write_tokens: Some(100),
        reasoning_tokens: Some(50),
        total_tokens: None,
    };
    let mut usage = NormalizedUsage::default();
    usage
        .merge_turn_usage_with_accounting(&inclusive_delta, CacheInputAccounting::InclusiveOfInput);
    assert_eq!(usage.total_tokens, Some(1_300));
    let cost = usage
        .apply_pricing(&card(
            2.0,
            8.0,
            0.5,
            2.5,
            Some(12.0),
            CacheInputAccounting::InclusiveOfInput,
        ))
        .expect("cost");
    assert!((cost - 0.00345).abs() < 1e-12, "unexpected cost: {cost}");

    let exclusive_delta = UsageDelta {
        input_tokens: Some(600),
        output_tokens: Some(200),
        cached_read_tokens: Some(400),
        cache_write_tokens: Some(100),
        reasoning_tokens: None,
        total_tokens: None,
    };
    let mut ant_usage = NormalizedUsage::default();
    ant_usage
        .merge_turn_usage_with_accounting(&exclusive_delta, CacheInputAccounting::ExclusiveOfInput);
    assert_eq!(ant_usage.total_tokens, Some(1_300));
    let ant_cost = ant_usage
        .apply_pricing(&card(
            3.0,
            15.0,
            0.3,
            3.75,
            None,
            CacheInputAccounting::ExclusiveOfInput,
        ))
        .expect("anthropic cost");
    assert!(
        (ant_cost - 0.005295).abs() < 1e-12,
        "unexpected anthropic cost: {ant_cost}"
    );

    let mut tracker = RunBudgetTracker::new(RunBudgetLimits {
        max_spend_usd: Some(0.50),
        ..Default::default()
    });
    assert_eq!(
        tracker.record_usage(&inclusive_delta, None),
        Some(BudgetStopReason::UnknownPriceCannotSatisfyCap)
    );
}

#[tokio::test]
async fn assert_no_silent_feature_loss_catches_tool_and_usage_regressions() {
    let mut baseline = ConformanceMatrix::new();
    baseline.insert(run_profile_conformance(ConformanceProfileKind::OpenAiChatCompletions).await);
    baseline.insert(run_profile_conformance(ConformanceProfileKind::AnthropicMessages).await);

    let mut regressed = baseline.clone();
    if let Some(openai) = regressed
        .records
        .get_mut(&ConformanceProfileKind::OpenAiChatCompletions)
    {
        openai.operations.insert(
            ConformanceOperation::MixedTextAndToolCalls,
            OperationResult::Unsupported("gateway silently stripped tools".into()),
        );
        openai.qualified_for_tools = false;
    }
    if let Some(anthropic) = regressed
        .records
        .get_mut(&ConformanceProfileKind::AnthropicMessages)
    {
        anthropic.operations.insert(
            ConformanceOperation::UsageAccountingAndUnknownPrice,
            OperationResult::Failed("usage omitted in final frame".into()),
        );
        anthropic.usage_verified = false;
    }

    let errs = regressed
        .assert_no_silent_feature_loss(&baseline)
        .expect_err("expected silent feature loss to be caught");
    let joined = errs.join("\n");
    assert!(
        joined.contains("MixedTextAndToolCalls") && joined.contains("Unsupported"),
        "expected MixedTextAndToolCalls regression, got:\n{joined}"
    );
    assert!(
        joined.contains("UsageAccountingAndUnknownPrice") && joined.contains("Failed"),
        "expected UsageAccountingAndUnknownPrice regression, got:\n{joined}"
    );

    // Flagging `silent_feature_loss_detected = true` alone must also fail visibly.
    let mut flagged = baseline.clone();
    if let Some(openai) = flagged
        .records
        .get_mut(&ConformanceProfileKind::OpenAiChatCompletions)
    {
        openai.silent_feature_loss_detected = true;
    }
    let flag_errs = flagged
        .assert_no_silent_feature_loss(&baseline)
        .expect_err("expected silent_feature_loss_detected flag to be caught");
    assert!(
        flag_errs
            .iter()
            .any(|e| e.contains("silent_feature_loss_detected")),
        "expected silent_feature_loss_detected error, got: {flag_errs:?}"
    );
}

#[tokio::test]
async fn run_turn_collect_drains_more_than_channel_capacity_without_deadlock() {
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;

    use super::fixture::{FixtureResp, FixtureServer};
    use super::runner::{RecordingHost, run_turn_collect, setup_profile, turn_input};
    use orbyn_harness::{HostPort, TurnOutcome};

    let mut payload = String::new();
    for _ in 0..80 {
        payload.push_str("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"x\"}}]}\n\n");
    }
    payload.push_str(
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":80,\"total_tokens\":90}}\n\ndata: [DONE]\n\n",
    );
    let bytes = payload.into_bytes();
    let srv = FixtureServer::start(move |_, _| FixtureResp::Sse(vec![bytes.clone()]))
        .await
        .expect("fixture server");
    let (_, _, transport) =
        setup_profile(ConformanceProfileKind::OpenAiChatCompletions, &srv).expect("setup");
    let host: Arc<dyn HostPort> = Arc::new(RecordingHost::default());

    let (text, outcome) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run_turn_collect(
            &transport,
            host,
            turn_input("high-event-count", "stream 80 deltas"),
            CancellationToken::new(),
        ),
    )
    .await
    .expect("run_turn_collect must drain channel concurrently and never deadlock");
    assert_eq!(text.len(), 80);
    assert_eq!(outcome, Some(TurnOutcome::Completed));
}
