use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::CheckOutcome;
use serde_json::json;

use super::super::gitops::{self, Scratch};
use super::super::queue::{MergeOutcome, MergeTarget};
use super::blocked;
use crate::app::Core;
use crate::crew::checks::run_line;
use crate::error::{CoreError, Result};
use crate::source_control::forge;
use crate::source_control::forge::crew::{CrewRepository, crew_find_pull, crew_pull};
use crate::source_control::git::{git, text};
use crate::store::{ForgeMerge, ForgePhase, MergeEntry};

impl Core {
    /// Reads existing effects only. Safe for startup even when scheduled work and CI policy are disabled.
    pub(super) async fn recover_crew_forge_merges(self: &Arc<Self>, now: i64) -> Result<()> {
        let _serial = self.crew_merges.lock().await;
        let mut first_error = None;
        for mut intent in self.store.crew_forge_unfinished()? {
            let recovered: Result<()> = async {
                let entry = self.store.merge_entry(&intent.task_id)?.ok_or_else(|| {
                    CoreError::Invalid("an unfinished forge intent has no queue record".into())
                })?;
                let target = MergeTarget {
                    repo: intent.repo.clone().into(),
                    branch: intent.branch.clone(),
                    owed: None,
                };
                if text(&git(&target.repo, &["remote", "get-url", "origin"]).await?)
                    != intent.remote
                {
                    self.forge_needs_person(&mut intent, "origin changed before recovery")?;
                    return Ok(());
                }
                self.reconcile_forge_intent(&entry, &target, &mut intent, now)
                    .await?;
                Ok(())
            }
            .await;
            if let Err(error) = recovered {
                tracing::warn!(task = %intent.task_id, %error, "Crew forge intent remains unresolved; later intents are still observed");
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        // Rejected intents whose merge request may still land: a failure here never blocks the work above.
        self.reconcile_rejected_requests(None, None, now, &mut Vec::new())
            .await;
        first_error.map_or(Ok(()), Err)
    }

    pub(super) async fn reconcile_forge_intent(
        &self,
        entry: &MergeEntry,
        target: &MergeTarget,
        intent: &mut ForgeMerge,
        now: i64,
    ) -> Result<Option<MergeOutcome>> {
        if !matches!(
            intent.phase,
            ForgePhase::Publishing | ForgePhase::MergeRequested | ForgePhase::Merged
        ) {
            return Ok(None);
        }
        let context =
            CrewRepository::for_checkout(std::path::Path::new(&intent.repo), &intent.remote)
                .await?;
        let number = match intent.pull {
            Some(number) => Some(number),
            None => crew_find_pull(&context, &target.repo, &intent.source, &intent.branch).await?,
        };
        let Some(number) = number else {
            return self.forge_needs_person(intent, "publication result is unknown; no matching PR was found, so publication is not repeated").map(Some);
        };
        intent.pull = Some(number);
        let receipt = crew_pull(&context, &target.repo, number).await?;
        if !identity_matches(intent, &receipt) {
            return self
                .forge_needs_person(intent, "the PR identity or head changed")
                .map(Some);
        }
        if receipt.state == "merged" {
            intent.merge_commit = receipt.merge_commit;
            intent.phase = ForgePhase::Merged;
            self.store.save_crew_forge_merge(intent)?;
            return self.finish_forge_merge(entry, intent, now).await.map(Some);
        }
        if intent.phase == ForgePhase::MergeRequested || intent.phase == ForgePhase::Merged {
            return Ok(Some(blocked(
                &entry.task_id,
                "the requested merge is not confirmed; reconcile this PR before any retry",
            )));
        }
        if receipt.state != "open" {
            return self
                .forge_needs_person(intent, "the published PR is closed without a merge")
                .map(Some);
        }
        intent.phase = ForgePhase::AwaitingCi;
        self.store.save_crew_forge_merge(intent)?;
        Ok(None)
    }

    /// Fresh lane Gates and persisted same-engine authorization. Locked lanes
    /// remain owed; a historical pass or a model verdict is never admission.
    pub(in crate::crew) async fn forge_review_precondition(
        &self,
        entry: &MergeEntry,
        target: &MergeTarget,
    ) -> Result<Option<String>> {
        let intent = self
            .store
            .crew_forge_merge(&entry.task_id)?
            .ok_or_else(|| CoreError::Invalid("forge intent missing".into()))?;
        let run = self
            .store
            .crew_run(&entry.task_id)?
            .ok_or_else(|| CoreError::NotFound("merge run".into()))?;
        let base = run
            .base_commit
            .as_deref()
            .ok_or_else(|| CoreError::Invalid("review rule base missing".into()))?;
        let rules = crate::crew::review::read_rules_at(std::path::Path::new(&entry.repo), base)
            .await
            .map_err(CoreError::Invalid)?;
        let (paths, _) = gitops::diff_facts(
            std::path::Path::new(&entry.repo),
            &intent.base,
            &entry.candidate,
        )
        .await?;
        let status = self
            .review_status(&entry.task_id)
            .map_err(|e| CoreError::Invalid(e.message))?;
        if status["blocked"] == json!(true) {
            return Ok(Some("a confirmed finding blocks it".into()));
        }
        let risk = self.refresh_merge_review_risk(entry)?;
        let mut required: std::collections::BTreeSet<String> = if entry.released {
            Default::default()
        } else {
            target
                .owed
                .clone()
                .unwrap_or_else(|| super::super::owed_lanes(risk))
                .into_iter()
                .collect()
        };
        // A person may stand in for an ordinary required lane. Locked lanes remain owed in every mode.
        for rule in rules
            .iter()
            .filter(|rule| rule.applies(Some(&paths)) && (rule.locked || !entry.released))
        {
            required.insert(rule.lane.as_str().to_owned());
        }
        let added_lanes = self.store.crew_added_lanes(&entry.task_id)?;
        for added in added_lanes
            .iter()
            .filter(|a| a.state != "cancelled" && (a.state == "launched" || a.when_mode == "now"))
        {
            required.insert(added.lane.clone());
        }
        for lane in &required {
            let locked = rules.iter().any(|r| r.lane.as_str() == lane && r.locked);
            if !locked && self.review_lane_removed(&entry.task_id, lane)? {
                continue;
            }
            let gate = self
                .review_lane_gate(&entry.task_id, lane, &entry.candidate)
                .map_err(|e| CoreError::Invalid(e.message))?;
            if gate.is_none_or(|g| g.decision != orbyn_contracts::GateDecision::Pass) {
                return Ok(Some(format!(
                    "the required {lane} lane has no passing Gate for the current candidate; locked lanes survive a person's release"
                )));
            }
        }
        if entry.released {
            return Ok(None);
        }
        if let Some(review) = self
            .store
            .crew_reviews_of(&entry.task_id)?
            .iter()
            .filter(|r| {
                r.role == "review"
                    && r.lane == crate::crew::SECURITY_LANE
                    && !added_lanes.iter().any(|a| {
                        a.state == "cancelled"
                            && a.lane_task_id.as_deref() == Some(r.task_id.as_str())
                    })
            })
            .max_by_key(|r| r.round)
        {
            let routes = self.store.crew_route_decisions(&review.task_id)?;
            if routes.last().is_none_or(|route| {
                let same = route
                    .reasons
                    .iter()
                    .any(|r| r.code.as_str() == "same_engine_as_author");
                let authorized = route.reasons.iter().any(|r| {
                    matches!(
                        r.code.as_str(),
                        "same_engine_person_once" | "same_engine_full_security"
                    )
                });
                same && (!authorized
                    || route.tier != orbyn_contracts::RouteTier::Lead
                    || risk != super::super::Risk::High)
            }) {
                return Ok(Some("Security review has no distinct-vendor consent/risk receipt; a person must release this entry".into()));
            }
        }
        Ok(None)
    }

    pub(super) async fn check_forge_combination(
        &self,
        scratch: &Scratch,
        entry: &MergeEntry,
        intent: &mut ForgeMerge,
        now: i64,
    ) -> Result<()> {
        let combined = gitops::merge(
            scratch,
            &entry.candidate,
            "Merge crew candidate for verification",
        )
        .await
        .map_err(|_| {
            CoreError::Invalid("the candidate cannot merge cleanly onto the pinned base".into())
        })?;
        let commands = self
            .merge_checks(&entry.task_id, &scratch.dir, &intent.base)
            .await?;
        if commands.is_empty() {
            return Err(CoreError::Invalid(
                "forge merging needs runnable combined-state checks".into(),
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(30 * 60);
        let mut ids = Vec::new();
        for (number, command) in commands.iter().enumerate() {
            // run_line holds a whole command run; boxed to keep it off this merge chain's stack.
            let ran = Box::pin(run_line(command, &scratch.dir, deadline)).await;
            ids.push(self.merge_evidence(&entry.task_id, &combined, number, &ran, now)?);
            if ran.outcome != CheckOutcome::Pass {
                return Err(CoreError::Invalid(
                    "a combined-state check did not pass".into(),
                ));
            }
        }
        intent.combined = Some(combined);
        intent.evidence = ids;
        self.store.save_crew_forge_merge(intent)
    }

    pub(super) async fn finish_forge_merge(
        &self,
        entry: &MergeEntry,
        intent: &mut ForgeMerge,
        now: i64,
    ) -> Result<MergeOutcome> {
        let commit = intent
            .merge_commit
            .clone()
            .ok_or_else(|| CoreError::Invalid("merge receipt lacks a commit".into()))?;
        if self.store.crew_merge(&entry.task_id)?.is_none() {
            git(
                std::path::Path::new(&intent.repo),
                &["fetch", "--no-tags", &intent.remote, &commit],
            )
            .await?;
            // A forge that merged a different base/tree is an observed merge needing a person, never a retry.
            let tree = text(
                &git(
                    std::path::Path::new(&intent.repo),
                    &["rev-parse", &format!("{commit}^{{tree}}")],
                )
                .await?,
            );
            let combined = intent
                .combined
                .as_deref()
                .ok_or_else(|| CoreError::Invalid("combined commit missing".into()))?;
            let checked_tree = text(
                &git(
                    std::path::Path::new(&intent.repo),
                    &["rev-parse", &format!("{combined}^{{tree}}")],
                )
                .await?,
            );
            let parents = text(
                &git(
                    std::path::Path::new(&intent.repo),
                    &["show", "-s", "--format=%P", &commit],
                )
                .await?,
            );
            let mismatch = (tree != checked_tree
                || parents.split_whitespace().collect::<Vec<_>>()
                    != [intent.base.as_str(), intent.candidate.as_str()])
            .then_some("the actual forge merge differs from the checked combined state");
            self.record_merge(
                entry,
                &intent.base,
                &commit,
                u32::try_from(intent.evidence.len()).unwrap_or(u32::MAX),
                now,
                mismatch,
            )?;
        }
        self.project_forge_correction(&entry.task_id, now)?;
        Ok(MergeOutcome::Merged {
            task_id: entry.task_id.clone(),
            merge_commit: commit,
        })
    }
}

pub(in crate::crew::autopilot::merge) fn identity_matches(
    intent: &ForgeMerge,
    receipt: &forge::crew::CrewPullReceipt,
) -> bool {
    CrewRepository::from_remote(&intent.remote).is_ok_and(|context| {
        context.host == receipt.host && context.repository == receipt.repository
    }) && intent.pull == Some(receipt.number)
        && intent.source == receipt.source
        && intent.branch == receipt.target
        && intent.candidate == receipt.head
}
