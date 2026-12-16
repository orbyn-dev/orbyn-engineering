use std::path::Path;

use orbyn_contracts::{
    AnswerKey, CheckKind, CheckOutcome, CrewAuthor, CrewCommit, CrewError, CrewHash, CrewId,
    CrewObject, CrewShortText, ErrorCode, Evidence, Gate, GateDecider, GateDecision, GateStage,
    ResultCheck,
};

use super::{
    DIRTY, Failed, FailureKind, Judgement, NOT_PROVEN, Rerun, ZERO_COMMIT,
    budget_left_after_downtime, head, keep_check_log, manual_check, refused_check, short,
    worker_reason,
};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::crew::checks::{Site, tail};
use crate::crew::guard::{key_needles, redact, refuse_secret};
use crate::crew::leases::{core_author, internal, timestamp};
use crate::crew::protect::{Snapshot, protected_changes};
use crate::store::{CrewRun, CrewTask};

impl Core {
    pub(in crate::crew) async fn judge(
        &self,
        task: &CrewTask,
        run: &CrewRun,
        key: &AnswerKey,
        worktree: &Path,
        live: bool,
        rerun: Option<&Rerun<'_>>,
    ) -> Result<Judgement, CrewError> {
        let minutes = self
            .store
            .crew_brief(&task.id)
            .map_err(internal)?
            .map_or(30, |brief| u64::from(brief.budget.minutes));
        // A verification inside the task gets what is left of its budget; one the core runs
        // again after the run has ended gets a fresh one.
        let left = if live {
            budget_left_after_downtime(
                &task.created_at,
                minutes,
                crate::util::unix_now(),
                run.downtime_secs,
            )
        } else {
            std::time::Duration::from_secs(minutes * 60)
        };
        let left = rerun.map_or(left, |r| left.min(r.cap));
        let site = Site {
            worktree,
            deadline: std::time::Instant::now() + left,
            base: run.base_commit.as_deref(),
        };
        let dirty = !crate::source_control::git::git_hardened(worktree, &["status", "--porcelain"])
            .await
            .is_ok_and(|out| out.is_empty());
        let commit = head(worktree)
            .await
            .unwrap_or_else(|| CrewCommit::new(ZERO_COMMIT).expect("a fixed commit"));
        let needles = key_needles(key);
        let run_id = CrewId::new(task.run_id.clone())
            .map_err(|why| CrewError::new(ErrorCode::InvalidObject, why))?;
        let author: CrewAuthor = core_author();
        let mut verdict = Judgement {
            commit: commit.clone(),
            checks: Vec::new(),
            evidence: Vec::new(),
            failures: Vec::new(),
            not_verified: Vec::new(),
            awaiting: Vec::new(),
            passes: 0,
        };
        // N7, H9 and H11: if the worker changed a file the checks use, nothing is run. The
        // checks would be the worker's own. The reason does not name the file.
        // A key with protected paths needs the record taken when the task started. Without a
        // usable one nothing can be compared, so nothing is run.
        let before: Option<Snapshot> = if key.protected_paths.is_empty() {
            None
        } else {
            Some(
                run.protected
                    .as_deref()
                    .and_then(|text| serde_json::from_str(text).ok())
                    .ok_or_else(|| {
                        CrewError::new(
                            ErrorCode::InvalidObject,
                            "the protected files were not recorded when the task started",
                        )
                    })?,
            )
        };
        if let Some(before) = before {
            let touched = protected_changes(&before, worktree, &key.protected_paths);
            if !touched.is_empty() {
                verdict.failures.push(Failed {
                    id: "protected_paths".to_owned(),
                    kind: FailureKind::Core("protected paths"),
                    outcome: CheckOutcome::Fail,
                    exit_code: None,
                    names: touched,
                    reason: "Your changes include files you may not modify. Revert them, and \
                             change only the paths you were given."
                        .to_owned(),
                });
                return Ok(verdict);
            }
        }
        // A flag that hides a file from git blinds every git-based check, so any present flag fails the attempt. If the
        // flags cannot be read, or were recorded for another directory than the one checked, nothing is run: the task goes to a
        // person rather than passing a check that could not be made.
        if let Some(text) = run.index_flags.as_deref() {
            // A proof's checkout is not the folder the flags were recorded for; it is read for flags below all the same.
            if rerun.is_none_or(|r| r.kept.is_none()) {
                let recorded: serde_json::Value = serde_json::from_str(text).map_err(|_| {
                    CrewError::new(
                        ErrorCode::InvalidObject,
                        "the index flags were not recorded",
                    )
                })?;
                serde_json::from_value::<Vec<String>>(recorded["flags"].clone()).map_err(|_| {
                    CrewError::new(
                        ErrorCode::InvalidObject,
                        "the index flags were not recorded",
                    )
                })?;
                if recorded["dir"].as_str().map(std::path::Path::new) != Some(worktree) {
                    return Err(CrewError::new(
                        ErrorCode::InvalidObject,
                        "the index flags were recorded for another directory than the one checked",
                    ));
                }
            }
            let now = crate::crew::index_flags::flagged(worktree)
                .await
                .map_err(|error| {
                    CrewError::new(
                        ErrorCode::InvalidObject,
                        format!(
                            "the checkout's git index could not be read ({})",
                            error.public_message()
                        ),
                    )
                })?;
            let hidden = now;
            if !hidden.is_empty() {
                verdict.failures.push(Failed {
                    id: "index_flags".to_owned(),
                    kind: FailureKind::Core("index flags"),
                    outcome: CheckOutcome::Fail,
                    exit_code: None,
                    names: hidden,
                    reason: "Your changes hide files from git (assume-unchanged or skip-worktree). Undo that, \
                             and change only the paths you were given."
                        .to_owned(),
                });
                return Ok(verdict);
            }
        }
        for check in &key.checks {
            if live
                && self
                    .store
                    .crew_task(&task.id)
                    .map_err(internal)?
                    .is_none_or(|t| t.state != "verifying")
            {
                return Err(CrewError::new(
                    ErrorCode::RunEnded,
                    "the task is no longer being verified",
                ));
            }
            let mut ran = match rerun
                .and_then(|r| r.refused.iter().find(|(id, _)| id == check.id.as_str()))
            {
                // A check the screen refused is never run. It counts as an error, so the Gate cannot pass on the rest.
                Some((_, rule)) => refused_check(check, rule),
                None => {
                    if check.id.as_str() == "chk-fix-touched"
                        || check.params["name"] == "crew-fix-touched"
                    {
                        if check.id.as_str() != "chk-fix-touched"
                            || !matches!(check.kind, orbyn_contracts::CheckKind::RepoRequired)
                            || check.params["name"] != "crew-fix-touched"
                        {
                            return Err(CrewError::new(
                                ErrorCode::InvalidObject,
                                "the byte check marker is invalid",
                            ));
                        }
                        let fix = self
                            .store
                            .crew_fix_for_task(&task.id)
                            .map_err(internal)?
                            .ok_or_else(|| {
                                CrewError::new(
                                    ErrorCode::InvalidObject,
                                    "the byte check has no fix task",
                                )
                            })?;
                        let found = self
                            .store
                            .crew_finding(&fix.finding_id)
                            .map_err(internal)?
                            .ok_or_else(|| {
                                CrewError::new(ErrorCode::InvalidObject, "the fix has no finding")
                            })?;
                        let stored = self
                            .store
                            .crew_answer_key(&task.id)
                            .map_err(internal)?
                            .ok_or_else(|| {
                                CrewError::new(ErrorCode::InvalidObject, "the fix has no key")
                            })?;
                        if fix.fix_task_id != task.id
                            || fix.subject_id != found.subject_id
                            || run.task_id != task.id
                            || run.worktree.as_deref().map(Path::new) != Some(worktree)
                            || stored.id != key.id
                            || stored.checks.iter().find(|c| c.id == check.id) != Some(check)
                        {
                            return Err(CrewError::new(
                                ErrorCode::InvalidObject,
                                "the byte check does not match the stored fix",
                            ));
                        }
                        crate::crew::checks::fix_touched(
                            found.finding.path.as_str(),
                            check.params["note"].as_str().unwrap_or(""),
                            &site,
                        )
                    } else if check.kind == CheckKind::Manual {
                        // A check only a person can make: their stored answer, or the wait for one.
                        manual_check(self, task, check, &mut verdict)?
                    } else {
                        // Boxed: this future is the biggest one in the verify chain, and the chain is awaited from the
                        // forge watch, so it sits on a small stack (a 2 MiB thread overflowed there).
                        let page = self
                            .browser_host()
                            .map(|host| crate::crew::browser::PageHost {
                                host,
                                evidence: match rerun {
                                    Some(r) if r.kept.is_some() => {
                                        self.crew_page_evidence_dir(&task.id).join("proofs")
                                    }
                                    Some(_) => self.crew_page_evidence_dir(&task.id).join("reruns"),
                                    None => self.crew_page_evidence_dir(&task.id),
                                },
                            });
                        Box::pin(crate::crew::checks::run_check_with(
                            check,
                            &site,
                            page.as_ref(),
                        ))
                        .await
                    }
                }
            };
            keep_check_log(self, &task.id, rerun.is_some(), &mut ran);
            let mut evidence = Evidence {
                v: 0,
                id: key.id.clone(),
                crew_id: key.crew_id.clone(),
                author: author.clone(),
                created_at: timestamp(crate::util::unix_now())?,
                run_id: run_id.clone(),
                check: check.id.clone(),
                claim: None,
                command: short(&ran.command)?,
                outcome: ran.outcome,
                exit_code: ran.exit_code,
                duration_ms: ran.duration_ms,
                commit: commit.clone(),
                log_hash: CrewHash::new(format!(
                    "sha256:{}",
                    crate::util::hex(&Sha256::digest(ran.log.as_bytes()))
                ))
                .map_err(|why| CrewError::new(ErrorCode::InvalidObject, why))?,
                // Only the excerpt is redacted; a secret in any other field is refused.
                excerpt: redact(&tail(&ran.log, 4000)),
                artifacts: ran.artifacts.clone(),
                proves: check.proves.clone(),
                does_not_prove: {
                    let own = check
                        .does_not_prove
                        .as_ref()
                        .map_or(NOT_PROVEN, CrewShortText::as_str);
                    // The commit is HEAD, but the checks ran on the checkout as it was.
                    if dirty {
                        short(&format!("{own} {DIRTY}"))?
                    } else {
                        short(own)?
                    }
                },
                page: ran.page.clone().map(crate::crew::page_detail::capped),
            };
            evidence.validate()?;
            evidence.id = CrewObject::Evidence(evidence.clone()).computed_id()?;
            let object = CrewObject::Evidence(evidence.clone());
            refuse_secret(&object.to_value())?;
            match rerun {
                None => self
                    .store
                    .add_crew_object(&task.id, &object)
                    .map_err(internal)?,
                Some(Rerun {
                    kept: Some(kept), ..
                }) => kept
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(evidence.clone()),
                Some(_) => {}
            }
            verdict.checks.push(ResultCheck {
                check: check.id.clone(),
                evidence: evidence.id.clone(),
                outcome: ran.outcome,
            });
            verdict.evidence.push(evidence.id);
            match ran.outcome {
                CheckOutcome::Pass => verdict.passes += 1,
                CheckOutcome::Skipped => verdict.not_verified.push(ran.command.clone()),
                CheckOutcome::Fail | CheckOutcome::Error => verdict.failures.push(Failed {
                    id: check.id.as_str().to_owned(),
                    kind: FailureKind::Check(check.kind),
                    outcome: ran.outcome,
                    exit_code: ran.exit_code,
                    names: ran.names.clone(),
                    reason: worker_reason(&ran, &needles),
                }),
            }
        }
        // A check waiting for a person decides nothing yet: the checks gate is written once the wait is answered.
        if rerun.is_none()
            && !verdict.undecided()
            && !verdict.evidence.is_empty()
            && !verdict.waiting()
        {
            // A dirty, missing or changed checkout cannot prove a decision at HEAD.
            let attributable = !dirty
                && verdict.commit.as_str() != ZERO_COMMIT
                && head(worktree).await.as_ref() == Some(&verdict.commit)
                && crate::source_control::git::git_hardened(worktree, &["status", "--porcelain"])
                    .await
                    .is_ok_and(|out| out.is_empty());
            self.store_checks_gate(task, key, &run_id, &verdict, attributable)?;
            if attributable {
                self.apply_feature_checks(&task.id, &verdict)
                    .map_err(internal)?;
            }
        }
        Ok(verdict)
    }

    fn store_checks_gate(
        &self,
        task: &CrewTask,
        key: &AnswerKey,
        run_id: &CrewId,
        verdict: &Judgement,
        attributable: bool,
    ) -> Result<(), CrewError> {
        let passed = verdict.passed();
        let reason = if passed {
            format!("All {} runnable checks passed.", verdict.passes)
        } else {
            format!(
                "{} of {} checks did not pass.",
                verdict.failures.len(),
                verdict.checks.len()
            )
        };
        let decision = if passed {
            GateDecision::Pass
        } else {
            GateDecision::Fail
        };
        let mut gate = Gate {
            v: 0,
            id: key.id.clone(),
            crew_id: key.crew_id.clone(),
            author: core_author(),
            created_at: timestamp(crate::util::unix_now())?,
            run_id: run_id.clone(),
            stage: GateStage::Checks,
            subject: key.brief.clone(),
            decision,
            decided_by: GateDecider::Code,
            evidence: verdict.evidence.clone(),
            reason: short(&reason)?,
            lane: None,
        };
        gate.validate()?;
        gate.id = CrewObject::Gate(gate.clone()).computed_id()?;
        self.store_and_link_gate(task, gate, attributable.then_some(verdict))
    }
}
