//! Bind an unattended repair to the isolated checkout that the channel actually launched.
//! Only Core derives these snapshots. A worker's text is never execution evidence.
use std::path::Path;

use orbyn_contracts::{
    ComparisonVariant, CounterexampleFinding, FindingState, RunnerCandidate, RunnerVariant,
};

use super::super::reality::{is_ancestor, object_id, resolve_tree, stale, workspace_state};
use crate::app::Core;
use crate::error::Result;
use crate::util::new_id;

const PREFIX: &str = "task-repair-";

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

impl Core {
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
        let (commit, _) = snapshot(path).await?;
        if !object_id(&finding.source_revision)
            || !is_ancestor(Path::new(path), &finding.source_revision, &commit).await?
        {
            return Err(stale(
                "The repair checkout does not include the finding revision.",
            ));
        }
        self.store.counterexample_transition_finding(
            &finding.project_id,
            &finding.id,
            "freeze-repair-base",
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
                a.note = Some(commit.clone());
                Ok(())
            },
        )?;
        Ok(())
    }

    pub(super) async fn repaired_commit(
        &self,
        finding: &CounterexampleFinding,
        path: &str,
    ) -> Result<String> {
        let before = finding
            .assignment
            .as_ref()
            .and_then(|a| a.note.as_deref())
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
        Ok(commit)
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
        self: &std::sync::Arc<Self>,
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
