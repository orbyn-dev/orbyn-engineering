//! Read-time derivation of a deliverable's state from stored selection plus the workspace file.
//!
//! The read never writes and never claims verification without recorded evidence: `verified` needs
//! both a matching digest and a positive verification label for the stored task and revision.

use orbyn_contracts::{CrewGoal, SessionDeliverable, Thread};

use super::facts::{
    FileState, bot_name, observed_paths, verification_labels, workspace_file, workspace_root,
};
use crate::app::Core;
use crate::error::Result;
use crate::store::{CrewDeliverable, DELIVERABLES_LIMIT};

/// Every presented deliverable for this parent conversation, oldest selection first, capped.
pub(crate) fn deliverable_rows(
    core: &Core,
    thread: &Thread,
    goal: Option<&CrewGoal>,
) -> Result<Vec<SessionDeliverable>> {
    let stored = core.store.crew_deliverables(&thread.id)?;
    let mut rows: Vec<SessionDeliverable> = stored
        .iter()
        .map(|row| derive_one(core, thread, goal, row))
        .collect::<Result<Vec<_>>>()?;
    rows.truncate(DELIVERABLES_LIMIT);
    Ok(rows)
}

/// Derives the public row for one stored selection.
pub(crate) fn derive_one(
    core: &Core,
    thread: &Thread,
    goal: Option<&CrewGoal>,
    row: &CrewDeliverable,
) -> Result<SessionDeliverable> {
    let root = workspace_root(thread);
    let data_dir = Some(core.config.data_dir.as_path());
    let mut moved_to: Option<String> = None;
    let mut current_digest: Option<String> = None;
    let mut current_size: Option<u64> = None;
    let mut evidence: Option<String> = None;
    let state = match workspace_file(&root, data_dir, &row.path) {
        FileState::Present { digest, .. } if digest.eq_ignore_ascii_case(&row.digest) => {
            let labels = verification_labels(core, goal, &row.task_id, &row.revision)?;
            if labels.is_empty() {
                "presented"
            } else {
                evidence = Some(labels.join(", "));
                "verified"
            }
        }
        FileState::Present { digest, size } => {
            current_digest = Some(digest);
            current_size = Some(size);
            "changed"
        }
        FileState::Absent | FileState::Unavailable => {
            // The presented path is gone: a matching digest at another observed path of the same
            // task means the file moved. Only stored observed paths are searched, never text.
            for candidate in observed_paths(core, &row.task_id)? {
                if candidate == row.path {
                    continue;
                }
                if let FileState::Present { digest, .. } =
                    workspace_file(&root, data_dir, &candidate)
                    && digest.eq_ignore_ascii_case(&row.digest)
                {
                    moved_to = Some(candidate);
                    break;
                }
            }
            if moved_to.is_some() {
                "moved"
            } else {
                "missing"
            }
        }
    };
    Ok(SessionDeliverable {
        path: row.path.clone(),
        task_id: row.task_id.clone(),
        attempt_id: row.attempt_id.clone(),
        producing_bot_id: row.producing_bot_id.clone(),
        producing_bot_name: bot_name(core, thread, goal, &row.task_id, &row.producing_bot_id)?,
        revision: row.revision.clone(),
        digest: row.digest.clone(),
        size: row.size,
        state: state.to_owned(),
        moved_to,
        current_digest,
        current_size,
        evidence,
        selected_by: row.selected_by.clone(),
        selected_at: row.selected_at.clone(),
        last_seen_at: matches!(state, "missing" | "moved").then(|| row.selected_at.clone()),
    })
}
