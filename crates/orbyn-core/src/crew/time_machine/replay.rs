use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{TimeMachineCheckOutcome, TimeMachineVerifyProfile};
use orbyn_crew::time_machine::{HistoryCommit, ReplayStepOutcome, TimeMachineStatus};
use tokio::sync::watch;
use tokio::time::Instant;

use super::DisposableReplayReport;
use super::git::{
    Acc, abort_reset, aborted, ambig, bounded, finalize, glines, gok, gs, hunks, inv, parse_log,
    probe_revert, step,
};
use super::verify::{VerificationResult, run_verification};
use crate::error::Result;

pub(super) async fn run(
    src: &Path,
    dir: &Path,
    target: &str,
    tip: &str,
    (max_commits, timeout, verify_profile): (u32, Duration, TimeMachineVerifyProfile),
    cancel: &mut watch::Receiver<bool>,
) -> Result<DisposableReplayReport> {
    if *cancel.borrow() {
        return aborted(target, dir, "cancelled");
    }
    let dl = Instant::now() + timeout.min(Duration::from_secs(600));
    let (s, d) = (src.to_string_lossy(), dir.to_string_lossy());
    let clone = [
        "clone",
        "--no-hardlinks",
        "-q",
        "-c",
        "user.name=Orbyn",
        "-c",
        "user.email=crew@orbyn.invalid",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "rerere.enabled=false",
        "-c",
        "core.quotePath=false",
        "--",
        &s,
        &d,
    ];
    if let Err(why) = bounded(gs(src, &clone), dl, cancel).await? {
        return aborted(target, dir, why);
    }

    let tr = format!("{target}^{{commit}}");
    let hr = format!("{tip}^{{commit}}");
    let tsha = gs(dir, &["rev-parse", "--verify", "--end-of-options", &tr]).await?;
    let hsha = gs(dir, &["rev-parse", "--verify", "--end-of-options", &hr]).await?;
    if !gok(dir, &["merge-base", "--is-ancestor", &tsha, &hsha]).await? {
        return Err(inv(if tip == "HEAD" {
            "Target not in HEAD history."
        } else {
            "Target not in tip history."
        }));
    }
    let pline = gs(dir, &["rev-list", "--parents", "-n", "1", &tsha]).await?;
    let parents: Vec<&str> = pline.split_whitespace().skip(1).collect();
    let Some(&base) = parents.first() else {
        return Err(inv("Cannot omit root."));
    };

    let rng = format!("{base}..{hsha}");
    let total: usize = gs(dir, &["rev-list", "--count", &rng])
        .await?
        .trim()
        .parse()
        .unwrap_or(usize::MAX);
    let merges = gs(dir, &["rev-list", "--merges", "-n", "1", &rng]).await?;
    let (has_merge, too_many) = (
        parents.len() > 1 || !merges.trim().is_empty(),
        total > max_commits as usize,
    );
    let pre = (has_merge || too_many)
        .then(|| ["exceeds max_commits", "merge commit"][has_merge as usize]);
    let fmt = "--format=%x1e%H%n%P%n%s";
    let raw = match (pre.is_none(), hsha == tsha) {
        (true, _) => gs(dir, &["log", "--reverse", fmt, "--name-only", &rng]).await?,
        (false, true) => gs(dir, &["show", fmt, "--name-only", &tsha]).await?,
        (false, false) => gs(dir, &["show", fmt, "--name-only", &tsha, &hsha]).await?,
    };
    let mut history = parse_log(&raw, pre.is_some())?;
    if let Some(why) = pre
        && history.len() == 1
    {
        return aborted(&tsha, dir, why);
    }

    if pre.is_none() {
        let cancelled = *cancel.borrow();
        if cancelled || Instant::now() >= dl {
            return aborted(&tsha, dir, ["timed out", "cancelled"][cancelled as usize]);
        }
        let co = ["checkout", "--detach", "-q", base];
        if let Err(why) = bounded(gs(dir, &co), dl, cancel).await? {
            return aborted(&tsha, dir, why);
        }
    }

    let mut acc = Acc {
        steps: vec![],
        clean: Default::default(),
        hunks: Default::default(),
        first: None,
        status: TimeMachineStatus::CompletedClean,
        early: pre.is_some(),
    };
    let mut stopped = false;
    for (i, hc) in history.iter_mut().enumerate() {
        if i == 0 {
            acc.steps.push(step(hc, ReplayStepOutcome::OmittedTarget));
            continue;
        }
        if stopped {
            acc.steps
                .push(step(hc, ReplayStepOutcome::SkippedAfterStop));
            continue;
        }
        if let Some(why) = pre {
            (acc.status, stopped) = (TimeMachineStatus::StoppedAmbiguous, true);
            acc.steps.push(ambig(hc, why));
        } else if !step_pick(dir, hc, dl, cancel, &mut acc).await? {
            stopped = true;
        }
    }

    let has_clean = acc
        .steps
        .iter()
        .any(|s| matches!(s.outcome, ReplayStepOutcome::ReplayedClean { .. }));
    let (mut tree, mut verify, mut rev) = (vec![], VerificationResult::default(), (false, vec![]));
    if !acc.early {
        tree = glines(dir, &["ls-files"]).await?;
        // Omitting the tip leaves its parent as the candidate without any cherry-picks.
        if has_clean || hsha == tsha {
            verify = run_verification(verify_profile, dir, &tree, dl, cancel).await;
        }
        if !*cancel.borrow()
            && Instant::now() < dl
            && let Ok(r) = bounded(probe_revert(dir, &hsha, &tsha), dl, cancel).await?
        {
            rev = r;
        }
    }
    finalize(history, &tsha, hsha, dir, acc, (tree, verify), rev)
}

