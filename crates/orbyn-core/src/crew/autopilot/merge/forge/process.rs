use std::sync::Arc;

use orbyn_contracts::{CheckOutcome, MergePull};
use serde_json::json;

use super::super::gitops::Scratch;
use super::super::queue::{MergeOutcome, MergeTarget};
use super::reconcile::identity_matches;
use super::{blocked, check_owner};
use crate::app::Core;
use crate::crew::checks::Ran;
use crate::crew::goal_delivery::GoalGrant;
use crate::error::{CoreError, Result};
use crate::source_control::forge::crew::{
    CrewCheckState, CrewRepository, crew_base, crew_ci_green, crew_pull,
};
use crate::source_control::{
    forge,
    git::{git, text},
};
use crate::store::{ForgeMerge, ForgePhase, MergeEntry, OPEN_MERGE_STATES};

impl Core {
    pub(super) async fn process_forge_entry(
        self: &Arc<Self>,
        entry: &MergeEntry,
        target: &MergeTarget,
        intent: &mut ForgeMerge,
        actor: &str,
        now: i64,
        grant: Option<&GoalGrant<'_>>,
    ) -> Result<MergeOutcome> {
        check_owner(intent, grant)?;
        let task = entry.task_id.as_str();
        let actual_remote = text(&git(&target.repo, &["remote", "get-url", "origin"]).await?);
        if intent.repo != target.repo.to_string_lossy().as_ref()
            || intent.branch != target.branch
            || intent.remote != actual_remote
            || intent.candidate != entry.candidate
        {
            return self.forge_needs_person(intent, "the forge target or candidate changed");
        }
        let selected =
            CrewRepository::for_checkout(std::path::Path::new(&intent.repo), &intent.remote)
                .await?;
        if let Some(outcome) = self
            .reconcile_forge_intent(entry, target, intent, now)
            .await?
        {
            return Ok(outcome);
        }
        // A `needs_person` intent never reaches here: the lane skips it and a person's answer is the only way out.
        if intent.phase == ForgePhase::NeedsPerson {
            return Ok(MergeOutcome::NeedsPerson {
                task_id: task.into(),
                why: intent
                    .note
                    .clone()
                    .unwrap_or_else(|| "reconcile the forge intent".into()),
            });
        }
        // No person release can stand in for actual current-head CI.
        if self.config.crew_merge_required_checks.is_empty() {
            return Ok(blocked(task, "required forge CI policy is not configured"));
        }
        if let Some(why) = self.forge_review_precondition(entry, target).await? {
            return Ok(blocked(task, &why));
        }
        if let Some(why) = self.merge_blocker(entry, target, now)? {
            return Ok(blocked(task, &why));
        }
        let pinned = MergeTarget {
            repo: target.repo.clone(),
            branch: intent.base.clone(),
            owed: target.owed.clone(),
        };
        if let Some(why) = self.merge_hold_now(entry, &pinned, now).await? {
            return Ok(blocked(task, &why));
        }
        if crew_base(&selected, &target.repo, &intent.branch).await? != intent.base {
            return self.forge_needs_person(intent, "the target base moved; combined-state evidence must be rebuilt under a new reviewed task");
        }
        if intent.phase == ForgePhase::Prepared {
            // Checked again right before the first forge write: a correction needs a person's Revert answer.
            if let Err(error) = self.refuse_unrequested_correction(task) {
                return Ok(blocked(task, &error.public_message()));
            }
            let scratch = Scratch::at(
                &target.repo,
                &self.config.data_dir.join("crew-merge"),
                &intent.base,
            )
            .await?;
            let checked = self
                .check_forge_combination(&scratch, entry, intent, now)
                .await;
            scratch.finish().await;
            match checked {
                Ok(()) => {}
                // A failed combined-state check is a verdict, not a fault: stop here so the slow checks
                // do not run again on every call. A person or a new reviewed task decides what next.
                Err(CoreError::Invalid(why)) => return self.forge_needs_person(intent, &why),
                Err(error) => return Err(error),
            }
            // Durable before either effect. An interruption here is reconciled, not retried.
            if let Some(grant) = grant {
                grant.check().await?;
            }
            intent.phase = ForgePhase::Publishing;
            self.store.save_crew_forge_merge(intent)?;
            self.merge_event(task, "merge_queued", &json!({"forge_publish_requested": true, "actor": actor, "head": intent.candidate, "base": intent.base}));
            if text(&git(&target.repo, &["remote", "get-url", "origin"]).await?) != intent.remote {
                return self.forge_needs_person(intent, "origin changed before publication");
            }
            if let Some(grant) = grant {
                grant.check().await?;
            }
            git(
                &target.repo,
                &[
                    "push",
                    &intent.remote,
                    &format!("{}:refs/heads/{}", intent.candidate, intent.source),
                ],
            )
            .await?;
            let (title, body) = self.forge_pull_text(task)?;
            if let Some(grant) = grant {
                grant.check().await?;
            }
            let url = forge::create_pull_in(
                selected.forge,
                &target.repo,
                &intent.source,
                &title,
                &body,
                Some(&intent.branch),
                &selected.selector(),
            )
            .await?;
            intent.pull = Some(forge::number_from_url(&url).ok_or_else(|| {
                CoreError::Invalid(
                    "the forge did not return a PR number; reconcile publication".into(),
                )
            })?);
            // The forge's own address, kept beside the number so the Run page can link it. A url that is not a plain
            // web address is dropped, never an error: the pull request exists and the number is what the pipeline needs.
            intent.pull_url = crate::store::usable_pull_url(&url);
            intent.phase = ForgePhase::AwaitingCi;
            self.store.save_crew_forge_merge(intent)?;
        }
        let number = intent
            .pull
            .ok_or_else(|| CoreError::Invalid("forge intent lacks a PR".into()))?;
        let receipt = crew_pull(&selected, &target.repo, number).await?;
        if !identity_matches(intent, &receipt) {
            return self.forge_needs_person(intent, "the PR identity or head changed");
        }
        if !crew_ci_green(
            &receipt,
            &self.config.crew_merge_required_checks,
            &intent.candidate,
            &intent.base,
        ) {
            if let Some(grant) = grant
                && receipt.state == "open"
                && receipt.base == intent.base
                && self
                    .config
                    .crew_merge_required_checks
                    .iter()
                    .all(|name| receipt.checks.iter().any(|c| &c.name == name))
                && receipt
                    .checks
                    .iter()
                    .any(|c| c.state == CrewCheckState::Pending)
                && receipt.checks.iter().all(|c| {
                    c.head == intent.candidate
                        && match c.state {
                            CrewCheckState::Success | CrewCheckState::Pending => true,
                            CrewCheckState::Neutral => {
                                !self.config.crew_merge_required_checks.contains(&c.name)
                            }
                            CrewCheckState::Failed => false,
                        }
                })
            {
                grant.note_pending_ci();
            }
            return Ok(blocked(
                task,
                "every configured current-head CI check must succeed on the pinned base",
            ));
        }
        // Re-read holds and CI immediately before the final writer, after potentially long scratch checks.
        if let Some(why) = self.merge_blocker(entry, target, now)? {
            return Ok(blocked(task, &why));
        }
        if let Some(why) = self.merge_hold_now(entry, &pinned, now).await? {
            return Ok(blocked(task, &why));
        }
        if let Some(why) = self.forge_review_precondition(entry, target).await? {
            return Ok(blocked(task, &why));
        }
        let fresh = crew_pull(&selected, &target.repo, number).await?;
        if !identity_matches(intent, &fresh)
            || !crew_ci_green(
                &fresh,
                &self.config.crew_merge_required_checks,
                &intent.candidate,
                &intent.base,
            )
        {
            return Ok(blocked(task, "PR head, base or CI changed before merge"));
        }
        if text(&git(&target.repo, &["remote", "get-url", "origin"]).await?) != intent.remote {
            return self.forge_needs_person(intent, "origin changed before merge");
        }
        let ran = Ran {
            outcome: CheckOutcome::Pass,
            exit_code: None,
            command: "forge CI receipt".into(),
            log: serde_json::to_string(&fresh)?,
            duration_ms: 0,
            reason: None,
            names: Vec::new(),
            page: None,
            artifacts: Vec::new(),
        };
        let id = self.merge_evidence(task, &intent.candidate, intent.evidence.len(), &ran, now)?;
        intent.evidence.push(id);
        let combined = intent
            .combined
            .as_deref()
            .ok_or_else(|| CoreError::Invalid("combined evidence missing".into()))?;
        self.merge_gate_from_evidence(task, &intent.evidence, combined, &intent.candidate, now)?;
        if let Some(grant) = grant {
            grant.check().await?;
        }
        intent.phase = ForgePhase::MergeRequested;
        self.store.save_crew_forge_merge(intent)?;
        // Re-read the escape check with the request saved: a withdraw either committed before this or sees the saved phase and is
        // refused, so a withdrawn check never lands. `merge_requested` has no way back to `awaiting_ci`, so the intent goes to
        // `needs_person` (nothing was sent to the forge) and the entry is blocked; this answers Blocked, never an error.
        if let Err(error) = self.refuse_unproven_escape_check(task, Some(&intent.candidate)) {
            let why = error.public_message();
            intent.phase = ForgePhase::NeedsPerson;
            intent.note = Some(why.clone());
            self.store.save_crew_forge_merge(intent)?;
            // The entry is only blocked while it is open; a person's reject is left as it is.
            self.merge_state(&intent.task_id, &OPEN_MERGE_STATES, "blocked", Some(&why))?;
            return Ok(blocked(task, &why));
        }
        // Durable before the request: from here on a merge request may be on the forge, so a person can never retry it, and a
        // reject stays reconcilable. A request that was never sent (the check above) leaves this false.
        if let Some(grant) = grant {
            grant.check().await?;
        }
        intent.merge_sent = true;
        self.store.save_crew_forge_merge(intent)?;
        self.merge_event(task, "merge_queued", &json!({"forge_merge_requested": true, "actor": actor, "pull": number, "head": intent.candidate, "base": intent.base}));
        let options = MergePull {
            method: "merge".into(),
            auto: false,
            delete_branch: false,
            subject: None,
            body: None,
            strip_credits: false,
            remove_agent_credits: None,
            expected_head: Some(intent.candidate.clone()),
        };
        // Even an error may mean the server merged. Keep MergeRequested until a receipt settles it.
        let requested = forge::merge_in(
            selected.forge,
            &target.repo,
            number,
            &options,
            &selected.selector(),
        )
        .await;
        let receipt = crew_pull(&selected, &target.repo, number).await?;
        if identity_matches(intent, &receipt) && receipt.state == "merged" {
            intent.merge_commit = receipt.merge_commit;
            intent.phase = ForgePhase::Merged;
            self.store.save_crew_forge_merge(intent)?;
            return self.finish_forge_merge(entry, intent, now).await;
        }
        if let Err(error) = requested {
            intent.note = Some(error.public_message());
            self.store.save_crew_forge_merge(intent)?;
        }
        Ok(blocked(
            task,
            "merge requested; awaiting an exact merge receipt",
        ))
    }

