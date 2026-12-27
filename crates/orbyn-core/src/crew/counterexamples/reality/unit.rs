use super::*;
use orbyn_contracts::{ComparisonClassification, ComparisonVersionStatus};

#[test]
fn version_attempts_maps_only_repeat_consistent_results() {
    assert_eq!(
        version_attempts(ComparisonVersionStatus::Pass, 4, 0).unwrap(),
        (4, 3, 0)
    );
    assert_eq!(
        version_attempts(ComparisonVersionStatus::ConfirmedFailure, 4, 4).unwrap(),
        (4, 3, 4)
    );
    assert!(version_attempts(ComparisonVersionStatus::UnconfirmedFailure, 4, 1).is_err());
    assert!(version_attempts(ComparisonVersionStatus::Inconclusive, 4, 0).is_err());
    assert!(version_attempts(ComparisonVersionStatus::Pass, 3, 0).is_err());
}

#[test]
fn only_clean_or_candidate_failure_classifications_are_importable() {
    for allowed in [
        Some(ComparisonClassification::Clean),
        Some(ComparisonClassification::InvestigateA),
        Some(ComparisonClassification::InvestigateB),
        Some(ComparisonClassification::InvestigateBoth),
    ] {
        assert!(allowed_classification(allowed));
    }
    for refused in [
        Some(ComparisonClassification::PreExisting),
        Some(ComparisonClassification::Interaction),
        Some(ComparisonClassification::Inconclusive),
        None,
    ] {
        assert!(!allowed_classification(refused));
    }
}

#[test]
fn object_and_digest_shapes_are_strict() {
    assert!(object_id(&"a".repeat(40)));
    assert!(object_id(&"b".repeat(64)));
    assert!(!object_id("short"));
    assert!(!object_id(&"z".repeat(40)));
    assert!(!object_id(&"a".repeat(41)));
    assert!(digest64(&"c".repeat(64)));
    assert!(digest64(&format!("sha256:{}", "d".repeat(64))));
    assert!(!digest64(&"c".repeat(63)));
}

#[test]
fn gate_profile_validates_placeholders_and_cwd() {
    let good = GateProfile {
        unmetered: true,
        tests: gates::GateCommand {
            program: "git".into(),
            args: vec![
                "diff".into(),
                "--exit-code".into(),
                "{base}".into(),
                "{commit}".into(),
            ],
            cwd: Some("web".into()),
            timeout_secs: 30,
        },
        migration: gates::GateCommand {
            program: "git".into(),
            args: vec!["rev-parse".into(), "{commit}".into()],
            cwd: None,
            timeout_secs: 30,
        },
        security: gates::GateCommand {
            program: "git".into(),
            args: vec!["status".into(), "--porcelain".into()],
            cwd: None,
            timeout_secs: 30,
        },
        offline: None,
        accessibility: None,
        metrics: None,
    };
    good.validate().unwrap();
    let mut metered = good.clone();
    metered.unmetered = false;
    assert!(metered.validate().is_err());
    let first = good.digest();
    assert_eq!(first.len(), 64);
    assert_eq!(first, good.digest());

    let mut bad = good.clone();
    bad.tests.args = vec!["{unknown}".into()];
    assert!(bad.validate().is_err());
    for cwd in [
        "../outside",
        "/tmp",
        #[cfg(windows)]
        r"\tmp",
        #[cfg(windows)]
        r"C:tmp",
        #[cfg(windows)]
        r"C:\tmp",
    ] {
        let mut bad = good.clone();
        bad.tests.cwd = Some(cwd.into());
        assert!(bad.validate().is_err(), "accepted cwd {cwd:?}");
    }
    let mut bad = good.clone();
    bad.security.args = vec!["sk-abcdefghijklmnopqrstuvwxyz1234567890".into()];
    assert!(bad.validate().is_err());
    let mut bad = good.clone();
    bad.tests.program = "bash".into();
    assert!(bad.validate().is_err());
    let mut bad = good.clone();
    bad.tests.program = "/bin/sh".into();
    assert!(bad.validate().is_err());
    let mut json = good.clone();
    json.tests.args = vec!["run".into(), "{commit}".into(), "{commit}".into()];
    assert!(json.validate().is_ok());
    let mut bad = good;
    bad.migration.timeout_secs = 0;
    assert!(bad.validate().is_err());
}

