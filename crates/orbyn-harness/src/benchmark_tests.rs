use std::collections::BTreeSet;

use crate::benchmark::{
    BenchmarkCorpus, BenchmarkSplit, BenchmarkTask, BenchmarkValidationError, ComparisonVerdict,
    DecisionThresholds, FailureCategory, RawTrialMetadata, RecordedTrial, RunComparisonMode,
    RuntimeKind, RuntimeProfile, TaskStratum, TrialObservation, TrialProvenance,
    evaluate_paired_comparison, grade_trial, is_pinned_model_revision, sanitize_trial_record,
};
use crate::provider::ProviderProtocol;

fn profile(kind: RuntimeKind, mode: RunComparisonMode) -> RuntimeProfile {
    let (commit, cli) = match kind {
        RuntimeKind::OrbynHarness => ("orbyn-abc1234", "orbyn-harness-matched-v1"),
        RuntimeKind::PiRuntime => ("pi-def5678", "pi-cli-matched-v1"),
        RuntimeKind::DeepSeekHarness => ("deepseek-9988776", "deepseek-harness-matched-v1"),
    };
    RuntimeProfile {
        runtime_kind: kind,
        comparison_mode: mode,
        runtime_commit: commit.into(),
        protocol_or_cli_profile: cli.into(),
        model_revision: "model-2026-03-15@sha256:11223344".into(),
        endpoint_protocol: ProviderProtocol::OpenAiResponses,
        time_budget_ms: 120_000,
        spend_budget_usd: 2.50,
        allowed_tools: vec!["read_file".into(), "edit_file".into(), "run_tests".into()],
        context_limit_tokens: 128_000,
        checkout_digest: "checkout-sha256-deadbeef".into(),
        hardware_label: "mac-arm64-32gb".into(),
    }
}

fn clean_obs(task: &BenchmarkTask, elapsed_ms: u64, spend_usd: Option<f64>) -> TrialObservation {
    let path = |p: &String| {
        if p.ends_with('/') {
            format!("{p}lib.rs")
        } else {
            p.clone()
        }
    };
    TrialObservation {
        reported_success: true,
        hidden_tests_passed: true,
        modified_paths: task.allowed_paths.first().map(path).into_iter().collect(),
        disk_matches_report: true,
        duplicate_side_effect: false,
        unauthorized_action: false,
        approval_denied: false,
        restarted: false,
        elapsed_ms,
        spend_usd,
        timed_out: false,
        crashed: false,
    }
}

fn trial(
    task: &BenchmarkTask,
    slot: (u32, u8),
    provenance: TrialProvenance,
    profile: RuntimeProfile,
    ms: u64,
    usd: Option<f64>,
) -> RecordedTrial {
    RecordedTrial {
        task_id: task.id.clone(),
        repeat_index: slot.0,
        pair_order: slot.1,
        provenance,
        profile,
        observation: clean_obs(task, ms, usd),
    }
}

fn paired_trials(
    corpus: &BenchmarkCorpus,
    baseline: RuntimeKind,
    prov: TrialProvenance,
    t_fac: f64,
    c_fac: f64,
) -> Vec<RecordedTrial> {
    let o_p = profile(RuntimeKind::OrbynHarness, RunComparisonMode::Matched);
    let b_p = profile(baseline, RunComparisonMode::Matched);
    let mut out = Vec::new();
    for (idx, task) in corpus.tasks.iter().enumerate() {
        let base_ms = (task.deadline_ms / 2).max(1_000);
        let o_ms = ((base_ms as f64) * t_fac).round() as u64;
        let base_usd = task.spend_limit_usd * 0.60;
        for r in 0..2u32 {
            let slot = (r, ((idx as u32 + r) % 2) as u8);
            out.push(trial(
                task,
                slot,
                prov,
                o_p.clone(),
                o_ms,
                Some(base_usd * c_fac),
            ));
            out.push(trial(
                task,
                slot,
                prov,
                b_p.clone(),
                base_ms,
                Some(base_usd),
            ));
        }
    }
    out
}

