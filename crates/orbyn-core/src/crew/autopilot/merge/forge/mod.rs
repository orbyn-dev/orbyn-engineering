//! Forge final writer. The local queue is an explicitly separate compatibility path.

mod process;
mod reconcile;

pub(in crate::crew::autopilot::merge) use reconcile::identity_matches;
pub(super) mod resolve;
pub(super) mod watch;

use std::sync::Arc;

use super::queue::{MergeOutcome, MergeTarget};
use crate::app::Core;
use crate::crew::goal_delivery::GoalGrant;
use crate::error::{CoreError, Result};
use crate::source_control::forge::crew::{CrewRepository, crew_base};
use crate::source_control::git::{git, text};
use crate::store::{ForgeMerge, ForgePhase, MergeEntry};

/// Who asked for a forge lane pass, in the ledger's own words.
#[derive(Clone, Copy)]
pub(super) enum ForgeActor {
    /// A lead's merge tool, scoped to its crew.
    Lead,
    /// The local HTTP caller of the service: no proof of who.
    LocalCaller,
}

impl ForgeActor {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::LocalCaller => "local_caller",
        }
    }
}

pub(super) fn blocked(task: &str, why: &str) -> MergeOutcome {
    MergeOutcome::Blocked {
        task_id: task.into(),
        why: why.into(),
    }
}

// ForgeMerge.source is immutable across retries, person resolution and startup recovery.
// Ordinary task IDs cannot contain a slash. This namespace belongs only to the interactive
// goal path. Its durable intent alone never authorizes a write by a later queue drain.
pub(super) fn goal_owned(intent: &ForgeMerge) -> bool {
    intent.source.starts_with("crew/goals/")
}

pub(super) fn check_owner(intent: &ForgeMerge, grant: Option<&GoalGrant<'_>>) -> Result<()> {
    let allowed = match grant {
        Some(grant) => {
            intent.source == grant.source(&intent.task_id) && intent.candidate == grant.head
        }
        None => !goal_owned(intent),
    };
    if !allowed {
        return Err(CoreError::Invalid(
            "This forge intent belongs to another delivery request.".into(),
        ));
    }
    Ok(())
}

impl Core {
    /// The target is resolved from the caller's project, never from an agent-supplied path.
    pub async fn crew_queue_forge_merge(
        self: &Arc<Self>,
        task_id: &str,
        target: &MergeTarget,
        now: i64,
    ) -> Result<MergeEntry> {
        self.queue_forge_intent(task_id, target, now, None).await
    }