    /// The pull request text is written by code alone: fixed words, ids and numbers, never agent text or a mention.
    fn forge_pull_text(&self, task: &str) -> Result<(String, String)> {
        let Some(correction) = self.store.crew_correction_for_task(task)? else {
            return Ok((
                format!(
                    "Merge crew task {}",
                    task.chars().skip(7).take(12).collect::<String>()
                ),
                "Core-checked Crew task. Combined-state checks are recorded in the task proof."
                    .into(),
            ));
        };
        let original = self
            .store
            .crew_forge_merge(&correction.parent_task)?
            .and_then(|intent| intent.pull)
            .map_or_else(
                || "the original Crew PR".to_owned(),
                |number| format!("the original Crew PR #{number}"),
            );
        Ok((
            format!(
                "Revert crew merge {}",
                correction
                    .parent_commit
                    .chars()
                    .take(12)
                    .collect::<String>()
            ),
            format!(
                "Core-prepared rollback of {original}, merge commit {}. The exact rollback tree and the repository checks are recorded in the corrective task proof.",
                correction.parent_commit
            ),
        ))
    }

    pub(super) fn forge_needs_person(
        &self,
        intent: &mut ForgeMerge,
        why: &str,
    ) -> Result<MergeOutcome> {
        intent.phase = ForgePhase::NeedsPerson;
        intent.note = Some(why.into());
        self.store.save_crew_forge_merge(intent)?;
        self.merge_state(&intent.task_id, &OPEN_MERGE_STATES, "blocked", Some(why))?;
        Ok(MergeOutcome::NeedsPerson {
            task_id: intent.task_id.clone(),
            why: why.into(),
        })
    }
}
