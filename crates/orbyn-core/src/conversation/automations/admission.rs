//! Single durable admission gate for all workflow trigger kinds (`Manual`, `Issue`,
//! `FailedThread`, `Webhook`, `Timed`).
//!
//! Computes a deterministic, collision-free canonical dedupe key over
//! `(project_id, source_kind, task_id, occurrence_key, workflow_id, workflow_version,
//! workflow_revision)` and claims it atomically in SQLite (`crew_background_events`)
//! BEFORE any thread creation, run enqueue, or model call. Project trust, pinned Crew
//! workflow bindings, and prerequisite/condition flags are re-verified fail-closed
//! prior to claiming so refused or skipped triggers create zero threads and zero runs.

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
    /// admitted. Refused, skipped, or duplicate triggers return immediately with zero threads,
    /// zero runs, and zero model calls.
    pub async fn admit_and_fire_workflow_trigger(
        &self,
        req: &WorkflowAdmissionRequest,
        task: &ScheduledTask,
        prompt: &str,
    ) -> Result<AdmittedTriggerFire> {
        let dedupe_key = match self.admit_workflow_trigger(req)? {
            WorkflowAdmissionOutcome::Admitted { dedupe_key } => dedupe_key,
            other => return Ok(AdmittedTriggerFire::NotAdmitted(other)),
        };
        match self
            .fire_recorded_outcome(task, prompt, req.source_kind.as_str())
            .await?
        {
            RecordedFire::Started(thread_id) => Ok(AdmittedTriggerFire::Started {
                dedupe_key,
                thread_id,
            }),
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
