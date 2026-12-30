use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::TimeMachineCheckOutcome;
use orbyn_redaction::{Redactor, find_secret};

use super::{
    BaselineComparison, BaselineDiff, CheckDifference, DependencyEdge, HistoryCommit,
    MAX_REPLAY_COMMITS, ReplayStep, ReplayStepOutcome, TimeMachineError, TimeMachineReport,
    TimeMachineRequest, TimeMachineStatus,
};

/// Analyzes omitting `request.omit_commit_id` without mutating any source history.
pub fn analyze_alternative_history(
    request: &TimeMachineRequest,
) -> Result<TimeMachineReport, TimeMachineError> {
    let omit_idx = validate_request(request)?;
    let omitted = &request.commits[omit_idx];
    let mut symbols: BTreeSet<&str> = BTreeSet::new();
    let (mut steps, mut surv, mut kept, mut trace) = (vec![], vec![], vec![], vec![]);
    let (mut first_incompat, mut status, mut stopped) =
        (None, TimeMachineStatus::CompletedClean, false);

    for (idx, c) in request.commits.iter().enumerate() {
        let prior = &request.commits[..idx];
        let step = |outcome| ReplayStep {
            commit_id: c.commit_id.clone(),
            capability_id: c.capability_id.clone(),
            check_id: c.check_id.clone(),
            outcome,
        };
        if idx == omit_idx {
            steps.push(step(ReplayStepOutcome::OmittedTarget));
        } else if stopped {
            let why = "depends on omitted decision (skipped after stop)";
            trace.extend(edges(prior, c, &omitted.commit_id, why, false));
            steps.push(step(ReplayStepOutcome::SkippedAfterStop));
        } else if idx > omit_idx && c.ambiguous_resolution {
            let reason = format!("ambiguous resolution at '{}'", c.commit_id);
            let e = edges(prior, c, &omitted.commit_id, &reason, true);
            trace.extend(e.clone());
            let out = ReplayStepOutcome::AmbiguousStopped {
                reason,
                dependency_trace: e,
            };
            steps.push(step(out));
            (status, stopped) = (TimeMachineStatus::StoppedAmbiguous, true);
        } else {
            if idx > omit_idx {
                let paths = intersect(&c.touched_paths, &omitted.touched_paths);
                let missing: Vec<_> = intersect(&c.required_symbols, &omitted.provided_symbols)
                    .into_iter()
                    .filter(|s| !symbols.contains(s.as_str()))
                    .collect();
                if !paths.is_empty() || !missing.is_empty() {
                    let why = "depends on omitted decision via path or symbol";
                    trace.extend(edges(prior, c, &omitted.commit_id, why, true));
                    let s = step(ReplayStepOutcome::IncompatibleConflict {
                        conflicting_paths: paths,
                        missing_symbols: missing,
                        preserved_inputs: Box::new(c.clone()),
                    });
                    first_incompat = Some(s.clone());
                    steps.push(s);
                    (status, stopped) = (TimeMachineStatus::StoppedIncompatible, true);
                    continue;
                }
            }
            symbols.extend(c.provided_symbols.iter().map(String::as_str));
            let clean = step(ReplayStepOutcome::ReplayedClean {
                git_replay_ok: true,
                build_status: c.build_status,
                test_status: c.test_status,
                behaviorally_verified: c.behaviorally_verified(),
            });
            surv.push(clean.clone());
            steps.push(clean);
            kept.push(c);
        }
    }

    let build_status = aggregate_outcome(kept.iter().map(|c| c.build_status));
    let test_status = aggregate_outcome(kept.iter().map(|c| c.test_status));
    let behaviorally_verified = !kept.is_empty()
        && build_status == TimeMachineCheckOutcome::Passed
        && test_status == TimeMachineCheckOutcome::Passed;
    let git_replayed_capabilities: Vec<String> =
        surv.iter().map(|s| s.capability_id.clone()).collect();
    let preserved_independent_features: Vec<String> = surv
        .iter()
        .filter(|s| {
            matches!(
                s.outcome,
                ReplayStepOutcome::ReplayedClean {
                    behaviorally_verified: true,
                    ..
                }
            )
        })
        .map(|s| s.capability_id.clone())
        .collect();
    let unresolved_dependencies = first_incompat
        .as_ref()
        .and_then(|s| match &s.outcome {
            ReplayStepOutcome::IncompatibleConflict {
                missing_symbols, ..
            } => Some(missing_symbols.clone()),
            _ => None,
        })
        .unwrap_or_default();

    Ok(TimeMachineReport {
        status,
        omitted_commit_id: request.omit_commit_id.clone(),
        source_history_mutated: false,
        git_replay_ok: status == TimeMachineStatus::CompletedClean,
        build_status,
        test_status,
        behaviorally_verified,
        git_replayed_capabilities,
        preserved_independent_features,
        unresolved_dependencies,
        verification_commands: vec![],
        steps,
        surviving_capabilities: surv,
        first_incompatible_commit: first_incompat,
        read_only_dependency_trace: trace,
        baseline_comparison: BaselineComparison {
            current_tip: diff_against(&kept, &request.commits),
            direct_revert: diff_against(&kept, &request.commits[..omit_idx]),
        },
    })
}

