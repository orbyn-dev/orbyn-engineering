//! K9-a target resolution: the parent conversation, trusted project, known worker and latest
//! completed compaction episode for person/Chief routes and worker MCP tools.

use orbyn_contracts::{Thread, ThreadEvent};

use super::{latest_completed_compaction, parse_episode, refuse};
use crate::app::Core;
use crate::error::{CoreError, Result};

pub(super) struct Target {
    pub(super) worker: Thread,
    pub(super) events: Vec<ThreadEvent>,
    pub(super) latest_seq: i64,
}

/// Validate the parent conversation, trusted project, known worker and latest completed
/// compaction episode. Unknown/other-thread workers are `404`; no compaction and stale episodes
/// are `409`; untrusted projects are `403`.
pub(super) fn resolve_target(
    core: &Core,
    thread_id: &str,
    worker_id: &str,
    episode: Option<&str>,
) -> Result<Target> {
    core.crew_preview_only()?;
    if thread_id.trim().is_empty() || worker_id.trim().is_empty() {
        return Err(CoreError::Invalid(
            "thread_id and worker_thread_id are required".into(),
        ));
    }
    let thread = core.store.thread(thread_id)?;
    if thread.scratch
        || thread.lifecycle.as_ref().is_some_and(|lifecycle| {
            lifecycle.relation.is_some() || lifecycle.archived_at.is_some()
        })
    {
        return Err(CoreError::Invalid(
            "Open the parent conversation to restore recorded context.".into(),
        ));
    }
    let project = core.store.project(&thread.project_id)?;
    if !project.trusted {
        return Err(refuse(
            403,
            "untrusted_project",
            "Trust this project before restoring recorded context.",
        ));
    }
    let worker = core
        .store
        .thread(worker_id)
        .map_err(|_| CoreError::NotFound(format!("worker thread {worker_id}")))?;
    if worker.project_id != thread.project_id {
        return Err(CoreError::NotFound(format!(
            "worker thread {worker_id} in this conversation"
        )));
    }
    let bots = core.crew_thread_bots(thread_id)?.bots;
    let linked_by_bot = bots
        .iter()
        .any(|bot| bot.worker_thread_id.as_deref() == Some(worker_id));
    let linked_by_parent = worker
        .lifecycle
        .as_ref()
        .and_then(|lifecycle| lifecycle.parent_thread_id.as_deref())
        == Some(thread_id);
    let linked_by_run = core
        .store
        .crew_task_for_worker(worker_id)
        .ok()
        .flatten()
        .is_some_and(|(task, _)| {
            core.store
                .crew_run(&task.id)
                .ok()
                .flatten()
                .is_some_and(|run| run.lead_thread_id == thread_id)
        });
    if !(linked_by_bot || linked_by_parent || linked_by_run) {
        return Err(CoreError::NotFound(format!(
            "worker thread {worker_id} in this conversation"
        )));
    }
    let events = core.store.thread_event_tail(worker_id, 5_000)?;
    let Some(latest_seq) = latest_completed_compaction(&events) else {
        return Err(refuse(
            409,
            "restore_no_compaction",
            "This worker has no completed context compaction to restore from.",
        ));
    };
    if let Some(raw) = episode {
        let Some(seq) = parse_episode(raw) else {
            return Err(refuse(
                422,
                "restore_invalid_request",
                "episode must be compaction:<seq> or an event sequence number.",
            ));
        };
        if seq != latest_seq {
            return Err(refuse(
                409,
                "restore_episode_superseded",
                "A newer compaction episode has replaced this selection episode.",
            ));
        }
    }
    Ok(Target {
        worker,
        events,
        latest_seq,
    })
}

/// Validate the worker's own thread and latest completed compaction episode for a worker MCP tool.
/// The parent-conversation link is not required here; the worker is the caller, and its project
/// must be trusted.
pub(super) fn resolve_own_target(
    core: &Core,
    worker_id: &str,
    episode: Option<&str>,
) -> Result<Target> {
    core.crew_preview_only()?;
    if worker_id.trim().is_empty() {
        return Err(CoreError::Invalid("worker_thread_id is required".into()));
    }
    let worker = core
        .store
        .thread(worker_id)
        .map_err(|_| CoreError::NotFound(format!("worker thread {worker_id}")))?;
    let project = core.store.project(&worker.project_id)?;
    if !project.trusted {
        return Err(refuse(
            403,
            "untrusted_project",
            "Trust this project before restoring recorded context.",
        ));
    }
    let events = core.store.thread_event_tail(worker_id, 5_000)?;
    let Some(latest_seq) = latest_completed_compaction(&events) else {
        return Err(refuse(
            409,
            "restore_no_compaction",
            "This worker has no completed context compaction to restore from.",
        ));
    };
    if let Some(raw) = episode {
        let Some(seq) = parse_episode(raw) else {
            return Err(refuse(
                422,
                "restore_invalid_request",
                "episode must be compaction:<seq> or an event sequence number.",
            ));
        };
        if seq != latest_seq {
            return Err(refuse(
                409,
                "restore_episode_superseded",
                "A newer compaction episode has replaced this selection episode.",
            ));
        }
    }
    Ok(Target {
        worker,
        events,
        latest_seq,
    })
}
