use orbyn_contracts::TimeMachineCheckOutcome;

use super::*;

fn c(id: &str, path: &str, prov: &str, req: &str, chk: &str) -> HistoryCommit {
    let cap = id.strip_prefix("add-").unwrap_or(id);
    let one = |s: &str| if s.is_empty() { vec![] } else { vec![s.into()] };
    let status = if chk.is_empty() {
        TimeMachineCheckOutcome::NotRun
    } else {
        TimeMachineCheckOutcome::Passed
    };
    HistoryCommit {
        commit_id: id.into(),
        title: format!("feat: {cap}"),
        capability_id: cap.into(),
        touched_paths: one(path),
        provided_symbols: one(prov),
        required_symbols: one(req),
        check_id: (!chk.is_empty()).then(|| chk.into()),
        build_status: status,
        test_status: status,
        ambiguous_resolution: false,
        complexity_delta: 2,
        latency_delta_ms: 10,
    }
}

fn run(commits: Vec<HistoryCommit>, omit: &str) -> Result<TimeMachineReport, TimeMachineError> {
    analyze_alternative_history(&TimeMachineRequest {
        commits,
        omit_commit_id: omit.into(),
    })
}

#[test]
fn pilot_6023_omitting_cache_preserves_search_and_stops_at_export() {
    let mut cache = c("add-cache", "cache.rs", "cache::get", "", "chk-cache");
    (cache.complexity_delta, cache.latency_delta_ms) = (5, 25);
    let mut export = c("add-export", "export.rs", "", "cache::get", "chk-export");
    let ep = &mut export.touched_paths;
    ep.extend(["cache.rs".into(), "lib.rs".into()]);
    let base = c("base", "lib.rs", "core::init", "", "chk-base");
    let mut search = c("add-search", "search.rs", "s::q", "core::init", "chk-s");
    search.required_symbols.push("ext::prewindow".into());
    let commits = vec![base.clone(), cache, search, export.clone()];
    let r = run(commits, "add-cache").expect("pilot");
    assert_eq!(r.status, TimeMachineStatus::StoppedIncompatible);
    assert!(!r.source_history_mutated);
    let clean = run(vec![base.clone(), c("i", "i.rs", "", "", "")], "base").unwrap();
    assert_eq!(clean.status, TimeMachineStatus::CompletedClean);
    assert!(clean.git_replay_ok);
    assert_eq!(clean.build_status, TimeMachineCheckOutcome::NotRun);
    assert_eq!(clean.test_status, TimeMachineCheckOutcome::NotRun);
    assert!(!clean.behaviorally_verified);
    assert_eq!(clean.git_replayed_capabilities, vec!["i"]);
    assert!(clean.preserved_independent_features.is_empty());
    let s = &r.surviving_capabilities;
    assert_eq!((&*s[0].commit_id, &*s[1].commit_id), ("base", "add-search"));
    assert_eq!(s[1].check_id.as_deref(), Some("chk-s"));
    let ok = ReplayStepOutcome::ReplayedClean {
        git_replay_ok: true,
        build_status: TimeMachineCheckOutcome::Passed,
        test_status: TimeMachineCheckOutcome::Passed,
        behaviorally_verified: true,
    };
    assert_eq!(s[1].outcome, ok);
    let ser = serde_json::to_string(&ok).unwrap();
    assert!(ser.contains("gitReplayOk") && ser.contains("behaviorallyVerified"));
    let inc = r.first_incompatible_commit.as_ref().expect("export stops");
    assert_eq!(inc.commit_id, "add-export");
    let exp = ReplayStepOutcome::IncompatibleConflict {
        conflicting_paths: vec!["cache.rs".into()],
        missing_symbols: vec!["cache::get".into()],
        preserved_inputs: Box::new(export),
    };
    assert_eq!(inc.outcome, exp);
    let tr = &r.read_only_dependency_trace;
    assert_eq!(tr[0].from_commit, "base");
    assert_eq!(tr[0].reason, "depends on prior commit");
    assert_eq!(tr[1].from_commit, "add-cache");
    assert_eq!(tr[1].to_commit, "add-export");
    assert_eq!(tr[1].shared_paths, ["cache.rs"]);
    assert_eq!(tr[1].shared_symbols, ["cache::get"]);
    assert!(tr[1].reason.contains("omitted decision"));
    let tip = &r.baseline_comparison.current_tip;
    let rev = &r.baseline_comparison.direct_revert;
    assert_eq!(tip.lost_capabilities, vec!["cache", "export"]);
    assert_eq!((tip.complexity_delta, tip.latency_delta_ms), (-7, -35));
    assert_eq!(rev.preserved_over_baseline, vec!["search"]);
    let d = &rev.check_differences[0];
    assert_eq!(d.check_id, "chk-s");
    assert_eq!(d.baseline_passed, None);
    assert_eq!(d.alternative_passed, Some(true));
}

#[test]
fn ambiguous_conflict_stops_cleanly_with_read_only_trace() {
    let mut ambig = c("c2", "billing.rs", "", "", "chk-bill");
    ambig.ambiguous_resolution = true;
    let c0 = c("c0", "lib.rs", "", "", "");
    let c1 = c("c1", "billing.rs", "", "", "");
    let c3 = c("c3", "audit.rs", "", "", "");
    let r = run(vec![c0, c1, ambig, c3], "c1").expect("ambiguous");
    assert_eq!(r.status, TimeMachineStatus::StoppedAmbiguous);
    assert!(!r.source_history_mutated);
    let amb = &r.steps[2].outcome;
    assert!(matches!(amb, ReplayStepOutcome::AmbiguousStopped { .. }));
    assert_eq!(r.steps[3].outcome, ReplayStepOutcome::SkippedAfterStop);
    let tr = &r.read_only_dependency_trace;
    assert_eq!((&*tr[0].from_commit, &*tr[0].to_commit), ("c1", "c2"));
}

#[test]
fn enforces_budget_validation_and_serde_contracts() {
    let over = (0..=MAX_REPLAY_COMMITS)
        .map(|i| c(&format!("c{i}"), "a.rs", "", "", ""))
        .collect();
    let err = run(over, "c0").unwrap_err();
    assert_eq!(err, TimeMachineError::TooManyCommits { count: 65, max: 64 });
    let tok = "ghp_123456789012345678901234567890123456";
    assert!(run(vec![c(tok, "a.rs", "", "", "")], tok).is_err());
    let bad = r#"{"commits":[],"omitCommitId":"c0","x":1}"#;
    assert!(serde_json::from_str::<TimeMachineRequest>(bad).is_err());
    let bad_out = r#"{"replayedClean":{"checkPassed":true,"x":1}}"#;
    assert!(serde_json::from_str::<ReplayStepOutcome>(bad_out).is_err());
    let old_only = r#"{"replayedClean":{"checkPassed":true}}"#;
    assert!(serde_json::from_str::<ReplayStepOutcome>(old_only).is_err());
}
