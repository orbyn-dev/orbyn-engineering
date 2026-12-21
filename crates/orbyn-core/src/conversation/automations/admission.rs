//! Single durable admission gate for workflow triggers (`Manual`, `Issue`,
//! `FailedThread`, `Webhook`, `Timed`).
//!
//! Computes a deterministic, collision-free canonical dedupe key over
//! `(project_id, source_kind, task_id, occurrence_key, workflow_id, workflow_version,
//! workflow_revision)` and claims it atomically in SQLite (`crew_background_events`)
//! BEFORE any thread creation, run enqueue, or model call. Project trust, pinned Crew
//! workflow bindings, and prerequisite/condition flags are re-verified fail-closed
//! prior to claiming so refused or skipped triggers create zero threads and zero runs.
//!
//! Wired runtime callers:
//! - `Timed` (`run_due_tasks`), `FailedThread` (`answer_finished_run`), and `Webhook`
//!   (`Core::webhook` when a dedupe key is present) all route through
//!   `fire_recorded_outcome_for_occurrence` -> `admit_workflow_trigger`.
//! - `Manual` (`run_task`) and `Issue` background listeners keep their existing callers
//!   and can adopt `admit_workflow_trigger` / `admit_and_fire_workflow_trigger` cleanly.

use orbyn_contracts::{CrewWorkflowBinding, ScheduledTask};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::hex;

use super::fire::RecordedFire;

const DEDUPE_PREFIX: &str = "workflow_admission:v1:";

/// Origin of a workflow trigger routed through the single durable admission gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TriggerSourceKind {
    Manual,
    Issue,
    FailedThread,
    Webhook,
    Timed,
}

impl TriggerSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Issue => "issue",
            Self::FailedThread => "failed_thread",
            Self::Webhook => "webhook",
            Self::Timed => "timed",
        }
    }
}

/// Canonical admission request evaluated before any run or thread is created.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowAdmissionRequest {
    pub project_id: String,
    pub task_id: String,
    pub source_kind: TriggerSourceKind,
    pub occurrence_key: String,
    pub workflow_binding: Option<CrewWorkflowBinding>,
    pub trust_verified: bool,
    pub prerequisite_met: bool,
    /// Caller-supplied observation timestamp in Unix milliseconds. Excluded from
    /// `canonical_dedupe_key` so replayed deliveries at later timestamps collide
    /// deterministically on the same occurrence.
    pub now_ms: i64,
}

/// Durable outcome of attempting to admit a workflow trigger occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowAdmissionOutcome {
    Admitted { dedupe_key: String },
    DuplicateSkipped { dedupe_key: String },
    RefusedTrustRevoked,
    RefusedWorkflowDrift { reason: String },
    SkippedCondition { reason: String },
}

/// Result of admitting and firing a task through the single durable admission path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmittedTriggerFire {
    Started {
        dedupe_key: String,
        thread_id: String,
    },
    NotAdmitted(WorkflowAdmissionOutcome),
    SkippedPrerequisite {
        dedupe_key: String,
        reason: String,
    },
    PrerequisiteError {
        dedupe_key: String,
        reason: String,
    },
    Cancelled {
        dedupe_key: String,
        reason: String,
    },
    DuplicateInFlight {
        dedupe_key: String,
    },
}

fn push_len_prefixed(hasher: &mut Sha256, value: &str) {
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
}

/// Computes the deterministic canonical dedupe key for
/// `(project_id, source_kind, task_id, occurrence_key, workflow_id, workflow_version,
/// workflow_revision)`. Length-prefixing every field prevents separator collisions and
/// the `workflow_admission:v1:` prefix keeps keys disjoint from legacy background prefixes.
pub fn canonical_dedupe_key(req: &WorkflowAdmissionRequest) -> String {
    let mut hasher = Sha256::new();
    push_len_prefixed(&mut hasher, req.project_id.trim());
    push_len_prefixed(&mut hasher, req.source_kind.as_str());
    push_len_prefixed(&mut hasher, req.task_id.trim());
    push_len_prefixed(&mut hasher, req.occurrence_key.trim());
    match req.workflow_binding.as_ref() {
        Some(binding) => {
            push_len_prefixed(&mut hasher, "1");
            push_len_prefixed(&mut hasher, binding.workflow_id.trim());
            push_len_prefixed(&mut hasher, &binding.workflow_version.to_string());
            push_len_prefixed(&mut hasher, binding.workflow_revision.trim());
        }
        None => {
            push_len_prefixed(&mut hasher, "0");
            push_len_prefixed(&mut hasher, "");
            push_len_prefixed(&mut hasher, "0");
            push_len_prefixed(&mut hasher, "");
        }
    }
    let digest = hasher.finalize();
    format!("{DEDUPE_PREFIX}{}", hex(&digest))
}

