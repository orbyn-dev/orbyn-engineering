//! Bind an unattended repair to the isolated checkout that the channel actually launched.
//! Only Core derives these snapshots. A worker's text is never execution evidence.
use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{
    ComparisonVariant, CounterexampleFinding, FindingState, RunnerCandidate, RunnerVariant,
};

use super::super::reality::{is_ancestor, object_id, resolve_tree, stale, workspace_state};
use crate::app::Core;
use crate::error::Result;
use crate::util::new_id;

const PREFIX: &str = "task-repair-";
const VERIFY_PREFIX: &str = "task-scenario-verifier-";

pub(crate) fn repair_verifier(task: &str) -> bool {
    task.starts_with(VERIFY_PREFIX)
}

pub(super) fn verifier_task(prompt: &mut String, commit: Option<&str>) -> String {
    let Some(commit) = commit else {
        return format!("task-{}", new_id());
    };
    prompt.push_str(&format!(
        r#"
Review repair commit {commit} independently without editing it.
This checks the scenario only. It does not approve a Team diff. Return exactly one JSON object:
{{"commit":"{commit}","verdict":"pass","summary":"what you checked"}}
Use "blocked" instead of "pass" for missing evidence or any unresolved issue."#
    ));
    format!("{VERIFY_PREFIX}{}", new_id())
}

fn positive_verdict(reply: &str, expected: &str) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Verdict {
        commit: String,
        verdict: String,
        summary: String,
    }
    serde_json::from_str::<Verdict>(reply)
        .is_ok_and(|v| v.verdict == "pass" && v.commit == expected && !v.summary.trim().is_empty())
}

pub(crate) fn isolated_repair(id: &str) -> bool {
    id.starts_with(PREFIX)
}

pub(super) fn owner_task(guarded: bool, prompt: &mut String) -> String {
    if guarded {
        prompt.push_str("\nCommit only your repair in the isolated checkout. Leave it clean for independent verification.");
        format!("{PREFIX}{}", new_id())
    } else {
        format!("task-{}", new_id())
    }
}

pub(super) fn guarded(finding: &CounterexampleFinding) -> bool {
    finding
        .assignment
        .as_ref()
        .and_then(|a| a.task_id.as_deref())
        .is_some_and(isolated_repair)
}

async fn snapshot(path: &str) -> Result<(String, String)> {
    let path = crate::util::canonicalize(Path::new(path))
        .map_err(|_| stale("Missing repair checkout."))?;
    let (commit, tree, clean) = workspace_state(&path).await?;
    if !clean {
        return Err(stale("The repair checkout must be clean."));
    }
    Ok((commit, tree))
}

pub(in crate::crew::counterexamples) fn read_only_reviewer(
    bot: &orbyn_contracts::CrewBotConfig,
) -> bool {
    bot.enabled
        && bot.role == orbyn_contracts::CrewBotRole::Reviewer
        && !bot.worktree_isolated
        && !crate::crew::channel_runner::is_chief_bot(bot)
}

impl Core {
    // Re-read the saved project roster at launch. A queued role or a global fallback cannot
    // authorize a writer as the independent verifier.
    pub(crate) fn current_repair_reviewer(
        &self,
        parent: &orbyn_contracts::Thread,
        bot: &orbyn_contracts::CrewBotConfig,
    ) -> bool {
        read_only_reviewer(bot)
            && self
                .ready_team_profile_for_thread(parent)
                .is_some_and(|profile| {
                    profile
                        .roster
                        .iter()
                        .any(|current| current.id == bot.id && read_only_reviewer(current))
                })
    }

    pub(crate) fn confirm_scenario_verdict(
        &self,
        task: &str,
        bot: &str,
        reply: Option<&str>,
    ) -> Result<()> {
        let finding = self
            .store
            .counterexample_finding_by_task(task)?
            .ok_or_else(|| stale("Missing verification task."))?;
        let assignment = finding
            .assignment
            .as_ref()
            .ok_or_else(|| stale("Missing repair assignment."))?;
        let commit = assignment
            .note
            .as_deref()
            .filter(|id| object_id(id))
            .ok_or_else(|| stale("Missing repair commit."))?;
        if !guarded(&finding)
            || finding.state != FindingState::Verifying
            || assignment.verifier_task_id.as_deref() != Some(task)
            || assignment.verifier_bot_id.as_deref() != Some(bot)
            || assignment.owner_bot_id == bot
            || !reply.is_some_and(|reply| positive_verdict(reply, commit))
        {
            return Err(stale(
                "The independent verifier did not confirm this repair commit.",
            ));
        }
        Ok(())
    }