fn aggregate_outcome(
    outcomes: impl Iterator<Item = TimeMachineCheckOutcome>,
) -> TimeMachineCheckOutcome {
    let mut saw_any = false;
    let mut rank = 0u8;
    for outcome in outcomes {
        saw_any = true;
        let next = match outcome {
            TimeMachineCheckOutcome::Passed => 0,
            TimeMachineCheckOutcome::NotRun => 1,
            TimeMachineCheckOutcome::Unsupported => 2,
            TimeMachineCheckOutcome::Failed => 3,
            TimeMachineCheckOutcome::TimedOut => 4,
        };
        rank = rank.max(next);
    }
    if !saw_any {
        return TimeMachineCheckOutcome::NotRun;
    }
    match rank {
        0 => TimeMachineCheckOutcome::Passed,
        1 => TimeMachineCheckOutcome::NotRun,
        2 => TimeMachineCheckOutcome::Unsupported,
        3 => TimeMachineCheckOutcome::Failed,
        _ => TimeMachineCheckOutcome::TimedOut,
    }
}

fn validate_request(req: &TimeMachineRequest) -> Result<usize, TimeMachineError> {
    if req.commits.is_empty() {
        return Err(TimeMachineError::EmptyHistory);
    }
    if req.commits.len() > MAX_REPLAY_COMMITS {
        return Err(TimeMachineError::TooManyCommits {
            count: req.commits.len(),
            max: MAX_REPLAY_COMMITS,
        });
    }
    check_text("omitCommitId", &req.omit_commit_id)?;
    let (mut seen, mut omit_idx) = (BTreeSet::new(), None);
    for (idx, c) in req.commits.iter().enumerate() {
        let f = format!("commits[{idx}]");
        for v in [&c.commit_id, &c.title, &c.capability_id]
            .into_iter()
            .chain(&c.touched_paths)
            .chain(&c.provided_symbols)
            .chain(&c.required_symbols)
            .chain(&c.check_id)
        {
            check_text(&f, v)?;
        }
        let dup = format!("dup {}", c.commit_id);
        if !seen.insert(c.commit_id.as_str()) {
            return Err(TimeMachineError::InvalidInput(dup));
        }
        if c.commit_id == req.omit_commit_id {
            omit_idx = Some(idx);
        }
    }
    let commit_id = req.omit_commit_id.clone();
    omit_idx.ok_or(TimeMachineError::TargetCommitNotFound { commit_id })
}

fn check_text(field: &str, text: &str) -> Result<(), TimeMachineError> {
    let err = |msg: &str| Err(TimeMachineError::InvalidInput(format!("{field} {msg}")));
    if text.trim().is_empty() || text.chars().any(char::is_control) {
        return err("is invalid");
    }
    if find_secret(&serde_json::Value::String(text.into())).is_some()
        || !Redactor::locked().spans(text).is_empty()
    {
        return err("looks like a secret");
    }
    Ok(())
}

fn intersect(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = vec![];
    for x in a {
        if b.contains(x) && !out.contains(x) {
            out.push(x.clone());
        }
    }
    out
}

fn edges(
    prior: &[HistoryCommit],
    to: &HistoryCommit,
    omit: &str,
    omit_why: &str,
    fb: bool,
) -> Vec<DependencyEdge> {
    let mk = |from: &str, reason: &str, shared_paths, shared_symbols| DependencyEdge {
        from_commit: from.into(),
        to_commit: to.commit_id.clone(),
        reason: reason.into(),
        shared_paths,
        shared_symbols,
    };
    let mut out = vec![];
    for p in prior {
        let paths = intersect(&to.touched_paths, &p.touched_paths);
        let syms = intersect(&to.required_symbols, &p.provided_symbols);
        if !paths.is_empty() || !syms.is_empty() {
            let w = if p.commit_id == omit {
                omit_why
            } else {
                "depends on prior commit"
            };
            out.push(mk(&p.commit_id, w, paths, syms));
        }
    }
    if out.is_empty() && fb {
        out.push(mk(omit, omit_why, vec![], vec![]));
    }
    out
}

fn caps<'a>(xs: impl Iterator<Item = &'a HistoryCommit>) -> Vec<String> {
    let mut out = vec![];
    for c in xs {
        if !out.contains(&c.capability_id) {
            out.push(c.capability_id.clone());
        }
    }
    out
}

fn diff_against(alt: &[&HistoryCommit], base: &[HistoryCommit]) -> BaselineDiff {
    let (ac, bc) = (caps(alt.iter().copied()), caps(base.iter()));
    let pick = |a: &[String], b: &[String], w: bool| -> Vec<String> {
        a.iter().filter(|id| b.contains(id) == w).cloned().collect()
    };
    let delta = |f: fn(&HistoryCommit) -> i64| {
        let a = alt.iter().fold(0i64, |acc, c| acc.saturating_add(f(c)));
        let b = base.iter().fold(0i64, |acc, c| acc.saturating_add(f(c)));
        a.saturating_sub(b)
    };
    let mut checks: BTreeMap<&str, (Option<bool>, Option<bool>)> = BTreeMap::new();
    for c in base {
        if let Some(id) = &c.check_id {
            checks.entry(id.as_str()).or_default().0 = Some(c.behaviorally_verified());
        }
    }
    for c in alt {
        if let Some(id) = &c.check_id {
            checks.entry(id.as_str()).or_default().1 = Some(c.behaviorally_verified());
        }
    }
    let check_differences = checks
        .into_iter()
        .filter(|(_, (b, a))| b != a)
        .map(|(id, (b, a))| CheckDifference {
            check_id: id.into(),
            baseline_passed: b,
            alternative_passed: a,
        })
        .collect();
    BaselineDiff {
        surviving_capabilities: pick(&ac, &bc, true),
        lost_capabilities: pick(&bc, &ac, false),
        preserved_over_baseline: pick(&ac, &bc, false),
        check_differences,
        complexity_delta: delta(|c| c.complexity_delta),
        latency_delta_ms: delta(|c| c.latency_delta_ms),
    }
}
