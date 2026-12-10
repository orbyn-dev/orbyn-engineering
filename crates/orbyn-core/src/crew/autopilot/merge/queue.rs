//! The merge queue. A passed task asks to merge; its diff is scored; the mode and the tier decide whether it goes on or waits
//! for a person; and merges happen one at a time. Each candidate is merged (`--no-ff`) onto the branch's tip in a scratch
//! checkout and its required checks run again on that combined state before the branch moves. A merge is a merge commit, so
//! a revert is one `git revert -m 1` and a bisect walks first parents.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::CheckOutcome;
use serde_json::{Value, json};

use super::gitops::{self, Refused, Scratch};
use super::review_window;
use super::risk::{DiffFacts, Risk, areas_of, score};
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::checks::run_line;
use crate::error::{CoreError, Result};
use crate::store::{MergeEntry, MergeRecord, MergeStateMove};

/// Where merges go: a repository and the branch in it.
#[derive(Clone, Debug)]
pub struct MergeTarget {
    pub repo: PathBuf,
    pub branch: String,
    /// The review lanes owed before a merge. `None` is the default by risk (`guard::owed_lanes`: code review for medium and high,
    /// security review as well for high); a person's release stands in for them.
    pub owed: Option<Vec<String>>,
}

/// What came of one entry when the queue was processed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MergeOutcome {
    Merged {
        task_id: String,
        merge_commit: String,
    },
    /// Held back; the queue retries it when it is processed again.
    Blocked { task_id: String, why: String },
    /// Needs a person before anything moves.
    NeedsPerson { task_id: String, why: String },
    /// Not merged, and not retried.
    Rejected { task_id: String, why: String },
}

/// The window a check may run in.
const CHECK_TIME: Duration = Duration::from_secs(15 * 60);

impl Core {
    /// A guarded state write for the lane: true when the entry moved, false when it was no longer in one of the `expected` states
    /// (a person's reject, a recovery) and was left as it is. A lost race never overwrites what the other writer decided.
    pub(super) fn merge_state(
        &self,
        task_id: &str,
        expected: &[&str],
        state: &str,
        note: Option<&str>,
    ) -> Result<bool> {
        match self
            .store
            .set_merge_entry_state(task_id, expected, state, note)?
        {
            MergeStateMove::Moved => Ok(true),
            MergeStateMove::Changed(now) => {
                tracing::info!(task = %task_id, now = %now, wanted = %state, "the merge entry changed under the lane; left as it is");
                Ok(false)
            }
        }
    }

    /// The subject of the merge commit the queue makes for a task. Recovery looks for it on the branch.
    pub(crate) fn merge_subject(task_id: &str) -> String {
        format!(
            "Merge crew task {}",
            task_id.chars().skip(7).take(8).collect::<String>()
        )
    }

    fn merge_key(&self, task_id: &str) -> Vec<String> {
        self.store
            .crew_answer_key(task_id)
            .ok()
            .flatten()
            .map(|key| crate::crew::key_needles(&key))
            .unwrap_or_default()
    }

    /// Appends a merge event to the approval ledger.
    pub(crate) fn merge_event(&self, task_id: &str, kind: &str, body: &Value) {
        let Ok(Some(task)) = self.store.crew_task(task_id) else {
            return;
        };
        let needles = self.merge_key(task_id);
        if let Err(error) = self.autopilot_record(&task, kind, body, &needles) {
            tracing::warn!(%error, "could not write a merge event");
        }
    }