    pub(in crate::crew) async fn queue_forge_intent(
        self: &Arc<Self>,
        task_id: &str,
        target: &MergeTarget,
        now: i64,
        grant: Option<&GoalGrant<'_>>,
    ) -> Result<MergeEntry> {
        self.crew_preview_only()?;
        self.refuse_unrequested_correction(task_id)?;
        self.refuse_unproven_escape_check(task_id, None)?;
        if self.config.crew_merge_required_checks.is_empty() {
            return Err(CoreError::Invalid(
                "the person must configure the forge's required CI names before queueing".into(),
            ));
        }
        let _serial = self.crew_merges.lock().await;
        if grant.is_none() && self.store.crew_goal_subject(task_id)?.is_some() {
            return Err(CoreError::Invalid(
                "A goal task must be delivered from its live goal.".into(),
            ));
        }
        if let Some(intent) = self.store.crew_forge_merge(task_id)? {
            check_owner(&intent, grant)?;
            if intent.repo != target.repo.to_string_lossy().as_ref()
                || intent.branch != target.branch
            {
                return Err(CoreError::Invalid("the queued forge target differs".into()));
            }
            if let Some(entry) = self.store.merge_entry(task_id)? {
                return Ok(entry);
            }
            let correction = self
                .store
                .crew_correction_for_task(task_id)?
                .ok_or_else(|| {
                    CoreError::Invalid(
                        "forge intent has no queue entry; a person must reconcile it".into(),
                    )
                })?;
            let remote = text(&git(&target.repo, &["remote", "get-url", "origin"]).await?);
            let selected = CrewRepository::for_checkout(&target.repo, &remote).await?;
            let candidate = self
                .store
                .crew_results(task_id)?
                .into_iter()
                .rfind(|result| result.state == orbyn_contracts::ResultState::Passed)
                .and_then(|result| result.commit)
                .map(|commit| commit.as_str().to_owned());
            if intent.phase != ForgePhase::Prepared
                || correction.remote != remote
                || correction.repo != intent.repo
                || correction.branch != intent.branch
                || correction.base != intent.base
                || correction.candidate != intent.candidate
                || candidate.as_deref() != Some(intent.candidate.as_str())
                || crew_base(&selected, &target.repo, &target.branch).await? != intent.base
            {
                return Err(CoreError::Invalid(
                    "the interrupted corrective admission no longer matches its pinned target"
                        .into(),
                ));
            }
            self.correction_review_thread(
                &self.store.thread(
                    &self
                        .store
                        .crew_run(task_id)?
                        .ok_or_else(|| CoreError::NotFound("corrective run".into()))?
                        .lead_thread_id,
                )?,
                task_id,
            )
            .await
            .map_err(|error| CoreError::Invalid(error.message))?;
            return self.crew_queue_merge(task_id, target, now).await;
        }
        let remote = text(&git(&target.repo, &["remote", "get-url", "origin"]).await?);
        let selected = CrewRepository::for_checkout(&target.repo, &remote).await?;
        let base = crew_base(&selected, &target.repo, &target.branch).await?;
        if let Some(correction) = self.store.crew_correction_for_task(task_id)? {
            if correction.repo != target.repo.to_string_lossy()
                || correction.remote != remote
                || correction.branch != target.branch
                || correction.base != base
            {
                return Err(CoreError::Invalid(
                    "the corrective target moved; a person must reconcile the pinned task".into(),
                ));
            }
            self.correction_review_thread(
                &self.store.thread(
                    &self
                        .store
                        .crew_run(task_id)?
                        .ok_or_else(|| CoreError::NotFound("corrective run".into()))?
                        .lead_thread_id,
                )?,
                task_id,
            )
            .await
            .map_err(|error| CoreError::Invalid(error.message))?;
        }
        let result = self
            .store
            .crew_results(task_id)?
            .into_iter()
            .rfind(|r| r.state == orbyn_contracts::ResultState::Passed)
            .ok_or_else(|| CoreError::Invalid("the task has no passed result".into()))?;
        let candidate = result
            .commit
            .ok_or_else(|| CoreError::Invalid("the result names no commit".into()))?
            .as_str()
            .to_owned();
        // Fetch an object only: never update the person's branch or checkout.
        git(&target.repo, &["fetch", "--no-tags", &remote, &base]).await?;
        let intent = ForgeMerge {
            task_id: task_id.into(),
            repo: target.repo.to_string_lossy().into_owned(),
            remote,
            branch: target.branch.clone(),
            source: grant.map_or_else(
                || format!("crew/{}", task_id.replace(':', "-")),
                |g| g.source(task_id),
            ),
            candidate,
            base,
            combined: None,
            pull: None,
            phase: ForgePhase::Prepared,
            merge_commit: None,
            evidence: Vec::new(),
            note: None,
            merge_sent: false,
            pull_url: None,
            revision: 0,
        };
        // The intent pins the trusted base used by the normal holds and risk computation.
        check_owner(&intent, grant)?;
        if let Some(grant) = grant {
            grant.check().await?;
        }
        self.store.add_crew_forge_merge(&intent)?;
        self.crew_queue_merge(task_id, target, now).await
    }

    /// Reconciles intent on every call. A previously requested effect is read, never blindly repeated.
    pub async fn crew_process_forge_merges(
        self: &Arc<Self>,
        target: &MergeTarget,
        now: i64,
    ) -> Result<Vec<MergeOutcome>> {
        self.process_forge_merges_for(target, None, now).await
    }

    pub(in crate::crew) async fn process_forge_merges_for(
        self: &Arc<Self>,
        target: &MergeTarget,
        crew_id: Option<&str>,
        now: i64,
    ) -> Result<Vec<MergeOutcome>> {
        let actor = if crew_id.is_some() {
            ForgeActor::Lead
        } else {
            ForgeActor::LocalCaller
        };
        let outcomes = self.process_forge_lane(target, crew_id, actor, now).await?;
        // Holds the whole watch and correction chain; boxed to keep it off this process's stack.
        Box::pin(self.crew_watch_forge_main(target, crew_id, now)).await?;
        Ok(outcomes)
    }

