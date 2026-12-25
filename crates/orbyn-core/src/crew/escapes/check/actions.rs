use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::EscapeCheckState;
use serde_json::Value;

use super::super::check_brief::drafts;
use super::super::check_paths;
use super::{Starting, TEXT_MAX, answer, commit_of, crew_error, driving, is_hex};
use crate::app::Core;
use crate::crew::background::text;
use crate::crew::refuse_secret;
use crate::crew::start::{Launch, Links};
use crate::error::{CoreError, Result};
use crate::store::{CheckFinish, CheckProposal, EscapeRecord};
use crate::util::unix_now;

impl Core {
    /// `POST /api/crew/escapes/{id}/check`: a person proposes a check for a confirmed escape. A proposal only: no task, no worker, no
    /// repository change. The fix commit is the one the body names, else the revert or fix the escape recorded; an escape with
    /// neither needs the person to name one.
    pub async fn crew_escape_check_propose(
        &self,
        id: &str,
        body: &wire::EscapeCheckPropose,
    ) -> Result<wire::EscapeCheckAnswer> {
        self.escape_scope(&body.project, id)?;
        let path = body.path.trim();
        if let Some(why) = check_paths::refusal(path) {
            return Err(CoreError::Invalid(why.into()));
        }
        refuse_secret(
            &serde_json::json!({ "path": path, "asserts": body.asserts, "run": body.run }),
        )
        .map_err(crew_error)?;
        let asserts = text("asserts", &body.asserts, TEXT_MAX)?;
        let run = text("run", &body.run, TEXT_MAX)?;
        let escape = self.check_escape(&body.project, id)?;
        // A view that is not the escape's is stale before anything is read from git. (A repeat of a standing proposal is the store's to
        // answer: it changes nothing whatever was seen.)
        let held = self.store.crew_escape_check(id)?;
        if held
            .as_ref()
            .is_none_or(|c| c.state != EscapeCheckState::Proposed)
            && (escape.state, escape.gap, held.map(|c| c.state))
                != (body.seen.state, body.seen.gap, body.seen.check)
        {
            return Err(CoreError::Stale(
                "This check changed since you looked. Reload it and choose again.".into(),
            ));
        }
        let merge = self
            .store
            .crew_merge(&escape.merge_task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        let repo = PathBuf::from(self.store.project(&body.project)?.path);
        let escaped = commit_of(&repo, &merge.merge_commit).await.ok_or_else(|| {
            CoreError::Invalid("The merge that escaped is not in this project's repository.".into())
        })?;
        let wanted = match body.fix_commit.as_deref().map(str::trim) {
            Some(commit) if !commit.is_empty() => commit.to_owned(),
            _ => self.recorded_fix(&escape, merge.reverted_commit.as_deref())?,
        };
        let fix = commit_of(&repo, &wanted).await.ok_or_else(|| {
            CoreError::Invalid(
                "The commit the check must pass on is not in this project's repository. Name the revert or fix commit.".into(),
            )
        })?;
        if fix == escaped {
            return Err(CoreError::Invalid(
                "The fix commit is the merge that escaped. Name the revert or fix commit.".into(),
            ));
        }
        let (escape, check) = self.store.propose_escape_check(
            &body.project,
            id,
            &body.seen,
            &CheckProposal {
                path,
                asserts: &asserts,
                run: &run,
                fix_commit: &fix,
            },
            unix_now(),
        )?;
        Ok(answer(&escape, &check))
    }

    /// The revert or fix commit the escape recorded: the merge's own revert, else the commit its detection named.
    fn recorded_fix(&self, escape: &EscapeRecord, reverted: Option<&str>) -> Result<String> {
        if let Some(commit) = reverted.filter(|c| is_hex(c, 7)) {
            return Ok(commit.to_owned());
        }
        for event in self
            .store
            .crew_escape_events(&escape.id, crate::store::EVENTS_PER_ESCAPE_MAX)?
        {
            if event.kind != wire::EscapeEventKind::Detected {
                continue;
            }
            if let Some(commit) = event
                .cause
                .strip_prefix("revert:")
                .or_else(|| event.cause.strip_prefix("follow_up_fix:"))
                .filter(|c| is_hex(c, 7))
            {
                return Ok(commit.to_owned());
            }
        }
        Err(CoreError::Invalid(
            "This escape recorded no revert or fix commit. Name the commit the check must pass on."
                .into(),
        ))
    }

    /// `POST /api/crew/escapes/{id}/check/accept`: the only route that starts a worker. The audit row and `writing` are written first;
    /// the worker is started after. If the start is refused before any task exists, the check goes back to `proposed` and the person
    /// sees the reason; if a task exists and cannot run, the check is `failed` with the reason. A check withdrawn between the audit row
    /// and the start gets no worker, and one withdrawn just after has its task cancelled.
    pub async fn crew_escape_check_accept(
        self: &Arc<Self>,
        id: &str,
        body: &wire::EscapeCheckAct,
    ) -> Result<wire::EscapeCheckAnswer> {
        self.escape_scope(&body.project, id)?;
        let escape = self.check_escape(&body.project, id)?;
        let check = self.check_of(id)?;
        if check.state == EscapeCheckState::Writing {
            return Ok(answer(&escape, &check));
        }
        let _starting = Starting::new(id);
        let merge = self
            .store
            .crew_merge(&escape.merge_task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !is_hex(&merge.merge_commit, 40) {
            return Err(CoreError::Invalid(
                "The merge that escaped has no full commit id, so no check can be proven for it."
                    .into(),
            ));
        }
        let thread = self
            .store
            .crew_run(&escape.merge_task_id)?
            .and_then(|run| self.store.thread(&run.lead_thread_id).ok())
            .filter(|thread| thread.project_id == body.project)
            .ok_or_else(|| {
                CoreError::Invalid(
                    "The lead of this merge is gone, so no check can be written for it.".into(),
                )
            })?;
        let stamper = self
            .review_stamper(&thread, &thread.engine)
            .map_err(crew_error)?;
        let (brief_draft, key_draft) = drafts(
            &escape,
            &check,
            &merge.merge_commit,
            self.store.crew_escape_check_round(id)?,
        );
        let brief = stamper.brief(&brief_draft).map_err(crew_error)?;
        let key = stamper
            .answer_key(&key_draft, &brief.id)
            .map_err(crew_error)?;
        let task_id = brief.id.as_str().to_owned();
        let proposal = CheckProposal {
            path: &check.path,
            asserts: &check.asserts,
            run: &check.run,
            fix_commit: &check.fix_commit,
        };
        let (escape, check, started) = self.store.accept_escape_check(
            &body.project,
            id,
            &body.seen,
            &proposal,
            &task_id,
            unix_now(),
        )?;
        if !started {
            return Ok(answer(&escape, &check));
        }
        // Withdrawn after the audit row and before the start: no worker.
        let current = self.check_of(id)?;
        if current.state != EscapeCheckState::Writing
            || current.task_id.as_deref() != Some(task_id.as_str())
        {
            return Ok(answer(&escape, &current));
        }
        let launched = self
            .launch_crew_task(Launch {
                lead: &thread,
                now: stamper.now.clone(),
                brief,
                key,
                role: None,
                lane: None,
                lane_keeps_lead: false,
                author_engine: None,
                prefix: "worker",
                prompt: None,
                links: Links {
                    correction_subject: None,
                    review: None,
                    fix: None,
                    crew_started: true,
                    trigger: Some(crate::crew::capacity::PausedTrigger {
                        kind: crate::crew::capacity::PausedKind::EscapeCheck,
                        key: id.to_owned(),
                    }),
                    protocol: crate::crew::start::ProtocolLaunch::Router,
                },
            })
            .await;
        let now = unix_now();
        let failed = |note: String| {
            self.store.finish_escape_check(
                id,
                &task_id,
                &CheckFinish::Failed { proof: None, note },
                now,
            )
        };
        match launched {
            Ok(started) if started["routed"] == Value::Bool(true) => {
                // Withdrawn while the task was starting: it is stopped, not left running.
                if self.check_of(id)?.state == EscapeCheckState::Withdrawn {
                    self.cancel_check_task(&task_id).await?;
                }
            }
            Ok(refused) => {
                let why = refused["refusal"]["message"]
                    .as_str()
                    .unwrap_or("No engine could take the task.");
                failed(format!("The worker was not started: {why}"))?;
            }
            Err(error) if self.store.crew_task(&task_id)?.is_some() => {
                failed(format!("The worker was not started: {}", error.message))?;
            }
            Err(error) => {
                self.store.unwind_escape_check_accept(
                    &body.project,
                    id,
                    &task_id,
                    &error.message,
                    now,
                )?;
                return Err(crew_error(error));
            }
        }
        self.check_answer(&body.project, id)
    }

    /// `POST /api/crew/escapes/{id}/check/retry`: a failed check goes back to `proposed`. It starts nothing; only accept does.
    pub fn crew_escape_check_retry(
        &self,
        id: &str,
        body: &wire::EscapeCheckAct,
    ) -> Result<wire::EscapeCheckAnswer> {
        self.escape_scope(&body.project, id)?;
        self.check_escape(&body.project, id)?;
        let (escape, check) =
            self.store
                .retry_escape_check(&body.project, id, &body.seen, unix_now())?;
        Ok(answer(&escape, &check))
    }

    /// `POST /api/crew/escapes/{id}/check/approve`: on a machine that cannot restrict the proof, a person approves exactly the change
    /// the core read (its commit and the hash over its paths and bytes). The audit row is written first; then the proof runs. An
    /// approval of anything else is `stale`.
    pub async fn crew_escape_check_approve(
        self: &Arc<Self>,
        id: &str,
        body: &wire::EscapeCheckApprove,
    ) -> Result<wire::EscapeCheckAnswer> {
        self.escape_scope(&body.project, id)?;
        self.check_escape(&body.project, id)?;
        if !is_hex(&body.commit, 40)
            || body.diff_hash.len() != 64
            || !body.diff_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(CoreError::Invalid(
                "The approval names a full commit id and the change's hash.".into(),
            ));
        }
        let (escape, check, wrote) = self.store.approve_escape_check(
            &body.project,
            id,
            &body.seen,
            &body.commit,
            &body.diff_hash,
            unix_now(),
        )?;
        if wrote {
            self.spawn_escape_check_drive(id);
        }
        Ok(answer(&escape, &check))
    }

    /// `POST /api/crew/escapes/{id}/check/withdraw`: a person withdraws a check that is not merged. A worker still writing it is
    /// cancelled (an ended or missing task is not an error), a proof still running is stopped, and a queued merge of it is turned
    /// down, all after the audit row and the state are written.
    pub async fn crew_escape_check_withdraw(
        self: &Arc<Self>,
        id: &str,
        body: &wire::EscapeCheckAct,
    ) -> Result<wire::EscapeCheckAnswer> {
        self.escape_scope(&body.project, id)?;
        self.check_escape(&body.project, id)?;
        let (escape, check, was) =
            self.store
                .withdraw_escape_check(&body.project, id, &body.seen, unix_now())?;
        if let Some(entry) = driving().lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            entry.token.cancel();
        }
        let mut check = check;
        if let (Some(task), Some(was)) = (&check.task_id, was) {
            match was {
                EscapeCheckState::Writing => self.cancel_check_task(task).await?,
                EscapeCheckState::Proven => {
                    // The check is withdrawn already: whatever the queue says now must not turn that into an error.
                    let note = match self.store.merge_entry(task) {
                        Ok(Some(entry))
                            if matches!(entry.state.as_str(), "waiting" | "queued" | "blocked") =>
                        {
                            self.crew_reject_merge(task, "The check is no longer proven for this task.")
                                .err()
                                .map(|_| "The queued merge could not be turned down; the tick will retry.")
                        }
                        Ok(Some(entry)) => Some(if entry.state == "merged" {
                            "Already merged: the merge could not be stopped."
                        } else {
                            "Already out of the queue: nothing to stop."
                        }),
                        Ok(None) => None,
                        Err(_) => Some("The queue could not be read; the tick will turn the merge down."),
                    };
                    if let Some(note) = note {
                        let _ = self.store.note_escape_check(id, task, note, unix_now());
                        if let Ok(Some(fresh)) = self.store.crew_escape_check(id) {
                            check = fresh;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(answer(&escape, &check))
    }

    /// Cancels the task of a withdrawn check. A task that is missing or already over is nothing to cancel.
    pub(super) async fn cancel_check_task(self: &Arc<Self>, task_id: &str) -> Result<()> {
        let over = |core: &Self| -> Result<bool> {
            Ok(core
                .store
                .crew_task(task_id)?
                .is_none_or(|task| crate::crew::lifecycle::is_final(&task.state)))
        };
        if over(self)? {
            return Ok(());
        }
        match self
            .crew_cancel_task(
                task_id,
                Some("The check is no longer proven for this task."),
                "user",
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(error) if over(self)? => {
                tracing::debug!(%error, "a withdrawn check's task had already ended");
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}