#[test]
fn binding_and_measurement_digests_change_with_identity_and_evidence() {
    use orbyn_store::{
        RealityBindingEvidence, RealityBindingIdentity, RealityComparisonBinding,
        reality_measurement_digest,
    };
    let identity = RealityBindingIdentity {
        project_id: "project".into(),
        comparison_id: "comparison".into(),
        reality_run_id: "run".into(),
        initiated_by: "person".into(),
        base_revision: "1".repeat(40),
        fixture_digest: "f".repeat(64),
        scenario_id: "scenario".into(),
        scenario_version: 1,
        scenario_digest: "s".repeat(64),
        runner_name: "runner".into(),
        runner_version: "1".into(),
        runner_digest: "r".repeat(64),
        schedule_id: 1,
        schedule_label: "reversed replies".into(),
        merge_order: "a_then_b".into(),
        merge_commit: "2".repeat(40),
        base_commit: "1".repeat(40),
        base_tree: "a".repeat(40),
        base_workspace: "/tmp/base".into(),
        combined_commit: "2".repeat(40),
        combined_tree: "c".repeat(40),
        combined_workspace: "/tmp/combined".into(),
        mapping: vec![],
        elapsed_ms: 100,
        spend_cents: 0,
        comparison_digest: "d".repeat(64),
    };
    let digest = reality_binding_digest(&identity).unwrap();
    assert_eq!(digest.len(), 64);
    let mut changed = identity.clone();
    changed.elapsed_ms += 1;
    assert_ne!(digest, reality_binding_digest(&changed).unwrap());
    let binding = RealityComparisonBinding {
        identity,
        state: RealityBindingState::Bound,
        binding_digest: digest,
        evidence: None,
        created_at: "2026-12-16T00:00:00Z".into(),
        updated_at: "2026-12-16T00:00:00Z".into(),
    };
    let measurement = reality_measurement_digest(&binding, &"e".repeat(64), &[]).unwrap();
    assert_eq!(measurement.len(), 64);
    let mut ev = binding.clone();
    ev.evidence = Some(RealityBindingEvidence {
        gate_receipt_digests: vec!["g".repeat(64)],
        evidence_digest: "h".repeat(64),
        verified_at: "2026-12-16T00:00:01Z".into(),
    });
    assert_ne!(
        measurement,
        reality_measurement_digest(&ev, &"e".repeat(64), &["g".repeat(64)]).unwrap()
    );
}

#[test]
fn canonical_workspace_requires_a_real_canonical_directory() {
    let dir = crate::testing::TempDir::new();
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let canonical = crate::util::canonicalize(&workspace).unwrap();
    assert_eq!(
        canonical_workspace(&canonical.to_string_lossy()).unwrap(),
        canonical.to_string_lossy()
    );
    assert!(canonical_workspace("").is_err());
    assert!(canonical_workspace(&dir.path().join("missing").to_string_lossy()).is_err());
    let file = dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    assert!(canonical_workspace(&file.to_string_lossy()).is_err());
}

#[test]
fn receipt_is_consistent_requires_passed_metrics_command_for_any_metrics() {
    use std::collections::BTreeMap;

    use crate::crew::counterexamples::reality::gates::{GATE_VERIFIER, receipt_is_consistent};
    use crate::store::{GateCommandReceipt, GateReceipt};

    let cmd = |gate: &str, exit_code: Option<i32>| GateCommandReceipt {
        gate: gate.into(),
        program: "echo".into(),
        args: vec![],
        cwd: ".".into(),
        exit_code,
        timed_out: false,
        duration_ms: 1,
        output_sha256: "0".repeat(64),
        output_bytes: 0,
    };
    let base = GateReceipt {
        project_id: "p".into(),
        comparison_id: "c".into(),
        reality_run_id: "r".into(),
        candidate_id: "cand".into(),
        comparison_candidate_id: "cc".into(),
        commit: "1".repeat(40),
        tree: "2".repeat(40),
        workspace: "/tmp/w".into(),
        verifier: GATE_VERIFIER.into(),
        profile_digest: "3".repeat(64),
        tests: true,
        migration: true,
        security: true,
        offline: None,
        accessibility: None,
        latency_p95_ms: None,
        memory_peak_mb: None,
        metrics: BTreeMap::new(),
        commands: vec![
            cmd("tests", Some(0)),
            cmd("migration", Some(0)),
            cmd("security", Some(0)),
        ],
        digest: String::new(),
        created_at: "2026-12-16T00:00:00Z".into(),
    };
    assert!(receipt_is_consistent(&base));

    // Populated `metrics` map without a metrics command must be rejected.
    let mut stray_metrics = base.clone();
    stray_metrics.metrics.insert("bundle_kb".into(), 12.0);
    assert!(!receipt_is_consistent(&stray_metrics));

    // Populated metrics with a FAILED metrics command must be rejected.
    let mut failed_metrics = stray_metrics.clone();
    failed_metrics.commands.push(cmd("metrics", Some(1)));
    assert!(!receipt_is_consistent(&failed_metrics));

    let mut failed_latency = base.clone();
    failed_latency.latency_p95_ms = Some(42);
    failed_latency.commands.push(cmd("metrics", Some(1)));
    assert!(!receipt_is_consistent(&failed_latency));

    // Populated metrics with a PASSED metrics command is accepted.
    let mut passed_metrics = stray_metrics;
    passed_metrics.latency_p95_ms = Some(42);
    passed_metrics.commands.push(cmd("metrics", Some(0)));
    assert!(receipt_is_consistent(&passed_metrics));
}