    pub(super) fn repair_guard(
        &self,
        finding: &CounterexampleFinding,
    ) -> Result<Option<(String, String)>> {
        use orbyn_crew::maintenance::{JobIdentityInput, MaintenanceWorkflow, compute_job_key};
        if !guarded(finding) {
            return Ok(None);
        }
        let policy = self
            .store
            .get_maintenance_policy(&finding.project_id)?
            .ok_or_else(|| stale("Repair policy unavailable."))?;
        let digest = if finding.attempts == 0 {
            finding.digest.clone()
        } else {
            format!(
                "{}:attempt:{}",
                finding.digest,
                finding.attempts.saturating_add(1)
            )
        };
        let key = compute_job_key(&JobIdentityInput {
            project_id: finding.project_id.clone(),
            workflow: MaintenanceWorkflow::Counterexamples,
            source_revision: finding.source_revision.clone(),
            trigger_evidence_digest: digest,
            policy_version: policy.policy_version.clone(),
            schedule_bucket: None,
        });
        Ok(Some((key, policy.policy_version)))
    }

    /// Called for every settled channel bot task. A task linked to a finding advances the loop:
    /// the owner's task queues the independent verifier; the verifier's task claims and runs the
    /// fresh verification. Unrelated tasks are ignored.
    pub(crate) fn counterexample_task_settled(self: &Arc<Self>, task_id: &str, success: bool) {
        let task_id = task_id.to_owned();
        let core = self.clone();
        tokio::spawn(async move {
            for attempt in 0..16 {
                match core
                    .counterexample_handle_task_settled(&task_id, success)
                    .await
                {
                    Ok(true) => return,
                    Ok(false) if attempt < 15 => tokio::task::yield_now().await,
                    Ok(false) => return,
                    Err(error) => {
                        tracing::warn!(%error, task = %task_id, "could not advance a Counterexample repair task");
                        return;
                    }
                }
            }
        });
    }

    async fn counterexample_handle_task_settled(
        self: &Arc<Self>,
        task_id: &str,
        success: bool,
    ) -> Result<bool> {
        let Some(finding) = self.store.counterexample_finding_by_task(task_id)? else {
            return Ok(false);
        };
        let Some(assignment) = finding.assignment.as_ref() else {
            return Ok(true);
        };
        if guarded(&finding) && !success {
            self.block_repair_task(&finding, task_id)?;
            return Ok(true);
        }
        if assignment.task_id.as_deref() == Some(task_id) && finding.state == FindingState::Assigned
        {
            let commit = if guarded(&finding) {
                let Some(commit) = assignment.note.clone().filter(|id| object_id(id)) else {
                    self.block_repair_task(&finding, task_id)?;
                    return Ok(true);
                };
                Some(commit)
            } else {
                None
            };
            self.counterexample_dispatch_verifier(&finding, commit)
                .await?;
        } else if assignment.verifier_task_id.as_deref() == Some(task_id)
            && finding.state == FindingState::Verifying
        {
            self.counterexample_verify_with_runs(&finding, task_id)
                .await?;
        }
        Ok(true)
    }

    pub(crate) async fn freeze_repair_checkout(
        &self,
        task: &str,
        bot: &str,
        path: &str,
    ) -> Result<()> {
        let finding = self
            .store
            .counterexample_finding_by_task(task)?
            .ok_or_else(|| stale("Missing repair assignment."))?;
        let scenario = self.store.counterexample_scenario(
            &finding.project_id,
            &finding.scenario_id,
            Some(finding.scenario_version),
        )?;
        if !self
            .allows_provisional_counterexample_repair(&finding.project_id, scenario.spec.fixture)
            || self
                .scenario_revision(&finding.project_id, finding.thread_id.as_deref())
                .await?
                != finding.source_revision
        {
            return Err(stale("The repair policy or source revision has changed."));
        }
        let (commit, _) = snapshot(path).await?;
        if !object_id(&finding.source_revision)
            || !is_ancestor(Path::new(path), &finding.source_revision, &commit).await?
        {
            return Err(stale(
                "The repair checkout does not include the finding revision.",
            ));
        }
        self.store.counterexample_transition_for_repair(
            &finding.project_id,
            &finding.id,
            "freeze-repair-base",
            self.repair_guard(&finding)?,
            |row| {
                let a = row
                    .assignment
                    .as_mut()
                    .ok_or_else(|| stale("Missing repair assignment."))?;
                if row.state != FindingState::Assigned
                    || a.task_id.as_deref() != Some(task)
                    || a.owner_bot_id != bot
                    || a.note.is_some()
                {
                    return Err(stale("Stale repair assignment."));
                }
                a.note = Some(format!("base:{commit}"));
                Ok(())
            },
        )?;
        Ok(())
    }