async fn step_pick(
    dir: &Path,
    hc: &mut HistoryCommit,
    dl: Instant,
    cancel: &mut watch::Receiver<bool>,
    acc: &mut Acc,
) -> Result<bool> {
    let cp = [
        "cherry-pick",
        "--allow-empty",
        "--keep-redundant-commits",
        "--no-gpg-sign",
        &hc.commit_id,
    ];
    match bounded(gok(dir, &cp), dl, cancel).await? {
        Err(why) => {
            abort_reset(dir, "cherry-pick").await;
            hc.ambiguous_resolution = true;
            (acc.status, acc.early) = (TimeMachineStatus::StoppedAmbiguous, true);
            acc.steps.push(ambig(hc, why));
            Ok(false)
        }
        Ok(true) => {
            acc.clean.extend(hc.touched_paths.iter().cloned());
            acc.steps.push(step(
                hc,
                ReplayStepOutcome::ReplayedClean {
                    git_replay_ok: true,
                    build_status: TimeMachineCheckOutcome::NotRun,
                    test_status: TimeMachineCheckOutcome::NotRun,
                    behaviorally_verified: false,
                },
            ));
            Ok(true)
        }
        Ok(false) => {
            let paths = glines(dir, &["diff", "--name-only", "--diff-filter=U"]).await?;
            acc.hunks = hunks(dir, &paths);
            abort_reset(dir, "cherry-pick").await;
            if paths.is_empty() {
                hc.ambiguous_resolution = true;
                acc.status = TimeMachineStatus::StoppedAmbiguous;
                acc.steps.push(ambig(hc, "cherry-pick failed"));
            } else {
                let out = ReplayStepOutcome::IncompatibleConflict {
                    conflicting_paths: paths,
                    missing_symbols: vec![],
                    preserved_inputs: Box::new(hc.clone()),
                };
                let s = step(hc, out);
                (acc.first, acc.status) = (Some(s.clone()), TimeMachineStatus::StoppedIncompatible);
                acc.steps.push(s);
            }
            Ok(false)
        }
    }
}
