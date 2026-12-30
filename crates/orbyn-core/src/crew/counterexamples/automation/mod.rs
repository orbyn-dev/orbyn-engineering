//! Automatic repair and independent verification loop for Counterexamples findings.
//!
//! A repeatable failure creates one finding; the core picks one repair owner and a different
//! independent verifier from the project roster, dispatches the owner through the ordinary Crew
//! delegation path, and later dispatches the verifier. When the verifier task settles, the core
//! replays the unchanged scenario version and one unseen timing variation from fresh state and
//! records the verdict from those runs. A failed check counts toward the bounded limit; before the
//! limit the same owner is dispatched again, and at the limit the finding escalates to the person.
//! Nothing here assigns policy or lets a bot verify its own repair.

use std::sync::Arc;

use orbyn_contracts::{
    CounterexampleFinding, CounterexampleFixture, FindingState, RepairAssignment, ScenarioStatus,
};
use serde_json::json;

use super::tools::{repair_prompt, verifier_prompt};
use crate::app::Core;
use crate::crew::channel_runner::CrewDelegateOptions;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

mod dispatch;
pub(super) mod proof;
mod verify;

use dispatch::{auto_binding, task_id_of};

fn is_test_scaffolding_fixture(fixture: CounterexampleFixture) -> bool {
    matches!(
        fixture,
        CounterexampleFixture::ReviewsSwitchIdentityFixture
            | CounterexampleFixture::InboxDraftPreservation
            | CounterexampleFixture::ChiefModelInheritance
    )
}

impl Core {
    /// Queues the automatic repair owner for a newly created finding, then records the task id.
    /// Called once after a repeatable failure creates a finding; a re-run of the same scenario
    /// version writes no new finding and never resets an active one.
    pub(crate) async fn counterexample_auto_dispatch_finding(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
    ) -> Result<()> {
        self.counterexample_auto_dispatch_if(project, finding_id, || Ok(true))
            .await
            .map(|_| ())
    }

    pub(crate) async fn counterexample_auto_dispatch_if(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
        claim: impl FnOnce() -> Result<bool> + Send,
    ) -> Result<bool> {
        self.counterexample_access(project)?;
        let _guard = self.crew.counterexamples.lock_repair_dispatch().await;
        let finding = self.store.counterexample_finding(project, finding_id)?;
        if finding.state != FindingState::Open || finding.assignment.is_some() {
            return Ok(false);
        }
        let Some(thread_id) = finding.thread_id.clone() else {
            return Ok(false);
        };
        let thread = self.store.thread(&thread_id)?;
        if thread.project_id != project {
            return Ok(false);
        }
        let scenario = self.store.counterexample_scenario(
            project,
            &finding.scenario_id,
            Some(finding.scenario_version),
        )?;
        let guarded = scenario.status == ScenarioStatus::Draft;
        if is_test_scaffolding_fixture(scenario.spec.fixture) {
            // Calibration and P6 hand-authored pages are test scaffolding, not product defects;
            // their findings stay for a person and never enter the automatic repair loop.
            return Ok(false);
        }
        if scenario.status == ScenarioStatus::Draft
            && !self.allows_provisional_counterexample_repair(project, scenario.spec.fixture)
        {
            return Ok(false);
        }
        let (owner, verifier) = self
            .counterexample_auto_repair_bots(project, guarded)
            .await
            .map_err(|error| CoreError::Invalid(error.message))?;
        // Claim after waiting for the dispatch lock and roster, before assigning the task.
        if !claim()? {
            return Ok(false);
        }
        let verifier_id = verifier.id.clone();
        let mut prompt = repair_prompt(&finding, &owner, &verifier_id);
        let task_id = proof::owner_task(guarded, &mut prompt);
        // Record the finding's task link before queueing the background task. Once queued, the
        // task can settle immediately, so the link must already exist; a queue failure rolls the
        // finding back to Open instead of leaving an assigned finding with no task.
        self.store.counterexample_transition_finding(
            project,
            finding_id,
            "auto-dispatch",
            |row| {
                if row.state != FindingState::Open || row.assignment.is_some() {
                    return Err(CoreError::Stale(
                        "The finding changed before the automatic repair could be recorded.".into(),
                    ));
                }
                row.assignment = Some(RepairAssignment {
                    owner_bot_id: owner.id.clone(),
                    verifier_bot_id: Some(verifier_id.clone()),
                    task_id: Some(task_id.clone()),
                    verifier_task_id: None,
                    verification_started: false,
                    note: None,
                    assigned_at: now(),
                });
                row.state = FindingState::Assigned;
                Ok(())
            },
        )?;
        let binding = auto_binding(&thread, format!("counterexample-repair-{}", new_id()));
        let dispatched = self
            .crew_delegate_tool_with_options(
                &binding,
                &json!({ "bot": owner.id.clone(), "prompt": prompt }),
                CrewDelegateOptions {
                    task_id: Some(task_id.clone()),
                    background: true,
                },
            )
            .await;
        let dispatched = match dispatched {
            Ok(dispatched) => dispatched,
            Err(error) => {
                let rolled = self.store.counterexample_transition_finding(
                    project,
                    finding_id,
                    "auto-dispatch-rollback",
                    |row| {
                        if row.state == FindingState::Assigned
                            && row.assignment.as_ref().is_some_and(|assignment| {
                                assignment.task_id.as_deref() == Some(task_id.as_str())
                            })
                        {
                            row.assignment = None;
                            row.state = FindingState::Open;
                        }
                        Ok(())
                    },
                );
                if rolled.is_err() {
                    let escalated = self.store.counterexample_transition_finding(
                        project,
                        finding_id,
                        "auto-dispatch-failed",
                        |row| {
                            if row.state == FindingState::Assigned
                                && row.assignment.as_ref().is_some_and(|assignment| {
                                    assignment.task_id.as_deref() == Some(task_id.as_str())
                                })
                            {
                                row.state = FindingState::Escalated;
                            }
                            Ok(())
                        },
                    );
                    if let Ok(updated) = escalated
                        && updated.state == FindingState::Escalated
                    {
                        self.escalate_counterexample_and_settle_job(
                            &updated,
                            "Automatic repair dispatch failed",
                            &error.message,
                        );
                    }
                }
                return Err(CoreError::Invalid(error.message));
            }
        };
        if task_id_of(&dispatched)? != task_id {
            return Err(CoreError::Internal(
                "the queued repair task id did not match the recorded task".into(),
            ));
        }
        Ok(true)
    }

