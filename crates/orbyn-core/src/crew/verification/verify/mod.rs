//! The verifier: code, not a model. It runs every check of a task's answer key in the task's
//! checkout, writes one Evidence per check and one Gate, and judges the run. It decides
//! nothing about the lifecycle; `settle` does that from the judgement.
//!
//! A failed check yields a *reason* for the worker: what failed, never the check's command or
//! any other part of the key (H1). The reason is redacted of secrets, has the key's text
//! withheld, and is proven free of both before it is used.

use std::path::Path;

use orbyn_contracts::{
    CheckKind, CheckOutcome, CrewCheck, CrewCommit, CrewError, CrewHash, CrewShortText, ErrorCode,
    Evidence, ResultCheck,
};
use sha2::{Digest, Sha256};

use crate::crew::checks::{Ran, tail};
use crate::crew::guard::{redact, refuse_leak, refuse_secret, withhold};
use crate::crew::leases::internal;
mod judge;

use crate::app::Core;
use crate::store::{CrewRun, CrewTask, ManualCheckState};

pub(super) const ZERO_COMMIT: &str = "0000000000000000000000000000000000000000";
pub(in crate::crew) const NOT_PROVEN: &str = "Anything this check does not run.";
pub(super) const DIRTY: &str =
    "The checkout had uncommitted changes, so this commit is not exactly what ran.";

/// What a failure names, in words a worker may read: a check's kind (never its id, its command or any other
/// part of the key), or the core's own words for a failure no check ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// A check in the answer key, by the kind it declares. The word is the protocol's own kind name, so a new
    /// kind gains its word with the contract.
    Check(CheckKind),
    /// A failure the core raises itself before any check runs, named by its own fixed words.
    Core(&'static str),
}

impl FailureKind {
    /// The word a stored lesson may name: the check's kind, never its id.
    pub fn word(self) -> String {
        match self {
            Self::Check(kind) => crate::crew::wire_name(&kind),
            Self::Core(word) => word.to_owned(),
        }
    }
}

/// One check that did not pass.
#[derive(Clone, Debug)]
pub struct Failed {
    /// The check's id, or the core's own name for a synthetic failure. Internal to the core: a fingerprint and
    /// the loop guard use it, and it never reaches a lesson, a brief or a worker.
    pub id: String,
    /// What the failure names in words a worker may read: the check's kind, never its id (H1).
    pub kind: FailureKind,
    pub outcome: CheckOutcome,
    pub exit_code: Option<u32>,
    /// What failed, by name. The fingerprint is made of these and not of the output.
    pub names: Vec<String>,
    /// Safe for a worker to read.
    pub reason: String,
}

/// What a run of the key found.
#[derive(Clone, Debug)]
pub struct Judgement {
    pub commit: CrewCommit,
    pub checks: Vec<ResultCheck>,
    pub evidence: Vec<CrewHash>,
    pub failures: Vec<Failed>,
    /// Checks this version does not run, so the result never implies more than was checked.
    pub not_verified: Vec<String>,
    /// The `manual` checks nobody has decided yet, by id: the task waits for a person and must not be judged either way.
    pub awaiting: Vec<String>,
    pub passes: usize,
}

impl Judgement {
    /// Nothing failed, at least one check passed, and no check is still waiting for a person.
    pub fn passed(&self) -> bool {
        self.failures.is_empty() && self.passes > 0 && self.awaiting.is_empty()
    }

    /// Nothing failed, and nothing passed either: every check was one this version cannot run.
    pub fn undecided(&self) -> bool {
        self.failures.is_empty() && self.passes == 0 && self.awaiting.is_empty()
    }

    /// A check waits for a person's decision: the task parks instead of passing or failing.
    pub fn waiting(&self) -> bool {
        !self.awaiting.is_empty()
    }

    /// A hash of the failures, so the loop guard can tell the same failure from another: the
    /// check, how it ended and the names of what failed. The output is left out, since it
    /// changes between two runs of one failure.
    pub fn fingerprint(&self) -> String {
        let mut lines: Vec<String> = self
            .failures
            .iter()
            .map(|f| {
                let mut names = f.names.clone();
                names.sort();
                format!(
                    "{}|{:?}|{:?}|{}",
                    f.id,
                    f.outcome,
                    f.exit_code,
                    names.join(",")
                )
            })
            .collect();
        lines.sort();
        crate::util::hex(&Sha256::digest(lines.join("\n").as_bytes()))
    }
}

