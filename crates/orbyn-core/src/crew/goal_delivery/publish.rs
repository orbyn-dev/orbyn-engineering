//! Forge operations scoped to one goal revision. The caller holds the publication grant.
use super::{
    Arc, Core, Delivery, DeliveryOutcome, Destination, GoalGrant, Ordering, Result, Thread, git,
    invalid, is_commit, text,
};
use crate::crew::{MergeOutcome, MergeTarget};
use crate::source_control::forge::{
    self,
    crew::{CrewRepository, crew_pull, goals},
};
use crate::store::ForgePhase;
use crate::util::unix_now;

impl Destination {
    pub(in crate::crew) async fn publish_draft(
        &self,
        grant: &GoalGrant<'_>,
    ) -> Result<DeliveryOutcome> {
        let (goal, head) = (grant.id, grant.head);
        if goal.is_empty() || !goal.bytes().all(|b| b.is_ascii_alphanumeric()) || !is_commit(head) {
            return Err(invalid("Invalid goal publication identity."));
        }
        let source = format!("crew/goal-{goal}-{head}");
        if source == self.target {
            return Err(invalid("A draft must not target its own branch."));
        }
        let pull = match goals::find(&self.repo, &self.root, &source, &self.target).await? {
            Some(number) => number,
            None => {
                let remote = text(&git(&self.root, &["remote", "get-url", "origin"]).await?);
                if goals::repository(self.repo.forge, &self.root, &remote).await? != self.repo {
                    return Err(invalid("The publication origin changed."));
                }
                let reference = format!("refs/heads/{source}");
                // A branch with no discoverable PR is an uncertain earlier publication. Do not
                // replay either write, even after a crash or when the forge list is stale.
                if !git(
                    &self.root,
                    &["ls-remote", "--refs", "--", &remote, &reference],
                )
                .await?
                .is_empty()
                {
                    return Err(invalid(
                        "The goal branch already exists. Reconcile its PR before retrying.",
                    ));
                }
                forge::publish::check_destination(&self.root, &remote).await?;
                grant.check().await?;
                git(
                    &self.root,
                    &[
                        "push",
                        "--no-follow-tags",
                        "--recurse-submodules=no",
                        &format!("--force-with-lease={reference}:"),
                        "--",
                        &remote,
                        &format!("{head}:{reference}"),
                    ],
                )
                .await?;
                grant.check().await?;
                let title = format!("Crew change {}", &head[..12]);
                let body =
                    format!("Reviewed revision: `{head}`. Published as a draft for human review.");
                let url = forge::create_draft_in(
                    &self.repo,
                    &self.root,
                    &source,
                    &title,
                    &body,
                    &self.target,
                )
                .await?;
                forge::number_from_url(&url)
                    .ok_or_else(|| invalid("Reconcile the draft on the forge before continuing."))?
            }
        };
        let receipt = goals::receipt(&self.repo, &self.root, pull).await?;
        if receipt.source != source {
            return Err(invalid("The forge returned a different source branch."));
        }
        grant.check().await?;
        self.verify(
            &Delivery {
                head: head.into(),
                pull,
            },
            "pr",
            &receipt,
        )
        .map(DeliveryOutcome::Confirmed)
    }
}

impl Core {
    pub(in crate::crew) fn require_goal_candidate(
        &self,
        thread: &Thread,
        task: &str,
        head: &str,
    ) -> Result<()> {
        let (subject, run) = self
            .review_subject(thread, task)
            .map_err(|_| invalid("Name a work task in this lead's crew."))?;
        let passed = self
            .store
            .crew_results(task)?
            .into_iter()
            .rfind(|r| r.state == orbyn_contracts::ResultState::Passed)
            .and_then(|r| r.commit);
        if subject.state != "passed"
            || run.lead_thread_id != thread.id
            || passed.as_ref().map(|c| c.as_str()) != Some(head)
        {
            return Err(invalid(
                "Merge requires a passed Autopilot task for the exact reviewed commit.",
            ));
        }
        Ok(())
    }