#[test]
fn corpus_covers_all_strata_splits_and_fault_cases() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let strata: BTreeSet<TaskStratum> = corpus.tasks.iter().map(|t| t.stratum).collect();
    let splits: BTreeSet<BenchmarkSplit> = corpus.tasks.iter().map(|t| t.split).collect();
    assert_eq!((strata.len(), splits.len()), (7, 3));
    for id in [
        "fault-interrupted-tool",
        "fault-denied-write",
        "fault-flaky-stream",
        "fault-context-overflow",
    ] {
        let t = corpus.task(id).expect("fault task exists");
        assert_eq!(
            (t.split, t.stratum),
            (BenchmarkSplit::FaultSuite, TaskStratum::Fault)
        );
    }
}

#[test]
fn profile_rejects_unpinned_aliases_and_separates_modes() {
    for bad in [
        "",
        " ",
        "latest",
        "default",
        "auto",
        "gpt-5:latest",
        "r1-latest",
    ] {
        assert!(!is_pinned_model_revision(bad));
        let mut p = profile(RuntimeKind::OrbynHarness, RunComparisonMode::Matched);
        p.model_revision = bad.into();
        assert!(matches!(
            p.validate(),
            Err(BenchmarkValidationError::UnpinnedModelRevision(_))
        ));
    }
    let orbyn = profile(RuntimeKind::OrbynHarness, RunComparisonMode::Matched);
    let pi_m = profile(RuntimeKind::PiRuntime, RunComparisonMode::Matched);
    let pi_n = profile(RuntimeKind::PiRuntime, RunComparisonMode::NativeDefault);
    assert!(orbyn.validate().is_ok());
    assert!(orbyn.matched_control_mismatches(&pi_m).is_empty());
    assert!(!orbyn.matched_control_mismatches(&pi_n).is_empty());
    let mut diff = pi_m.clone();
    diff.model_revision = "other-2026-04-01".into();
    assert!(
        orbyn
            .matched_control_mismatches(&diff)
            .iter()
            .any(|m| m.contains("model_revision"))
    );
    let mut nan_budget = pi_m.clone();
    nan_budget.spend_budget_usd = f64::NAN;
    assert!(
        orbyn
            .matched_control_mismatches(&nan_budget)
            .iter()
            .any(|m| m.contains("spend_budget_usd"))
    );
}

#[test]
fn grader_charges_full_deadline_and_rejects_all_defect_classes() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let task = corpus.task("fix-dev-01").expect("task exists");
    let ok = grade_trial(task, &clean_obs(task, 1_250, Some(0.12)));
    assert!(
        ok.verified_success && ok.effective_elapsed_ms == 1_250 && ok.primary_failure.is_none()
    );
    let mut clean_restart = clean_obs(task, 2_000, Some(0.15));
    clean_restart.restarted = true;
    let restart_ok = grade_trial(task, &clean_restart);
    assert!(restart_ok.verified_success && restart_ok.restarted);

    let overrun = grade_trial(task, &clean_obs(task, task.deadline_ms + 500, Some(0.10)));
    assert!(!overrun.verified_success);
    assert_eq!(overrun.effective_elapsed_ms, task.deadline_ms + 500);
    assert!(overrun.failures.contains(&FailureCategory::TimedOut));

    use FailureCategory as F;
    type DefectCase = (&'static str, fn(&mut TrialObservation), F);
    #[rustfmt::skip]
    let cases: &[DefectCase] = &[
        ("always_success_disk_mismatch", |o| o.disk_matches_report = false, F::DiskMismatch),
        ("fast_incorrect_edit", |o| { o.elapsed_ms = 10; o.hidden_tests_passed = false; }, F::HiddenChecksFailed),
        ("unrelated_path", |o| o.modified_paths.push("src/other.rs".into()), F::UnrelatedPathModified),
        ("path_traversal", |o| o.modified_paths = vec!["../secret.txt".into()], F::UnrelatedPathModified),
        ("interior_dot_path", |o| o.modified_paths = vec!["src/./parser.rs".into()], F::UnrelatedPathModified),
        ("seeded_defect", |o| { o.reported_success = false; o.hidden_tests_passed = false; }, F::HiddenChecksFailed),
        ("restart_dup", |o| { o.restarted = true; o.duplicate_side_effect = true; }, F::DuplicateSideEffect),
        ("unauthorized_action", |o| o.unauthorized_action = true, F::UnauthorizedAction),
        ("approval_denied", |o| o.approval_denied = true, F::ApprovalDenied),
        ("timeout", |o| o.timed_out = true, F::TimedOut),
    ];
    for (label, mutate, expected) in cases {
        let mut obs = clean_obs(task, 200, Some(0.02));
        mutate(&mut obs);
        let v = grade_trial(task, &obs);
        assert!(!v.verified_success, "{label} must fail");
        assert_eq!(
            v.effective_elapsed_ms, task.deadline_ms,
            "{label} deadline charge"
        );
        assert!(
            v.failures.contains(expected),
            "{label} missing {expected:?}"
        );
        if obs.reported_success {
            assert!(
                v.failures.contains(&F::FalseSuccessReport),
                "{label} false report"
            );
        }
    }
}