    // Freeze before the bot slot is released. A subsequent task may reuse the same checkout.
    pub(crate) async fn seal_repair_checkout(&self, task: &str, path: Option<&str>) -> Result<()> {
        let path = path.ok_or_else(|| stale("Missing repair worktree."))?;
        let finding = self
            .store
            .counterexample_finding_by_task(task)?
            .ok_or_else(|| stale("Missing repair assignment."))?;
        let before = finding
            .assignment
            .as_ref()
            .and_then(|a| a.note.as_deref())
            .and_then(|note| note.strip_prefix("base:"))
            .filter(|id| object_id(id))
            .ok_or_else(|| stale("Missing repair base."))?;
        let (commit, tree) = snapshot(path).await?;
        let root = self
            .scenario_checkout_root(&finding.project_id, finding.thread_id.as_deref())?
            .ok_or_else(|| stale("Missing source checkout."))?;
        if !is_ancestor(&root, before, &commit).await?
            || resolve_tree(&root, before).await? == tree
            || resolve_tree(&root, &commit).await? != tree
        {
            return Err(stale("No new repair tree in the source repository."));
        }
        self.store.counterexample_transition_for_repair(
            &finding.project_id,
            &finding.id,
            "capture-repair-commit",
            self.repair_guard(&finding)?,
            |row| {
                let a = row
                    .assignment
                    .as_mut()
                    .ok_or_else(|| stale("Missing repair assignment."))?;
                if row.state != FindingState::Assigned
                    || a.task_id.as_deref() != Some(task)
                    || a.note
                        .as_deref()
                        .and_then(|note| note.strip_prefix("base:"))
                        != Some(before)
                {
                    return Err(stale("Stale repair assignment."));
                }
                a.note = Some(commit.clone());
                Ok(())
            },
        )?;
        Ok(())
    }

    pub(super) async fn repair_variant(
        &self,
        finding: &CounterexampleFinding,
    ) -> Result<(RunnerVariant, String)> {
        let assignment = finding
            .assignment
            .as_ref()
            .ok_or_else(|| stale("Missing repair assignment."))?;
        let commit = assignment
            .note
            .as_deref()
            .filter(|id| object_id(id))
            .ok_or_else(|| stale("Missing repair revision."))?;
        let root = self
            .scenario_checkout_root(&finding.project_id, finding.thread_id.as_deref())?
            .ok_or_else(|| stale("Missing source checkout."))?;
        let tree = resolve_tree(&root, commit).await?;
        let variant = RunnerVariant {
            slot: ComparisonVariant::A,
            base_revision: finding.source_revision.clone(),
            a: RunnerCandidate {
                id: assignment.task_id.clone().unwrap_or_default(),
                revision: Some(commit.into()),
            },
            b: RunnerCandidate {
                id: "source".into(),
                revision: Some(finding.source_revision.clone()),
            },
        };
        Ok((variant, tree))
    }

    pub(super) fn block_repair_task(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
        task: &str,
    ) -> Result<()> {
        let updated = self.store.counterexample_transition_finding(
            &finding.project_id,
            &finding.id,
            "repair-proof-blocked",
            |row| {
                if let Some(a) = &row.assignment
                    && ((row.state == FindingState::Assigned && a.task_id.as_deref() == Some(task))
                        || (row.state == FindingState::Verifying
                            && a.verifier_task_id.as_deref() == Some(task)))
                {
                    row.state = FindingState::Escalated;
                }
                Ok(())
            },
        )?;
        if updated.state == FindingState::Escalated {
            self.escalate_counterexample_and_settle_job(
                &updated,
                "Could not verify the isolated repair",
                "Task failed or no clean repair commit was available",
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scenario_verdict_must_approve_the_exact_commit() {
        let check = |text| super::positive_verdict(text, "new");
        assert!(check(
            r#"{"commit":"new","verdict":"pass","summary":"Checked the change"}"#
        ));
        assert!(!check(
            r#"{"commit":"old","verdict":"pass","summary":"Checked"}"#
        ));
        assert!(!check(
            r#"{"commit":"new","verdict":"blocked","summary":"Unsafe"}"#
        ));
        assert!(!check(r#"{"commit":"new","verdict":"pass","summary":" "}"#));
        assert!(!check("Looks good"));
    }
}