    /// The mode in force for a task's crew and repository.
    pub(crate) fn merge_mode(&self, task_id: &str) -> Result<Mode> {
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
        let run = self
            .store
            .crew_run(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew run {task_id}")))?;
        let project = self.store.thread(&run.lead_thread_id)?.project_id;
        Ok(self.crew_autopilot_mode(&project, &task.crew_id))
    }

    /// Scores a passed task's diff and queues it. Under `off`, or a high-risk diff under `on`, it waits for a person.
    pub async fn crew_queue_merge(
        self: &Arc<Self>,
        task_id: &str,
        target: &MergeTarget,
        now: i64,
    ) -> Result<MergeEntry> {
        self.refuse_unrequested_correction(task_id)?;
        self.refuse_unproven_escape_check(task_id, None)?;
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
        if task.state != "passed" {
            return Err(CoreError::Invalid(
                "only a task that passed can merge".into(),
            ));
        }
        let result = self
            .store
            .crew_results(task_id)?
            .into_iter()
            .rfind(|r| r.state == orbyn_contracts::ResultState::Passed);
        let candidate = result
            .as_ref()
            .and_then(|r| r.commit.as_ref())
            .map(|c| c.as_str().to_owned())
            .ok_or_else(|| CoreError::Invalid("the passed task names no commit to merge".into()))?;
        self.refuse_unproven_escape_check(task_id, Some(&candidate))?;
        // A lowered area whose way back is met returns here or when a merge is recorded (at most one merge late). Never waits for the
        // merge lock: a long check or bisect holds it, and the check is skipped then. No GET does this.
        if let Err(error) = self.area_restore_if_free(task_id, now) {
            tracing::warn!(%error, "could not check the areas for a return");
        }
        let repo = target.repo.clone();
        gitops::rev(&repo, &candidate).await.map_err(|_| {
            CoreError::Invalid("the commit to merge is not in the target repository".into())
        })?;
        let base = self
            .store
            .crew_forge_merge(task_id)?
            .map_or_else(|| target.branch.clone(), |intent| intent.base);
        let (paths, lines) = gitops::diff_facts(&repo, &base, &candidate).await?;
        let engine = self
            .store
            .crew_route_decisions(task_id)?
            .last()
            .map(|d| d.engine.as_str().to_owned())
            .unwrap_or_default();
        let areas = areas_of(&paths);
        let project = self
            .project_of_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew run {task_id}")))?;
        let (by_area, by_engine) = self.merge_rates(&project, &areas, &engine, now)?;
        let recent = self.merge_recent(target, now)?;
        let facts = DiffFacts {
            files: u32::try_from(paths.len()).unwrap_or(u32::MAX),
            lines,
            paths,
            areas: by_area,
            engine: Some((engine.clone(), by_engine)),
            recent,
        };
        let mut scored = score(&facts);
        if self.review_security_requires_high(task_id)? {
            scored.risk = Risk::High;
            scored
                .reasons
                .push("Same engine as author: Security review raises risk to High.".into());
        }
        // The mode the diff runs under: the crew's mode (recorded as the entry's `mode`) lowered by every area it touches.
        let effect = self.merge_effect(task_id, &areas, now)?;
        let mode = effect.ceiling;
        let held = self.merge_holds(task_id, target, &facts.paths).await?;
        let (state, note) = if !held.is_empty() {
            (
                "waiting",
                Some(format!("Held for a person: {}.", held.join("; "))),
            )
        } else if let Some(why) = effect.wait_note(scored.risk) {
            ("waiting", Some(why))
        } else {
            ("queued", None)
        };
        let entry = MergeEntry {
            task_id: task_id.to_owned(),
            crew_id: task.crew_id.clone(),
            repo: repo.to_string_lossy().into_owned(),
            branch: target.branch.clone(),
            candidate,
            state: state.to_owned(),
            risk: scored.risk.name().to_owned(),
            reasons: json!(scored.reasons),
            areas,
            samples: scored.samples.clone(),
            engine,
            files: facts.files,
            lines: facts.lines,
            mode: mode.name().to_owned(),
            note,
            released: false,
            queued_unix: now,
        };
        self.store.add_merge_entry(&entry)?;
        let mut body = json!({ "risk": entry.risk, "reasons": entry.reasons, "mode": entry.mode, "files": facts.files, "lines": facts.lines, "state": state, "not_measured": scored.not_measured, "samples": scored.samples });
        if effect.mode != effect.ceiling {
            body["effective_mode"] = json!(effect.mode.name());
            body["area_modes"] = json!(effect.lines.iter().map(|l| &l.line).collect::<Vec<_>>());
        }
        self.merge_event(task_id, "merge_queued", &body);
        if state == "waiting" {
            self.merge_event(
                task_id,
                "merge_waiting",
                &json!({ "why": entry.note, "risk": entry.risk, "held": held }),
            );
        }
        Ok(entry)
    }

    /// A person lets a waiting merge go. It is reviewed by that act, and its review is closed when it lands.
    pub fn crew_release_merge(&self, task_id: &str) -> Result<()> {
        self.store.release_merge_entry(task_id)
    }

    /// A person turns a waiting merge down.
    pub fn crew_reject_merge(&self, task_id: &str, why: &str) -> Result<()> {
        let entry = self
            .store
            .merge_entry(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("queued merge {task_id}")))?;
        if !matches!(entry.state.as_str(), "waiting" | "queued" | "blocked") {
            return Err(CoreError::Invalid(
                "this merge is no longer in the queue".into(),
            ));
        }
        // A forge intent waiting on a person ends through the same audited resolve as a person's reject, so one whose merge
        // request may still land stays reconcilable. Any other phase keeps its own recovery (merge_requested is already in it).
        match self
            .store
            .crew_forge_merge(task_id)?
            .filter(|intent| intent.phase == crate::store::ForgePhase::NeedsPerson)
        {
            Some(intent) => {
                self.store.resolve_crew_forge_merge(
                    task_id,
                    intent.revision,
                    &crate::store::ForgeResolution::Reject,
                    "core",
                    "queue reject",
                )?;
            }
            None => {
                // The state was read above, but a lane pass may have moved it since: a merge already `merging` is not turned down here.
                if !self.merge_state(
                    task_id,
                    &["waiting", "queued", "blocked"],
                    "rejected",
                    Some(why),
                )? {
                    return Err(CoreError::Invalid(
                        "this merge is no longer in the queue".into(),
                    ));
                }
                self.store.note_crew_forge_entry_rejected(task_id, why)?;
            }
        }
        self.merge_event(
            task_id,
            "merge_rejected",
            &json!({ "why": why, "by": "person", "actor": "local_caller" }),
        );
        Ok(())
    }