    pub(super) async fn process_forge_lane(
        self: &Arc<Self>,
        target: &MergeTarget,
        crew_id: Option<&str>,
        actor: ForgeActor,
        now: i64,
    ) -> Result<Vec<MergeOutcome>> {
        self.crew_preview_only()?;
        let actor = actor.as_str();
        let mut outcomes = Vec::new();
        {
            let _serial = self.crew_merges.lock().await;
            let entries = self.store.merge_entries(
                &target.repo.to_string_lossy(),
                &target.branch,
                &["queued", "blocked", "merging", "waiting"],
            )?;
            for entry in entries {
                let Some(mut intent) = self.store.crew_forge_merge(&entry.task_id)? else {
                    continue;
                };
                if goal_owned(&intent) || self.store.crew_goal_subject(&entry.task_id)?.is_some() {
                    // The interactive drain is the sole writer. Even the owning lead's
                    // ordinary queue must continue past a paused or abandoned goal.
                    continue;
                }
                // Ordering rule: merges are ordered per repository, and a published or uncertain entry keeps the lane. An intent in
                // `needs_person` is different: it is not progressing, each entry pins its own base and is checked against the
                // forge's base, so no later entry depends on it, and a later merge only moves the base, which that intent would have
                // to rebuild on anyway. It waits for a person and the lane goes on past it, whichever crew owns it. What this does
                // not promise: an intent that reached `needs_person` after a merge request (`merge_sent`) may still have that
                // request on the forge; it is never sent again, and its PR is read below and recorded if it merged. A scoped lead
                // reads only its own crew's entries; another crew's is skipped without a forge read.
                if intent.phase == ForgePhase::NeedsPerson {
                    let own = crew_id.is_none_or(|crew| entry.crew_id == crew);
                    let waiting = MergeOutcome::NeedsPerson {
                        task_id: entry.task_id.clone(),
                        why: intent
                            .note
                            .clone()
                            .unwrap_or_else(|| "reconcile the forge intent".into()),
                    };
                    if !own {
                        outcomes.push(waiting);
                        continue;
                    }
                    match self
                        .settle_hand_merged(&entry, &mut intent, "core", "lane reconcile", now)
                        .await
                    {
                        Ok(Some(outcome)) => outcomes.push(outcome),
                        Ok(None) => outcomes.push(waiting),
                        Err(error) => {
                            tracing::warn!(task = %entry.task_id, %error, "a forge intent waiting on a person could not be settled; the lane goes on");
                            // The forge's merge may already be saved: say what is true, recovery finishes it.
                            let merged = self
                                .store
                                .crew_forge_merge(&entry.task_id)
                                .ok()
                                .flatten()
                                .is_some_and(|saved| saved.phase == ForgePhase::Merged);
                            outcomes.push(if merged {
                                blocked(
                                    &entry.task_id,
                                    &format!("the forge merged it; recording the merge failed and is retried: {}", error.public_message()),
                                )
                            } else {
                                waiting
                            });
                        }
                    }
                    continue;
                }
                // The repository lane outlives one caller/turn. A scoped lead cannot overtake another
                // crew's earlier intent, especially an effect whose remote result is still unknown.
                if crew_id.is_some_and(|crew| entry.crew_id != crew) {
                    outcomes.push(blocked(
                        &entry.task_id,
                        "an earlier intent from another crew owns this repository's merge lane",
                    ));
                    break;
                }
                let outcome = self
                    .process_forge_entry(&entry, target, &mut intent, actor, now, None)
                    .await?;
                let landed = matches!(outcome, MergeOutcome::Merged { .. });
                outcomes.push(outcome);
                // A published/uncertain first entry owns the lane; later candidates cannot overtake it.
                if !landed {
                    break;
                }
            }
            // A rejected intent whose merge request may still land is read for its PR, once per pass.
            self.reconcile_rejected_requests(Some(target), crew_id, now, &mut outcomes)
                .await;
        }
        Ok(outcomes)
    }

    /// A goal has authority for one task only. Respect the normal repository FIFO without
    /// processing siblings, reconciling unrelated effects, or starting a separate watcher.
    pub(in crate::crew) async fn process_goal_forge_entry(
        self: &Arc<Self>,
        target: &MergeTarget,
        task: &str,
        crew: &str,
        grant: &GoalGrant<'_>,
    ) -> Result<MergeOutcome> {
        let head = grant.head;
        self.crew_preview_only()?;
        let _serial = self.crew_merges.lock().await;
        for entry in self.store.merge_entries(
            &target.repo.to_string_lossy(),
            &target.branch,
            &["queued", "blocked", "merging", "waiting"],
        )? {
            let Some(mut intent) = self.store.crew_forge_merge(&entry.task_id)? else {
                continue;
            };
            if entry.task_id != task {
                if goal_owned(&intent)
                    || intent.phase == ForgePhase::NeedsPerson
                    || self.store.crew_goal_subject(&entry.task_id)?.is_some()
                {
                    continue;
                }
                return Ok(blocked(
                    task,
                    "An earlier intent owns the repository merge lane.",
                ));
            }
            if entry.crew_id != crew || entry.candidate != head || intent.candidate != head {
                return Err(CoreError::Invalid(
                    "The queued task or reviewed revision changed.".into(),
                ));
            }
            if intent.phase == ForgePhase::NeedsPerson {
                return Ok(MergeOutcome::NeedsPerson {
                    task_id: task.into(),
                    why: "Reconcile the forge intent before continuing.".into(),
                });
            }
            check_owner(&intent, Some(grant))?;
            grant.check().await?;
            return self
                .process_forge_entry(
                    &entry,
                    target,
                    &mut intent,
                    ForgeActor::Lead.as_str(),
                    crate::util::unix_now(),
                    Some(grant),
                )
                .await;
        }
        Err(CoreError::Invalid(
            "No live merge entry for this goal.".into(),
        ))
    }
}