    pub(in crate::crew) async fn deliver_goal_merge(
        self: &Arc<Self>,
        target: &MergeTarget,
        crew: &str,
        task: &str,
        grant: &GoalGrant<'_>,
    ) -> Result<DeliveryOutcome> {
        let head = grant.head;
        grant.check().await?;
        let entry = self
            .queue_forge_intent(task, target, unix_now(), Some(grant))
            .await?;
        if entry.crew_id != crew || entry.candidate != head {
            return Err(invalid("The queued merge is not for the reviewed task."));
        }
        let intent = self
            .store
            .crew_forge_merge(task)?
            .ok_or_else(|| invalid("Missing forge intent."))?;
        if intent.candidate != head
            || intent.source != grant.source(task)
            || intent.branch != target.branch
            || intent.repo != target.repo.to_string_lossy()
        {
            return Err(invalid(
                "The stored merge intent targets a different revision or repository.",
            ));
        }
        if intent.phase != ForgePhase::Merged {
            if matches!(intent.phase, ForgePhase::Rejected | ForgePhase::NeedsPerson) {
                return Err(invalid(
                    "A person must resolve this forge intent before delivery.",
                ));
            }
            match Box::pin(self.process_goal_forge_entry(target, task, crew, grant)).await? {
                MergeOutcome::Blocked { why, .. } => {
                    let reason = super::super::redact(&why);
                    return Ok(if grant.pending_ci.load(Ordering::Relaxed) {
                        DeliveryOutcome::Pending(reason)
                    } else {
                        DeliveryOutcome::Held(reason)
                    });
                }
                MergeOutcome::NeedsPerson { why, .. } | MergeOutcome::Rejected { why, .. } => {
                    return Err(invalid(&why));
                }
                MergeOutcome::Merged { .. } => {}
            }
        }
        grant.check().await?;
        let intent = self
            .store
            .crew_forge_merge(task)?
            .ok_or_else(|| invalid("Missing final forge intent."))?;
        let record = self
            .store
            .crew_merge(task)?
            .ok_or_else(|| invalid("Missing merge evidence."))?;
        let combined = intent
            .combined
            .as_deref()
            .filter(|c| is_commit(c))
            .ok_or_else(|| invalid("Missing combined-state proof."))?;
        let number = intent
            .pull
            .ok_or_else(|| invalid("Missing merged pull number."))?;
        let evidence = self.store.crew_evidence(task)?;
        let checked = |commit: &str, ci: bool| {
            evidence.iter().any(|e| {
                e.commit.as_str() == commit
                    && e.outcome == orbyn_contracts::CheckOutcome::Pass
                    && (e.command.as_str() == "forge CI receipt") == ci
                    && intent.evidence.iter().any(|id| id == e.id.as_str())
            })
        };
        if intent.phase != ForgePhase::Merged
            || intent.source != grant.source(task)
            || !checked(head, true)
            || !checked(combined, false)
            || record.proof["forge"]["combined"].as_str() != Some(combined)
            || intent.candidate != head
            || record.candidate != head
            || record.crew_id != crew
            || record.needs_person.is_some()
            || record.reverted_commit.is_some()
            || record.before_commit != intent.base
            || record.branch != target.branch
            || record.repo != target.repo.to_string_lossy()
            || intent.merge_commit.as_deref() != Some(record.merge_commit.as_str())
        {
            return Err(invalid(
                "The merge has incomplete evidence or needs a person to reconcile it.",
            ));
        }
        let dest = Destination {
            repo: CrewRepository::for_checkout(&target.repo, &intent.remote).await?,
            root: target.repo.clone(),
            target: target.branch.clone(),
        };
        let receipt = crew_pull(&dest.repo, &dest.root, number).await?;
        if receipt.source != intent.source || receipt.merge_commit != intent.merge_commit {
            return Err(invalid(
                "The merged pull no longer matches the saved forge evidence.",
            ));
        }
        let proof = dest.verify(
            &Delivery {
                head: head.into(),
                pull: number,
            },
            "merge",
            &receipt,
        )?;
        Ok(DeliveryOutcome::Confirmed(format!(
            "{proof}. Checked combined commit {combined}."
        )))
    }
}