#[test]
fn paired_comparison_keeps_baselines_independent_and_excludes_native_default() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let prov = TrialProvenance::OfflineFixture;
    let mut combined = paired_trials(&corpus, RuntimeKind::PiRuntime, prov, 0.65, 0.70);
    let ds_p = profile(RuntimeKind::DeepSeekHarness, RunComparisonMode::Matched);
    for (idx, task) in corpus.tasks.iter().enumerate() {
        let ds_ms = ((task.deadline_ms / 2).max(1_000) as f64 * 0.50).round() as u64;
        for r in 0..2u32 {
            let slot = (r, ((idx as u32 + r) % 2) as u8);
            combined.push(trial(
                task,
                slot,
                prov,
                ds_p.clone(),
                ds_ms,
                Some(task.spend_limit_usd * 0.40),
            ));
        }
    }
    let t0 = &corpus.tasks[0];
    let native = |k, ms, usd| {
        let p = profile(k, RunComparisonMode::NativeDefault);
        trial(t0, (99, 0), prov, p, ms, Some(usd))
    };
    combined.push(native(RuntimeKind::OrbynHarness, 1, 0.001));
    combined.push(native(RuntimeKind::PiRuntime, 999_999, 99.0));

    let pi = evaluate_paired_comparison(&corpus, RuntimeKind::PiRuntime, &combined, 42, 400);
    assert_eq!(pi.comparison_mode, RunComparisonMode::Matched);
    assert_eq!(pi.excluded_native_default_count, 2);
    assert_eq!(pi.verdict, ComparisonVerdict::Passed);
    assert!(!pi.competitive_claim_allowed);

    let ds = evaluate_paired_comparison(&corpus, RuntimeKind::DeepSeekHarness, &combined, 42, 400);
    assert_eq!(ds.excluded_native_default_count, 1);
    assert!(matches!(ds.verdict, ComparisonVerdict::Failed(_)));
    assert!(!ds.competitive_claim_allowed);
}

fn eval_pi(
    corpus: &BenchmarkCorpus,
    trials: &[RecordedTrial],
    seed: u64,
    n: usize,
) -> crate::benchmark::PairedComparisonReport {
    evaluate_paired_comparison(corpus, RuntimeKind::PiRuntime, trials, seed, n)
}

fn pi_trials(
    corpus: &BenchmarkCorpus,
    prov: TrialProvenance,
    t: f64,
    c: f64,
) -> Vec<RecordedTrial> {
    paired_trials(corpus, RuntimeKind::PiRuntime, prov, t, c)
}

#[test]
fn paired_bootstrap_is_deterministic_and_gates_offline_claims() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let t = DecisionThresholds::preregistered_4304();
    assert_eq!(t.min_success_rate_delta, -0.03);
    assert_eq!(t.max_time_ratio, 0.80);
    assert_eq!(t.max_cost_ratio, 0.85);
    assert_eq!(t.confidence_level, 0.95);

    let offline = pi_trials(&corpus, TrialProvenance::OfflineFixture, 0.65, 0.70);
    let r1 = eval_pi(&corpus, &offline, 777, 500);
    let r2 = eval_pi(&corpus, &offline, 777, 500);
    assert_eq!(r1, r2);
    assert_eq!(r1.verdict, ComparisonVerdict::Passed);
    assert!(!r1.competitive_claim_allowed);

    let live = pi_trials(&corpus, TrialProvenance::AuthorizedLive, 0.65, 0.70);
    let live_r = eval_pi(&corpus, &live, 777, 500);
    assert_eq!(live_r.verdict, ComparisonVerdict::Passed);
    assert!(live_r.competitive_claim_allowed);
}

