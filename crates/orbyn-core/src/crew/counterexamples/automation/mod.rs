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
    CounterexampleFixture, FindingState, PermissionMode, RepairAssignment, Thread,
};
use serde_json::json;

use super::tools::repair_prompt;
use crate::app::Core;
use crate::crew::channel_runner::CrewDelegateOptions;
use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;
use crate::util::{new_id, now};

fn auto_binding(thread: &Thread, run_id: String) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id,
            thread_id: thread.id.clone(),
            project_id: thread.project_id.clone(),
            engine: thread.engine.clone(),
            family: thread.engine.clone(),
            mode: PermissionMode::FullAccess,
            write_scope: None,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

fn is_test_scaffolding_fixture(fixture: CounterexampleFixture) -> bool {
    matches!(
        fixture,
        CounterexampleFixture::ReviewsSwitchIdentityFixture
            | CounterexampleFixture::InboxDraftPreservation
            | CounterexampleFixture::ChiefModelInheritance
    )
}

fn task_id_of(dispatched: &serde_json::Value) -> Result<String> {
    dispatched
        .get("task_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| CoreError::Internal("the repair task was not queued".into()))
}

impl Core {
    /// Queues the automatic repair owner for a newly created finding, then records the task id.
    /// Called once after a repeatable failure creates a finding; a re-run of the same scenario
    /// version writes no new finding and never resets an active one.
    pub(super) async fn counterexample_auto_dispatch_finding(
        self: &Arc<Self>,
        project: &str,
        finding_id: &str,
    ) -> Result<()> {
        self.counterexample_access(project)?;
        let _guard = self.crew.counterexamples.lock_repair_dispatch().await;
        let finding = self.store.counterexample_finding(project, finding_id)?;
        if finding.state != FindingState::Open || finding.assignment.is_some() {
            return Ok(());
        }
        let Some(thread_id) = finding.thread_id.clone() else {
            return Ok(());
        };
        let thread = self.store.thread(&thread_id)?;
        if thread.project_id != project {
            return Ok(());
        }
        if let Ok(scenario) = self.store.counterexample_scenario(
            project,
            &finding.scenario_id,
            Some(finding.scenario_version),
        ) && is_test_scaffolding_fixture(scenario.spec.fixture)
        {
            // Calibration and P6 hand-authored pages are test scaffolding, not product defects;
            // their findings stay for a person and never enter the automatic repair loop.
            return Ok(());
        }
        let (owner, verifier) = self
            .counterexample_auto_repair_bots(project)
            .await
            .map_err(|error| CoreError::Invalid(error.message))?;
        let verifier_id = verifier.id.clone();
        let prompt = repair_prompt(&finding, &owner, &verifier_id);
        let task_id = format!("task-{}", new_id());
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
                        self.escalate_counterexample_finding(&updated);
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
        Ok(())
    }
}