/// How the core runs the key again for a person (`rerun`): checks the screen refused are not run, the whole run has an upper
/// bound of its own, and **nothing is stored**: Review and the merge proof count every Evidence and Gate of a task as the task's own
/// verification, and the protocol's Evidence has no field that says "a person's re-run", so a re-run's rows would change what a
/// reviewer is told and the commit it reads. The re-run's record is its audit rows (`rerun`).
pub(in crate::crew) struct Rerun<'a> {
    /// The checks not to run, by id, with the rule that refused each.
    pub refused: &'a [(String, &'static str)],
    /// The longest the whole run may take, whatever the task's budget was.
    pub cap: std::time::Duration,
    /// Set for a proof on a pull request's head (`prove_head`): the checkout is a scratch one, not the task's own, so the index
    /// flags recorded for the task's folder do not apply (the scratch checkout is still read for flags), and each Evidence is
    /// handed over here for the proof's own table instead of being dropped. It is still stored nowhere else.
    pub kept: Option<&'a std::sync::Mutex<Vec<Evidence>>>,
}

/// What is left of a task's time budget: its start plus its minutes, less `now`.
pub(in crate::crew) fn budget_left(
    created_at: &str,
    minutes: u64,
    now: i64,
) -> std::time::Duration {
    let start = crate::util::parse_time(created_at).unwrap_or(now);
    let end = start.saturating_add(i64::try_from(minutes * 60).unwrap_or(i64::MAX));
    std::time::Duration::from_secs(u64::try_from(end - now).unwrap_or(0))
}

/// What is left of a task's time budget after a restart: the time between its start and its last
/// recorded event, less the downtime already excused, clamped to the budget. The app being off
/// spends no minutes; `last_event` is a unix second from `Store::crew_task_last_event` (or now
/// for a live check, where `downtime_secs` is the only part of the elapsed time excused).
pub(in crate::crew) fn budget_left_after_downtime(
    created_at: &str,
    minutes: u64,
    last_event: i64,
    downtime_secs: i64,
) -> std::time::Duration {
    let start = crate::util::parse_time(created_at).unwrap_or(last_event);
    let budget = i64::try_from(minutes.saturating_mul(60)).unwrap_or(i64::MAX);
    let spent = last_event
        .saturating_sub(start)
        .saturating_sub(downtime_secs)
        .clamp(0, budget);
    std::time::Duration::from_secs(u64::try_from(budget - spent).unwrap_or(0))
}

/// What a refused check records: that it did not run, and the rule, never the command.
pub(super) fn refused_check(check: &orbyn_contracts::CrewCheck, rule: &str) -> Ran {
    let why = format!("The check was not run: the command guard refused it ({rule}).");
    Ran {
        outcome: CheckOutcome::Error,
        exit_code: None,
        command: format!("refused: {}", check.id),
        log: why.clone(),
        duration_ms: 0,
        reason: Some(why),
        names: Vec::new(),
        page: None,
        artifacts: Vec::new(),
    }
}

/// One `manual` check of the key: the person's stored decision once they made it, and otherwise the wait for one. A wait parks the check
/// in `crew_manual_checks` and is listed on the judgement's `awaiting`, so the task holds rather than passing on the other checks or
/// failing on a check nobody ran. A person's own words go only into the worker-facing reason, where the usual leak and secret checks
/// apply; no Evidence excerpt carries them, and the pass and fail cases log nothing of their own.
pub(super) fn manual_check(
    core: &Core,
    task: &CrewTask,
    check: &CrewCheck,
    verdict: &mut Judgement,
) -> Result<Ran, CrewError> {
    let held = core
        .store
        .crew_manual_check(&task.id, check.id.as_str())
        .map_err(internal)?;
    let (decided, note) = match held {
        Some(row) => (row.state, row.note),
        None => (ManualCheckState::Awaiting, None),
    };
    let ran = |outcome: CheckOutcome, command: String| Ran {
        outcome,
        exit_code: None,
        command,
        log: String::new(),
        duration_ms: 0,
        reason: None,
        names: Vec::new(),
        page: None,
        artifacts: Vec::new(),
    };
    match decided {
        ManualCheckState::Passed => Ok(ran(
            CheckOutcome::Pass,
            format!("manual: {} checked by a person", check.id),
        )),
        ManualCheckState::Failed => {
            let why = note
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| "A person checked this and it does not hold.".to_owned());
            let mut failed = ran(
                CheckOutcome::Fail,
                format!("manual: {} checked by a person", check.id),
            );
            failed.reason = Some(why);
            failed.names = vec![check.id.as_str().to_owned()];
            Ok(failed)
        }
        ManualCheckState::Awaiting => {
            core.store
                .park_manual_check(&task.id, check.id.as_str(), crate::util::unix_now())
                .map_err(internal)?;
            verdict.awaiting.push(check.id.as_str().to_owned());
            Ok(ran(
                CheckOutcome::Skipped,
                format!("manual: {} waits for a person", check.id),
            ))
        }
    }
}

