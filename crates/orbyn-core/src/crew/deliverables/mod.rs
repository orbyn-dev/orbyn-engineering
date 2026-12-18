//! Explicit deliverables (plan P1, design `crew-deliverables`): a Person route and a thin Chief
//! command present selected final files for a Crew task; the session view derives each file's
//! verified/presented/changed/missing/moved state from recorded facts and the workspace file.
//!
//! A presented file must be an observed changed file of the task or inside its declared write scope,
//! must resolve inside the parent conversation's checkout (no absolute path, `..` or symlink escape),
//! and is stored by name, size and sha256 only; file contents never leave the request.

mod derive;
mod facts;

use orbyn_contracts::{PresentDeliverableRequest, RemoveDeliverableRequest, SessionDeliverable};

use crate::app::Core;
use crate::crew::bot_drain::paths_overlap;
use crate::error::{CoreError, Result};
use crate::store::NewCrewDeliverable;
pub(crate) use derive::deliverable_rows;
use derive::derive_one;
use facts::{
    FileState, observed_paths, producing_facts, validate_deliverable_path, workspace_file,
    workspace_root, write_scope_patterns,
};

/// The local person route presents as `person`; the Chief tool presents as `chief`.
const PERSON: &str = "person";
pub(crate) const CHIEF: &str = "chief";

impl Core {
    /// Presents one selected final file for a task in this parent conversation's session view.
    /// Person/local-only route; a file outside the task's observed changes and write scope, or
    /// outside the workspace, is refused.
    pub fn crew_present_deliverable(
        &self,
        thread_id: &str,
        request: &PresentDeliverableRequest,
    ) -> Result<SessionDeliverable> {
        self.present_deliverable(thread_id, request, PERSON)
    }

    /// Removes one presented path from this conversation. Idempotent: a path that was not
    /// presented is already absent.
    pub fn crew_remove_deliverable(
        &self,
        thread_id: &str,
        request: &RemoveDeliverableRequest,
    ) -> Result<()> {
        self.crew_preview_only()?;
        let thread = self.deliverable_thread(thread_id)?;
        let path = validate_deliverable_path(&request.path)?;
        self.store.remove_crew_deliverable(&thread.id, &path)?;
        Ok(())
    }

    /// The thin Chief/agent command path: same validation and storage as the Person route, with
    /// the selector recorded as `chief`. Used only by the goal `present` action; never bypasses
    /// the observed/write-scope or workspace checks.
    pub(crate) fn present_deliverable_as_chief(
        &self,
        thread_id: &str,
        request: &PresentDeliverableRequest,
    ) -> Result<SessionDeliverable> {
        self.present_deliverable(thread_id, request, CHIEF)
    }

    fn deliverable_thread(&self, thread_id: &str) -> Result<orbyn_contracts::Thread> {
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }
        let thread = self.store.thread(thread_id)?;
        if thread.scratch
            || thread.lifecycle.as_ref().is_some_and(|lifecycle| {
                lifecycle.relation.is_some() || lifecycle.archived_at.is_some()
            })
        {
            return Err(CoreError::Invalid(
                "Open the parent conversation to manage deliverables.".into(),
            ));
        }
        Ok(thread)
    }

    fn present_deliverable(
        &self,
        thread_id: &str,
        request: &PresentDeliverableRequest,
        selected_by: &str,
    ) -> Result<SessionDeliverable> {
        self.crew_preview_only()?;
        let thread = self.deliverable_thread(thread_id)?;
        let goal = self.store.crew_goal(thread_id).ok().flatten();
        let path = validate_deliverable_path(&request.path)?;
        let producing = producing_facts(self, &thread, goal.as_ref(), &request.task_id)?;
        let observed = observed_paths(self, &producing.task_id);
        let scope = write_scope_patterns(self, &producing.task_id);
        let eligible = observed.iter().any(|observed| observed == &path)
            || scope.iter().any(|pattern| paths_overlap(pattern, &path));
        if !eligible {
            return Err(CoreError::Invalid(
                "That file is not an observed change or in this task's write scope.".into(),
            ));
        }
        let root = workspace_root(&thread);
        let data_dir = Some(self.config.data_dir.as_path());
        let (digest, size) = match workspace_file(&root, data_dir, &path) {
            FileState::Present { digest, size } => (digest, size),
            FileState::Absent => {
                return Err(CoreError::Invalid(
                    "The selected file is not present in the workspace.".into(),
                ));
            }
            FileState::Unavailable => {
                return Err(CoreError::Invalid(
                    "The selected file cannot be read safely in the workspace.".into(),
                ));
            }
        };
        let row = self.store.present_crew_deliverable(NewCrewDeliverable {
            parent_thread_id: &thread.id,
            task_id: &producing.task_id,
            attempt_id: &producing.attempt_id,
            path: &path,
            producing_bot_id: &producing.producing_bot_id,
            revision: &producing.revision,
            digest: &digest,
            size,
            selected_by,
        })?;
        Ok(derive_one(self, &thread, goal.as_ref(), &row))
    }
}