impl Core {
    /// Evaluates trust, pinned Crew workflow binding, and prerequisite conditions fail-closed,
    /// then atomically claims the canonical dedupe key in SQLite so duplicate deliveries,
    /// concurrent starts, and daemon restarts admit at most one logical run per occurrence.
    pub fn admit_workflow_trigger(
        &self,
        req: &WorkflowAdmissionRequest,
    ) -> Result<WorkflowAdmissionOutcome> {
        let project_id = req.project_id.trim();
        let task_id = req.task_id.trim();
        let occurrence_key = req.occurrence_key.trim();
        if project_id.is_empty() || task_id.is_empty() || occurrence_key.is_empty() {
            return Err(CoreError::Invalid(
                "Workflow admission requires project_id, task_id, and occurrence_key.".into(),
            ));
        }

        // Fail closed on revoked trust before claiming or creating any side effects.
        if !req.trust_verified {
            return Ok(WorkflowAdmissionOutcome::RefusedTrustRevoked);
        }
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Ok(WorkflowAdmissionOutcome::RefusedTrustRevoked);
        }

        // Re-verify pinned Crew workflow binding before claiming.
        if let Some(binding) = req.workflow_binding.as_ref()
            && let Err(error) = self.verify_crew_workflow_binding(&project.id, binding)
        {
            return Ok(WorkflowAdmissionOutcome::RefusedWorkflowDrift {
                reason: error.public_message(),
            });
        }

        // Skip cleanly on unmet prerequisite/condition before claiming.
        if !req.prerequisite_met {
            return Ok(WorkflowAdmissionOutcome::SkippedCondition {
                reason: "Trigger prerequisite or condition was not met.".into(),
            });
        }