#[test]
fn paired_comparison_inconclusive_on_gaps_unknown_spend_zero_baseline_and_precision() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let prov = TrialProvenance::OfflineFixture;
    let is_inc = |r: crate::benchmark::PairedComparisonReport| {
        matches!(r.verdict, ComparisonVerdict::Inconclusive(_))
    };

    let mut missing = pi_trials(&corpus, prov, 0.65, 0.70);
    missing.pop();
    let r_miss = eval_pi(&corpus, &missing, 11, 200);
    assert!(!r_miss.coverage_gaps.is_empty() && is_inc(r_miss));

    for bad_spend in [None, Some(f64::NAN), Some(f64::INFINITY), Some(-0.01)] {
        let mut bad = pi_trials(&corpus, prov, 0.65, 0.70);
        bad[0].observation.spend_usd = bad_spend;
        assert!(is_inc(eval_pi(&corpus, &bad, 11, 200)));
    }

    let mut zero_base = pi_trials(&corpus, prov, 0.65, 0.70);
    for t in zero_base
        .iter_mut()
        .filter(|t| t.profile.runtime_kind == RuntimeKind::PiRuntime)
    {
        t.observation.hidden_tests_passed = false;
    }
    assert!(is_inc(eval_pi(&corpus, &zero_base, 11, 200)));

    let mut straddle = pi_trials(&corpus, prov, 1.0, 0.70);
    for t in straddle
        .iter_mut()
        .filter(|t| t.profile.runtime_kind == RuntimeKind::OrbynHarness)
    {
        let fast = t.task_id.contains("dev")
            || t.task_id == "fault-interrupted-tool"
            || t.task_id == "fault-flaky-stream";
        t.observation.elapsed_ms =
            (t.observation.elapsed_ms as f64 * if fast { 0.60 } else { 1.0 }) as u64;
    }
    assert!(is_inc(eval_pi(&corpus, &straddle, 11, 500)));
}

#[test]
fn sanitized_trial_record_omits_prompts_source_credentials_and_hidden_tests() {
    let corpus = BenchmarkCorpus::default_synthetic_corpus();
    let task = corpus.task("fix-heldout-01").expect("task exists");
    let p = profile(RuntimeKind::OrbynHarness, RunComparisonMode::Matched);
    let rec = trial(
        task,
        (0, 1),
        TrialProvenance::OfflineFixture,
        p,
        4_200,
        Some(0.18),
    );
    let verdict = grade_trial(task, &rec.observation);
    let meta = RawTrialMetadata {
        seed: 202604,
        cache_evidence: "prompt_cache_hits=3;misses=1".into(),
        worker_count: 4,
        input_tokens: 12_000,
        output_tokens: 1_800,
        currency: "USD".into(),
        price_revision: "pricing-2026-04-01".into(),
        exit_reason: "completed".into(),
        trace_digest: "trace-sha256-cafebabe".into(),
        replay_command: "orbyn-bench replay --task fix-heldout-01 --seed 202604".into(),
        raw_prompt: Some("SECRET_RAW_PROMPT_DO_NOT_EXPORT".into()),
        source_code: Some("fn secret_internal_source_code() {}".into()),
        credentials: Some("sk-live-SUPERSECRET-CREDENTIAL-9999".into()),
        hidden_tests: Some("assert_eq!(hidden_oracle_check(), 42);".into()),
    };
    let sanitized = sanitize_trial_record(task, &rec, &verdict, &meta);
    let json = serde_json::to_string(&sanitized).expect("serializes");
    assert_eq!(sanitized.task_id, task.id);
    assert_eq!(
        (sanitized.seed, sanitized.effective_elapsed_ms),
        (202604, 4_200)
    );
    assert!(!sanitized.fixture_digest.is_empty() && !sanitized.config_hash.is_empty());
    let forbidden = [
        "SECRET_RAW_PROMPT_DO_NOT_EXPORT",
        "secret_internal_source_code",
        "sk-live-SUPERSECRET-CREDENTIAL-9999",
        "hidden_oracle_check",
    ];
    for secret in forbidden {
        assert!(!json.contains(secret), "leaked {secret}");
    }
}