    /// Merges what is ready, one at a time and in the order queued.
    pub async fn crew_process_merges(
        self: &Arc<Self>,
        target: &MergeTarget,
        now: i64,
    ) -> Result<Vec<MergeOutcome>> {
        let _one_at_a_time = self.crew_merges.lock().await;
        let (repo, branch) = (
            target.repo.to_string_lossy().into_owned(),
            target.branch.clone(),
        );
        let mut outcomes = Vec::new();
        for entry in self
            .store
            .merge_entries(&repo, &branch, &["queued", "blocked"])?
        {
            // A forge intent must never fall back to a local update-ref after an auth or network failure.
            if self.store.crew_forge_merge(&entry.task_id)?.is_some() {
                continue;
            }
            if let Some(why) = self.merge_blocker(&entry, target, now)? {
                if !self.merge_state(
                    &entry.task_id,
                    &["queued", "blocked"],
                    "blocked",
                    Some(&why),
                )? {
                    continue;
                }
                // A change of reason is news; the same reason on every pass is not.
                if entry.note.as_deref() != Some(why.as_str()) {
                    self.merge_event(
                        &entry.task_id,
                        "merge_waiting",
                        &json!({ "why": why, "blocked": true, "risk": entry.risk }),
                    );
                }
                outcomes.push(MergeOutcome::Blocked {
                    task_id: entry.task_id,
                    why,
                });
                continue;
            }
            // Only a still-open entry starts: one a person rejected since the list was read stays rejected.
            if !self.merge_state(&entry.task_id, &["queued", "blocked"], "merging", None)? {
                continue;
            }
            // Re-read the escape check now `merging` is written: a withdraw either committed before this (blocked here) or sees `merging` and
            // is refused, so a withdrawn check never lands.
            if let Err(error) =
                self.refuse_unproven_escape_check(&entry.task_id, Some(&entry.candidate))
            {
                let why = error.public_message();
                self.merge_state(&entry.task_id, &["merging"], "blocked", Some(&why))?;
                outcomes.push(MergeOutcome::Blocked {
                    task_id: entry.task_id,
                    why,
                });
                continue;
            }
            let outcome = self.integrate(&entry, target, now).await;
            let outcome = match outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    let why = error.public_message();
                    self.merge_state(&entry.task_id, &["merging"], "queued", Some(&why))?;
                    MergeOutcome::Blocked {
                        task_id: entry.task_id.clone(),
                        why,
                    }
                }
            };
            let stop = matches!(outcome, MergeOutcome::NeedsPerson { .. });
            outcomes.push(outcome);
            if stop {
                break;
            }
        }
        Ok(outcomes)
    }

    fn scratch_root(&self) -> PathBuf {
        self.config.data_dir.join("crew-merge")
    }

    /// The commands the merge runs again on the combined state: the task's own command checks, and the repository's.
    pub(super) async fn merge_checks(
        &self,
        task_id: &str,
        repo: &std::path::Path,
        tip: &str,
    ) -> Result<Vec<String>> {
        let mut commands: Vec<String> = self
            .store
            .crew_answer_key(task_id)?
            .map(|key| {
                key.checks
                    .iter()
                    .filter_map(orbyn_contracts::CrewCheck::command)
                    .collect()
            })
            .unwrap_or_default();
        commands.extend(gitops::repo_checks(repo, tip).await?);
        Ok(commands)
    }

    async fn integrate(
        self: &Arc<Self>,
        entry: &MergeEntry,
        target: &MergeTarget,
        now: i64,
    ) -> Result<MergeOutcome> {
        let task_id = entry.task_id.clone();
        if let Some(why) = self.merge_hold_now(entry, target, now).await? {
            self.merge_state(&task_id, &["merging"], "waiting", Some(&why))?;
            self.merge_event(
                &task_id,
                "merge_waiting",
                &json!({ "why": why, "risk": entry.risk }),
            );
            return Ok(MergeOutcome::NeedsPerson { task_id, why });
        }
        let reject = |why: &str, retry: bool| -> Result<MergeOutcome> {
            let state = if retry { "queued" } else { "rejected" };
            if !self.merge_state(&task_id, &["merging"], state, Some(why))? {
                return Ok(MergeOutcome::Blocked {
                    task_id: task_id.clone(),
                    why:
                        "the queue entry changed while it was merging; its state was left as it is"
                            .to_owned(),
                });
            }
            if retry {
                return Ok(MergeOutcome::Blocked {
                    task_id: task_id.clone(),
                    why: why.to_owned(),
                });
            }
            self.merge_event(
                &task_id,
                "merge_rejected",
                &json!({ "why": why, "by": "queue" }),
            );
            Ok(MergeOutcome::Rejected {
                task_id: task_id.clone(),
                why: why.to_owned(),
            })
        };
        if let Some(folder) = gitops::checked_out(&target.repo, &target.branch).await? {
            let why = format!(
                "{} is checked out in {folder}, and the crew never moves a checked-out branch",
                target.branch
            );
            self.merge_state(&task_id, &["merging"], "waiting", Some(&why))?;
            self.merge_event(
                &task_id,
                "merge_waiting",
                &json!({ "why": "the branch is checked out" }),
            );
            return Ok(MergeOutcome::NeedsPerson { task_id, why });
        }
        // A candidate the branch already holds leaves nothing to merge: `git merge` would say "Already up to date", make no commit, and
        // the old tip would be recorded as this task's merge.
        if gitops::already_on(&target.repo, &target.branch, &entry.candidate).await? {
            return reject(
                &format!(
                    "the change is already on {}; nothing to merge",
                    target.branch
                ),
                false,
            );
        }
        let before = gitops::rev(&target.repo, &target.branch).await?;
        let scratch = Scratch::at(&target.repo, &self.scratch_root(), &before).await?;
        let merged = self
            .merge_in_scratch(&scratch, entry, &before, &target.repo)
            .await;
        scratch.finish().await;
        let (merge_commit, ran) = match merged? {
            Ok(done) => done,
            Err(why) => return reject(&why, false),
        };
        // Whatever git did, the commit that moves the branch is a merge of exactly the tip and the candidate.
        if !gitops::is_merge_of(&target.repo, &merge_commit, &before, &entry.candidate)
            .await
            .unwrap_or(false)
        {
            return reject(
                "git did not make a merge of this change; nothing was moved",
                false,
            );
        }
        if gitops::move_branch(&target.repo, &target.branch, &merge_commit, &before)
            .await
            .is_err()
        {
            return reject(
                "the branch moved while this merged; it will be tried again",
                true,
            );
        }
        self.record_merge(entry, &before, &merge_commit, ran, now, None)?;
        Ok(MergeOutcome::Merged {
            task_id,
            merge_commit,
        })
    }

    /// Merges and re-checks in the scratch checkout. The inner error is a reason to reject; the outer is a failure to try.
    async fn merge_in_scratch(
        &self,
        scratch: &Scratch,
        entry: &MergeEntry,
        before: &str,
        repo: &std::path::Path,
    ) -> Result<std::result::Result<(String, u32), String>> {
        let message = Self::merge_subject(&entry.task_id);
        let merge_commit = match gitops::merge(scratch, &entry.candidate, &message).await {
            Ok(commit) => commit,
            Err(Refused::Conflict) => return Ok(Err("it conflicts with the branch".to_owned())),
            Err(Refused::Other(why)) => return Err(CoreError::Git(why)),
        };
        let commands = self.merge_checks(&entry.task_id, repo, before).await?;
        let deadline = Instant::now() + CHECK_TIME * 2;
        let mut ran = 0u32;
        for command in &commands {
            // run_line holds a whole command run; boxed to keep it off this merge chain's stack.
            let result = Box::pin(run_line(command, &scratch.dir, deadline)).await;
            ran += 1;
            if result.outcome != CheckOutcome::Pass {
                return Ok(Err(
                    "a required check failed on the combined state".to_owned()
                ));
            }
        }
        Ok(Ok((merge_commit, ran)))
    }

    pub(super) fn record_merge(
        &self,
        entry: &MergeEntry,
        before: &str,
        merge_commit: &str,
        merge_checks: u32,
        now: i64,
        needs_person: Option<&str>,
    ) -> Result<()> {
        let task_id = &entry.task_id;
        let effective_risk = self.refresh_merge_review_risk(entry)?;
        let results = self.store.crew_results(task_id)?;
        let passed = results
            .iter()
            .rfind(|r| r.state == orbyn_contracts::ResultState::Passed);
        let reviews = self.store.crew_reviews_of(task_id)?;
        let reviewers: Vec<Value> = reviews
            .iter()
            .map(|r| {
                let engine = self.store.crew_route_decisions(&r.task_id).ok().and_then(|d| d.last().map(|d| d.engine.as_str().to_owned()));
                let state = self.store.crew_task(&r.task_id).ok().flatten().map_or_else(String::new, |t| t.state);
                json!({ "lane": r.lane, "round": r.round, "engine": engine, "state": state, "role": r.role })
            })
            .collect();
        let status = self.review_status(task_id).ok();
        let findings = |check: &str| {
            status.as_ref().map_or(0, |s| {
                s["findings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|f| f["check"] == check)
                    .count()
            })
        };
        let fixed = status.as_ref().map_or(0, |s| {
            s["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| f["status"] == "fixed")
                .count()
        });
        let forge = self.store.crew_forge_merge(task_id)?;
        let proof = json!({
            "task_checks": passed.map(|r| r.checks.iter().map(|c| json!({ "check": c.check, "outcome": c.outcome })).collect::<Vec<_>>()),
            "merge_checks_run": merge_checks,
            "reviewers": reviewers,
            "findings": { "confirmed": findings("confirmed"), "unconfirmed": findings("unconfirmed"), "fixed": fixed },
            "cost": passed.map(|r| &r.usage),
            "risk_samples": entry.samples,
            "forge": forge.as_ref().map(|intent| json!({ "pull": intent.pull, "head": intent.candidate, "base": intent.base, "combined": intent.combined, "evidence": intent.evidence })),
        });
        let mut not_verified: Vec<String> = passed
            .map(|r| {
                r.not_verified
                    .iter()
                    .map(|n| n.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        not_verified.push("test coverage of the touched code".to_owned());
        if forge.is_none() {
            not_verified
                .push("a forge or CI run: the checks ran locally on the merged state".to_owned());
        } else if !self.store.crew_evidence(task_id)?.iter().any(|evidence| {
            evidence.command.as_str() == "forge CI receipt"
                && evidence.commit.as_str() == entry.candidate
                && evidence.outcome == CheckOutcome::Pass
                && forge.as_ref().is_some_and(|intent| {
                    intent.evidence.iter().any(|id| id == evidence.id.as_str())
                })
        }) {
            not_verified
                .push("current-head forge CI has no Core receipt for this observed merge".into());
        }
        let risk = effective_risk;
        let record = MergeRecord {
            id: 0,
            task_id: task_id.clone(),
            crew_id: entry.crew_id.clone(),
            repo: entry.repo.clone(),
            branch: entry.branch.clone(),
            before_commit: before.to_owned(),
            merge_commit: merge_commit.to_owned(),
            candidate: entry.candidate.clone(),
            risk: risk.name().to_owned(),
            reasons: self
                .store
                .merge_entry(task_id)?
                .map_or_else(|| entry.reasons.clone(), |e| e.reasons),
            areas: entry.areas.clone(),
            engine: entry.engine.clone(),
            mode: entry.mode.clone(),
            files: entry.files,
            lines: entry.lines,
            proof,
            not_verified: json!(not_verified),
            merged_unix: now,
            due_unix: review_window(risk).map(|w| now + w),
            review_state: "waiting".to_owned(),
            comment: None,
            watch: "unknown".to_owned(),
            reverted_commit: None,
            reverted_reason: None,
            needs_person: needs_person.map(str::to_owned),
        };
        let id = self.store.add_crew_merge(&record)?;
        // Under the merge lock `crew_process_merges` holds. The merge just recorded counts toward a trip and toward the way back.
        let stored = MergeRecord {
            id,
            ..record.clone()
        };
        if let Err(error) = self.area_breaker_after_merge(&stored, now) {
            self.area_breaker_failed(task_id, "merge", None, &error);
        }
        self.capacity_after_merge(&stored, now);
        // A merge a person released was reviewed by that act.
        if entry.released && record.needs_person.is_none() {
            self.store.set_merge_review(task_id, "looks_good", None)?;
        }
        self.merge_event(task_id, "merged", &json!({ "merge": merge_commit, "before": before, "risk": entry.risk, "mode": entry.mode, "due": record.due_unix }));
        Ok(())
    }
}