    /// Called for every settled channel bot task. A task linked to a finding advances the loop:
    /// the owner's task queues the independent verifier; the verifier's task claims and runs the
    /// fresh verification. Unrelated tasks are ignored.
    pub(crate) fn counterexample_task_settled(
        self: &Arc<Self>,
        task_id: &str,
        success: bool,
        path: Option<&str>,
    ) {
        let path = path.map(str::to_owned);
        let task_id = task_id.to_owned();
        let core = self.clone();
        tokio::spawn(async move {
            for attempt in 0..16 {
                match core
                    .counterexample_handle_task_settled(&task_id, success, path.as_deref())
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
        path: Option<&str>,
    ) -> Result<bool> {
        let Some(finding) = self.store.counterexample_finding_by_task(task_id)? else {
            return Ok(false);
        };
        let Some(assignment) = finding.assignment.as_ref() else {
            return Ok(true);
        };
        if proof::guarded(&finding) && !success {
            self.block_repair_task(&finding, task_id)?;
            return Ok(true);
        }
        if assignment.task_id.as_deref() == Some(task_id) && finding.state == FindingState::Assigned
        {
            let commit = if proof::guarded(&finding) {
                let Ok(commit) = self
                    .repaired_commit(&finding, path.unwrap_or_default())
                    .await
                else {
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

    async fn counterexample_dispatch_verifier(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
        commit: Option<String>,
    ) -> Result<()> {
        let project = finding.project_id.clone();
        self.counterexample_access(&project)?;
        let _guard = self.crew.counterexamples.lock_repair_dispatch().await;
        let current = self.store.counterexample_finding(&project, &finding.id)?;
        if current.state != FindingState::Assigned {
            return Ok(());
        }
        let Some(assignment) = current.assignment.as_ref() else {
            return Ok(());
        };
        if let Ok(scenario) = self.store.counterexample_scenario(
            &project,
            &current.scenario_id,
            Some(current.scenario_version),
        ) && scenario.status == ScenarioStatus::Draft
            && !self.allows_provisional_counterexample_repair(&project, scenario.spec.fixture)
        {
            return Ok(());
        }
        if assignment.verifier_task_id.is_some() || assignment.verification_started {
            return Ok(());
        }
        let Some(verifier_id) = assignment.verifier_bot_id.clone() else {
            return Ok(());
        };
        let owner_id = assignment.owner_bot_id.clone();
        if owner_id == verifier_id {
            return Ok(());
        }
        let Some(thread_id) = current.thread_id.clone() else {
            return Ok(());
        };
        let thread = self.store.thread(&thread_id)?;
        if thread.project_id != project {
            return Ok(());
        }
        let (owner, verifier) = self
            .counterexample_repair_bots(&project, &owner_id, &verifier_id)
            .await
            .map_err(|error| CoreError::Invalid(error.message))?;
        let mut prompt = verifier_prompt(&current, &owner, &verifier);
        if let Some(commit) = &commit {
            prompt.push_str(&format!(
                "\nReview repair commit {commit} independently without editing it."
            ));
        }
        let verifier_task = format!("task-{}", new_id());
        // Record the verifier task before queueing so a fast split-settle cannot miss the link.
        let claimed = self.store.counterexample_transition_finding(
            &project,
            &current.id,
            "verifier-dispatch",
            |row| {
                if row.state != FindingState::Assigned {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_mut() else {
                    return Ok(());
                };
                if assignment.verifier_task_id.is_some() || assignment.verification_started {
                    return Ok(());
                }
                if assignment.task_id != finding.assignment.as_ref().and_then(|a| a.task_id.clone())
                {
                    return Ok(());
                }
                if commit.is_some() {
                    assignment.note = commit.clone();
                }
                assignment.verifier_task_id = Some(verifier_task.clone());
                assignment.verification_started = false;
                row.state = FindingState::Verifying;
                Ok(())
            },
        )?;
        if claimed.state != FindingState::Verifying
            || claimed
                .assignment
                .as_ref()
                .and_then(|assignment| assignment.verifier_task_id.as_deref())
                != Some(verifier_task.as_str())
        {
            return Ok(());
        }
        let binding = auto_binding(&thread, format!("counterexample-verify-{}", new_id()));
        let dispatched = self
            .crew_delegate_tool_with_options(
                &binding,
                &json!({ "bot": verifier.id.clone(), "prompt": prompt }),
                CrewDelegateOptions {
                    task_id: Some(verifier_task.clone()),
                    background: true,
                },
            )
            .await;
        let dispatched = match dispatched {
            Ok(dispatched) => dispatched,
            Err(error) => {
                let rolled = self.store.counterexample_transition_finding(
                    &project,
                    &current.id,
                    "verifier-dispatch-rollback",
                    |row| {
                        if row.state == FindingState::Verifying
                            && let Some(assignment) = row.assignment.as_mut()
                            && assignment.verifier_task_id.as_deref()
                                == Some(verifier_task.as_str())
                            && !assignment.verification_started
                        {
                            assignment.verifier_task_id = None;
                            row.state = FindingState::Assigned;
                        }
                        Ok(())
                    },
                );
                if rolled.is_err() {
                    let escalated = self.store.counterexample_transition_finding(
                        &project,
                        &current.id,
                        "verifier-dispatch-failed",
                        |row| {
                            if row.state == FindingState::Verifying
                                && let Some(assignment) = row.assignment.as_mut()
                                && assignment.verifier_task_id.as_deref()
                                    == Some(verifier_task.as_str())
                            {
                                row.state = FindingState::Escalated;
                            }
                            Ok(())
                        },
                    );
                    if let Ok(updated) = escalated
                        && updated.state == FindingState::Escalated
                    {
                        self.escalate_counterexample_and_settle_job(
                            &updated,
                            "Independent verifier dispatch failed",
                            &error.message,
                        );
                    }
                }
                return Err(CoreError::Invalid(error.message));
            }
        };
        if task_id_of(&dispatched)? != verifier_task {
            return Err(CoreError::Internal(
                "the queued verifier task id did not match the recorded task".into(),
            ));
        }
        Ok(())
    }

    /// Dispatches the next bounded repair cycle to the same owner after a failed check, before
    /// the attempt limit escalates the finding.
    pub(super) async fn counterexample_redispatch_owner(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
        previous_task_id: Option<String>,
        previous_verifier_task_id: Option<String>,
    ) -> Result<()> {
        self.counterexample_access(project)?;
        let _guard = self.crew.counterexamples.lock_repair_dispatch().await;
        let current = self.store.counterexample_finding(project, finding_id)?;
        if current.state != FindingState::Assigned {
            return Ok(());
        }
        let Some(assignment) = current.assignment.as_ref() else {
            return Ok(());
        };
        if let Ok(scenario) = self.store.counterexample_scenario(
            project,
            &current.scenario_id,
            Some(current.scenario_version),
        ) && scenario.status == ScenarioStatus::Draft
            && !self.allows_provisional_counterexample_repair(project, scenario.spec.fixture)
        {
            return Ok(());
        }
        if assignment.task_id.is_some() || assignment.verification_started {
            return Ok(());
        }
        let Some(verifier_id) = assignment.verifier_bot_id.clone() else {
            self.counterexample_escalate_unlinked_redispatch(
                project,
                finding_id,
                None,
                previous_task_id,
                previous_verifier_task_id,
            )
            .await?;
            return Ok(());
        };
        let owner_id = assignment.owner_bot_id.clone();
        let Some(thread_id) = current.thread_id.clone() else {
            self.counterexample_escalate_unlinked_redispatch(
                project,
                finding_id,
                None,
                previous_task_id,
                previous_verifier_task_id,
            )
            .await?;
            return Ok(());
        };
        let thread = self.store.thread(&thread_id)?;
        if thread.project_id != project {
            self.counterexample_escalate_unlinked_redispatch(
                project,
                finding_id,
                None,
                previous_task_id,
                previous_verifier_task_id,
            )
            .await?;
            return Ok(());
        }
        let (owner, verifier) = match self
            .counterexample_repair_bots(project, &owner_id, &verifier_id)
            .await
        {
            Ok(pair) => pair,
            Err(error) => {
                self.counterexample_escalate_unlinked_redispatch(
                    project,
                    finding_id,
                    None,
                    previous_task_id,
                    previous_verifier_task_id,
                )
                .await?;
                return Err(CoreError::Invalid(error.message));
            }
        };
        let mut prompt = repair_prompt(&current, &owner, &verifier.id);
        let guarded = previous_task_id
            .as_deref()
            .is_some_and(proof::isolated_repair);
        let task_id = proof::owner_task(guarded, &mut prompt);
        let linked = match self.store.counterexample_transition_finding(
            project,
            finding_id,
            "auto-redispatch",
            |row| {
                if row.state != FindingState::Assigned {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_mut() else {
                    return Ok(());
                };
                if assignment.task_id.is_some() || assignment.verification_started {
                    return Ok(());
                }
                if guarded {
                    assignment.note = None;
                }
                assignment.task_id = Some(task_id.clone());
                assignment.verifier_task_id = None;
                assignment.verification_started = false;
                Ok(())
            },
        ) {
            Ok(linked) => linked,
            Err(error) => {
                self.counterexample_escalate_unlinked_redispatch(
                    project,
                    finding_id,
                    Some(&task_id),
                    previous_task_id,
                    previous_verifier_task_id,
                )
                .await?;
                return Err(error);
            }
        };
        if linked.state != FindingState::Assigned
            || linked
                .assignment
                .as_ref()
                .and_then(|assignment| assignment.task_id.as_deref())
                != Some(task_id.as_str())
        {
            return Ok(());
        }

        let binding = auto_binding(&thread, format!("counterexample-repair-{}", new_id()));
        let dispatched = self
            .crew_delegate_tool_with_options(
                &binding,
                &json!({ "bot": owner.id.clone(), "prompt": prompt }),
                CrewDelegateOptions {
                    task_id: Some(task_id.clone()),
                    background: true,
                },
            )
            .await;
        let dispatched = match dispatched {
            Ok(dispatched) => dispatched,
            Err(error) => {
                self.counterexample_escalate_unlinked_redispatch(
                    project,
                    finding_id,
                    Some(&task_id),
                    previous_task_id,
                    previous_verifier_task_id,
                )
                .await?;
                return Err(CoreError::Invalid(error.message));
            }
        };
        if task_id_of(&dispatched)? != task_id {
            self.counterexample_escalate_unlinked_redispatch(
                project,
                finding_id,
                Some(&task_id),
                previous_task_id,
                previous_verifier_task_id,
            )
            .await?;
            return Err(CoreError::Internal(
                "the queued repair task id did not match the recorded task".into(),
            ));
        }
        Ok(())
    }

    async fn counterexample_escalate_unlinked_redispatch(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
        attempted_task_id: Option<&str>,
        previous_task_id: Option<String>,
        previous_verifier_task_id: Option<String>,
    ) -> Result<()> {
        let updated = self.store.counterexample_transition_finding(
            project,
            finding_id,
            "auto-redispatch-failed",
            |row| {
                if row.state != FindingState::Assigned {
                    return Ok(());
                }
                let Some(assignment) = row.assignment.as_mut() else {
                    return Ok(());
                };
                if attempted_task_id.is_some_and(|attempted| {
                    assignment
                        .task_id
                        .as_deref()
                        .is_some_and(|linked| linked != attempted)
                }) {
                    return Ok(());
                }
                assignment.task_id = previous_task_id
                    .clone()
                    .or_else(|| attempted_task_id.map(str::to_owned));
                assignment.verifier_task_id = previous_verifier_task_id.clone();
                assignment.verification_started = false;
                row.state = FindingState::Escalated;
                Ok(())
            },
        )?;
        if updated.state == FindingState::Escalated {
            self.escalate_counterexample_and_settle_job(
                &updated,
                "Automatic repair redispatch failed",
                "repair redispatch failed",
            );
        }
        Ok(())
    }
}