pub(in crate::crew) fn short(text: &str) -> Result<CrewShortText, CrewError> {
    let cut: String = text.chars().take(1000).collect();
    let cut = if cut.trim().is_empty() {
        "(empty)".to_owned()
    } else {
        cut
    };
    CrewShortText::new(cut).map_err(|why| CrewError::new(ErrorCode::InvalidObject, why))
}

pub(in crate::crew) async fn head(worktree: &Path) -> Option<CrewCommit> {
    let out = crate::source_control::git::git_hardened(worktree, &["rev-parse", "HEAD"])
        .await
        .ok()?;
    CrewCommit::new(crate::source_control::git::text(&out)).ok()
}

/// The reason a worker is shown: redacted, with the key's text withheld, and checked.
pub(in crate::crew) fn worker_reason(ran: &Ran, needles: &[String]) -> String {
    let reason = ran
        .reason
        .clone()
        .unwrap_or_else(|| "The check did not pass.".to_owned());
    let safe = withhold(&redact(&reason), needles);
    let value = serde_json::json!({ "reason": safe });
    if refuse_leak(&value, needles).is_err() || refuse_secret(&value).is_err() {
        return "A check failed. Its output is withheld.".to_owned();
    }
    safe
}

/// The most characters of a failed check's own output that are kept as its `log` artifact.
const LOG_KEPT: usize = 64 * 1024;

/// Keeps what a failed or errored check printed, redacted, so the check's own text can be read later.
/// Only a successful write adds the artifact; a check that already named a log keeps that one.
pub(super) fn keep_check_log(core: &Core, task_id: &str, rerun: bool, ran: &mut Ran) {
    if !matches!(ran.outcome, CheckOutcome::Fail | CheckOutcome::Error)
        || ran
            .artifacts
            .iter()
            .any(|artifact| artifact.kind == orbyn_contracts::ArtifactKind::Log)
    {
        return;
    }
    let text = redact(&tail(&ran.log, LOG_KEPT));
    let dir = core.crew_page_evidence_dir(task_id);
    let dir = if rerun { dir.join("reruns") } else { dir };
    if let Ok(artifact) = crate::crew::evidence_files::keep_log(&dir, &text) {
        ran.artifacts.push(artifact);
    }
}

impl Core {
    /// Runs every check of the task's key, stores their Evidence and the Gate, and judges.
    /// Can be called again at any time, including after the run has ended: it adds Evidence
    /// and a Gate and changes no state (SPEC.md H7).
    pub async fn crew_verify(
        &self,
        task: &CrewTask,
        run: &CrewRun,
    ) -> Result<Judgement, CrewError> {
        let key = self
            .store
            .crew_answer_key(&task.id)
            .map_err(internal)?
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no key"))?;
        let worktree = run
            .worktree
            .as_deref()
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no checkout"))?;
        self.judge(task, run, &key, Path::new(worktree), false, None)
            .await
    }

    /// The verification of a task that is `verifying` now: it runs inside what is left of the
    /// task's time budget, and stops as soon as the task is no longer `verifying`, such as when
    /// the budget timer stopped it.
    pub(in crate::crew) async fn crew_verify_live(
        &self,
        task: &CrewTask,
        run: &CrewRun,
    ) -> Result<Judgement, CrewError> {
        let key = self
            .store
            .crew_answer_key(&task.id)
            .map_err(internal)?
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no key"))?;
        let worktree = run
            .worktree
            .as_deref()
            .ok_or_else(|| CrewError::new(ErrorCode::InvalidObject, "the task has no checkout"))?;
        self.judge(task, run, &key, Path::new(worktree), true, None)
            .await
    }
}
