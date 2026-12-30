use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path};

use orbyn_contracts::TimeMachineCheckOutcome;
use orbyn_crew::time_machine::{
    BaselineComparison, BaselineDiff, DependencyEdge, HistoryCommit, MAX_REPLAY_COMMITS,
    ReplayStep, ReplayStepOutcome, TimeMachineReport, TimeMachineRequest, TimeMachineStatus,
    analyze_alternative_history,
};
use tokio::sync::watch;
use tokio::time::Instant;

use super::DisposableReplayReport;
use super::verify::VerificationResult;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::source_control::git::{git_hardened_capped, git_hardened_output_capped, text};

const CAP: usize = 256 * 1024;
pub(super) fn inv(m: &str) -> CoreError {
    CoreError::Invalid(m.into())
}
pub(super) async fn gs(d: &Path, a: &[&str]) -> Result<String> {
    Ok(text(&git_hardened_capped(d, a, CAP).await?))
}
pub(super) async fn gok(d: &Path, a: &[&str]) -> Result<bool> {
    Ok(git_hardened_output_capped(d, a, CAP).await?.0.success())
}
pub(super) async fn glines(d: &Path, a: &[&str]) -> Result<Vec<String>> {
    Ok(gs(d, a)
        .await?
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}
pub(super) async fn abort_reset(d: &Path, op: &str) {
    if !gok(d, &[op, "--abort"]).await.unwrap_or(false) {
        let _ = gs(d, &["reset", "--hard", "HEAD"]).await;
        let _ = gs(d, &["clean", "-fdq"]).await;
    }
}
pub(super) async fn bounded<T, F: std::future::Future<Output = Result<T>>>(
    fut: F,
    dl: Instant,
    cancel: &mut watch::Receiver<bool>,
) -> Result<std::result::Result<T, &'static str>> {
    let wait_c = async {
        if cancel.wait_for(|v| *v).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _ = wait_c => Ok(Err("cancelled")),
        _ = tokio::time::sleep_until(dl) => Ok(Err("timed out")),
        res = fut => res.map(Ok),
    }
}
pub(super) fn parse_log(raw: &str, stop: bool) -> Result<Vec<HistoryCommit>> {
    let blks: Vec<_> = raw.split('\x1e').filter(|b| !b.trim().is_empty()).collect();
    if blks.is_empty() {
        return Err(inv("No commits found."));
    }
    let cl = |s: &str| Redactor::locked().dotted(&s.trim().replace(char::is_control, " "));
    Ok(blks
        .into_iter()
        .take(MAX_REPLAY_COMMITS)
        .enumerate()
        .map(|(i, b)| {
            let mut ls = b.lines();
            let (sha, _) = (ls.next().unwrap_or_default().trim(), ls.next());
            let t = cl(ls.next().unwrap_or_default());
            let title = if t.is_empty() { sha } else { &t };
            let paths: Vec<_> = ls.map(cl).filter(|s| !s.is_empty()).collect();
            let cap = format!("commit:{}", &sha[..sha.len().min(12)]);
            HistoryCommit {
                commit_id: sha.to_owned(),
                title: title.to_owned(),
                capability_id: cap,
                touched_paths: paths,
                provided_symbols: vec![],
                required_symbols: vec![],
                check_id: None,
                build_status: TimeMachineCheckOutcome::NotRun,
                test_status: TimeMachineCheckOutcome::NotRun,
                ambiguous_resolution: stop && i == 1,
                complexity_delta: 0,
                latency_delta_ms: 0,
            }
        })
        .collect())
}
pub(super) async fn probe_revert(
    d: &Path,
    head: &str,
    target: &str,
) -> Result<(bool, Vec<String>)> {
    gs(d, &["checkout", "--detach", "-f", "-q", head]).await?;
    gs(d, &["clean", "-fdq"]).await?;
    if gok(d, &["revert", "--no-edit", "--no-gpg-sign", target]).await? {
        return Ok((true, vec![]));
    }
    let conflicts = glines(d, &["diff", "--name-only", "--diff-filter=U"]).await?;
    abort_reset(d, "revert").await;
    Ok((false, conflicts))
}
pub(super) fn hunks(d: &Path, paths: &[String]) -> BTreeMap<String, String> {
    let Ok(base) = std::fs::canonicalize(d) else {
        return BTreeMap::new();
    };
    paths
        .iter()
        .take(16)
        .map(|r| {
            let p = Path::new(r);
            let ok = !p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir));
            let (mut h, mut buf) = (format!("modify/delete conflict in {r}"), Vec::new());
            if ok
                && let Ok(f) = std::fs::canonicalize(base.join(p))
                && f.starts_with(&base)
                && let Ok(file) = std::fs::File::open(f)
                && file.take(32 * 1024).read_to_end(&mut buf).is_ok()
            {
                let txt = String::from_utf8_lossy(&buf);
                let ls: Vec<_> = txt
                    .lines()
                    .skip_while(|l| !l.starts_with("<<<<<<<"))
                    .take(40)
                    .collect();
                if !ls.is_empty() {
                    h = ls.join("\n");
                }
            }
            (r.clone(), Redactor::locked().dotted(&h))
        })
        .collect()
}
pub(super) struct Acc {
    pub(super) steps: Vec<ReplayStep>,
    pub(super) clean: BTreeSet<String>,
    pub(super) hunks: BTreeMap<String, String>,
    pub(super) first: Option<ReplayStep>,
    pub(super) status: TimeMachineStatus,
    pub(super) early: bool,
}
pub(super) fn step(hc: &HistoryCommit, outcome: ReplayStepOutcome) -> ReplayStep {
    ReplayStep {
        commit_id: hc.commit_id.clone(),
        capability_id: hc.capability_id.clone(),
        check_id: None,
        outcome,
    }
}
pub(super) fn ambig(hc: &HistoryCommit, reason: &str) -> ReplayStep {
    step(
        hc,
        ReplayStepOutcome::AmbiguousStopped {
            reason: reason.into(),
            dependency_trace: vec![],
        },
    )
}
pub(super) fn aborted(target: &str, dir: &Path, why: &str) -> Result<DisposableReplayReport> {
    let edge = DependencyEdge {
        from_commit: target.into(),
        to_commit: target.into(),
        reason: why.into(),
        shared_paths: vec![],
        shared_symbols: vec![],
    };
    let st = ReplayStep {
        commit_id: target.into(),
        capability_id: "replay".into(),
        check_id: None,
        outcome: ReplayStepOutcome::AmbiguousStopped {
            reason: why.into(),
            dependency_trace: vec![edge.clone()],
        },
    };
    let empty_diff = BaselineDiff {
        surviving_capabilities: vec![],
        lost_capabilities: vec![],
        preserved_over_baseline: vec![],
        check_differences: vec![],
        complexity_delta: 0,
        latency_delta_ms: 0,
    };
    Ok(DisposableReplayReport {
        summary: TimeMachineReport {
            status: TimeMachineStatus::StoppedAmbiguous,
            omitted_commit_id: target.into(),
            source_history_mutated: false,
            git_replay_ok: false,
            build_status: TimeMachineCheckOutcome::NotRun,
            test_status: TimeMachineCheckOutcome::NotRun,
            behaviorally_verified: false,
            git_replayed_capabilities: vec![],
            preserved_independent_features: vec![],
            unresolved_dependencies: vec![],
            verification_commands: vec![],
            steps: vec![st],
            surviving_capabilities: vec![],
            first_incompatible_commit: None,
            read_only_dependency_trace: vec![edge],
            baseline_comparison: BaselineComparison {
                current_tip: empty_diff.clone(),
                direct_revert: empty_diff,
            },
        },
        head_commit_id: String::new(),
        temp_checkout_path: dir.to_path_buf(),
        replayed_clean_files: vec![],
        surviving_tree_paths: vec![],
        conflict_hunks: BTreeMap::new(),
        direct_revert_clean: false,
        direct_revert_conflicts: vec![],
    })
}
fn eng(h: &[HistoryCommit], target: &str) -> Result<TimeMachineReport> {
    let req = TimeMachineRequest {
        commits: h.to_vec(),
        omit_commit_id: target.into(),
    };
    analyze_alternative_history(&req).map_err(|e| inv(&e.to_string()))
}
pub(super) fn finalize(
    mut h: Vec<HistoryCommit>,
    target: &str,
    head: String,
    dir: &Path,
    mut acc: Acc,
    (tree, verify): (Vec<String>, VerificationResult),
    (rev_ok, rev_conf): (bool, Vec<String>),
) -> Result<DisposableReplayReport> {
    let mut rep = eng(&h, target)?;
    if acc.status == TimeMachineStatus::StoppedIncompatible
        && rep.first_incompatible_commit.is_none()
        && let Some(p) = acc
            .steps
            .iter()
            .position(|s| matches!(s.outcome, ReplayStepOutcome::IncompatibleConflict { .. }))
    {
        h[p].ambiguous_resolution = true;
        rep = eng(&h, target)?;
    }
    for s in &mut acc.steps {
        match &mut s.outcome {
            ReplayStepOutcome::AmbiguousStopped {
                dependency_trace, ..
            } => {
                *dependency_trace = rep.read_only_dependency_trace.clone();
            }
            ReplayStepOutcome::ReplayedClean {
                git_replay_ok,
                build_status,
                test_status,
                behaviorally_verified,
            } => {
                *git_replay_ok = true;
                *build_status = verify.build_status;
                *test_status = verify.test_status;
                *behaviorally_verified = verify.behaviorally_verified;
            }
            _ => {}
        }
    }
    rep.surviving_capabilities = acc
        .steps
        .iter()
        .filter(|s| matches!(s.outcome, ReplayStepOutcome::ReplayedClean { .. }))
        .cloned()
        .collect();
    rep.git_replayed_capabilities = rep
        .surviving_capabilities
        .iter()
        .map(|s| s.capability_id.clone())
        .collect();
    rep.preserved_independent_features = if verify.behaviorally_verified {
        rep.git_replayed_capabilities.clone()
    } else {
        vec![]
    };
    rep.git_replay_ok = acc.status == TimeMachineStatus::CompletedClean && !acc.early;
    rep.build_status = verify.build_status;
    rep.test_status = verify.test_status;
    rep.behaviorally_verified = verify.behaviorally_verified;
    rep.verification_commands = verify.verification_commands;
    let mut unresolved: Vec<String> = verify.unresolved_dependencies;
    if let Some(ref first) = acc.first
        && let ReplayStepOutcome::IncompatibleConflict {
            missing_symbols, ..
        } = &first.outcome
    {
        for sym in missing_symbols {
            if !unresolved.contains(sym) {
                unresolved.push(sym.clone());
            }
        }
    }
    rep.unresolved_dependencies = unresolved;
    (rep.status, rep.steps, rep.first_incompatible_commit) = (acc.status, acc.steps, acc.first);
    Ok(DisposableReplayReport {
        summary: rep,
        head_commit_id: head,
        temp_checkout_path: dir.to_path_buf(),
        replayed_clean_files: acc.clean.into_iter().collect(),
        surviving_tree_paths: tree,
        conflict_hunks: acc.hunks,
        direct_revert_clean: rev_ok,
        direct_revert_conflicts: rev_conf,
    })
}