        let dedupe_key = canonical_dedupe_key(req);
        if self.store.claim_background_event(&dedupe_key)? {
            Ok(WorkflowAdmissionOutcome::Admitted { dedupe_key })
        } else {
            Ok(WorkflowAdmissionOutcome::DuplicateSkipped { dedupe_key })
        }
    }

    /// Read-only check of whether a workflow trigger occurrence has already been durably admitted.
    pub fn workflow_trigger_admitted(&self, req: &WorkflowAdmissionRequest) -> Result<bool> {
        self.store
            .background_event_claimed(&canonical_dedupe_key(req))
    }

    /// Routes a trigger through the single durable admission gate and fires the task only when
    /// admitted. Verifies request-vs-task consistency, trust, workflow binding, and caller
    /// prerequisite fail-closed first, then delegates to `fire_recorded_outcome_for_occurrence`
    /// so in-flight locks, checkout verification, and task-level prerequisite evaluation run
    /// BEFORE claiming in `crew_background_events` (preventing burned dedupe keys).
    pub async fn admit_and_fire_workflow_trigger(
        &self,
        req: &WorkflowAdmissionRequest,
        task: &ScheduledTask,
        prompt: &str,
    ) -> Result<AdmittedTriggerFire> {
        let project_id = req.project_id.trim();
        let task_id = req.task_id.trim();
        let occurrence_key = req.occurrence_key.trim();
        if project_id.is_empty() || task_id.is_empty() || occurrence_key.is_empty() {
            return Err(CoreError::Invalid(
                "Workflow admission requires project_id, task_id, and occurrence_key.".into(),
            ));
        }
        if project_id != task.project_id
            || task_id != task.id
            || req.workflow_binding != task.crew_workflow
        {
            return Err(CoreError::Invalid(
                "Workflow admission request does not match the target task.".into(),
            ));
        }

        // Fast-path fail-closed checks before entering task_runs or claiming in SQLite.
        if !req.trust_verified {
            return Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::RefusedTrustRevoked,
            ));
        }
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::RefusedTrustRevoked,
            ));
        }
        if let Some(binding) = req.workflow_binding.as_ref()
            && let Err(error) = self.verify_crew_workflow_binding(&project.id, binding)
        {
            return Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::RefusedWorkflowDrift {
                    reason: error.public_message(),
                },
            ));
        }
        if !req.prerequisite_met {
            return Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::SkippedCondition {
                    reason: "Trigger prerequisite or condition was not met.".into(),
                },
            ));
        }
        let dedupe_key = canonical_dedupe_key(req);
        if self.store.background_event_claimed(&dedupe_key)? {
            return Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::DuplicateSkipped { dedupe_key },
            ));
        }

        match self
            .fire_recorded_outcome_for_occurrence(
                task,
                prompt,
                req.source_kind.as_str(),
                Some((req.source_kind, occurrence_key.to_owned())),
            )
            .await?
        {
            RecordedFire::Started(thread_id) => Ok(AdmittedTriggerFire::Started {
                dedupe_key,
                thread_id,
            }),
            RecordedFire::DuplicateAdmitted => Ok(AdmittedTriggerFire::NotAdmitted(
                WorkflowAdmissionOutcome::DuplicateSkipped { dedupe_key },
            )),
            RecordedFire::SkippedPrerequisite(reason) => {
                Ok(AdmittedTriggerFire::SkippedPrerequisite { dedupe_key, reason })
            }
            RecordedFire::PrerequisiteError(reason) => {
                Ok(AdmittedTriggerFire::PrerequisiteError { dedupe_key, reason })
            }
            RecordedFire::Cancelled(reason) => {
                Ok(AdmittedTriggerFire::Cancelled { dedupe_key, reason })
            }
            RecordedFire::DuplicateInFlight => {
                Ok(AdmittedTriggerFire::DuplicateInFlight { dedupe_key })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_dedupe_key_prevents_boundary_collisions_and_ignores_now_ms() {
        let req = |project_id: &str, task_id: &str, binding: Option<CrewWorkflowBinding>| {
            WorkflowAdmissionRequest {
                project_id: project_id.into(),
                task_id: task_id.into(),
                source_kind: TriggerSourceKind::Webhook,
                occurrence_key: "occ".into(),
                workflow_binding: binding,
                trust_verified: true,
                prerequisite_met: true,
                now_ms: 1_797_800_000_000,
            }
        };
        let a = req("p:1", "t", None);
        let b = req("p", "1:t", None);
        assert_ne!(canonical_dedupe_key(&a), canonical_dedupe_key(&b));

        let empty_binding = CrewWorkflowBinding {
            workflow_id: String::new(),
            workflow_version: 0,
            workflow_revision: String::new(),
            objective_template: None,
        };
        let with_empty = req("p:1", "t", Some(empty_binding));
        assert_ne!(canonical_dedupe_key(&a), canonical_dedupe_key(&with_empty));

        let mut later = a.clone();
        later.now_ms += 60_000;
        later.project_id = "  p:1  ".into();
        later.occurrence_key = " occ ".into();
        assert_eq!(canonical_dedupe_key(&a), canonical_dedupe_key(&later));
    }

    #[test]
    fn dst_transitions_and_missed_windows_admit_each_slot_once() {
        let dir = crate::testing::TempDir::new();
        let mut cfg =
            crate::app::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        cfg.engines.lookup_latest = false;
        let core = Core::open(cfg).unwrap();
        let repo = dir.path().join("dst-windows");
        std::fs::create_dir_all(&repo).unwrap();
        let repo_str = repo.to_string_lossy();
        let project = core
            .store
            .add_project(crate::store::NewProject {
                name: "dst-windows",
                path: &repo_str,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();

        let fixed = |time: &str, offset: i32| orbyn_contracts::TaskSchedule {
            kind: "fixed_time".into(),
            every_minutes: None,
            time: Some(time.into()),
            weekdays: Vec::new(),
            utc_offset_minutes: offset,
            after_thread: None,
            only_on_success: false,
        };
        let slot_edt = crate::util::parse_time("2026-11-01T01:30:00-04:00").unwrap();
        let now_est = crate::util::parse_time("2026-11-01T01:00:00-05:00").unwrap();
        let next_slot =
            super::super::schedule::next_after_fire(&fixed("01:30", -300), slot_edt, now_est)
                .unwrap()
                .unwrap();
        assert_eq!(next_slot - slot_edt, 25 * 3600);

        let slot_spring = crate::util::parse_time("2026-03-08T02:30:00-05:00").unwrap();
        let next_spring = super::super::schedule::next_after_fire(
            &fixed("02:30", -240),
            slot_spring,
            slot_spring,
        )
        .unwrap()
        .unwrap();
        assert_eq!(next_spring - slot_spring, 23 * 3600);

        let interval = orbyn_contracts::TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(15),
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        };
        let missed_due = 1_800_000_000i64;
        let next_grid = super::super::schedule::next_after_fire(
            &interval,
            missed_due,
            missed_due + 5 * 900 + 42,
        )
        .unwrap()
        .unwrap();
        assert_eq!(next_grid, missed_due + 6 * 900);

        let req = WorkflowAdmissionRequest {
            project_id: project.id,
            task_id: "task-dst".into(),
            source_kind: TriggerSourceKind::Timed,
            occurrence_key: format!("slot:{missed_due}"),
            workflow_binding: None,
            trust_verified: true,
            prerequisite_met: true,
            now_ms: 1_797_800_000_000,
        };
        assert!(matches!(
            core.admit_workflow_trigger(&req).unwrap(),
            WorkflowAdmissionOutcome::Admitted { .. }
        ));
        assert!(matches!(
            core.admit_workflow_trigger(&req).unwrap(),
            WorkflowAdmissionOutcome::DuplicateSkipped { .. }
        ));
    }
}
